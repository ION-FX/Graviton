// WebGL 1: Khronos API and constants over native OpenGL ES 3 contexts (`src/page/webgl.rs`).
// Inserted inside the dom.js closure after canvas.js, so `N` stays private to browser code.
const GL_ERR = { INV_ENUM: 0x0500, INV_VALUE: 0x0501, INV_OP: 0x0502, OOM: 0x0505 };
const GL_LOST = 0x9242;
const GLC = {
  DEPTH_BUFFER_BIT: 256, STENCIL_BUFFER_BIT: 1024, COLOR_BUFFER_BIT: 16384, POINTS: 0, LINES: 1, LINE_LOOP: 2,
  LINE_STRIP: 3, TRIANGLES: 4, TRIANGLE_STRIP: 5, TRIANGLE_FAN: 6, ZERO: 0, ONE: 1,
  SRC_COLOR: 768, ONE_MINUS_SRC_COLOR: 769, SRC_ALPHA: 770, ONE_MINUS_SRC_ALPHA: 771, DST_ALPHA: 772, ONE_MINUS_DST_ALPHA: 773,
  DST_COLOR: 774, ONE_MINUS_DST_COLOR: 775, SRC_ALPHA_SATURATE: 776, FUNC_ADD: 32774, BLEND_EQUATION: 32777, BLEND_EQUATION_RGB: 32777,
  BLEND_EQUATION_ALPHA: 34877, FUNC_SUBTRACT: 32778, FUNC_REVERSE_SUBTRACT: 32779, BLEND_DST_RGB: 32968, BLEND_SRC_RGB: 32969, BLEND_DST_ALPHA: 32970,
  BLEND_SRC_ALPHA: 32971, CONSTANT_COLOR: 32769, ONE_MINUS_CONSTANT_COLOR: 32770, CONSTANT_ALPHA: 32771, ONE_MINUS_CONSTANT_ALPHA: 32772, BLEND_COLOR: 32773,
  ARRAY_BUFFER: 34962, ELEMENT_ARRAY_BUFFER: 34963, ARRAY_BUFFER_BINDING: 34964, ELEMENT_ARRAY_BUFFER_BINDING: 34965, STREAM_DRAW: 35040, STATIC_DRAW: 35044,
  DYNAMIC_DRAW: 35048, BUFFER_SIZE: 34660, BUFFER_USAGE: 34661, CURRENT_VERTEX_ATTRIB: 34342, FRONT: 1028, BACK: 1029,
  FRONT_AND_BACK: 1032, TEXTURE_2D: 3553, CULL_FACE: 2884, BLEND: 3042, DITHER: 3024, STENCIL_TEST: 2960,
  DEPTH_TEST: 2929, SCISSOR_TEST: 3089, POLYGON_OFFSET_FILL: 32823, SAMPLE_ALPHA_TO_COVERAGE: 32926, SAMPLE_COVERAGE: 32928, NO_ERROR: 0,
  INVALID_ENUM: 1280, INVALID_VALUE: 1281, INVALID_OPERATION: 1282, OUT_OF_MEMORY: 1285, CW: 2304, CCW: 2305,
  LINE_WIDTH: 2849, ALIASED_POINT_SIZE_RANGE: 33901, ALIASED_LINE_WIDTH_RANGE: 33902, CULL_FACE_MODE: 2885, FRONT_FACE: 2886, DEPTH_RANGE: 2928,
  DEPTH_WRITEMASK: 2930, DEPTH_CLEAR_VALUE: 2931, DEPTH_FUNC: 2932, STENCIL_CLEAR_VALUE: 2961, STENCIL_FUNC: 2962, STENCIL_FAIL: 2964,
  STENCIL_PASS_DEPTH_FAIL: 2965, STENCIL_PASS_DEPTH_PASS: 2966, STENCIL_REF: 2967, STENCIL_VALUE_MASK: 2963, STENCIL_WRITEMASK: 2968, STENCIL_BACK_FUNC: 34816,
  STENCIL_BACK_FAIL: 34817, STENCIL_BACK_PASS_DEPTH_FAIL: 34818, STENCIL_BACK_PASS_DEPTH_PASS: 34819, STENCIL_BACK_REF: 36003, STENCIL_BACK_VALUE_MASK: 36004, STENCIL_BACK_WRITEMASK: 36005,
  VIEWPORT: 2978, SCISSOR_BOX: 3088, COLOR_CLEAR_VALUE: 3106, COLOR_WRITEMASK: 3107, UNPACK_ALIGNMENT: 3317, PACK_ALIGNMENT: 3333,
  MAX_TEXTURE_SIZE: 3379, MAX_VIEWPORT_DIMS: 3386, SUBPIXEL_BITS: 3408, RED_BITS: 3410, GREEN_BITS: 3411, BLUE_BITS: 3412,
  ALPHA_BITS: 3413, DEPTH_BITS: 3414, STENCIL_BITS: 3415, POLYGON_OFFSET_UNITS: 10752, POLYGON_OFFSET_FACTOR: 32824, TEXTURE_BINDING_2D: 32873,
  SAMPLE_BUFFERS: 32936, SAMPLES: 32937, SAMPLE_COVERAGE_VALUE: 32938, SAMPLE_COVERAGE_INVERT: 32939, COMPRESSED_TEXTURE_FORMATS: 34467, DONT_CARE: 4352,
  FASTEST: 4353, NICEST: 4354, GENERATE_MIPMAP_HINT: 33170, BYTE: 5120, UNSIGNED_BYTE: 5121, SHORT: 5122,
  UNSIGNED_SHORT: 5123, INT: 5124, UNSIGNED_INT: 5125, FLOAT: 5126, DEPTH_COMPONENT: 6402, ALPHA: 6406,
  RGB: 6407, RGBA: 6408, LUMINANCE: 6409, LUMINANCE_ALPHA: 6410, UNSIGNED_SHORT_4_4_4_4: 32819, UNSIGNED_SHORT_5_5_5_1: 32820,
  UNSIGNED_SHORT_5_6_5: 33635, FRAGMENT_SHADER: 35632, VERTEX_SHADER: 35633, MAX_VERTEX_ATTRIBS: 34921, MAX_VERTEX_UNIFORM_VECTORS: 36347, MAX_VARYING_VECTORS: 36348,
  MAX_COMBINED_TEXTURE_IMAGE_UNITS: 35661, MAX_VERTEX_TEXTURE_IMAGE_UNITS: 35660, MAX_TEXTURE_IMAGE_UNITS: 34930, MAX_FRAGMENT_UNIFORM_VECTORS: 36349, SHADER_TYPE: 35663, DELETE_STATUS: 35712,
  LINK_STATUS: 35714, VALIDATE_STATUS: 35715, ATTACHED_SHADERS: 35717, ACTIVE_UNIFORMS: 35718, ACTIVE_ATTRIBUTES: 35721, SHADING_LANGUAGE_VERSION: 35724,
  CURRENT_PROGRAM: 35725, NEVER: 512, LESS: 513, EQUAL: 514, LEQUAL: 515, GREATER: 516,
  NOTEQUAL: 517, GEQUAL: 518, ALWAYS: 519, KEEP: 7680, REPLACE: 7681, INCR: 7682,
  DECR: 7683, INVERT: 5386, INCR_WRAP: 34055, DECR_WRAP: 34056, VENDOR: 7936, RENDERER: 7937,
  VERSION: 7938, NEAREST: 9728, LINEAR: 9729, NEAREST_MIPMAP_NEAREST: 9984, LINEAR_MIPMAP_NEAREST: 9985, NEAREST_MIPMAP_LINEAR: 9986,
  LINEAR_MIPMAP_LINEAR: 9987, TEXTURE_MAG_FILTER: 10240, TEXTURE_MIN_FILTER: 10241, TEXTURE_WRAP_S: 10242, TEXTURE_WRAP_T: 10243, TEXTURE: 5890,
  TEXTURE_CUBE_MAP: 34067, TEXTURE_BINDING_CUBE_MAP: 34068, TEXTURE_CUBE_MAP_POSITIVE_X: 34069, TEXTURE_CUBE_MAP_NEGATIVE_X: 34070, TEXTURE_CUBE_MAP_POSITIVE_Y: 34071, TEXTURE_CUBE_MAP_NEGATIVE_Y: 34072,
  TEXTURE_CUBE_MAP_POSITIVE_Z: 34073, TEXTURE_CUBE_MAP_NEGATIVE_Z: 34074, MAX_CUBE_MAP_TEXTURE_SIZE: 34076, TEXTURE0: 33984, TEXTURE1: 33985, TEXTURE2: 33986,
  TEXTURE3: 33987, TEXTURE4: 33988, TEXTURE5: 33989, TEXTURE6: 33990, TEXTURE7: 33991, TEXTURE8: 33992,
  TEXTURE9: 33993, TEXTURE10: 33994, TEXTURE11: 33995, TEXTURE12: 33996, TEXTURE13: 33997, TEXTURE14: 33998,
  TEXTURE15: 33999, TEXTURE16: 34000, TEXTURE17: 34001, TEXTURE18: 34002, TEXTURE19: 34003, TEXTURE20: 34004,
  TEXTURE21: 34005, TEXTURE22: 34006, TEXTURE23: 34007, TEXTURE24: 34008, TEXTURE25: 34009, TEXTURE26: 34010,
  TEXTURE27: 34011, TEXTURE28: 34012, TEXTURE29: 34013, TEXTURE30: 34014, TEXTURE31: 34015, ACTIVE_TEXTURE: 34016,
  REPEAT: 10497, CLAMP_TO_EDGE: 33071, MIRRORED_REPEAT: 33648, FLOAT_VEC2: 35664, FLOAT_VEC3: 35665, FLOAT_VEC4: 35666,
  INT_VEC2: 35667, INT_VEC3: 35668, INT_VEC4: 35669, BOOL: 35670, BOOL_VEC2: 35671, BOOL_VEC3: 35672,
  BOOL_VEC4: 35673, FLOAT_MAT2: 35674, FLOAT_MAT3: 35675, FLOAT_MAT4: 35676, SAMPLER_2D: 35678, SAMPLER_CUBE: 35680,
  VERTEX_ATTRIB_ARRAY_ENABLED: 34338, VERTEX_ATTRIB_ARRAY_SIZE: 34339, VERTEX_ATTRIB_ARRAY_STRIDE: 34340, VERTEX_ATTRIB_ARRAY_TYPE: 34341, VERTEX_ATTRIB_ARRAY_NORMALIZED: 34922, VERTEX_ATTRIB_ARRAY_POINTER: 34373,
  VERTEX_ATTRIB_ARRAY_BUFFER_BINDING: 34975, IMPLEMENTATION_COLOR_READ_TYPE: 35738, IMPLEMENTATION_COLOR_READ_FORMAT: 35739, COMPILE_STATUS: 35713, LOW_FLOAT: 36336, MEDIUM_FLOAT: 36337,
  HIGH_FLOAT: 36338, LOW_INT: 36339, MEDIUM_INT: 36340, HIGH_INT: 36341, FRAMEBUFFER: 36160, RENDERBUFFER: 36161,
  RGBA4: 32854, RGB5_A1: 32855, RGB565: 36194, DEPTH_COMPONENT16: 33189, STENCIL_INDEX8: 36168, DEPTH_STENCIL: 34041,
  RENDERBUFFER_WIDTH: 36162, RENDERBUFFER_HEIGHT: 36163, RENDERBUFFER_INTERNAL_FORMAT: 36164, RENDERBUFFER_RED_SIZE: 36176, RENDERBUFFER_GREEN_SIZE: 36177, RENDERBUFFER_BLUE_SIZE: 36178,
  RENDERBUFFER_ALPHA_SIZE: 36179, RENDERBUFFER_DEPTH_SIZE: 36180, RENDERBUFFER_STENCIL_SIZE: 36181, FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: 36048, FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: 36049, FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL: 36050,
  FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE: 36051, COLOR_ATTACHMENT0: 36064, DEPTH_ATTACHMENT: 36096, STENCIL_ATTACHMENT: 36128, DEPTH_STENCIL_ATTACHMENT: 33306, NONE: 0,
  FRAMEBUFFER_COMPLETE: 36053, FRAMEBUFFER_INCOMPLETE_ATTACHMENT: 36054, FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT: 36055, FRAMEBUFFER_INCOMPLETE_DIMENSIONS: 36057, FRAMEBUFFER_UNSUPPORTED: 36061, FRAMEBUFFER_BINDING: 36006,
  RENDERBUFFER_BINDING: 36007, MAX_RENDERBUFFER_SIZE: 34024, INVALID_FRAMEBUFFER_OPERATION: 1286, UNPACK_FLIP_Y_WEBGL: 37440, UNPACK_PREMULTIPLY_ALPHA_WEBGL: 37441, CONTEXT_LOST_WEBGL: 37442,
  UNPACK_COLORSPACE_CONVERSION_WEBGL: 37443, BROWSER_DEFAULT_WEBGL: 37444, RGB8: 32849, RGBA8: 32856,
};
const glConstDesc = v => ({ value: v, writable: false, enumerable: true, configurable: false });
function glInterface(name, base) {
  const C = { [name]: class extends (base || Object) { constructor() { throw new TypeError('Illegal constructor'); } } }[name];
  Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  return C;
}
const WebGLObject = glInterface('WebGLObject');
const WebGLBuffer = glInterface('WebGLBuffer', WebGLObject);
const WebGLTexture = glInterface('WebGLTexture', WebGLObject);
const WebGLProgram = glInterface('WebGLProgram', WebGLObject);
const WebGLShader = glInterface('WebGLShader', WebGLObject);
const WebGLFramebuffer = glInterface('WebGLFramebuffer', WebGLObject);
const WebGLRenderbuffer = glInterface('WebGLRenderbuffer', WebGLObject);
const WebGLUniformLocation = glInterface('WebGLUniformLocation');
const WebGLActiveInfo = glInterface('WebGLActiveInfo');
const WebGLShaderPrecisionFormat = glInterface('WebGLShaderPrecisionFormat');
const WebGLVertexArrayObjectOES = glInterface('WebGLVertexArrayObjectOES');

class WebGLContextEvent extends Event {
  constructor(type, o = {}) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'WebGLContextEvent': 1 argument required");
    super(String(type), o || {});
    hide(this, '_status', o && o.statusMessage !== undefined ? String(o.statusMessage) : '');
  }
  get statusMessage() { return this._status; }
}
Object.defineProperty(WebGLContextEvent.prototype, Symbol.toStringTag, { value: 'WebGLContextEvent', configurable: true });

// Native bytes view of any ArrayBufferView or ArrayBuffer, honoring byteOffset and byteLength.
const glU8 = v => {
  if (v instanceof Uint8Array) return v;
  if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
  if (v instanceof ArrayBuffer) return new Uint8Array(v);
  return null;
};
const glPutErr = (gl, code) => { if (gl._errs.length < 64 && !gl._errs.includes(code)) gl._errs.push(code); };
const glInt = v => { const n = Number(v); return Number.isFinite(n) ? (n < 0 ? Math.ceil(n) : Math.floor(n)) : 0; };
const glNums = v => Array.isArray(v) ? v.map(Number) : ArrayBuffer.isView(v) ? Array.from(v, Number) : (v == null || typeof v.length !== 'number') ? null : Array.from(v, Number);
const glEnumIn = (v, list) => list.includes(v >>> 0);
const glBpe = type => type === GLC.FLOAT || type === 0x1404 || type === 0x1405 || type === 0x8368 || type === 0x8D9F ? 4 : (type === GLC.BYTE || type === GLC.UNSIGNED_BYTE) ? 1 : 2;
const glTexChannels = fmt => fmt === GLC.RGBA || fmt === 0x8C42 || fmt === 0x8D99 ? 4 : fmt === GLC.RGB || fmt === 0x8C40 || fmt === 0x8D98 ? 3 : fmt === GLC.LUMINANCE_ALPHA || fmt === 0x8227 || fmt === 0x8228 ? 2 : 1;
const glHalfType = 0x8D61;
const glPixelBPP = (fmt, type) => {
  if (type === GLC.UNSIGNED_SHORT_4_4_4_4 || type === GLC.UNSIGNED_SHORT_5_5_5_1 || type === GLC.UNSIGNED_SHORT_5_6_5) return 2;
  return glTexChannels(fmt) * (type === GLC.FLOAT ? 4 : (type === glHalfType || type === GLC.BYTE || type === GLC.UNSIGNED_BYTE) ? 1 : 2);
};
const glWrapOfType = (C, gl, h, fill) => { const o = Object.create(C.prototype); hide(o, '_gl', gl); hide(o, '_h', h); if (fill) fill(o); return o; };
const glObjOk = (v, C, gl) => v instanceof C && v._gl === gl && !v._del;
const glBrand = (v, C) => { if (!(v instanceof C)) throw new TypeError(`parameter is not of type '${C.name}'`); };
const glF2H = f => {
  const fl = new Float32Array(1), ui = new Uint32Array(fl.buffer);
  return x => {
    fl[0] = x; const b = ui[0], s = (b >>> 16) & 0x8000, e = ((b >>> 23) & 255) - 127 + 15, m = b & 0x7FFFFF;
    return e <= 0 ? s : e >= 31 ? s | 0x7C00 : s | (e << 10) | (m >>> 13);
  };
};
const glProgInfo = (gl, p) => {
  if (p._ut) return p._ut;
  const n = N.wCall(gl._id, 'getProgramParameter', [p._h, GLC.ACTIVE_UNIFORMS])[0] | 0, out = [];
  for (let i = 0; i < n; i++) {
    const r = N.wActiveInfo(gl._id, p._h, false, i);
    if (!r || !r.length) continue;
    out.push({ name: r[0], size: r[1], type: r[2], loc: N.wUniformLoc(gl._id, p._h, r[0]) });
  }
  hide(p, '_ut', out);
  return out;
};

const GL_PARAM_EXACT = new Set([
  GLC.ALIASED_LINE_WIDTH_RANGE, GLC.ALIASED_POINT_SIZE_RANGE, GLC.ARRAY_BUFFER_BINDING, GLC.BLEND, GLC.BLEND_COLOR, GLC.BLEND_DST_ALPHA, GLC.BLEND_DST_RGB, GLC.BLEND_EQUATION_ALPHA, GLC.BLEND_EQUATION_RGB, GLC.BLEND_SRC_ALPHA, GLC.BLEND_SRC_RGB,
  GLC.COLOR_CLEAR_VALUE, GLC.COLOR_WRITEMASK, GLC.COMPRESSED_TEXTURE_FORMATS, GLC.CULL_FACE, GLC.CULL_FACE_MODE, GLC.CURRENT_PROGRAM, GLC.CURRENT_VERTEX_ATTRIB, GLC.DEPTH_CLEAR_VALUE, GLC.DEPTH_FUNC, GLC.DEPTH_RANGE, GLC.DEPTH_TEST, GLC.DEPTH_WRITEMASK,
  GLC.DITHER, GLC.ELEMENT_ARRAY_BUFFER_BINDING, GLC.FRAMEBUFFER_BINDING, GLC.FRONT_FACE, GLC.GENERATE_MIPMAP_HINT, GLC.IMPLEMENTATION_COLOR_READ_FORMAT, GLC.IMPLEMENTATION_COLOR_READ_TYPE, GLC.LINE_WIDTH, GLC.MAX_COMBINED_TEXTURE_IMAGE_UNITS, GLC.MAX_CUBE_MAP_TEXTURE_SIZE,
  GLC.MAX_FRAGMENT_UNIFORM_VECTORS, GLC.MAX_RENDERBUFFER_SIZE, GLC.MAX_TEXTURE_IMAGE_UNITS, GLC.MAX_TEXTURE_SIZE, GLC.MAX_VARYING_VECTORS, GLC.MAX_VERTEX_ATTRIBS, GLC.MAX_VERTEX_TEXTURE_IMAGE_UNITS, GLC.MAX_VERTEX_UNIFORM_VECTORS, GLC.MAX_VIEWPORT_DIMS, GLC.PACK_ALIGNMENT,
  GLC.RED_BITS, GLC.GREEN_BITS, GLC.BLUE_BITS, GLC.ALPHA_BITS, GLC.DEPTH_BITS, GLC.STENCIL_BITS, GLC.POLYGON_OFFSET_FACTOR, GLC.POLYGON_OFFSET_FILL, GLC.POLYGON_OFFSET_UNITS, GLC.RENDERBUFFER_BINDING, GLC.RENDERER, GLC.SAMPLE_ALPHA_TO_COVERAGE, GLC.SAMPLE_BUFFERS, GLC.SAMPLE_COVERAGE, GLC.SAMPLE_COVERAGE_INVERT, GLC.SAMPLE_COVERAGE_VALUE, GLC.SAMPLES,
  GLC.SCISSOR_BOX, GLC.SCISSOR_TEST, GLC.SHADING_LANGUAGE_VERSION, GLC.STENCIL_BACK_FAIL, GLC.STENCIL_BACK_FUNC, GLC.STENCIL_BACK_PASS_DEPTH_FAIL, GLC.STENCIL_BACK_PASS_DEPTH_PASS, GLC.STENCIL_BACK_REF, GLC.STENCIL_BACK_VALUE_MASK, GLC.STENCIL_BACK_WRITEMASK,
  0x8824, 0x8CDF, 0x84FF, GLC.ACTIVE_TEXTURE, GLC.STENCIL_CLEAR_VALUE, GLC.STENCIL_FAIL, GLC.STENCIL_FUNC, GLC.STENCIL_PASS_DEPTH_FAIL, GLC.STENCIL_PASS_DEPTH_PASS, GLC.STENCIL_REF, GLC.STENCIL_TEST, GLC.STENCIL_VALUE_MASK, GLC.STENCIL_WRITEMASK, GLC.SUBPIXEL_BITS, GLC.TEXTURE_BINDING_2D,
  GLC.TEXTURE_BINDING_CUBE_MAP, GLC.UNPACK_ALIGNMENT, GLC.UNPACK_COLORSPACE_CONVERSION_WEBGL, GLC.UNPACK_FLIP_Y_WEBGL, GLC.UNPACK_PREMULTIPLY_ALPHA_WEBGL, GLC.VENDOR, GLC.VERSION, GLC.VIEWPORT,
]);
const GL_BOOL_EXACT = new Set([GLC.BLEND, GLC.CULL_FACE, GLC.DEPTH_TEST, GLC.DEPTH_WRITEMASK, GLC.DITHER, GLC.POLYGON_OFFSET_FILL, GLC.SAMPLE_ALPHA_TO_COVERAGE, GLC.SAMPLE_COVERAGE, GLC.SCISSOR_TEST, GLC.STENCIL_TEST, GLC.SAMPLE_COVERAGE_INVERT]);
const GL_INT_MAT_TYPES = [0x1404, 0x1405, 0x8B53, 0x8B54, 0x8B55, 0x8B56, 0x8B57, 0x8B58, 0x8B59, 0x8B5E, 0x8B60];

const glWait = new Set(), glShow = () => { const l = [...glWait]; glWait.clear(); for (const g of l) if (!g._lost) g._present(false); };
class WebGLRenderingContext {
  constructor() { throw new TypeError('Illegal constructor'); }
  get canvas() { return this._c; }
  get drawingBufferWidth() { return this._dw; }
  get drawingBufferHeight() { return this._dh; }
  _dirty() {
    // It is shown with the next frame, and can be drawn in several goes until then.
    this._need = true;
    if (!glWait.has(this)) { glWait.add(this); N.needShow(); }
  }
  _present(force) {
    if (this._lost || (!force && !this._need)) return;
    this._need = false;
    N.wPresent(this._id, this._attrs.preserveDrawingBuffer, this._attrs.premultipliedAlpha, this._tainted);
  }
  getContextAttributes() { return { ...this._attrs }; }
  isContextLost() { return !!this._lost; }
  getError() {
    if (this._lost) { if (!this._lostErr) { this._lostErr = true; return GL_LOST; } return 0; }
    if (this._errs.length) return this._errs.shift();
    return N.wGetError(this._id);
  }

  // ---- object creation and deletion
  createBuffer() { const h = N.wGen(this._id, 0); if (!h) return null; const b = glWrapOfType(WebGLBuffer, this, h, o => { hide(o, '_sz', 0); hide(o, '_u8', null); }); this._maps.b.set(h, b); return b; }
  createTexture() { const h = N.wGen(this._id, 3); if (!h) return null; const t = glWrapOfType(WebGLTexture, this, h); this._maps.t.set(h, t); return t; }
  createShader(type) {
    if (!glEnumIn(type, [GLC.VERTEX_SHADER, GLC.FRAGMENT_SHADER])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    const h = N.wCreateShader(this._id, type); if (!h) return null;
    const s = glWrapOfType(WebGLShader, this, h, o => { hide(o, '_src', ''); hide(o, '_st', type >>> 0); }); this._maps.s.set(h, s); return s;
  }
  createProgram() { const h = N.wCreateProgram(this._id); if (!h) return null; const p = glWrapOfType(WebGLProgram, this, h, o => { hide(o, '_sh', []); hide(o, '_link', false); hide(o, '_ut', null); }); this._maps.p.set(h, p); return p; }
  createFramebuffer() { const h = N.wGen(this._id, 1); if (!h) return null; const f = glWrapOfType(WebGLFramebuffer, this, h); this._maps.f.set(h, f); return f; }
  createRenderbuffer() { const h = N.wGen(this._id, 2); if (!h) return null; const r = glWrapOfType(WebGLRenderbuffer, this, h); this._maps.r.set(h, r); return r; }
  _delObj(v, C, kind) {
    if (v == null) return;
    glBrand(v, C);
    if (!glObjOk(v, C, this)) { glPutErr(this, GL_ERR.INV_OP); return; }
    v._del = true;
    this._maps[kind].delete(v._h);
  }
  deleteBuffer(b) {
    this._delObj(b, WebGLBuffer, 'b'); if (!b || !b._del) return;
    for (const t of [GLC.ARRAY_BUFFER, GLC.ELEMENT_ARRAY_BUFFER]) if (this._bnd[t] === b) this._bnd[t] = null;
    for (const a of this._attr) if (a.buf === b) a.buf = null;
    N.wCall(this._id, 'deleteBuffer', [b._h]);
  }
  deleteTexture(t) {
    this._delObj(t, WebGLTexture, 't'); if (!t || !t._del) return;
    for (let i = 0; i < this._t2d.length; i++) { if (this._t2d[i] === t) this._t2d[i] = null; if (this._tc[i] === t) this._tc[i] = null; }
    N.wCall(this._id, 'deleteTexture', [t._h]);
  }
  deleteShader(s) { const d = s && !s._del; this._delObj(s, WebGLShader, 's'); if (d && s._del) N.wDeleteShader(this._id, s._h); }
  deleteProgram(p) { const d = p && !p._del; this._delObj(p, WebGLProgram, 'p'); if (d && p._del) { if (this._prog === p) this._prog = null; N.wDeleteProgram(this._id, p._h); } }
  deleteFramebuffer(f) { const d = f && !f._del; this._delObj(f, WebGLFramebuffer, 'f'); if (d && f._del) { if (this._fb === f) this._fb = null; N.wCall(this._id, 'deleteFramebuffer', [f._h]); } }
  deleteRenderbuffer(r) { const d = r && !r._del; this._delObj(r, WebGLRenderbuffer, 'r'); if (d && r._del) { if (this._rb === r) this._rb = null; N.wCall(this._id, 'deleteRenderbuffer', [r._h]); } }
  isBuffer(b) { return glObjOk(b, WebGLBuffer, this); }
  isTexture(t) { return glObjOk(t, WebGLTexture, this); }
  isShader(s) { return glObjOk(s, WebGLShader, this); }
  isProgram(p) { return glObjOk(p, WebGLProgram, this); }
  isFramebuffer(f) { return glObjOk(f, WebGLFramebuffer, this); }
  isRenderbuffer(r) { return glObjOk(r, WebGLRenderbuffer, this); }

  // ---- buffers
  _bufTargetOk(t) { return t === GLC.ARRAY_BUFFER || t === GLC.ELEMENT_ARRAY_BUFFER || (this._is2 && [0x8F36, 0x8F37, 0x88EB, 0x88EC, 0x8A11, 0x8C8E, 0x8F3F].includes(t)); }
  bindBuffer(target, b) {
    if (!this._bufTargetOk(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (b != null) { glBrand(b, WebGLBuffer); if (!glObjOk(b, WebGLBuffer, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    this._bnd[target] = b || null;
    N.wCall(this._id, 'bindBuffer', [target, b ? b._h : 0]);
  }
  bufferData(target, data, usage, from = 0, n = 0) {
    if (!this._bufTargetOk(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (!glEnumIn(usage, this._is2 ? [0x88E0, 0x88E1, 0x88E2, 0x88E4, 0x88E5, 0x88E6, 0x88E8, 0x88E9, 0x88EA] : [0x88E0, 0x88E4, 0x88E8])) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    const b = this._bnd[target];
    if (typeof data === 'number') {
      const sz = Number(data);
      if (!(sz >= 0 && isFinite(sz))) { glPutErr(this, GL_ERR.INV_VALUE); return; }
      // Without room for it the buffer stays as it was.
      const code = N.wBufferAlloc(this._id, target, Math.floor(sz), usage); this._sent(code);
      if (b && !code) { b._sz = Math.floor(sz); b._u8 = null; }
    } else if (data == null) {
      N.wBufferAlloc(this._id, target, 0, usage);
      if (b) { b._sz = 0; b._u8 = null; }
    } else {
      let u8 = glU8(data); if (u8 && this._is2) u8 = glCut(data, u8, glInt(from), glInt(n));
      if (!u8) throw new TypeError("Failed to execute 'bufferData': parameter 2 is not of type '(ArrayBufferView or long)'");
      N.wBufferData(this._id, target, usage, u8);
      if (b) { b._sz = u8.byteLength; b._u8 = target === GLC.ELEMENT_ARRAY_BUFFER ? new Uint8Array(u8) : null; }
    }
  }
  bufferSubData(target, offset, data, from = 0, n = 0) {
    if (!this._bufTargetOk(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    const off = glInt(offset); let u8 = glU8(data); if (u8 && this._is2) u8 = glCut(data, u8, glInt(from), glInt(n));
    if (!u8) throw new TypeError("Failed to execute 'bufferSubData': parameter 3 is not of type 'ArrayBufferView'");
    if (off < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const b = this._bnd[target];
    if (!b) { glPutErr(this, GL_ERR.INV_OP); return; }
    if (off + u8.byteLength > b._sz) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wBufferSubData(this._id, target, off, u8);
    if (b._u8) b._u8.set(u8, off);
  }
  getBufferParameter(target, pname) {
    if (!this._bufTargetOk(target)) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    if (!glEnumIn(pname, [GLC.BUFFER_SIZE, GLC.BUFFER_USAGE])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    return N.wCall(this._id, 'getBufferParameter', [target, pname])[0] | 0;
  }

  // ---- shaders & programs
  shaderSource(shader, source) {
    glBrand(shader, WebGLShader);
    if (!glObjOk(shader, WebGLShader, this)) { glPutErr(this, GL_ERR.INV_OP); return; }
    shader._src = String(source);
    N.wShaderSource(this._id, shader._h, shader._src);
  }
  compileShader(shader) { glBrand(shader, WebGLShader); if (glObjOk(shader, WebGLShader, this)) N.wCompileShader(this._id, shader._h); }
  getShaderSource(shader) { glBrand(shader, WebGLShader); return glObjOk(shader, WebGLShader, this) ? shader._src : null; }
  getShaderInfoLog(shader) { glBrand(shader, WebGLShader); if (!glObjOk(shader, WebGLShader, this)) { glPutErr(this, GL_ERR.INV_OP); return null; } return N.wShaderInfoLog(this._id, shader._h); }
  getShaderParameter(shader, pname) {
    glBrand(shader, WebGLShader);
    if (!glObjOk(shader, WebGLShader, this)) { glPutErr(this, GL_ERR.INV_OP); return null; }
    if (pname === GLC.SHADER_TYPE) return N.wCall(this._id, 'getShaderParameter', [shader._h, pname])[0] | 0;
    if (glEnumIn(pname, [GLC.DELETE_STATUS, GLC.COMPILE_STATUS])) return N.wCall(this._id, 'getShaderParameter', [shader._h, pname])[0] !== 0;
    glPutErr(this, GL_ERR.INV_ENUM); return null;
  }
  getShaderPrecisionFormat(shaderType, precisionType) {
    if (!glEnumIn(shaderType, [GLC.VERTEX_SHADER, GLC.FRAGMENT_SHADER]) || !glEnumIn(precisionType, [0x8DF0, 0x8DF1, 0x8DF2, 0x8DF3, 0x8DF4, 0x8DF5])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    const o = Object.create(WebGLShaderPrecisionFormat.prototype);
    hide(o, '_v', N.wShaderPrecision(this._id, shaderType, precisionType));
    return o;
  }
  attachShader(program, shader) {
    glBrand(program, WebGLProgram); glBrand(shader, WebGLShader);
    if (!glObjOk(program, WebGLProgram, this) || !glObjOk(shader, WebGLShader, this) || program._sh.includes(shader)) { glPutErr(this, GL_ERR.INV_OP); return; }
    program._sh.push(shader); program._link = false; program._ut = null;
    N.wAttachShader(this._id, program._h, shader._h, true);
  }
  detachShader(program, shader) {
    glBrand(program, WebGLProgram); glBrand(shader, WebGLShader);
    if (!glObjOk(program, WebGLProgram, this) || !glObjOk(shader, WebGLShader, this) || !program._sh.includes(shader)) { glPutErr(this, GL_ERR.INV_OP); return; }
    program._sh = program._sh.filter(s => s !== shader); program._ut = null;
    N.wAttachShader(this._id, program._h, shader._h, false);
  }
  getAttachedShaders(program) { glBrand(program, WebGLProgram); return glObjOk(program, WebGLProgram, this) ? program._sh.slice() : null; }
  linkProgram(program) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return; }
    N.wLinkProgram(this._id, program._h);
    program._link = N.wCall(this._id, 'getProgramParameter', [program._h, GLC.LINK_STATUS])[0] !== 0;
    program._ut = null;
  }
  useProgram(program) {
    if (program != null) { glBrand(program, WebGLProgram); if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    this._prog = program || null;
    N.wUseProgram(this._id, program ? program._h : 0);
  }
  validateProgram(program) { glBrand(program, WebGLProgram); if (glObjOk(program, WebGLProgram, this)) N.wValidateProgram(this._id, program._h); }
  getProgramParameter(program, pname) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return null; }
    if (glEnumIn(pname, [GLC.DELETE_STATUS, GLC.LINK_STATUS, GLC.VALIDATE_STATUS])) return N.wCall(this._id, 'getProgramParameter', [program._h, pname])[0] !== 0;
    if (glEnumIn(pname, [GLC.ATTACHED_SHADERS, GLC.ACTIVE_UNIFORMS, GLC.ACTIVE_ATTRIBUTES, ...this._is2 ? [0x8A36, 0x8C83, 0x8C7F] : []])) return N.wCall(this._id, 'getProgramParameter', [program._h, pname])[0] | 0;
    glPutErr(this, GL_ERR.INV_ENUM); return null;
  }
  getProgramInfoLog(program) { glBrand(program, WebGLProgram); if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return null; } return N.wProgramInfoLog(this._id, program._h); }
  bindAttribLocation(program, index, name) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return; }
    if ((index >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wBindAttribLoc(this._id, program._h, index >>> 0, String(name));
  }
  getAttribLocation(program, name) { glBrand(program, WebGLProgram); if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return -1; } return N.wAttribLoc(this._id, program._h, String(name)); }
  getUniformLocation(program, name) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return null; }
    const l = N.wUniformLoc(this._id, program._h, String(name));
    if (l < 0) return null;
    const o = Object.create(WebGLUniformLocation.prototype);
    hide(o, '_gl', this); hide(o, '_p', program._h); hide(o, '_h', l);
    return o;
  }
  getActiveAttrib(program, index) { return this._activeInfo(program, index, true); }
  getActiveUniform(program, index) { return this._activeInfo(program, index, false); }
  _activeInfo(program, index, attr) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return null; }
    const count = N.wCall(this._id, 'getProgramParameter', [program._h, attr ? GLC.ACTIVE_ATTRIBUTES : GLC.ACTIVE_UNIFORMS])[0] | 0;
    if (index < 0 || index >= count) { glPutErr(this, GL_ERR.INV_VALUE); return null; }
    const r = N.wActiveInfo(this._id, program._h, attr, index >>> 0);
    if (!r || r.length < 3) return null;
    const o = Object.create(WebGLActiveInfo.prototype);
    hide(o, '_a', { name: r[0], size: r[1], type: r[2] });
    return o;
  }

  // ---- uniforms & vertex attributes
  _uloc(loc) {
    if (loc === null || loc === undefined) return -1;
    if (!(loc instanceof WebGLUniformLocation)) throw new TypeError("parameter 1 is not of type 'WebGLUniformLocation'");
    if (loc._gl !== this || !this._prog || loc._p !== this._prog._h) { glPutErr(this, GL_ERR.INV_OP); return -2; }
    return loc._h;
  }
  uniform1f(l, x) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform1f', [h, +x]); }
  uniform2f(l, x, y) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform2f', [h, +x, +y]); }
  uniform3f(l, x, y, z) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform3f', [h, +x, +y, +z]); }
  uniform4f(l, x, y, z, w) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform4f', [h, +x, +y, +z, +w]); }
  uniform1i(l, x) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform1i', [h, glInt(x)]); }
  uniform2i(l, x, y) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform2i', [h, glInt(x), glInt(y)]); }
  uniform3i(l, x, y, z) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform3i', [h, glInt(x), glInt(y), glInt(z)]); }
  uniform4i(l, x, y, z, w) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform4i', [h, glInt(x), glInt(y), glInt(z), glInt(w)]); }
  _unifArr(kind, l, v, k, isInt) {
    const h = this._uloc(l); if (h < 0) return;
    let a;
    if (!isInt && v instanceof Float32Array) a = v;
    else if (isInt && v instanceof Int32Array) a = v;
    else { const nums = glNums(v); if (!nums) throw new TypeError("parameter 2 is not a valid sequence or typed array"); a = isInt ? new Int32Array(nums) : new Float32Array(nums); }
    if (a.length % k !== 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wUniformB(this._id, kind, h, glU8(a));
  }
  uniform1fv(l, v) { this._unifArr('1fv', l, v, 1, false); } uniform2fv(l, v) { this._unifArr('2fv', l, v, 2, false); } uniform3fv(l, v) { this._unifArr('3fv', l, v, 3, false); } uniform4fv(l, v) { this._unifArr('4fv', l, v, 4, false); }
  uniform1iv(l, v) { this._unifArr('1iv', l, v, 1, true); } uniform2iv(l, v) { this._unifArr('2iv', l, v, 2, true); } uniform3iv(l, v) { this._unifArr('3iv', l, v, 3, true); } uniform4iv(l, v) { this._unifArr('4iv', l, v, 4, true); }
  uniformMatrix2fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._unifArr('m2', l, v, 4, false); }
  uniformMatrix3fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._unifArr('m3', l, v, 9, false); }
  uniformMatrix4fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._unifArr('m4', l, v, 16, false); }
  getUniform(program, loc) {
    glBrand(program, WebGLProgram);
    if (!glObjOk(program, WebGLProgram, this)) { glPutErr(this, GL_ERR.INV_OP); return null; }
    glBrand(loc, WebGLUniformLocation);
    if (loc._gl !== this || loc._p !== program._h) { glPutErr(this, GL_ERR.INV_OP); return null; }
    const u = glProgInfo(this, program).find(x => x.loc === loc._h);
    if (!u) return null;
    const vals = N.wGetUniform(this._id, program._h, loc._h, u.type, u.size);
    const intType = GL_INT_MAT_TYPES.includes(u.type);
    if (vals.length === 1) return intType ? (vals[0] | 0) : vals[0];
    return intType ? new Int32Array(vals) : new Float32Array(vals);
  }
  enableVertexAttribArray(index) { const i = index >>> 0; if (i >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._attr[i].enabled = true; N.wCall(this._id, 'enableVertexAttribArray', [i]); }
  disableVertexAttribArray(index) { const i = index >>> 0; if (i >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._attr[i].enabled = false; N.wCall(this._id, 'disableVertexAttribArray', [i]); }
  vertexAttribPointer(index, size, type, norm, stride, offset) {
    const i = index >>> 0;
    if (i >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    if (![1, 2, 3, 4].includes(size)) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    if (![0x1400, 0x1401, 0x1402, 0x1403, 0x1406, glHalfType, ...this._is2 ? [0x140B, 0x1404, 0x1405, 0x8368, 0x8D9F] : []].includes(type)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    const bpe = glBpe(type), st = glInt(stride), off = glInt(offset);
    if (st < 0 || st > 255 || off < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    if (st % bpe !== 0 || off % bpe !== 0) { glPutErr(this, GL_ERR.INV_OP); return; }
    const b = this._bnd[GLC.ARRAY_BUFFER];
    if (!b) { glPutErr(this, GL_ERR.INV_OP); return; }
    assignTo(this._attr[i], { size, type, norm: !!norm, stride: st, offset: off, buf: b, bpe });
    N.wCall(this._id, 'vertexAttribPointer', [i, size, type, norm ? 1 : 0, st, off]);
  }
  vertexAttrib1f(i, x) { if ((i >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'vertexAttrib1f', [i >>> 0, +x]); }
  vertexAttrib2f(i, x, y) { if ((i >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'vertexAttrib2f', [i >>> 0, +x, +y]); }
  vertexAttrib3f(i, x, y, z) { if ((i >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'vertexAttrib3f', [i >>> 0, +x, +y, +z]); }
  vertexAttrib4f(i, x, y, z, w) { if ((i >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'vertexAttrib4f', [i >>> 0, +x, +y, +z, +w]); }
  vertexAttrib1fv(i, v) { const a = glNums(v); if (!a || a.length < 1) throw new TypeError('Invalid vertexAttrib value'); this.vertexAttrib1f(i, a[0]); }
  vertexAttrib2fv(i, v) { const a = glNums(v); if (!a || a.length < 2) throw new TypeError('Invalid vertexAttrib value'); this.vertexAttrib2f(i, a[0], a[1]); }
  vertexAttrib3fv(i, v) { const a = glNums(v); if (!a || a.length < 3) throw new TypeError('Invalid vertexAttrib value'); this.vertexAttrib3f(i, a[0], a[1], a[2]); }
  vertexAttrib4fv(i, v) { const a = glNums(v); if (!a || a.length < 4) throw new TypeError('Invalid vertexAttrib value'); this.vertexAttrib4f(i, a[0], a[1], a[2], a[3]); }
  getVertexAttrib(index, pname) {
    const i = index >>> 0;
    if (i >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return null; }
    if (pname === GLC.CURRENT_VERTEX_ATTRIB) return new Float32Array(N.wCall(this._id, 'getVertexAttrib', [i, pname]));
    if (!glEnumIn(pname, [GLC.VERTEX_ATTRIB_ARRAY_ENABLED, GLC.VERTEX_ATTRIB_ARRAY_SIZE, GLC.VERTEX_ATTRIB_ARRAY_STRIDE, GLC.VERTEX_ATTRIB_ARRAY_TYPE, GLC.VERTEX_ATTRIB_ARRAY_NORMALIZED, GLC.VERTEX_ATTRIB_ARRAY_BUFFER_BINDING])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    const v = N.wCall(this._id, 'getVertexAttrib', [i, pname])[0] | 0;
    if (pname === GLC.VERTEX_ATTRIB_ARRAY_ENABLED || pname === GLC.VERTEX_ATTRIB_ARRAY_NORMALIZED) return !!v;
    if (pname === GLC.VERTEX_ATTRIB_ARRAY_BUFFER_BINDING) return this._attr[i].buf || null;
    return v;
  }
  getVertexAttribOffset(index, pname) {
    if ((index >>> 0) >= this._maxAttribs) { glPutErr(this, GL_ERR.INV_VALUE); return 0; }
    if (pname !== GLC.VERTEX_ATTRIB_ARRAY_POINTER) { glPutErr(this, GL_ERR.INV_ENUM); return 0; }
    return N.wCall(this._id, 'getVertexAttribOffset', [index >>> 0, pname])[0] || 0;
  }

  // ---- drawing
  _drawCheck(indexed, mode, count, type, offsetOrFirst) {
    if (!glEnumIn(mode, [0, 1, 2, 3, 4, 5, 6])) { glPutErr(this, GL_ERR.INV_ENUM); return -1; }
    if (!this._prog || !this._prog._link) { glPutErr(this, GL_ERR.INV_OP); return -1; }
    let nVerts = count;
    if (!indexed) {
      if (offsetOrFirst < 0 || count < 0) { glPutErr(this, GL_ERR.INV_VALUE); return -1; }
    } else {
      const ebo = this._bnd[GLC.ELEMENT_ARRAY_BUFFER];
      if (!ebo) { glPutErr(this, GL_ERR.INV_OP); return -1; }
      const ib = type === 0x1401 ? 1 : type === 0x1403 ? 2 : (type === 0x1405 && (this._is2 || this._extOn.oes_element_index_uint)) ? 4 : 0;
      if (!ib) { glPutErr(this, type === 0x1405 ? GL_ERR.INV_OP : GL_ERR.INV_ENUM); return -1; }
      const off = glInt(offsetOrFirst);
      if (off < 0 || count < 0 || off % ib !== 0) { glPutErr(this, GL_ERR.INV_OP); return -1; }
      if (off + count * ib > ebo._sz) { glPutErr(this, GL_ERR.INV_OP); return -1; }
      if (count === 0) return 0;
      if (ebo._u8) {
        let maxI = 0;
        const b = ebo._u8;
        if (ib === 1) { for (let i = 0; i < count; i++) { const v = b[off + i]; if (v > maxI) maxI = v; } }
        else if (ib === 2) { for (let i = 0; i < count; i++) { const o = off + i * 2, v = b[o] | (b[o + 1] << 8); if (v > maxI) maxI = v; } }
        else { const dv = new DataView(b.buffer, b.byteOffset, b.byteLength); for (let i = 0; i < count; i++) { const v = dv.getUint32(off + i * 4, true); if (v > maxI) maxI = v; } }
        nVerts = maxI + 1;
      } else nVerts = count + 1;
    }
    if (!this._is2) for (const a of this._attr) {
      if (!a.enabled) continue;
      if (!a.buf || a.buf._del) { glPutErr(this, GL_ERR.INV_OP); return -1; }
      const stride = a.stride || a.size * a.bpe;
      const last = a.offset + (nVerts - 1) * stride + a.size * a.bpe;
      if (nVerts > 0 && last > a.buf._sz) { glPutErr(this, GL_ERR.INV_OP); return -1; }
    }
    return count;
  }
  drawArrays(mode, first, count) {
    const c = this._drawCheck(false, mode, glInt(count), 0, glInt(first));
    if (c <= 0) return;
    this._sent(N.wCall(this._id, 'drawArrays', [mode, glInt(first), c])[0]); this._dirty();
  }
  drawElements(mode, count, type, offset) {
    const c = this._drawCheck(true, mode, glInt(count), type >>> 0, glInt(offset));
    if (c <= 0) return;
    this._sent(N.wCall(this._id, 'drawElements', [mode, c, type >>> 0, glInt(offset)])[0]); this._dirty();
  }

  // ---- textures
  activeTexture(unit) {
    const t = unit >>> 0;
    if (t < GLC.TEXTURE0 || t >= GLC.TEXTURE0 + this._maxTexUnits) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    this._at = t - GLC.TEXTURE0;
    N.wCall(this._id, 'activeTexture', [t]);
  }
  bindTexture(target, tex) {
    if (!glEnumIn(target, [GLC.TEXTURE_2D, GLC.TEXTURE_CUBE_MAP]) && !(this._is2 && (target === 0x806F || target === 0x8C1A))) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (tex != null) { glBrand(tex, WebGLTexture); if (!glObjOk(tex, WebGLTexture, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    if (target === GLC.TEXTURE_2D) this._t2d[this._at] = tex || null; else if (target === GLC.TEXTURE_CUBE_MAP) this._tc[this._at] = tex || null; else if (this._t3d) this._t3d[this._at] = tex || null;
    N.wCall(this._id, 'bindTexture', [target, tex ? tex._h : 0]);
  }
  pixelStorei(pname, param) {
    const p = glInt(param);
    if (pname === GLC.UNPACK_FLIP_Y_WEBGL) { this._px.flip = !!p; return; }
    if (pname === GLC.UNPACK_PREMULTIPLY_ALPHA_WEBGL) { this._px.premul = !!p; return; }
    if (pname === GLC.UNPACK_COLORSPACE_CONVERSION_WEBGL) { if (p !== GLC.BROWSER_DEFAULT_WEBGL && p !== 0) { glPutErr(this, GL_ERR.INV_ENUM); return; } this._px.cs = p; return; }
    if (pname === GLC.UNPACK_ALIGNMENT || pname === GLC.PACK_ALIGNMENT) {
      if (![1, 2, 4, 8].includes(p)) { glPutErr(this, GL_ERR.INV_VALUE); return; }
      if (pname === GLC.UNPACK_ALIGNMENT) this._align = p;
      N.wCall(this._id, 'pixelStorei', [pname, p]); return;
    }
    if (this._is2 && [0x0CF2, 0x0CF3, 0x0CF4, 0x806D, 0x806E].includes(pname)) { if (p < 0) glPutErr(this, GL_ERR.INV_VALUE); else N.wCall(this._id, 'pixelStorei', [pname, p]); return; }
    // Rows of what is read are always next to each other here.
    if (this._is2 && [0x0D02, 0x0D03, 0x0D04].includes(pname) && p === 0) return;
    glPutErr(this, GL_ERR.INV_ENUM);
  }
  getTexParameter(target, pname) {
    if (!this._texTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    if (!glEnumIn(pname, [GLC.TEXTURE_MAG_FILTER, GLC.TEXTURE_MIN_FILTER, GLC.TEXTURE_WRAP_S, GLC.TEXTURE_WRAP_T, 0x84FE, ...this._is2 ? [0x8072, 0x884C, 0x884D, 0x813A, 0x813B, 0x813C, 0x813D, 0x912F, 0x82DF] : []])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    return N.wCall(this._id, 'getTexParameter', [target, pname])[0] | 0;
  }
  texParameterf(target, pname, param) { this._texParam(target, pname, +param, true); }
  texParameteri(target, pname, param) { this._texParam(target, pname, glInt(param), false); }
  _texParam(target, pname, val, isF) {
    if (!this._texTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (!glEnumIn(pname, [GLC.TEXTURE_MAG_FILTER, GLC.TEXTURE_MIN_FILTER, GLC.TEXTURE_WRAP_S, GLC.TEXTURE_WRAP_T, 0x84FE, ...this._is2 ? [0x8072, 0x884C, 0x884D, 0x813A, 0x813B, 0x813C, 0x813D] : []])) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    N.wTexParam(this._id, target, pname, val, isF);
  }
  generateMipmap(target) { if (!this._texTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; } N.wCall(this._id, 'generateMipmap', [target]); }
  _texTarget(target) { return target === GLC.TEXTURE_2D || target === GLC.TEXTURE_CUBE_MAP || (this._is2 && (target === 0x806F || target === 0x8C1A)); }
  _texImgTarget(target) { return target === GLC.TEXTURE_2D || (target >= 0x8515 && target <= 0x851A) || (this._is2 && (target === 0x806F || target === 0x8C1A)); }
  _texTypeOk(type) {
    if (this._is2) return true;
    if (type === glHalfType && !this._extOn.oes_texture_half_float) { glPutErr(this, GL_ERR.INV_ENUM); return false; }
    if (!glEnumIn(type, [GLC.UNSIGNED_BYTE, GLC.BYTE, GLC.UNSIGNED_SHORT, GLC.SHORT, GLC.FLOAT, GLC.UNSIGNED_SHORT_4_4_4_4, GLC.UNSIGNED_SHORT_5_5_5_1, GLC.UNSIGNED_SHORT_5_6_5, glHalfType])) { glPutErr(this, GL_ERR.INV_ENUM); return false; }
    return true;
  }
  _texPixelsOk(u8, w, h, fmt, type) {
    const packed = type === GLC.UNSIGNED_SHORT_4_4_4_4 || type === GLC.UNSIGNED_SHORT_5_5_5_1 || type === GLC.UNSIGNED_SHORT_5_6_5;
    const rowB = packed ? w * 2 : w * glTexChannels(fmt) * (type === GLC.FLOAT ? 4 : (type === glHalfType || type === GLC.BYTE || type === GLC.UNSIGNED_BYTE) ? 1 : 2);
    const align = this._align || 4, stride = Math.floor((rowB + align - 1) / align) * align;
    const need = h > 0 ? (h - 1) * stride + rowB : 0;
    if (u8.byteLength < need) { glPutErr(this, GL_ERR.INV_VALUE); return false; }
    return true;
  }
  _typeMatchesView(type, v) {
    if (this._is2) return type === 0x8DAD ? v instanceof Float32Array : [0x1405, 0x8368, 0x8C3B, 0x8C3E, 0x84FA].includes(type) ? v instanceof Uint32Array : type === 0x1404 ? v instanceof Int32Array : [0x140B, GLC.UNSIGNED_SHORT, GLC.UNSIGNED_SHORT_4_4_4_4, GLC.UNSIGNED_SHORT_5_5_5_1, GLC.UNSIGNED_SHORT_5_6_5].includes(type) ? v instanceof Uint16Array : type === GLC.UNSIGNED_BYTE ? v instanceof Uint8Array || v instanceof Uint8ClampedArray : type === GLC.SHORT ? v instanceof Int16Array : type === GLC.BYTE ? v instanceof Int8Array : type === GLC.FLOAT && v instanceof Float32Array;
    return (type === GLC.FLOAT && v instanceof Float32Array) || (type === GLC.BYTE && v instanceof Int8Array) ||
      (type === GLC.UNSIGNED_BYTE && (v instanceof Uint8Array || v instanceof Uint8ClampedArray)) ||
      (type === GLC.SHORT && v instanceof Int16Array) || (type === glHalfType && v instanceof Uint16Array) ||
      ((type === GLC.UNSIGNED_SHORT || type === GLC.UNSIGNED_SHORT_4_4_4_4 || type === GLC.UNSIGNED_SHORT_5_5_5_1 || type === GLC.UNSIGNED_SHORT_5_6_5) && v instanceof Uint16Array);
  }
  // What came of handing pictures over, see `upload_len` in webgl.rs.
  _sent(code) { if (code) glPutErr(this, code); }
  // A picture, canvas or video in place of numbers, with its size; WebGL 2 only.
  _isPic(v) { return this._is2 && typeof v === 'object' && v !== null && !ArrayBuffer.isView(v) && !(v instanceof ArrayBuffer); }
  texImage2D(target, level, internalformat, ...rest) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (level < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const fmtOk = f => glEnumIn(f, [GLC.ALPHA, GLC.LUMINANCE, GLC.LUMINANCE_ALPHA, GLC.RGB, GLC.RGBA]);
    if (rest.length === 6 || this._is2 && rest.length === 7) {
      const w = glInt(rest[0]), h = glInt(rest[1]), border = glInt(rest[2]), format = rest[3] >>> 0, type = rest[4] >>> 0, pixels = rest[5];
      if (w < 0 || h < 0 || border !== 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
      if (!this._is2 && (!fmtOk(format) || internalformat !== format)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
      if (!this._texTypeOk(type)) return;
      if (pixels == null) {
        this._sent(N.wTexImage2D(this._id, target, level, internalformat, w, h, border, format, type, new Uint8Array(0)));
        return;
      }
      if (this._isPic(pixels)) { const d = this._domTexData(pixels, format, type, w, h); this._sent(N.wTexImage2D(this._id, target, level, internalformat, w, h, 0, format, type, d.bytes)); return; }
      if (!this._typeMatchesView(type, pixels)) { glPutErr(this, GL_ERR.INV_OP); return; }
      let u8 = glU8(pixels); if (u8 && rest.length === 7) u8 = glCut(pixels, u8, glInt(rest[6]), 0);
      if (!u8) throw new TypeError("Failed to execute 'texImage2D': parameter 9 is not an ArrayBufferView or null");
      if (!this._is2 && !this._texPixelsOk(u8, w, h, format, type)) return;
      this._sent(N.wTexImage2D(this._id, target, level, internalformat, w, h, border, format, type, u8));
      return;
    }
    if (rest.length === 3) {
      const format = rest[0] >>> 0, type = rest[1] >>> 0, src = rest[2];
      if (!this._is2 && (!fmtOk(format) || internalformat !== format)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
      if (!this._texTypeOk(type)) return;
      const d = this._domTexData(src, format, type);
      this._sent(N.wTexImage2D(this._id, target, level, internalformat, d.w, d.h, 0, format, type, d.bytes));
      return;
    }
    throw new TypeError("Failed to execute 'texImage2D': 6 or 9 arguments required");
  }
  texSubImage2D(target, level, xoff, yoff, ...rest) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (level < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const fmtOk = f => glEnumIn(f, [GLC.ALPHA, GLC.LUMINANCE, GLC.LUMINANCE_ALPHA, GLC.RGB, GLC.RGBA]);
    xoff = glInt(xoff); yoff = glInt(yoff);
    if (rest.length === 5 || this._is2 && rest.length === 6) {
      const w = glInt(rest[0]), h = glInt(rest[1]), format = rest[2] >>> 0, type = rest[3] >>> 0, pixels = rest[4];
      if (w < 0 || h < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
      if (!this._is2 && !fmtOk(format)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
      if (!this._texTypeOk(type)) return;
      if (pixels == null) { glPutErr(this, GL_ERR.INV_VALUE); return; }
      if (this._isPic(pixels)) { const d = this._domTexData(pixels, format, type, w, h); this._sent(N.wTexSubImage2D(this._id, target, level, xoff, yoff, w, h, format, type, d.bytes)); return; }
      if (!this._typeMatchesView(type, pixels)) { glPutErr(this, GL_ERR.INV_OP); return; }
      let u8 = glU8(pixels); if (u8 && rest.length === 6) u8 = glCut(pixels, u8, glInt(rest[5]), 0);
      if (!u8) throw new TypeError('parameter 9 is not an ArrayBufferView');
      if (!this._is2 && !this._texPixelsOk(u8, w, h, format, type)) return;
      this._sent(N.wTexSubImage2D(this._id, target, level, xoff, yoff, w, h, format, type, u8));
      return;
    }
    if (rest.length === 3) {
      const format = rest[0] >>> 0, type = rest[1] >>> 0, src = rest[2];
      if (!this._is2 && !fmtOk(format)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
      if (!this._texTypeOk(type)) return;
      const d = this._domTexData(src, format, type);
      this._sent(N.wTexSubImage2D(this._id, target, level, xoff, yoff, d.w, d.h, format, type, d.bytes));
      return;
    }
    throw new TypeError("Failed to execute 'texSubImage2D': 9 or 7 arguments required");
  }
  _domTexData(src, format, type, wantW, wantH) {
    let rgba, w, h;
    if (src instanceof ImageData) {
      w = src.width; h = src.height; rgba = src.data;
    } else {
      const s = cvSource(src);
      if (!s) throw new DOMException('The source image is not available.', 'InvalidStateError');
      if (s instanceof HTMLCanvasElement && s._ctxKind === 'webgl' && s._cx) s._cx._present(true);
      w = Math.round(s.videoWidth || s.naturalWidth || s.width); h = Math.round(s.videoHeight || s.naturalHeight || s.height);
      if (!w || !h) throw new DOMException('The source image has zero width or height.', 'InvalidStateError');
      const c = document.createElement('canvas'); c.width = w; c.height = h;
      const g = c.getContext('2d'); g.drawImage(s, 0, 0, w, h);
      rgba = g.getImageData(0, 0, w, h).data;
    }
    if (wantW !== undefined && (wantW !== w || wantH !== h)) {
      // The upper left part of it, and nothing beyond its edge.
      const cut = new Uint8ClampedArray(wantW * wantH * 4); for (let y = 0; y < Math.min(h, wantH); y++) cut.set(rgba.subarray(y * w * 4, y * w * 4 + Math.min(w, wantW) * 4), y * wantW * 4);
      rgba = cut; w = wantW; h = wantH;
    }
    const half = type === glHalfType || type === 0x140B, flip = this._px.flip, prem = this._px.premul;
    if (glTexChannels(format) === 4 && type === GLC.UNSIGNED_BYTE && !prem) {
      if (!flip) return { w, h, bytes: new Uint8Array(rgba.buffer, rgba.byteOffset, w * h * 4) };
      const bytes = new Uint8Array(w * h * 4); for (let y = 0; y < h; y++) bytes.set(rgba.subarray((h - 1 - y) * w * 4, (h - y) * w * 4), y * w * 4); return { w, h, bytes };
    }
    // Several channels in one number: how many bits each has, from the top.
    const bits = { 0x8033: [4, 4, 4, 4], 0x8034: [5, 5, 5, 1], 0x8363: [5, 6, 5] }[type];
    const outC = bits ? 1 : glTexChannels(format), bytes = new Uint8Array(w * h * outC * (type === GLC.FLOAT ? 4 : half || bits ? 2 : 1));
    const f32 = type === GLC.FLOAT ? new Float32Array(bytes.buffer) : null, packed = bits ? new Uint16Array(bytes.buffer) : null;
    const u16 = half ? new Uint16Array(bytes.buffer) : null;
    const toH = u16 ? glF2H() : null;
    for (let y = 0; y < h; y++) {
      const sy = flip ? h - 1 - y : y;
      for (let x = 0; x < w; x++) {
        const si = (sy * w + x) * 4, di = y * w * outC + x * outC;
        let r = rgba[si], g = rgba[si + 1], b = rgba[si + 2]; const a = rgba[si + 3];
        if (prem && a < 255) { r = (r * a + 127) / 255 | 0; g = (g * a + 127) / 255 | 0; b = (b * a + 127) / 255 | 0; }
        const lum = (r * 77 + g * 150 + b * 29) >> 8;
        let v;
        if (packed) { let x = 0; const q = [r, g, b, a]; bits.forEach((n, k) => { x = x << n | q[k] >> 8 - n; }); packed[di] = x; continue; }
        if (glTexChannels(format) === 4) v = [r, g, b, a]; else if (glTexChannels(format) === 3) v = [r, g, b]; else if (format === 0x8227 || format === 0x8228) v = [r, g]; else if (format === 0x1903 || format === 0x8D94) v = [r]; else if (format === GLC.LUMINANCE_ALPHA) v = [lum, a]; else if (format === GLC.ALPHA) v = [a]; else v = [lum];
        if (f32) for (let k = 0; k < outC; k++) f32[di + k] = v[k] / 255;
        else if (u16) for (let k = 0; k < outC; k++) u16[di + k] = toH(v[k] / 255);
        else for (let k = 0; k < outC; k++) bytes[di + k] = v[k];
      }
    }
    return { w, h, bytes };
  }

  compressedTexImage2D(target, level, internalformat, w, h, border, data) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    const u8 = glU8(data); if (!u8) throw new TypeError('Invalid compressed data');
    if (w < 0 || h < 0 || border !== 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wCompressedTexImage2D(this._id, target, level, internalformat, w, h, border, u8);
  }
  compressedTexSubImage2D(target, level, xoff, yoff, w, h, format, data) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    const u8 = glU8(data); if (!u8) throw new TypeError('Invalid compressed data');
    N.wCompressedTexSubImage2D(this._id, target, level, xoff, yoff, w, h, format, u8);
  }
  copyTexImage2D(target, level, internalformat, x, y, w, h, border) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    N.wCall(this._id, 'copyTexImage2D', [target, level, internalformat, x, y, w, h, border]);
  }
  copyTexSubImage2D(target, level, xoff, yoff, x, y, w, h) {
    if (!this._texImgTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    N.wCall(this._id, 'copyTexSubImage2D', [target, level, xoff, yoff, x, y, w, h]);
  }

  // ---- framebuffers / renderbuffers
  bindFramebuffer(target, fb) {
    if (!this._fbTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (fb != null) { glBrand(fb, WebGLFramebuffer); if (!glObjOk(fb, WebGLFramebuffer, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    if (target !== 0x8CA8) this._fb = fb || null; if (target !== 0x8CA9) this._rfb = fb || null;
    N.wCall(this._id, 'bindFramebuffer', [target, fb ? fb._h : 0]); this._dirty();
  }
  // Drawing and reading can go to different ones in WebGL 2, and to more than one picture.
  _fbTarget(t) { return t === GLC.FRAMEBUFFER || this._is2 && (t === 0x8CA8 || t === 0x8CA9); }
  _fbPart(a) { return glEnumIn(a, [GLC.COLOR_ATTACHMENT0, GLC.DEPTH_ATTACHMENT, GLC.STENCIL_ATTACHMENT, GLC.DEPTH_STENCIL_ATTACHMENT]) || this._is2 && a > GLC.COLOR_ATTACHMENT0 && a < GLC.COLOR_ATTACHMENT0 + 16; }
  checkFramebufferStatus(target) { if (!this._fbTarget(target)) { glPutErr(this, GL_ERR.INV_ENUM); return 0; } return N.wCall(this._id, 'checkFramebufferStatus', [target])[0] >>> 0; }
  framebufferRenderbuffer(target, attachment, rbTarget, rb) {
    if (!this._fbTarget(target) || rbTarget !== GLC.RENDERBUFFER || !this._fbPart(attachment)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (rb != null) { glBrand(rb, WebGLRenderbuffer); if (!glObjOk(rb, WebGLRenderbuffer, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    N.wCall(this._id, 'framebufferRenderbuffer', [target, attachment, rbTarget, rb ? rb._h : 0]);
  }
  framebufferTexture2D(target, attachment, textarget, tex, level) {
    if (!this._fbTarget(target) || !this._texImgTarget(textarget) || !this._fbPart(attachment)) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (tex != null) { glBrand(tex, WebGLTexture); if (!glObjOk(tex, WebGLTexture, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    N.wCall(this._id, 'framebufferTexture2D', [target, attachment, textarget, tex ? tex._h : 0, glInt(level)]);
  }
  getFramebufferAttachmentParameter(target, attachment, pname) {
    if (!this._fbTarget(target) || !this._fbPart(attachment) && !(this._is2 && [0x0405, 0x1801, 0x1802].includes(attachment)) || !(this._is2 && pname >= 0x8210 && pname <= 0x8217) && !(this._is2 && pname === 0x8CD4) && !glEnumIn(pname, [GLC.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE, GLC.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME, GLC.FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL, GLC.FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE])) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    const v = N.wCall(this._id, 'getFramebufferAttachmentParameter', [target, attachment, pname])[0] | 0;
    if (pname === GLC.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME) return v === 0 ? null : (this._maps.t.get(v) || this._maps.r.get(v) || null);
    return v;
  }
  bindRenderbuffer(target, rb) {
    if (target !== GLC.RENDERBUFFER) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (rb != null) { glBrand(rb, WebGLRenderbuffer); if (!glObjOk(rb, WebGLRenderbuffer, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    this._rb = rb || null;
    N.wCall(this._id, 'bindRenderbuffer', [target, rb ? rb._h : 0]);
  }
  renderbufferStorage(target, internalformat, width, height) {
    width = glInt(width); height = glInt(height);
    if (target !== GLC.RENDERBUFFER) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (this._is2) { N.wCall(this._id, 'renderbufferStorage', [target, internalformat === GLC.DEPTH_STENCIL ? 0x88F0 : internalformat >>> 0, width, height]); return; }
    if (!glEnumIn(internalformat, [GLC.RGBA4, GLC.RGB5_A1, GLC.RGB565, GLC.DEPTH_COMPONENT16, GLC.STENCIL_INDEX8, GLC.DEPTH_STENCIL])) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (width < 0 || height < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wCall(this._id, 'renderbufferStorage', [target, internalformat, width, height]);
  }
  getRenderbufferParameter(target, pname) {
    const ok = [GLC.RENDERBUFFER_WIDTH, GLC.RENDERBUFFER_HEIGHT, GLC.RENDERBUFFER_INTERNAL_FORMAT, GLC.RENDERBUFFER_RED_SIZE, GLC.RENDERBUFFER_GREEN_SIZE, GLC.RENDERBUFFER_BLUE_SIZE, GLC.RENDERBUFFER_ALPHA_SIZE, GLC.RENDERBUFFER_DEPTH_SIZE, GLC.RENDERBUFFER_STENCIL_SIZE, ...this._is2 ? [0x8CAB] : []];
    if (target !== GLC.RENDERBUFFER || !glEnumIn(pname, ok)) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    return N.wCall(this._id, 'getRenderbufferParameter', [target, pname])[0] | 0;
  }

  // ---- state & queries
  clear(mask) { N.wCall(this._id, 'clear', [mask >>> 0]); this._dirty(); }
  clearColor(r, g, b, a) { N.wCall(this._id, 'clearColor', [+r, +g, +b, +a]); }
  clearDepth(d) { N.wCall(this._id, 'clearDepth', [+d]); }
  clearStencil(s) { N.wCall(this._id, 'clearStencil', [glInt(s)]); }
  colorMask(r, g, b, a) { N.wCall(this._id, 'colorMask', [r ? 1 : 0, g ? 1 : 0, b ? 1 : 0, a ? 1 : 0]); }
  depthMask(m) { N.wCall(this._id, 'depthMask', [m ? 1 : 0]); }
  depthRange(near, far) { if (!(+near >= 0 && +near <= 1) || !(+far >= 0 && +far <= 1)) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'depthRange', [+near, +far]); }
  enable(cap) { N.wCall(this._id, 'enable', [cap >>> 0]); }
  disable(cap) { N.wCall(this._id, 'disable', [cap >>> 0]); }
  isEnabled(cap) { return N.wCall(this._id, 'isEnabled', [cap >>> 0])[0] !== 0; }
  viewport(x, y, w, h) { if (w < 0 || h < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'viewport', [glInt(x), glInt(y), glInt(w), glInt(h)]); }
  scissor(x, y, w, h) { if (w < 0 || h < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'scissor', [glInt(x), glInt(y), glInt(w), glInt(h)]); }
  blendColor(r, g, b, a) { N.wCall(this._id, 'blendColor', [+r, +g, +b, +a]); }
  blendEquation(m) { N.wCall(this._id, 'blendEquation', [m >>> 0]); }
  blendEquationSeparate(rgb, alpha) { N.wCall(this._id, 'blendEquationSeparate', [rgb >>> 0, alpha >>> 0]); }
  blendFunc(s, d) { N.wCall(this._id, 'blendFunc', [s >>> 0, d >>> 0]); }
  blendFuncSeparate(sr, dr, sb, db) { N.wCall(this._id, 'blendFuncSeparate', [sr >>> 0, dr >>> 0, sb >>> 0, db >>> 0]); }
  cullFace(m) { N.wCall(this._id, 'cullFace', [m >>> 0]); }
  frontFace(m) { N.wCall(this._id, 'frontFace', [m >>> 0]); }
  depthFunc(f) { N.wCall(this._id, 'depthFunc', [f >>> 0]); }
  lineWidth(w) { N.wCall(this._id, 'lineWidth', [+w]); }
  polygonOffset(f, u) { N.wCall(this._id, 'polygonOffset', [+f, +u]); }
  sampleCoverage(v, inv) { N.wCall(this._id, 'sampleCoverage', [+v, inv ? 1 : 0]); }
  stencilFunc(f, ref, mask) { N.wCall(this._id, 'stencilFunc', [f >>> 0, glInt(ref), mask >>> 0]); }
  stencilFuncSeparate(face, f, ref, mask) { N.wCall(this._id, 'stencilFuncSeparate', [face >>> 0, f >>> 0, glInt(ref), mask >>> 0]); }
  stencilMask(m) { N.wCall(this._id, 'stencilMask', [m >>> 0]); }
  stencilMaskSeparate(face, m) { N.wCall(this._id, 'stencilMaskSeparate', [face >>> 0, m >>> 0]); }
  stencilOp(f, dpf, dpp) { N.wCall(this._id, 'stencilOp', [f >>> 0, dpf >>> 0, dpp >>> 0]); }
  stencilOpSeparate(face, f, dpf, dpp) { N.wCall(this._id, 'stencilOpSeparate', [face >>> 0, f >>> 0, dpf >>> 0, dpp >>> 0]); }
  hint(t, m) { N.wCall(this._id, 'hint', [t >>> 0, m >>> 0]); }
  finish() { N.wCall(this._id, 'finish', []); }
  flush() { N.wCall(this._id, 'flush', []); }

  readPixels(x, y, w, h, format, type, pixels, from = 0) {
    w = glInt(w); h = glInt(h);
    if (w < 0 || h < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    if (this._is2) {
      if (typeof pixels === 'number' || this._bnd[0x88EB]) { if (typeof pixels !== 'number' || !this._bnd[0x88EB]) glPutErr(this, GL_ERR.INV_OP); else N.wReadPixelsTo(this._id, glInt(x), glInt(y), w, h, format >>> 0, type >>> 0, glInt(pixels)); return; }
      if (!ArrayBuffer.isView(pixels)) throw new TypeError("Failed to execute 'readPixels': parameter 7 is not a typed array");
      const out = glCut(pixels, glU8(pixels), glInt(from), 0); this._sent(N.wReadPixels(this._id, glInt(x), glInt(y), w, h, format >>> 0, type >>> 0, out)); return;
    }
    const u8ok = format === GLC.RGBA && type === GLC.UNSIGNED_BYTE;
    if (!u8ok && !(format === GLC.RGBA && type === GLC.FLOAT)) { glPutErr(this, GL_ERR.INV_OP); return; }
    if (!ArrayBuffer.isView(pixels)) throw new TypeError("Failed to execute 'readPixels': parameter 7 is not a typed array");
    const bpp = u8ok ? 4 : 16;
    if (pixels.byteLength < w * h * bpp) { glPutErr(this, GL_ERR.INV_OP); return; }
    const view = pixels instanceof DataView ? new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength) : pixels;
    this._sent(N.wReadPixels(this._id, glInt(x), glInt(y), w, h, format, type, view));
  }

  getParameter(pname) {
    const p = pname >>> 0;
    if (p === 0x9245 || p === 0x9246) return N.wStr(this._id, p === 0x9245 ? GLC.VENDOR : GLC.RENDERER);
    if (p === GLC.VERSION) return 'WebGL 1.0 (' + N.wStr(this._id, GLC.VERSION) + ')';
    if (p === GLC.SHADING_LANGUAGE_VERSION) return 'WebGL GLSL ES 1.0 (' + N.wStr(this._id, 0x8B8C) + ')';
    if (p === GLC.VENDOR || p === GLC.RENDERER) return N.wStr(this._id, p);
    if (p === GLC.UNPACK_FLIP_Y_WEBGL) return this._px.flip;
    if (p === GLC.UNPACK_PREMULTIPLY_ALPHA_WEBGL) return this._px.premul;
    if (p === GLC.UNPACK_COLORSPACE_CONVERSION_WEBGL) return this._px.cs;
    switch (p) {
      case GLC.ARRAY_BUFFER_BINDING: return this._bnd[GLC.ARRAY_BUFFER] || null;
      case GLC.ELEMENT_ARRAY_BUFFER_BINDING: return this._bnd[GLC.ELEMENT_ARRAY_BUFFER] || null;
      case GLC.CURRENT_PROGRAM: return this._prog || null;
      case GLC.TEXTURE_BINDING_2D: return this._t2d[this._at] || null;
      case GLC.TEXTURE_BINDING_CUBE_MAP: return this._tc[this._at] || null;
      case GLC.FRAMEBUFFER_BINDING: return this._fb || null;
      case GLC.RENDERBUFFER_BINDING: return this._rb || null;
      case 0x85B5: if (this._extOn.oes_vertex_array_object) return this._vao || null; break;
    }
    if (!this._paramSet.has(p)) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    if (this._boolParamSet.has(p)) return N.wParam(this._id, p)[0] !== 0;
    if (p === GLC.COLOR_WRITEMASK) return N.wParam(this._id, p).map(v => v !== 0);
    const v = N.wParam(this._id, p);
    if (this._i32VecSet.has(p)) return new Int32Array(v);
    if (this._u32VecSet.has(p)) return new Uint32Array(v);
    if (this._f32VecSet.has(p)) return new Float32Array(v);
    return v[0];
  }

  getSupportedExtensions() { return this._extList.slice(); }
  getExtension(name) {
    const key = String(name).toLowerCase();
    if (!this._extNamesLower.has(key)) return null;
    if (this._extObjs.has(key)) return this._extObjs.get(key);
    const ext = this._makeExt(key);
    this._extObjs.set(key, ext);
    this._extOn[key] = true;
    return ext;
  }
  _makeExt(key) {
    const glExtIfaces = (WebGLRenderingContext._extIfaces || (WebGLRenderingContext._extIfaces = {}));
    const mk = (name, consts, methods) => {
      let C = glExtIfaces[name];
      if (!C) { C = glExtIfaces[name] = glInterface(name); def(G, { [name]: C }); }
      for (const [k, v] of Object.entries(consts || {})) {
        if (!Object.hasOwn(C.prototype, k)) Object.defineProperty(C.prototype, k, glConstDesc(v));
        if (!Object.hasOwn(C, k)) Object.defineProperty(C, k, glConstDesc(v));
      }
      if (methods) for (const [k, f] of Object.entries(methods)) if (!Object.hasOwn(C.prototype, k)) def(C.prototype, { [k]: f });
      return Object.create(C.prototype);
    };
    switch (key) {
      case 'oes_element_index_uint': return mk('OES_element_index_uint');
      case 'ext_color_buffer_float': return mk('EXT_color_buffer_float');
      case 'ext_color_buffer_half_float': return mk('EXT_color_buffer_half_float', { RGBA16F_EXT: 0x881A, RGB16F_EXT: 0x881B, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT: 0x8211, UNSIGNED_NORMALIZED_EXT: 0x8C17 });
      case 'ext_float_blend': return mk('EXT_float_blend');
      case 'webgl_compressed_texture_s3tc': return mk('WEBGL_compressed_texture_s3tc', { COMPRESSED_RGB_S3TC_DXT1_EXT: 0x83F0, COMPRESSED_RGBA_S3TC_DXT1_EXT: 0x83F1, COMPRESSED_RGBA_S3TC_DXT3_EXT: 0x83F2, COMPRESSED_RGBA_S3TC_DXT5_EXT: 0x83F3 });
      case 'webgl_compressed_texture_s3tc_srgb': return mk('WEBGL_compressed_texture_s3tc_srgb', { COMPRESSED_SRGB_S3TC_DXT1_EXT: 0x8C4C, COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT: 0x8C4D, COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT: 0x8C4E, COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT: 0x8C4F });
      case 'ext_texture_compression_bptc': return mk('EXT_texture_compression_bptc', { COMPRESSED_RGBA_BPTC_UNORM_EXT: 0x8E8C, COMPRESSED_SRGB_ALPHA_BPTC_UNORM_EXT: 0x8E8D, COMPRESSED_RGB_BPTC_SIGNED_FLOAT_EXT: 0x8E8E, COMPRESSED_RGB_BPTC_UNSIGNED_FLOAT_EXT: 0x8E8F });
      case 'ext_texture_compression_rgtc': return mk('EXT_texture_compression_rgtc', { COMPRESSED_RED_RGTC1_EXT: 0x8DBB, COMPRESSED_SIGNED_RED_RGTC1_EXT: 0x8DBC, COMPRESSED_RED_GREEN_RGTC2_EXT: 0x8DBD, COMPRESSED_SIGNED_RED_GREEN_RGTC2_EXT: 0x8DBE });
      case 'webgl_compressed_texture_astc': return mk('WEBGL_compressed_texture_astc', Object.fromEntries(['4x4', '5x4', '5x5', '6x5', '6x6', '8x5', '8x6', '8x8', '10x5', '10x6', '10x8', '10x10', '12x10', '12x12'].flatMap((n, i) => [[`COMPRESSED_RGBA_ASTC_${n}_KHR`, 0x93B0 + i], [`COMPRESSED_SRGB8_ALPHA8_ASTC_${n}_KHR`, 0x93D0 + i]])), { getSupportedProfiles: () => ['ldr'] });
      case 'oes_standard_derivatives': return mk('OES_standard_derivatives');
      case 'oes_texture_float': return mk('OES_texture_float');
      case 'oes_texture_half_float': return mk('OES_texture_half_float');
      case 'oes_texture_float_linear': return mk('OES_texture_float_linear');
      case 'oes_texture_half_float_linear': return mk('OES_texture_half_float_linear');
      case 'webgl_lose_context': {
        const gl = this;
        return mk('WEBGL_lose_context', null, {
          loseContext() { if (gl._lost) return; gl._lost = true; gl._lostErr = false; deliver(gl._c, new WebGLContextEvent('webglcontextlost', { cancelable: true, statusMessage: '' })); },
          restoreContext() { if (!gl._lost) return; gl._lost = false; deliver(gl._c, new WebGLContextEvent('webglcontextrestored', { cancelable: false })); },
        });
      }
      case 'webgl_debug_shaders':
        return mk('WEBGL_debug_shaders', null, { getTranslatedShaderSource(shader) { glBrand(shader, WebGLShader); return shader._src; } });
      case 'ext_texture_filter_anisotropic':
        return mk('EXT_texture_filter_anisotropic', { TEXTURE_MAX_ANISOTROPY_EXT: 0x84FE, MAX_TEXTURE_MAX_ANISOTROPY_EXT: 0x84FF });
      case 'ext_blend_minmax':
        return mk('EXT_blend_minmax', { MIN_EXT: 0x8007, MAX_EXT: 0x8008 });
      case 'webgl_debug_renderer_info':
        return mk('WEBGL_debug_renderer_info', { UNMASKED_VENDOR_WEBGL: 0x9245, UNMASKED_RENDERER_WEBGL: 0x9246 });
      case 'oes_vertex_array_object': {
        const gl = this;
        return mk('OES_vertex_array_object', { VERTEX_ARRAY_BINDING_OES: 0x85B5 }, {
          createVertexArrayOES() { const h = N.wGen(gl._id, 4); if (!h) return null; return glWrapOfType(WebGLVertexArrayObjectOES, gl, h); },
          deleteVertexArrayOES(v) { if (v == null) return; if (!(v instanceof WebGLVertexArrayObjectOES) || v._gl !== gl) throw new TypeError('Not a WebGLVertexArrayObjectOES'); if (!v._del) { v._del = true; N.wCall(gl._id, 'deleteVertexArrayOES', [v._h]); if (gl._vao === v) { gl._vao = null; N.wCall(gl._id, 'bindVertexArrayOES', [0]); } } },
          isVertexArrayOES(v) { return !!(v instanceof WebGLVertexArrayObjectOES && v._gl === gl && !v._del); },
          bindVertexArrayOES(v) {
            if (v != null && (!(v instanceof WebGLVertexArrayObjectOES) || v._gl !== gl || v._del)) { glPutErr(gl, GL_ERR.INV_OP); return; }
            gl._vao = v || null;
            N.wCall(gl._id, 'bindVertexArrayOES', [v ? v._h : 0]);
          },
        });
      }
      case 'angle_instanced_arrays': {
        const gl = this;
        return mk('ANGLE_instanced_arrays', { VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE: 0x88FE }, {
          drawArraysInstancedANGLE(mode, first, count, primcount) {
            if (primcount < 0) { glPutErr(gl, GL_ERR.INV_VALUE); return; }
            if (gl._drawCheck(false, mode, glInt(count), 0, glInt(first)) < 0 || primcount === 0) return;
            gl._sent(N.wCall(gl._id, 'drawArraysInstanced', [mode, glInt(first), glInt(count), glInt(primcount)])[0]); gl._dirty();
          },
          drawElementsInstancedANGLE(mode, count, type, offset, primcount) {
            if (primcount < 0) { glPutErr(gl, GL_ERR.INV_VALUE); return; }
            if (gl._drawCheck(true, mode, glInt(count), type >>> 0, glInt(offset)) < 0 || primcount === 0) return;
            gl._sent(N.wCall(gl._id, 'drawElementsInstanced', [mode, glInt(count), type >>> 0, glInt(offset), glInt(primcount)])[0]); gl._dirty();
          },
          vertexAttribDivisorANGLE(index, divisor) {
            if ((index >>> 0) >= gl._maxAttribs) { glPutErr(gl, GL_ERR.INV_VALUE); return; }
            N.wCall(gl._id, 'vertexAttribDivisor', [index >>> 0, glInt(divisor) >>> 0]);
          },
        });
      }
    }
    return Object.create(Object.prototype);
  }
}
for (const [k, v] of Object.entries(GLC)) {
  Object.defineProperty(WebGLRenderingContext.prototype, k, glConstDesc(v));
  Object.defineProperty(WebGLRenderingContext, k, glConstDesc(v));
}
Object.defineProperty(WebGLRenderingContext.prototype, Symbol.toStringTag, { value: 'WebGLRenderingContext', configurable: true });

Object.defineProperty(WebGLActiveInfo.prototype, 'name', { configurable: true, get() { return this._a.name; } });
Object.defineProperty(WebGLActiveInfo.prototype, 'size', { configurable: true, get() { return this._a.size; } });
Object.defineProperty(WebGLActiveInfo.prototype, 'type', { configurable: true, get() { return this._a.type; } });
for (const [k, i] of [['rangeMin', 0], ['rangeMax', 1], ['precision', 2]]) Object.defineProperty(WebGLShaderPrecisionFormat.prototype, k, { configurable: true, get() { return this._v[i]; } });

// Context-lost public methods are no-ops except state queries, per WebGL context loss handling.
for (const k of Object.getOwnPropertyNames(WebGLRenderingContext.prototype)) {
  if (['constructor', 'isContextLost', 'getError', 'getContextAttributes', 'getSupportedExtensions', 'getExtension'].includes(k)) continue;
  const d = Object.getOwnPropertyDescriptor(WebGLRenderingContext.prototype, k);
  if (d && typeof d.value === 'function') {
    Object.defineProperty(WebGLRenderingContext.prototype, k, { ...d, value: function (...a) { if (this._lost) return undefined; return d.value.apply(this, a); } });
  }
}

// Factory used by HTMLCanvasElement.getContext. `w` and `h` are drawing buffer pixel sizes.
function createWebGLContext(el, id, attrsIn, w, h) {
  const gl = Object.create(WebGLRenderingContext.prototype);
  hide(gl, '_c', el); hide(gl, '_id', id); hide(gl, '_dw', w); hide(gl, '_dh', h); hide(gl, '_is2', false); hide(gl, '_t3d', new Array(32).fill(null));
  hide(gl, '_attrs', {
    alpha: attrsIn.alpha, antialias: attrsIn.antialias, depth: attrsIn.depth, desynchronized: false,
    failIfMajorPerformanceCaveat: attrsIn.failIfMajorPerformanceCaveat, powerPreference: attrsIn.powerPreference,
    premultipliedAlpha: attrsIn.premultipliedAlpha, preserveDrawingBuffer: attrsIn.preserveDrawingBuffer,
    stencil: attrsIn.stencil, xrCompatible: false,
  });
  hide(gl, '_errs', []); hide(gl, '_lost', false); hide(gl, '_lostErr', false);
  hide(gl, '_bnd', {}); hide(gl, '_prog', null); hide(gl, '_fb', null); hide(gl, '_rb', null); hide(gl, '_vao', null);
  hide(gl, '_at', 0); hide(gl, '_t2d', new Array(32).fill(null)); hide(gl, '_tc', new Array(32).fill(null));
  const maxA = Math.min(64, Math.max(1, N.wParam(id, GLC.MAX_VERTEX_ATTRIBS)[0] | 0 || 16));
  hide(gl, '_maxAttribs', maxA);
  hide(gl, '_attr', Array.from({ length: maxA }, () => ({ enabled: false, size: 4, type: 0x1406, norm: false, stride: 0, offset: 0, buf: null, bpe: 4 })));
  hide(gl, '_maxTexUnits', Math.max(8, N.wParam(id, GLC.MAX_COMBINED_TEXTURE_IMAGE_UNITS)[0] | 0 || 8));
  hide(gl, '_maps', { b: new Map(), t: new Map(), s: new Map(), p: new Map(), f: new Map(), r: new Map() });
  hide(gl, '_px', { flip: false, premul: false, cs: 0x9244 }); hide(gl, '_align', 4);
  hide(gl, '_need', false); hide(gl, '_q', false); hide(gl, '_tainted', false);
  hide(gl, '_extObjs', new Map()); hide(gl, '_extOn', {});
  hide(gl, '_paramSet', new Set(GL_PARAM_EXACT)); hide(gl, '_boolParamSet', GL_BOOL_EXACT);
  hide(gl, '_i32VecSet', new Set([GLC.VIEWPORT, GLC.SCISSOR_BOX, GLC.MAX_VIEWPORT_DIMS]));
  hide(gl, '_u32VecSet', new Set([GLC.COMPRESSED_TEXTURE_FORMATS]));
  hide(gl, '_f32VecSet', new Set([GLC.DEPTH_RANGE, GLC.ALIASED_POINT_SIZE_RANGE, GLC.ALIASED_LINE_WIDTH_RANGE, GLC.COLOR_CLEAR_VALUE, GLC.BLEND_COLOR]));

  const glExts = N.wExtensions(id), has = s => glExts.includes(s);
  const list = [
    'ANGLE_instanced_arrays', 'EXT_blend_minmax', 'OES_element_index_uint', 'OES_standard_derivatives',
    'OES_texture_float', 'OES_texture_half_float', 'OES_texture_half_float_linear',
    'OES_vertex_array_object', 'WEBGL_debug_renderer_info', 'WEBGL_debug_shaders', 'WEBGL_lose_context',
  ];
  if (has('GL_EXT_texture_filter_anisotropic')) list.push('EXT_texture_filter_anisotropic');
  if (has('GL_OES_texture_float_linear')) list.push('OES_texture_float_linear');
  hide(gl, '_extList', list);
  hide(gl, '_extNamesLower', new Set(list.map(s => s.toLowerCase())));
  return gl;
}

for (const C of [WebGLRenderingContext, WebGLObject, WebGLBuffer, WebGLTexture, WebGLProgram, WebGLShader, WebGLFramebuffer, WebGLRenderbuffer, WebGLUniformLocation, WebGLActiveInfo, WebGLShaderPrecisionFormat, WebGLContextEvent]) {
  def(G, { [C.name]: C });
}

// ---- WebGL 2 on the same native GLES3 backend (exact WebGL2 interface name & constants).
const GL2C = {
  DEPTH_BUFFER_BIT: 256, STENCIL_BUFFER_BIT: 1024, COLOR_BUFFER_BIT: 16384, POINTS: 0, LINES: 1, LINE_LOOP: 2,
  LINE_STRIP: 3, TRIANGLES: 4, TRIANGLE_STRIP: 5, TRIANGLE_FAN: 6, ZERO: 0, ONE: 1,
  SRC_COLOR: 768, ONE_MINUS_SRC_COLOR: 769, SRC_ALPHA: 770, ONE_MINUS_SRC_ALPHA: 771, DST_ALPHA: 772, ONE_MINUS_DST_ALPHA: 773,
  DST_COLOR: 774, ONE_MINUS_DST_COLOR: 775, SRC_ALPHA_SATURATE: 776, FUNC_ADD: 32774, BLEND_EQUATION: 32777, BLEND_EQUATION_RGB: 32777,
  BLEND_EQUATION_ALPHA: 34877, FUNC_SUBTRACT: 32778, FUNC_REVERSE_SUBTRACT: 32779, BLEND_DST_RGB: 32968, BLEND_SRC_RGB: 32969, BLEND_DST_ALPHA: 32970,
  BLEND_SRC_ALPHA: 32971, CONSTANT_COLOR: 32769, ONE_MINUS_CONSTANT_COLOR: 32770, CONSTANT_ALPHA: 32771, ONE_MINUS_CONSTANT_ALPHA: 32772, BLEND_COLOR: 32773,
  ARRAY_BUFFER: 34962, ELEMENT_ARRAY_BUFFER: 34963, ARRAY_BUFFER_BINDING: 34964, ELEMENT_ARRAY_BUFFER_BINDING: 34965, STREAM_DRAW: 35040, STATIC_DRAW: 35044,
  DYNAMIC_DRAW: 35048, BUFFER_SIZE: 34660, BUFFER_USAGE: 34661, CURRENT_VERTEX_ATTRIB: 34342, FRONT: 1028, BACK: 1029,
  FRONT_AND_BACK: 1032, TEXTURE_2D: 3553, CULL_FACE: 2884, BLEND: 3042, DITHER: 3024, STENCIL_TEST: 2960,
  DEPTH_TEST: 2929, SCISSOR_TEST: 3089, POLYGON_OFFSET_FILL: 32823, SAMPLE_ALPHA_TO_COVERAGE: 32926, SAMPLE_COVERAGE: 32928, NO_ERROR: 0,
  INVALID_ENUM: 1280, INVALID_VALUE: 1281, INVALID_OPERATION: 1282, OUT_OF_MEMORY: 1285, CW: 2304, CCW: 2305,
  LINE_WIDTH: 2849, ALIASED_POINT_SIZE_RANGE: 33901, ALIASED_LINE_WIDTH_RANGE: 33902, CULL_FACE_MODE: 2885, FRONT_FACE: 2886, DEPTH_RANGE: 2928,
  DEPTH_WRITEMASK: 2930, DEPTH_CLEAR_VALUE: 2931, DEPTH_FUNC: 2932, STENCIL_CLEAR_VALUE: 2961, STENCIL_FUNC: 2962, STENCIL_FAIL: 2964,
  STENCIL_PASS_DEPTH_FAIL: 2965, STENCIL_PASS_DEPTH_PASS: 2966, STENCIL_REF: 2967, STENCIL_VALUE_MASK: 2963, STENCIL_WRITEMASK: 2968, STENCIL_BACK_FUNC: 34816,
  STENCIL_BACK_FAIL: 34817, STENCIL_BACK_PASS_DEPTH_FAIL: 34818, STENCIL_BACK_PASS_DEPTH_PASS: 34819, STENCIL_BACK_REF: 36003, STENCIL_BACK_VALUE_MASK: 36004, STENCIL_BACK_WRITEMASK: 36005,
  VIEWPORT: 2978, SCISSOR_BOX: 3088, COLOR_CLEAR_VALUE: 3106, COLOR_WRITEMASK: 3107, UNPACK_ALIGNMENT: 3317, PACK_ALIGNMENT: 3333,
  MAX_TEXTURE_SIZE: 3379, MAX_VIEWPORT_DIMS: 3386, SUBPIXEL_BITS: 3408, RED_BITS: 3410, GREEN_BITS: 3411, BLUE_BITS: 3412,
  ALPHA_BITS: 3413, DEPTH_BITS: 3414, STENCIL_BITS: 3415, POLYGON_OFFSET_UNITS: 10752, POLYGON_OFFSET_FACTOR: 32824, TEXTURE_BINDING_2D: 32873,
  SAMPLE_BUFFERS: 32936, SAMPLES: 32937, SAMPLE_COVERAGE_VALUE: 32938, SAMPLE_COVERAGE_INVERT: 32939, COMPRESSED_TEXTURE_FORMATS: 34467, DONT_CARE: 4352,
  FASTEST: 4353, NICEST: 4354, GENERATE_MIPMAP_HINT: 33170, BYTE: 5120, UNSIGNED_BYTE: 5121, SHORT: 5122,
  UNSIGNED_SHORT: 5123, INT: 5124, UNSIGNED_INT: 5125, FLOAT: 5126, DEPTH_COMPONENT: 6402, ALPHA: 6406,
  RGB: 6407, RGBA: 6408, LUMINANCE: 6409, LUMINANCE_ALPHA: 6410, UNSIGNED_SHORT_4_4_4_4: 32819, UNSIGNED_SHORT_5_5_5_1: 32820,
  UNSIGNED_SHORT_5_6_5: 33635, FRAGMENT_SHADER: 35632, VERTEX_SHADER: 35633, MAX_VERTEX_ATTRIBS: 34921, MAX_VERTEX_UNIFORM_VECTORS: 36347, MAX_VARYING_VECTORS: 36348,
  MAX_COMBINED_TEXTURE_IMAGE_UNITS: 35661, MAX_VERTEX_TEXTURE_IMAGE_UNITS: 35660, MAX_TEXTURE_IMAGE_UNITS: 34930, MAX_FRAGMENT_UNIFORM_VECTORS: 36349, SHADER_TYPE: 35663, DELETE_STATUS: 35712,
  LINK_STATUS: 35714, VALIDATE_STATUS: 35715, ATTACHED_SHADERS: 35717, ACTIVE_UNIFORMS: 35718, ACTIVE_ATTRIBUTES: 35721, SHADING_LANGUAGE_VERSION: 35724,
  CURRENT_PROGRAM: 35725, NEVER: 512, LESS: 513, EQUAL: 514, LEQUAL: 515, GREATER: 516,
  NOTEQUAL: 517, GEQUAL: 518, ALWAYS: 519, KEEP: 7680, REPLACE: 7681, INCR: 7682,
  DECR: 7683, INVERT: 5386, INCR_WRAP: 34055, DECR_WRAP: 34056, VENDOR: 7936, RENDERER: 7937,
  VERSION: 7938, NEAREST: 9728, LINEAR: 9729, NEAREST_MIPMAP_NEAREST: 9984, LINEAR_MIPMAP_NEAREST: 9985, NEAREST_MIPMAP_LINEAR: 9986,
  LINEAR_MIPMAP_LINEAR: 9987, TEXTURE_MAG_FILTER: 10240, TEXTURE_MIN_FILTER: 10241, TEXTURE_WRAP_S: 10242, TEXTURE_WRAP_T: 10243, TEXTURE: 5890,
  TEXTURE_CUBE_MAP: 34067, TEXTURE_BINDING_CUBE_MAP: 34068, TEXTURE_CUBE_MAP_POSITIVE_X: 34069, TEXTURE_CUBE_MAP_NEGATIVE_X: 34070, TEXTURE_CUBE_MAP_POSITIVE_Y: 34071, TEXTURE_CUBE_MAP_NEGATIVE_Y: 34072,
  TEXTURE_CUBE_MAP_POSITIVE_Z: 34073, TEXTURE_CUBE_MAP_NEGATIVE_Z: 34074, MAX_CUBE_MAP_TEXTURE_SIZE: 34076, TEXTURE0: 33984, TEXTURE1: 33985, TEXTURE2: 33986,
  TEXTURE3: 33987, TEXTURE4: 33988, TEXTURE5: 33989, TEXTURE6: 33990, TEXTURE7: 33991, TEXTURE8: 33992,
  TEXTURE9: 33993, TEXTURE10: 33994, TEXTURE11: 33995, TEXTURE12: 33996, TEXTURE13: 33997, TEXTURE14: 33998,
  TEXTURE15: 33999, TEXTURE16: 34000, TEXTURE17: 34001, TEXTURE18: 34002, TEXTURE19: 34003, TEXTURE20: 34004,
  TEXTURE21: 34005, TEXTURE22: 34006, TEXTURE23: 34007, TEXTURE24: 34008, TEXTURE25: 34009, TEXTURE26: 34010,
  TEXTURE27: 34011, TEXTURE28: 34012, TEXTURE29: 34013, TEXTURE30: 34014, TEXTURE31: 34015, ACTIVE_TEXTURE: 34016,
  REPEAT: 10497, CLAMP_TO_EDGE: 33071, MIRRORED_REPEAT: 33648, FLOAT_VEC2: 35664, FLOAT_VEC3: 35665, FLOAT_VEC4: 35666,
  INT_VEC2: 35667, INT_VEC3: 35668, INT_VEC4: 35669, BOOL: 35670, BOOL_VEC2: 35671, BOOL_VEC3: 35672,
  BOOL_VEC4: 35673, FLOAT_MAT2: 35674, FLOAT_MAT3: 35675, FLOAT_MAT4: 35676, SAMPLER_2D: 35678, SAMPLER_CUBE: 35680,
  VERTEX_ATTRIB_ARRAY_ENABLED: 34338, VERTEX_ATTRIB_ARRAY_SIZE: 34339, VERTEX_ATTRIB_ARRAY_STRIDE: 34340, VERTEX_ATTRIB_ARRAY_TYPE: 34341, VERTEX_ATTRIB_ARRAY_NORMALIZED: 34922, VERTEX_ATTRIB_ARRAY_POINTER: 34373,
  VERTEX_ATTRIB_ARRAY_BUFFER_BINDING: 34975, IMPLEMENTATION_COLOR_READ_TYPE: 35738, IMPLEMENTATION_COLOR_READ_FORMAT: 35739, COMPILE_STATUS: 35713, LOW_FLOAT: 36336, MEDIUM_FLOAT: 36337,
  HIGH_FLOAT: 36338, LOW_INT: 36339, MEDIUM_INT: 36340, HIGH_INT: 36341, FRAMEBUFFER: 36160, RENDERBUFFER: 36161,
  RGBA4: 32854, RGB5_A1: 32855, RGB565: 36194, DEPTH_COMPONENT16: 33189, STENCIL_INDEX8: 36168, DEPTH_STENCIL: 34041,
  RENDERBUFFER_WIDTH: 36162, RENDERBUFFER_HEIGHT: 36163, RENDERBUFFER_INTERNAL_FORMAT: 36164, RENDERBUFFER_RED_SIZE: 36176, RENDERBUFFER_GREEN_SIZE: 36177, RENDERBUFFER_BLUE_SIZE: 36178,
  RENDERBUFFER_ALPHA_SIZE: 36179, RENDERBUFFER_DEPTH_SIZE: 36180, RENDERBUFFER_STENCIL_SIZE: 36181, FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE: 36048, FRAMEBUFFER_ATTACHMENT_OBJECT_NAME: 36049, FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL: 36050,
  FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE: 36051, COLOR_ATTACHMENT0: 36064, DEPTH_ATTACHMENT: 36096, STENCIL_ATTACHMENT: 36128, DEPTH_STENCIL_ATTACHMENT: 33306, NONE: 0,
  FRAMEBUFFER_COMPLETE: 36053, FRAMEBUFFER_INCOMPLETE_ATTACHMENT: 36054, FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT: 36055, FRAMEBUFFER_INCOMPLETE_DIMENSIONS: 36057, FRAMEBUFFER_UNSUPPORTED: 36061, FRAMEBUFFER_BINDING: 36006,
  RENDERBUFFER_BINDING: 36007, MAX_RENDERBUFFER_SIZE: 34024, INVALID_FRAMEBUFFER_OPERATION: 1286, UNPACK_FLIP_Y_WEBGL: 37440, UNPACK_PREMULTIPLY_ALPHA_WEBGL: 37441, CONTEXT_LOST_WEBGL: 37442,
  UNPACK_COLORSPACE_CONVERSION_WEBGL: 37443, BROWSER_DEFAULT_WEBGL: 37444, READ_BUFFER: 3074, UNPACK_ROW_LENGTH: 3314, UNPACK_SKIP_ROWS: 3315, UNPACK_SKIP_PIXELS: 3316,
  PACK_ROW_LENGTH: 3330, PACK_SKIP_ROWS: 3331, PACK_SKIP_PIXELS: 3332, COLOR: 6144, DEPTH: 6145, STENCIL: 6146,
  RED: 6403, RGB8: 32849, RGBA8: 32856, RGB10_A2: 32857, TEXTURE_BINDING_3D: 32874, UNPACK_SKIP_IMAGES: 32877,
  UNPACK_IMAGE_HEIGHT: 32878, TEXTURE_3D: 32879, TEXTURE_WRAP_R: 32882, MAX_3D_TEXTURE_SIZE: 32883, UNSIGNED_INT_2_10_10_10_REV: 33640, MAX_ELEMENTS_VERTICES: 33000,
  MAX_ELEMENTS_INDICES: 33001, TEXTURE_MIN_LOD: 33082, TEXTURE_MAX_LOD: 33083, TEXTURE_BASE_LEVEL: 33084, TEXTURE_MAX_LEVEL: 33085, MIN: 32775,
  MAX: 32776, DEPTH_COMPONENT24: 33190, MAX_TEXTURE_LOD_BIAS: 34045, TEXTURE_COMPARE_MODE: 34892, TEXTURE_COMPARE_FUNC: 34893, CURRENT_QUERY: 34917,
  QUERY_RESULT: 34918, QUERY_RESULT_AVAILABLE: 34919, STREAM_READ: 35041, STREAM_COPY: 35042, STATIC_READ: 35045, STATIC_COPY: 35046,
  DYNAMIC_READ: 35049, DYNAMIC_COPY: 35050, MAX_DRAW_BUFFERS: 34852, DRAW_BUFFER0: 34853, DRAW_BUFFER1: 34854, DRAW_BUFFER2: 34855,
  DRAW_BUFFER3: 34856, DRAW_BUFFER4: 34857, DRAW_BUFFER5: 34858, DRAW_BUFFER6: 34859, DRAW_BUFFER7: 34860, DRAW_BUFFER8: 34861,
  DRAW_BUFFER9: 34862, DRAW_BUFFER10: 34863, DRAW_BUFFER11: 34864, DRAW_BUFFER12: 34865, DRAW_BUFFER13: 34866, DRAW_BUFFER14: 34867,
  DRAW_BUFFER15: 34868, MAX_FRAGMENT_UNIFORM_COMPONENTS: 35657, MAX_VERTEX_UNIFORM_COMPONENTS: 35658, SAMPLER_3D: 35679, SAMPLER_2D_SHADOW: 35682, FRAGMENT_SHADER_DERIVATIVE_HINT: 35723,
  PIXEL_PACK_BUFFER: 35051, PIXEL_UNPACK_BUFFER: 35052, PIXEL_PACK_BUFFER_BINDING: 35053, PIXEL_UNPACK_BUFFER_BINDING: 35055, FLOAT_MAT2x3: 35685, FLOAT_MAT2x4: 35686,
  FLOAT_MAT3x2: 35687, FLOAT_MAT3x4: 35688, FLOAT_MAT4x2: 35689, FLOAT_MAT4x3: 35690, SRGB: 35904, SRGB8: 35905,
  SRGB8_ALPHA8: 35907, COMPARE_REF_TO_TEXTURE: 34894, RGBA32F: 34836, RGB32F: 34837, RGBA16F: 34842, RGB16F: 34843,
  VERTEX_ATTRIB_ARRAY_INTEGER: 35069, MAX_ARRAY_TEXTURE_LAYERS: 35071, MIN_PROGRAM_TEXEL_OFFSET: 35076, MAX_PROGRAM_TEXEL_OFFSET: 35077, MAX_VARYING_COMPONENTS: 35659, TEXTURE_2D_ARRAY: 35866,
  TEXTURE_BINDING_2D_ARRAY: 35869, R11F_G11F_B10F: 35898, UNSIGNED_INT_10F_11F_11F_REV: 35899, RGB9_E5: 35901, UNSIGNED_INT_5_9_9_9_REV: 35902, TRANSFORM_FEEDBACK_BUFFER_MODE: 35967,
  MAX_TRANSFORM_FEEDBACK_SEPARATE_COMPONENTS: 35968, TRANSFORM_FEEDBACK_VARYINGS: 35971, TRANSFORM_FEEDBACK_BUFFER_START: 35972, TRANSFORM_FEEDBACK_BUFFER_SIZE: 35973, TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN: 35976, RASTERIZER_DISCARD: 35977,
  MAX_TRANSFORM_FEEDBACK_INTERLEAVED_COMPONENTS: 35978, MAX_TRANSFORM_FEEDBACK_SEPARATE_ATTRIBS: 35979, INTERLEAVED_ATTRIBS: 35980, SEPARATE_ATTRIBS: 35981, TRANSFORM_FEEDBACK_BUFFER: 35982, TRANSFORM_FEEDBACK_BUFFER_BINDING: 35983,
  RGBA32UI: 36208, RGB32UI: 36209, RGBA16UI: 36214, RGB16UI: 36215, RGBA8UI: 36220, RGB8UI: 36221,
  RGBA32I: 36226, RGB32I: 36227, RGBA16I: 36232, RGB16I: 36233, RGBA8I: 36238, RGB8I: 36239,
  RED_INTEGER: 36244, RGB_INTEGER: 36248, RGBA_INTEGER: 36249, SAMPLER_2D_ARRAY: 36289, SAMPLER_2D_ARRAY_SHADOW: 36292, SAMPLER_CUBE_SHADOW: 36293,
  UNSIGNED_INT_VEC2: 36294, UNSIGNED_INT_VEC3: 36295, UNSIGNED_INT_VEC4: 36296, INT_SAMPLER_2D: 36298, INT_SAMPLER_3D: 36299, INT_SAMPLER_CUBE: 36300,
  INT_SAMPLER_2D_ARRAY: 36303, UNSIGNED_INT_SAMPLER_2D: 36306, UNSIGNED_INT_SAMPLER_3D: 36307, UNSIGNED_INT_SAMPLER_CUBE: 36308, UNSIGNED_INT_SAMPLER_2D_ARRAY: 36311, DEPTH_COMPONENT32F: 36012,
  DEPTH32F_STENCIL8: 36013, FLOAT_32_UNSIGNED_INT_24_8_REV: 36269, FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING: 33296, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE: 33297, FRAMEBUFFER_ATTACHMENT_RED_SIZE: 33298, FRAMEBUFFER_ATTACHMENT_GREEN_SIZE: 33299,
  FRAMEBUFFER_ATTACHMENT_BLUE_SIZE: 33300, FRAMEBUFFER_ATTACHMENT_ALPHA_SIZE: 33301, FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE: 33302, FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE: 33303, FRAMEBUFFER_DEFAULT: 33304, UNSIGNED_INT_24_8: 34042,
  DEPTH24_STENCIL8: 35056, UNSIGNED_NORMALIZED: 35863, DRAW_FRAMEBUFFER_BINDING: 36006, READ_FRAMEBUFFER: 36008, DRAW_FRAMEBUFFER: 36009, READ_FRAMEBUFFER_BINDING: 36010,
  RENDERBUFFER_SAMPLES: 36011, FRAMEBUFFER_ATTACHMENT_TEXTURE_LAYER: 36052, MAX_COLOR_ATTACHMENTS: 36063, COLOR_ATTACHMENT1: 36065, COLOR_ATTACHMENT2: 36066, COLOR_ATTACHMENT3: 36067,
  COLOR_ATTACHMENT4: 36068, COLOR_ATTACHMENT5: 36069, COLOR_ATTACHMENT6: 36070, COLOR_ATTACHMENT7: 36071, COLOR_ATTACHMENT8: 36072, COLOR_ATTACHMENT9: 36073,
  COLOR_ATTACHMENT10: 36074, COLOR_ATTACHMENT11: 36075, COLOR_ATTACHMENT12: 36076, COLOR_ATTACHMENT13: 36077, COLOR_ATTACHMENT14: 36078, COLOR_ATTACHMENT15: 36079,
  FRAMEBUFFER_INCOMPLETE_MULTISAMPLE: 36182, MAX_SAMPLES: 36183, HALF_FLOAT: 5131, RG: 33319, RG_INTEGER: 33320, R8: 33321,
  RG8: 33323, R16F: 33325, R32F: 33326, RG16F: 33327, RG32F: 33328, R8I: 33329,
  R8UI: 33330, R16I: 33331, R16UI: 33332, R32I: 33333, R32UI: 33334, RG8I: 33335,
  RG8UI: 33336, RG16I: 33337, RG16UI: 33338, RG32I: 33339, RG32UI: 33340, VERTEX_ARRAY_BINDING: 34229,
  R8_SNORM: 36756, RG8_SNORM: 36757, RGB8_SNORM: 36758, RGBA8_SNORM: 36759, SIGNED_NORMALIZED: 36764, COPY_READ_BUFFER: 36662,
  COPY_WRITE_BUFFER: 36663, COPY_READ_BUFFER_BINDING: 36662, COPY_WRITE_BUFFER_BINDING: 36663, UNIFORM_BUFFER: 35345, UNIFORM_BUFFER_BINDING: 35368, UNIFORM_BUFFER_START: 35369,
  UNIFORM_BUFFER_SIZE: 35370, MAX_VERTEX_UNIFORM_BLOCKS: 35371, MAX_FRAGMENT_UNIFORM_BLOCKS: 35373, MAX_COMBINED_UNIFORM_BLOCKS: 35374, MAX_UNIFORM_BUFFER_BINDINGS: 35375, MAX_UNIFORM_BLOCK_SIZE: 35376,
  MAX_COMBINED_VERTEX_UNIFORM_COMPONENTS: 35377, MAX_COMBINED_FRAGMENT_UNIFORM_COMPONENTS: 35379, UNIFORM_BUFFER_OFFSET_ALIGNMENT: 35380, ACTIVE_UNIFORM_BLOCKS: 35382, UNIFORM_TYPE: 35383, UNIFORM_SIZE: 35384,
  UNIFORM_BLOCK_INDEX: 35386, UNIFORM_OFFSET: 35387, UNIFORM_ARRAY_STRIDE: 35388, UNIFORM_MATRIX_STRIDE: 35389, UNIFORM_IS_ROW_MAJOR: 35390, UNIFORM_BLOCK_BINDING: 35391,
  UNIFORM_BLOCK_DATA_SIZE: 35392, UNIFORM_BLOCK_ACTIVE_UNIFORMS: 35394, UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES: 35395, UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER: 35396, UNIFORM_BLOCK_REFERENCED_BY_FRAGMENT_SHADER: 35398, INVALID_INDEX: 4294967295,
  MAX_VERTEX_OUTPUT_COMPONENTS: 37154, MAX_FRAGMENT_INPUT_COMPONENTS: 37157, MAX_SERVER_WAIT_TIMEOUT: 37137, OBJECT_TYPE: 37138, SYNC_CONDITION: 37139, SYNC_STATUS: 37140,
  SYNC_FLAGS: 37141, SYNC_FENCE: 37142, SYNC_GPU_COMMANDS_COMPLETE: 37143, UNSIGNALED: 37144, SIGNALED: 37145, ALREADY_SIGNALED: 37146,
  TIMEOUT_EXPIRED: 37147, CONDITION_SATISFIED: 37148, WAIT_FAILED: 37149, SYNC_FLUSH_COMMANDS_BIT: 1, VERTEX_ATTRIB_ARRAY_DIVISOR: 35070, ANY_SAMPLES_PASSED: 35887,
  ANY_SAMPLES_PASSED_CONSERVATIVE: 36202, SAMPLER_BINDING: 35097, RGB10_A2UI: 36975, INT_2_10_10_10_REV: 36255, TRANSFORM_FEEDBACK: 36386, TRANSFORM_FEEDBACK_PAUSED: 36387,
  TRANSFORM_FEEDBACK_ACTIVE: 36388, TRANSFORM_FEEDBACK_BINDING: 36389, TEXTURE_IMMUTABLE_FORMAT: 37167, MAX_ELEMENT_INDEX: 36203, TEXTURE_IMMUTABLE_LEVELS: 33503, TIMEOUT_IGNORED: -1,
  MAX_CLIENT_WAIT_TIMEOUT_WEBGL: 37447,
};
const WebGLVertexArrayObject = glInterface('WebGLVertexArrayObject');
const [WebGLSampler, WebGLQuery, WebGLSync, WebGLTransformFeedback] = ['WebGLSampler', 'WebGLQuery', 'WebGLSync', 'WebGLTransformFeedback'].map(n => glInterface(n, WebGLObject));
// A part of the data, counted in its own elements.
const glCut = (v, u8, from, n) => { const k = v.BYTES_PER_ELEMENT || 1; return from || n ? u8.subarray(from * k, n ? (from + n) * k : undefined) : u8; };
const WebGL2RenderingContext = { WebGL2RenderingContext: class { constructor() { throw new TypeError('Illegal constructor'); } } }.WebGL2RenderingContext;
for (const k of Reflect.ownKeys(WebGLRenderingContext.prototype)) {
  if (k === 'constructor' || k === 'toStringTag') continue;
  const d = Object.getOwnPropertyDescriptor(WebGLRenderingContext.prototype, k);
  Object.defineProperty(WebGL2RenderingContext.prototype, k, d);
}
def(WebGL2RenderingContext.prototype, WebGLRenderingContext.prototype, true);
Object.defineProperty(WebGL2RenderingContext.prototype, 'constructor', { value: WebGL2RenderingContext, writable: true, configurable: true });
for (const [k, v] of Object.entries(GL2C)) {
  Object.defineProperty(WebGL2RenderingContext.prototype, k, glConstDesc(v));
  Object.defineProperty(WebGL2RenderingContext, k, glConstDesc(v));
}
Object.defineProperty(WebGL2RenderingContext.prototype, Symbol.toStringTag, { value: 'WebGL2RenderingContext', configurable: true });

// Not a method: a page could call that with a name of its own for what `wCall` is to do.
const glClearBuf = (gl, op, buffer, i, v, from) => {
  const l = glNums(v), n = buffer === GL2C.COLOR ? 4 : 1; from = glInt(from);
  if (!l || l.length - from < n) { glPutErr(gl, GL_ERR.INV_VALUE); return; }
  N.wCall(gl._id, op, [buffer >>> 0, glInt(i), ...l.slice(from, from + n)]); gl._dirty();
};
const gl2Methods = {
  createVertexArray() { const h = N.wGen(this._id, 4); if (!h) return null; return glWrapOfType(WebGLVertexArrayObject, this, h, o => { hide(o, '_ebo', null); }); },
  deleteVertexArray(v) { if (v == null) return; glBrand(v, WebGLVertexArrayObject); if (!glObjOk(v, WebGLVertexArrayObject, this)) return; v._del = true; if (this._vao === v) this._vao = null; N.wCall(this._id, 'deleteVertexArrayOES', [v._h]); },
  isVertexArray(v) { return glObjOk(v, WebGLVertexArrayObject, this); },
  bindVertexArray(v) {
    if (v != null) { glBrand(v, WebGLVertexArrayObject); if (!glObjOk(v, WebGLVertexArrayObject, this)) { glPutErr(this, GL_ERR.INV_OP); return; } }
    if (this._vao) this._vao._ebo = this._bnd[GLC.ELEMENT_ARRAY_BUFFER] || null; else this._ebo0 = this._bnd[GLC.ELEMENT_ARRAY_BUFFER] || null;
    this._vao = v || null;
    this._bnd[GLC.ELEMENT_ARRAY_BUFFER] = (v ? v._ebo : this._ebo0) || null;
    N.wCall(this._id, 'bindVertexArrayOES', [v ? v._h : 0]);
  },
  drawArraysInstanced(mode, first, count, primcount) { if (count < 0 || primcount < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._sent(N.wCall(this._id, 'drawArraysInstanced', [mode, glInt(first), glInt(count), glInt(primcount)])[0]); this._dirty(); },
  drawElementsInstanced(mode, count, type, offset, primcount) { if (count < 0 || primcount < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; } this._sent(N.wCall(this._id, 'drawElementsInstanced', [mode, glInt(count), type >>> 0, glInt(offset), glInt(primcount)])[0]); this._dirty(); },
  vertexAttribDivisor(index, divisor) { N.wCall(this._id, 'vertexAttribDivisor', [index >>> 0, glInt(divisor) >>> 0]); },
  vertexAttribIPointer(index, size, type, stride, offset) { if (!this._bnd[GLC.ARRAY_BUFFER] && glInt(offset) !== 0) { glPutErr(this, GL_ERR.INV_OP); return; } N.wCall(this._id, 'vertexAttribIPointer', [index >>> 0, glInt(size), type >>> 0, glInt(stride), glInt(offset)]); },
  texImage3D(target, level, internalformat, ...rest) {
    if (target !== 0x806F && target !== 0x8C1A) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (rest.length < 4) throw new TypeError("Failed to execute 'texImage3D': too few arguments");
    const [w, h, depth, border] = [glInt(rest[0]), glInt(rest[1]), glInt(rest[2]), glInt(rest[3])];
    const format = rest[4] >>> 0, type = rest[5] >>> 0, pixels = rest[6];
    if (w < 0 || h < 0 || depth < 0 || border !== 0) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const u8 = pixels == null ? new Uint8Array(0) : glU8(pixels);
    if (!u8) throw new TypeError('parameter 10 is not an ArrayBufferView or null');
    this._sent(N.wTexImage3D(this._id, target, level, internalformat, w, h, depth, border, format, type, u8));
  },
  texSubImage3D(target, level, xoff, yoff, zoff, ...rest) {
    if (target !== 0x806F && target !== 0x8C1A) { glPutErr(this, GL_ERR.INV_ENUM); return; }
    if (rest.length < 6) throw new TypeError("Failed to execute 'texSubImage3D': too few arguments");
    const [w, h, d] = [glInt(rest[0]), glInt(rest[1]), glInt(rest[2])];
    const format = rest[3] >>> 0, type = rest[4] >>> 0, pixels = rest[5];
    if (pixels == null) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const u8 = this._isPic(pixels) && d === 1 ? this._domTexData(pixels, format, type, w, h).bytes : glU8(pixels);
    if (!u8) throw new TypeError('pixels must be an ArrayBufferView');
    this._sent(N.wTexSubImage3D(this._id, target, level, glInt(xoff), glInt(yoff), glInt(zoff), w, h, d, format, type, u8));
  },
  copyTexSubImage3D(target, level, xoff, yoff, x, y, z, w, h) { N.wCall(this._id, 'copyTexSubImage3D', [target, level, xoff, yoff, x, y, z, w, h]); },
  texStorage2D(target, levels, internalformat, width, height) { N.wCall(this._id, 'texStorage2D', [target, glInt(levels), internalformat >>> 0, glInt(width), glInt(height)]); },
  texStorage3D(target, levels, internalformat, width, height, depth) { N.wCall(this._id, 'texStorage3D', [target, glInt(levels), internalformat >>> 0, glInt(width), glInt(height), glInt(depth)]); },
  drawBuffers(bufs) { const a = Array.from(bufs, v => v >>> 0); N.wDrawBuffers(this._id, a); },
  readBuffer(mode) { N.wCall(this._id, 'readBuffer', [mode >>> 0]); },
  renderbufferStorageMultisample(target, samples, internalformat, width, height) { N.wCall(this._id, 'renderbufferStorageMultisample', [target, glInt(samples), internalformat >>> 0, glInt(width), glInt(height)]); },
  blitFramebuffer(sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter) { N.wCall(this._id, 'blitFramebuffer', [sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask >>> 0, filter >>> 0]); },
  framebufferTextureLayer(target, attachment, tex, level, layer) { N.wCall(this._id, 'framebufferTextureLayer', [target, attachment, tex ? tex._h : 0, glInt(level), glInt(layer)]); },
  // Only for what has numbered places. Else what is counted as bound here is not what the driver has.
  bindBufferBase(target, index, b) { if (target !== 0x8A11 && target !== 0x8C8E) { glPutErr(this, GL_ERR.INV_ENUM); return; } if (!this._mine(b, WebGLBuffer)) return; this._bnd[target] = b || null; this._ranges.set((target === GL2C.UNIFORM_BUFFER ? 'u' : 't') + index, b ? [b, 0, 0] : null); N.wCall(this._id, 'bindBufferBase', [target >>> 0, index >>> 0, b ? b._h : 0]); },
  bindBufferRange(target, index, b, offset, size) { if (target !== 0x8A11 && target !== 0x8C8E) { glPutErr(this, GL_ERR.INV_ENUM); return; } if (!this._mine(b, WebGLBuffer)) return; this._bnd[target] = b || null; this._ranges.set((target === GL2C.UNIFORM_BUFFER ? 'u' : 't') + index, b ? [b, glInt(offset), glInt(size)] : null); N.wCall(this._id, 'bindBufferRange', [target >>> 0, index >>> 0, b ? b._h : 0, glInt(offset), glInt(size)]); },
  drawRangeElements(mode, start, end, count, type, offset) { this._sent(N.wCall(this._id, 'drawRangeElements', [mode, start >>> 0, end >>> 0, glInt(count), type >>> 0, glInt(offset)])[0]); this._dirty(); },
  getBufferSubData(target, srcByteOffset, dstBuffer, dstByteOffset = 0) {
    if (!ArrayBuffer.isView(dstBuffer)) throw new TypeError('dstBuffer is not an ArrayBufferView');
    const u8 = glU8(dstBuffer), off = glInt(dstByteOffset);
    if (off < 0 || off > u8.byteLength) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    const sub = off === 0 ? u8 : u8.subarray(off);
    N.wGetBufferSubData(this._id, target >>> 0, glInt(srcByteOffset), sub.byteLength, sub);
  },
  uniform1ui(l, x) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform1ui', [h, x >>> 0]); },
  uniform2ui(l, x, y) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform2ui', [h, x >>> 0, y >>> 0]); },
  uniform3ui(l, x, y, z) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform3ui', [h, x >>> 0, y >>> 0, z >>> 0]); },
  uniform4ui(l, x, y, z, w) { const h = this._uloc(l); if (h >= 0) N.wCall(this._id, 'uniform4ui', [h, x >>> 0, y >>> 0, z >>> 0, w >>> 0]); },
  uniform1uiv(l, v) { this._unifU('1uiv', l, v); }, uniform2uiv(l, v) { this._unifU('2uiv', l, v); }, uniform3uiv(l, v) { this._unifU('3uiv', l, v); }, uniform4uiv(l, v) { this._unifU('4uiv', l, v); },
  _unifU(kind, l, v) { const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, kind, h, glU8(new Uint32Array(glNums(v) || []))); },
  uniformMatrix2x3fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm2x3', h, glU8(new Float32Array(glNums(v) || []))); },
  uniformMatrix2x4fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm2x4', h, glU8(new Float32Array(glNums(v) || []))); },
  uniformMatrix3x2fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm3x2', h, glU8(new Float32Array(glNums(v) || []))); },
  uniformMatrix3x4fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm3x4', h, glU8(new Float32Array(glNums(v) || []))); },
  uniformMatrix4x2fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm4x2', h, glU8(new Float32Array(glNums(v) || []))); },
  uniformMatrix4x3fv(l, tr, v) { if (tr) { glPutErr(this, GL_ERR.INV_VALUE); return; } const h = this._uloc(l); if (h >= 0) N.wUniformUB(this._id, 'm4x3', h, glU8(new Float32Array(glNums(v) || []))); },
  getUniformBlockIndex(p, name) { glBrand(p, WebGLProgram); return N.wNamed(this._id, 'block', p._h, [String(name)], 0)[0] ?? 0xFFFFFFFF; },
  uniformBlockBinding(p, index, binding) { glBrand(p, WebGLProgram); N.wCall(this._id, 'uniformBlockBinding', [p._h, index >>> 0, binding >>> 0]); },
  getActiveUniformBlockName(p, index) { glBrand(p, WebGLProgram); return N.wNameOf(this._id, 'block', p._h, index >>> 0)[0] ?? null; },
  getActiveUniformBlockParameter(p, index, pname) {
    glBrand(p, WebGLProgram); const v = N.wCall(this._id, 'getActiveUniformBlockParameter', [p._h, index >>> 0, pname >>> 0]);
    return pname === GL2C.UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES ? new Uint32Array(v) : pname === GL2C.UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER || pname === GL2C.UNIFORM_BLOCK_REFERENCED_BY_FRAGMENT_SHADER ? !!v[0] : v[0] ?? null;
  },
  getUniformIndices(p, names) { glBrand(p, WebGLProgram); return N.wNamed(this._id, 'indices', p._h, Array.from(names, String), 0); },
  getActiveUniforms(p, indices, pname) { glBrand(p, WebGLProgram); const v = N.wCall(this._id, 'getActiveUniforms', [p._h, pname >>> 0, ...Array.from(indices, i => i >>> 0)]); return pname === GL2C.UNIFORM_IS_ROW_MAJOR ? v.map(Boolean) : v; },
  getFragDataLocation(p, name) { glBrand(p, WebGLProgram); return N.wNamed(this._id, 'output', p._h, [String(name)], 0)[0] ?? -1; },
  clearBufferfv(buffer, i, v, from = 0) { glClearBuf(this, 'clearBufferfv', buffer, i, v, from); },
  clearBufferiv(buffer, i, v, from = 0) { glClearBuf(this, 'clearBufferiv', buffer, i, v, from); },
  clearBufferuiv(buffer, i, v, from = 0) { glClearBuf(this, 'clearBufferuiv', buffer, i, v, from); },
  clearBufferfi(buffer, i, depth, stencil) { N.wCall(this._id, 'clearBufferfi', [buffer >>> 0, glInt(i), +depth, glInt(stencil)]); this._dirty(); },
  copyBufferSubData(read, write, from, to, size) { if (from < 0 || to < 0 || size < 0) { glPutErr(this, GL_ERR.INV_VALUE); return; } N.wCall(this._id, 'copyBufferSubData', [read >>> 0, write >>> 0, glInt(from), glInt(to), glInt(size)]); },
  invalidateFramebuffer(target, l) { N.wCall(this._id, 'invalidateFramebuffer', [target >>> 0, ...Array.from(l, x => x >>> 0)]); },
  invalidateSubFramebuffer(target, l, x, y, w, h) { N.wCall(this._id, 'invalidateSubFramebuffer', [target >>> 0, glInt(x), glInt(y), glInt(w), glInt(h), ...Array.from(l, x => x >>> 0)]); },
  getInternalformatParameter(target, format, pname) { if (pname !== GL2C.SAMPLES) { glPutErr(this, GL_ERR.INV_ENUM); return null; } return new Int32Array(N.wCall(this._id, 'getInternalformatSamples', [target >>> 0, format >>> 0])); },
  vertexAttribI4i(i, x, y, z, w) { N.wCall(this._id, 'vertexAttribI4i', [i >>> 0, x | 0, y | 0, z | 0, w | 0]); },
  vertexAttribI4ui(i, x, y, z, w) { N.wCall(this._id, 'vertexAttribI4ui', [i >>> 0, x >>> 0, y >>> 0, z >>> 0, w >>> 0]); },
  vertexAttribI4iv(i, v) { const l = glNums(v); if (!l || l.length < 4) { glPutErr(this, GL_ERR.INV_VALUE); return; } this.vertexAttribI4i(i, ...l); },
  vertexAttribI4uiv(i, v) { const l = glNums(v); if (!l || l.length < 4) { glPutErr(this, GL_ERR.INV_VALUE); return; } this.vertexAttribI4ui(i, ...l); },
  compressedTexImage3D(target, level, internalformat, w, h, depth, border, data, from = 0, n = 0) {
    const u8 = glU8(data); if (!u8) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wCompressedTex3D(this._id, [target >>> 0, glInt(level), internalformat >>> 0, glInt(w), glInt(h), glInt(depth), glInt(border)], glCut(data, u8, from, n));
  },
  compressedTexSubImage3D(target, level, x, y, z, w, h, depth, format, data, from = 0, n = 0) {
    const u8 = glU8(data); if (!u8) { glPutErr(this, GL_ERR.INV_VALUE); return; }
    N.wCompressedTex3D(this._id, [target >>> 0, glInt(level), glInt(x), glInt(y), glInt(z), glInt(w), glInt(h), glInt(depth), format >>> 0], glCut(data, u8, from, n));
  },
  // Settings for reading textures, apart from the textures.
  createSampler() { const h = N.wGen(this._id, 5); return h ? glWrapOfType(WebGLSampler, this, h) : null; },
  deleteSampler(s) { if (this._gone(s, WebGLSampler)) N.wCall(this._id, 'deleteSampler', [s._h]); },
  isSampler(s) { return glObjOk(s, WebGLSampler, this); },
  bindSampler(unit, s) { if (this._mine(s, WebGLSampler)) { this._smp[unit >>> 0] = s || null; N.wCall(this._id, 'bindSampler', [unit >>> 0, s ? s._h : 0]); } },
  samplerParameteri(s, pname, v) { if (s && this._mine(s, WebGLSampler)) N.wCall(this._id, 'samplerParameteri', [s._h, pname >>> 0, glInt(v)]); },
  samplerParameterf(s, pname, v) { if (s && this._mine(s, WebGLSampler)) N.wCall(this._id, 'samplerParameterf', [s._h, pname >>> 0, +v]); },
  getSamplerParameter(s, pname) { return s && this._mine(s, WebGLSampler) ? N.wCall(this._id, 'getSamplerParameter', [s._h, pname >>> 0])[0] ?? null : null; },
  createQuery() { const h = N.wGen(this._id, 6); return h ? glWrapOfType(WebGLQuery, this, h) : null; },
  deleteQuery(q) { if (this._gone(q, WebGLQuery)) { for (const [t, x] of this._qs) if (x === q) this.endQuery(t); N.wCall(this._id, 'deleteQuery', [q._h]); } },
  isQuery(q) { return glObjOk(q, WebGLQuery, this) && !!q._used; },
  beginQuery(target, q) {
    glBrand(q, WebGLQuery); if (!this._mine(q, WebGLQuery)) return;
    if (this._qs.has(target) || q._used && q._used !== target) { glPutErr(this, GL_ERR.INV_OP); return; }
    hide(q, '_used', target); this._qs.set(target, q); N.wCall(this._id, 'beginQuery', [target >>> 0, q._h]);
  },
  endQuery(target) { const q = this._qs.get(target); if (!q) { glPutErr(this, GL_ERR.INV_OP); return; } this._qs.delete(target); this._later(q); N.wCall(this._id, 'endQuery', [target >>> 0]); },
  getQuery(target, pname) { return pname === GL2C.CURRENT_QUERY ? this._qs.get(target) || null : null; },
  getQueryParameter(q, pname) {
    glBrand(q, WebGLQuery); if (!this._mine(q, WebGLQuery)) return null;
    if (!q._used || this._qs.get(q._used) === q) { glPutErr(this, GL_ERR.INV_OP); return null; }
    // Never within the script that has asked: pages may not wait in a circle.
    const ready = !q._soon && !!N.wCall(this._id, 'getQueryParameter', [q._h, GL2C.QUERY_RESULT_AVAILABLE])[0];
    if (pname === GL2C.QUERY_RESULT_AVAILABLE) return ready; if (pname !== GL2C.QUERY_RESULT) { glPutErr(this, GL_ERR.INV_ENUM); return null; }
    return N.wCall(this._id, 'getQueryParameter', [q._h, GL2C.QUERY_RESULT])[0];
  },
  fenceSync(condition, flags) {
    if (condition !== GL2C.SYNC_GPU_COMMANDS_COMPLETE) { glPutErr(this, GL_ERR.INV_ENUM); return null; } if (flags !== 0) { glPutErr(this, GL_ERR.INV_VALUE); return null; }
    const h = N.wFence(this._id); return h ? glWrapOfType(WebGLSync, this, h, s => this._later(s)) : null;
  },
  deleteSync(s) { if (this._gone(s, WebGLSync)) N.wFenceEnd(this._id, s._h); },
  isSync(s) { return glObjOk(s, WebGLSync, this); },
  clientWaitSync(s, flags, timeout) { glBrand(s, WebGLSync); if (!this._mine(s, WebGLSync)) return GL2C.WAIT_FAILED; if (timeout < 0 || timeout > 1e6) { glPutErr(this, GL_ERR.INV_OP); return GL2C.WAIT_FAILED; } return s._soon ? (N.wCall(this._id, 'flush', []), GL2C.TIMEOUT_EXPIRED) : N.wFenceWait(this._id, s._h, flags >>> 0, +timeout); },
  waitSync(s) { glBrand(s, WebGLSync); this._mine(s, WebGLSync); },
  getSyncParameter(s, pname) {
    glBrand(s, WebGLSync); if (!this._mine(s, WebGLSync)) return null;
    switch (pname) {
      case GL2C.OBJECT_TYPE: return GL2C.SYNC_FENCE; case GL2C.SYNC_CONDITION: return GL2C.SYNC_GPU_COMMANDS_COMPLETE; case GL2C.SYNC_FLAGS: return 0;
      case GL2C.SYNC_STATUS: return !s._soon && [GL2C.ALREADY_SIGNALED, GL2C.CONDITION_SATISFIED].includes(N.wFenceWait(this._id, s._h, 0, 0)) ? GL2C.SIGNALED : GL2C.UNSIGNALED;
    }
    glPutErr(this, GL_ERR.INV_ENUM); return null;
  },
  createTransformFeedback() { const h = N.wGen(this._id, 7); return h ? glWrapOfType(WebGLTransformFeedback, this, h) : null; },
  deleteTransformFeedback(t) { if (this._gone(t, WebGLTransformFeedback)) { if (this._tf === t) this._tf = null; N.wCall(this._id, 'deleteTransformFeedback', [t._h]); } },
  isTransformFeedback(t) { return glObjOk(t, WebGLTransformFeedback, this); },
  bindTransformFeedback(target, t) { if (this._mine(t, WebGLTransformFeedback)) { this._tf = t || null; N.wCall(this._id, 'bindTransformFeedback', [t ? t._h : 0]); } },
  beginTransformFeedback(mode) { N.wCall(this._id, 'beginTransformFeedback', [mode >>> 0]); }, endTransformFeedback() { N.wCall(this._id, 'endTransformFeedback', []); },
  pauseTransformFeedback() { N.wCall(this._id, 'pauseTransformFeedback', []); }, resumeTransformFeedback() { N.wCall(this._id, 'resumeTransformFeedback', []); },
  transformFeedbackVaryings(p, names, mode) { glBrand(p, WebGLProgram); N.wNamed(this._id, 'varyings', p._h, Array.from(names, String), mode >>> 0); },
  getTransformFeedbackVarying(p, i) { glBrand(p, WebGLProgram); const [name, size, type] = N.wNameOf(this._id, 'varying', p._h, i >>> 0); return name === undefined ? null : hide(Object.create(WebGLActiveInfo.prototype), '_a', { name, size: +size, type: +type }); },
  getIndexedParameter(target, i) {
    const b = this._ranges.get(target === GL2C.UNIFORM_BUFFER_BINDING || target === GL2C.UNIFORM_BUFFER_START || target === GL2C.UNIFORM_BUFFER_SIZE ? 'u' + i : 't' + i);
    switch (target) {
      case GL2C.UNIFORM_BUFFER_BINDING: case GL2C.TRANSFORM_FEEDBACK_BUFFER_BINDING: return b ? b[0] : null;
      case GL2C.UNIFORM_BUFFER_START: case GL2C.TRANSFORM_FEEDBACK_BUFFER_START: return b ? b[1] : 0; case GL2C.UNIFORM_BUFFER_SIZE: case GL2C.TRANSFORM_FEEDBACK_BUFFER_SIZE: return b ? b[2] : 0;
    }
    glPutErr(this, GL_ERR.INV_ENUM); return null;
  },
  // Whether an object may be used here (none is fine), and whether it can be deleted now.
  _mine(o, C) { if (o == null) return true; glBrand(o, C); if (glObjOk(o, C, this)) return true; glPutErr(this, GL_ERR.INV_OP); return false; },
  _gone(o, C) { if (o == null) return false; glBrand(o, C); if (!glObjOk(o, C, this)) return false; o._del = true; return true; },
  _later(o) { hide(o, '_soon', true); setTimeout(() => { o._soon = false; }, 0); },
};
def(WebGL2RenderingContext.prototype, gl2Methods);
// Non-enumerable like all other prototype methods.
for (const k of Object.keys(gl2Methods)) Object.defineProperty(WebGL2RenderingContext.prototype, k, { value: WebGL2RenderingContext.prototype[k], writable: true, configurable: true, enumerable: false });

const baseGetParam2 = WebGL2RenderingContext.prototype.getParameter;
Object.defineProperty(WebGL2RenderingContext.prototype, 'getParameter', {
  value: function (pname) {
    const p = pname >>> 0;
    if (p === GLC.VERSION) return 'WebGL 2.0 (' + N.wStr(this._id, GLC.VERSION) + ')';
    if (p === GLC.SHADING_LANGUAGE_VERSION) return 'WebGL GLSL ES 3.00 (' + N.wStr(this._id, 0x8B8C) + ')';
    if (p === GL2C.VERTEX_ARRAY_BINDING) return this._vao || null;
    if (p === GL2C.READ_FRAMEBUFFER_BINDING) return this._rfb || null; if (p === GL2C.SAMPLER_BINDING) return this._smp[this._at] || null; if (p === GL2C.TRANSFORM_FEEDBACK_BINDING) return this._tf || null;
    if (p === GL2C.MAX_CLIENT_WAIT_TIMEOUT_WEBGL) return 1e6; if (p === GL2C.MAX_SERVER_WAIT_TIMEOUT) return 0;
    { const t = { [GL2C.COPY_READ_BUFFER_BINDING]: 0x8F36, [GL2C.COPY_WRITE_BUFFER_BINDING]: 0x8F37, [GL2C.PIXEL_PACK_BUFFER_BINDING]: 0x88EB, [GL2C.PIXEL_UNPACK_BUFFER_BINDING]: 0x88EC, [GL2C.TRANSFORM_FEEDBACK_BUFFER_BINDING]: 0x8C8E }[p]; if (t) return this._bnd[t] || null; }
    if (p === GL2C.UNIFORM_BUFFER_BINDING) return this._bnd[GL2C.UNIFORM_BUFFER] || null;
    if (p === GL2C.TEXTURE_BINDING_3D) return this._t3d[this._at] || null;
    if (p === GL2C.TEXTURE_BINDING_2D_ARRAY) return this._t3d[this._at] || null;
    if (this._paramSet.has(p)) {
      // WebGL2 integer vector params (MAX_*_DIMS etc.)
      if ([GL2C.MAX_VIEWPORT_DIMS, GL2C.MAX_VIEWPORT_DIMS].includes(p)) return new Int32Array(N.wParam(this._id, p));
    }
    return baseGetParam2.call(this, pname);
  }, writable: true, configurable: true, enumerable: false,
});

function createWebGL2Context(el, id, attrsIn, w, h) {
  const gl = createWebGLContext(el, id, attrsIn, w, h);
  Object.setPrototypeOf(gl, WebGL2RenderingContext.prototype);
  gl._is2 = true;
  hide(gl, '_rfb', null); hide(gl, '_ebo0', null); hide(gl, '_ranges', new Map()); hide(gl, '_qs', new Map()); hide(gl, '_smp', []); hide(gl, '_tf', null);
  // Much of what WebGL 1 has as an extension is part of this one.
  const glExts = N.wExtensions(id), has = l => l.some(s => glExts.includes('GL_' + s)), list = gl._extList.filter(k => /^(WEBGL_|EXT_texture_filter|OES_texture_float_linear)/.test(k));
  for (const [k, ...l] of [['EXT_color_buffer_float', 'EXT_color_buffer_float'], ['EXT_color_buffer_half_float', 'EXT_color_buffer_half_float', 'EXT_color_buffer_float'], ['EXT_float_blend', 'EXT_float_blend'], ['WEBGL_compressed_texture_s3tc', 'EXT_texture_compression_s3tc', 'ANGLE_texture_compression_dxt5'], ['WEBGL_compressed_texture_s3tc_srgb', 'EXT_texture_compression_s3tc_srgb'], ['EXT_texture_compression_bptc', 'EXT_texture_compression_bptc'], ['EXT_texture_compression_rgtc', 'EXT_texture_compression_rgtc'], ['WEBGL_compressed_texture_astc', 'KHR_texture_compression_astc_ldr']]) if (has(l)) list.push(k);
  gl._extList = list; gl._extNamesLower = new Set(list.map(s => s.toLowerCase()));
  // Allow WebGL2 getParameter pnames from the Khronos WebGL2 parameter set.
  for (const k of ['MAX_3D_TEXTURE_SIZE', 'MAX_ARRAY_TEXTURE_LAYERS', 'MAX_DRAW_BUFFERS', 'MAX_COLOR_ATTACHMENTS', 'MAX_SAMPLES', 'MAX_ELEMENT_INDEX', 'MAX_SERVER_WAIT_TIMEOUT', 'MAX_TEXTURE_MAX_ANISOTROPY_EXT', 'MAX_UNIFORM_BLOCK_SIZE', 'MAX_UNIFORM_BLOCK_SIZE', 'MAX_VERTEX_UNIFORM_BLOCKS', 'MAX_FRAGMENT_UNIFORM_BLOCKS', 'MAX_COMBINED_UNIFORM_BLOCKS', 'MAX_UNIFORM_BUFFER_BINDINGS', 'UNIFORM_BUFFER_BINDING', 'VERTEX_ARRAY_BINDING', 'TEXTURE_BINDING_3D', 'TEXTURE_BINDING_2D_ARRAY']) {
    if (GL2C[k] !== undefined) gl._paramSet.add(GL2C[k]);
  }
  for (const k in GL2C) if (/^(MAX_|MIN_PROGRAM|UNPACK_|PACK_A|DRAW_BUFFER\d|READ_BUFFER$|UNIFORM_BUFFER_OFFSET_ALIGNMENT$)/.test(k)) gl._paramSet.add(GL2C[k]);
  return gl;
}

def(G, { WebGL2RenderingContext, WebGLVertexArrayObject, WebGLSampler, WebGLQuery, WebGLSync, WebGLTransformFeedback });
