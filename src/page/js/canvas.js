// Canvas 2D: thin wrappers; the pixels live on the native side.
const cvErr = (n, m) => { throw new DOMException(m, n); }, cvNums = a => { const v = a.map(Number); if (!v.every(isFinite)) throw new TypeError('The provided double value is non-finite.'); return v; };
const cvMat = m => m && [m.a ?? m.m11 ?? 1, m.b ?? m.m12 ?? 0, m.c ?? m.m21 ?? 0, m.d ?? m.m22 ?? 1, m.e ?? m.m41 ?? 0, m.f ?? m.m42 ?? 0].map(Number);
class CanvasGradient { constructor(k, a) { hide(this, '_g', { k, a, s: [] }); } addColorStop(o, c) { if (!(o >= 0 && o <= 1)) cvErr('IndexSizeError', 'The offset is out of range.'); if (N.color(String(c)) === null) cvErr('SyntaxError', `The value provided ('${c}') could not be parsed as a color.`); this._g.s.push([+o, String(c)]); } }
class CanvasPattern { constructor(s, r) { hide(this, '_p', { s, r, m: [] }); } setTransform(m) { this._p.m = cvMat(m) || []; } }
class ImageData {
  constructor(a, b, c) {
    if (a instanceof Uint8ClampedArray) {
      const n = a.length / 4, w = b >>> 0, h = c === undefined ? n / w : c >>> 0;
      if (!n || n % 1) cvErr('InvalidStateError', 'The input data length is not a multiple of 4.');
      if (!w || h % 1 || w * h !== n) cvErr('IndexSizeError', 'The input data length does not fit the size.');
      this.width = w; this.height = h; this._data = a;
    } else {
      this.width = a >>> 0; this.height = b >>> 0;
      if (!this.width || !this.height) cvErr('IndexSizeError', 'The source width or height is zero.');
      this._data = new Uint8ClampedArray(this.width * this.height * 4);
    }
    // Loops ask for it again and again.
    Object.defineProperty(this, 'data', { value: this._data, enumerable: true, configurable: true });
    this.colorSpace = 'srgb';
  }
}
kept(ImageData, 'width height data colorSpace');
class TextMetrics {
  constructor(m, s, t) { hide(this, '_m', [m, s, t]); }
  // Where the ink is takes longer to find out than the width, and few want to know it.
  get _b() { const m = this._m; return m[3] || (m[3] = N.cvInk(...m[1], m[2])); }
  get _l() { const [m, s] = this._m; return cvLeft(s[4], s[5]) * m[0]; } get _d() { return this._m[0][3]; }
  get width() { return this._m[0][0]; }
  get actualBoundingBoxLeft() { return this._l - this._b[0]; } get actualBoundingBoxRight() { return this._b[2] - this._l; }
  get actualBoundingBoxAscent() { return -this._b[1] - this._d; } get actualBoundingBoxDescent() { return this._b[3] + this._d; }
  get fontBoundingBoxAscent() { return this._m[0][1] - this._d; } get fontBoundingBoxDescent() { return this._m[0][2] + this._d; }
  get emHeightAscent() { return this._m[0][4] - this._d; } get emHeightDescent() { return this._m[0][5] + this._d; }
  get hangingBaseline() { return this._m[0][1] * 0.8 - this._d; } get alphabeticBaseline() { return 0 - this._d; } get ideographicBaseline() { return -this._m[0][2] - this._d; }
}
const cvLeft = (a, d) => a === 'center' ? 0.5 : a === 'right' || a === (d === 'rtl' ? 'start' : 'end') ? 1 : 0;
class Path2D {
  constructor(p) { hide(this, '_o', p instanceof Path2D ? [...p._o] : []); if (p !== undefined && !(p instanceof Path2D)) this._o.push(['svg', String(p)]); }
  addPath(p, m) { if (m) this._o.push(['add', [...p._o], cvMat(m)]); else this._o.push(...p._o); }
}
// The corners of roundRect: one to four, each a number or a point.
function cvRadii(r) {
  const l = r === undefined ? [0] : typeof r === 'object' && r && r[Symbol.iterator] ? [...r] : [r];
  if (!l.length || l.length > 4) throw new RangeError(`${l.length} radii provided. Between one and four radii are necessary.`);
  const v = l.map(r => typeof r === 'object' && r ? [+(r.x ?? 0), +(r.y ?? 0)] : [+r, +r]);
  if (v.some(r => r[0] < 0 || r[1] < 0)) throw new RangeError('Radius value is negative.');
  return [v[0], v[1] || v[0], v[2] || v[0], v[3] || v[1] || v[0]].flat();
}
const cvNeed = { moveTo: 2, lineTo: 2, quadraticCurveTo: 4, bezierCurveTo: 6, rect: 4, arc: 5, ellipse: 7, arcTo: 5, roundRect: 4, scale: 2, rotate: 1, translate: 2, transform: 6 };
const cvRound = { arc: [2, 2], ellipse: [2, 3], arcTo: [4, 4] };
const cvArgs = k => {
  const need = cvNeed[k] || 0, r = cvRound[k];
  return a => {
    if (a.length < need) throw new TypeError(`${need} arguments required, but only ${a.length} present.`);
    if (k === 'roundRect') a = [...a.slice(0, 4), ...cvRadii(a[4])];
    a = a.map(Number);
    if (r && (a[r[0]] < 0 || a[r[1]] < 0)) cvErr('IndexSizeError', 'The radius provided is negative.');
    return a;
  };
};
const cvHas = (a, n) => { if (a.length < n) throw new TypeError(`${n} arguments required, but only ${a.length} present.`); };
const cvOps = { beginPath: 0, moveTo: 1, lineTo: 2, quadraticCurveTo: 3, bezierCurveTo: 4, closePath: 5, rect: 6, arc: 7, ellipse: 8, arcTo: 9, roundRect: 10, fillRect: 20, strokeRect: 21, clearRect: 22, scale: 30, rotate: 31, translate: 32, transform: 33, setTransform: 34 };
const cvProps = { fillStyle: '#000000', strokeStyle: '#000000', lineWidth: 1, lineCap: 'butt', lineJoin: 'miter', miterLimit: 10, lineDashOffset: 0, globalAlpha: 1, globalCompositeOperation: 'source-over', font: '10px sans-serif', textAlign: 'start', textBaseline: 'alphabetic', shadowColor: 'rgba(0, 0, 0, 0)', shadowBlur: 0, shadowOffsetX: 0, shadowOffsetY: 0, filter: 'none', imageSmoothingEnabled: true, direction: 'inherit', letterSpacing: '0px', imageSmoothingQuality: 'low', wordSpacing: '0px', fontKerning: 'auto', textRendering: 'auto', fontStretch: 'normal', fontVariantCaps: 'normal' };
// What a property accepts: a test for numbers, and what becomes of a text.
const cvOne = l => { l = l.split(' '); return v => l.includes(v) ? v : null; }, cvColor = v => N.color(v), cvLength = v => /^[-+]?(\d+\.?\d*|\.\d+)[a-z]+$/i.test(v) ? v : null, cvFonts = new Map();
const cvOk = {
  lineWidth: v => v > 0, miterLimit: v => v > 0, globalAlpha: v => v >= 0 && v <= 1, shadowBlur: v => v >= 0, fillStyle: cvColor, strokeStyle: cvColor, shadowColor: cvColor, letterSpacing: cvLength, wordSpacing: cvLength,
  lineCap: cvOne('butt round square'), lineJoin: cvOne('miter round bevel'), textAlign: cvOne('start end left right center'), textBaseline: cvOne('top hanging middle alphabetic ideographic bottom'), direction: cvOne('ltr rtl inherit'), imageSmoothingQuality: cvOne('low medium high'),
  fontKerning: cvOne('auto normal none'), textRendering: cvOne('auto optimizeSpeed optimizeLegibility geometricPrecision'),
  globalCompositeOperation: cvOne('source-over source-in source-out source-atop destination-over destination-in destination-out destination-atop lighter copy xor multiply screen overlay darken lighten color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity'),
  filter: v => v === 'none' || N.cvFilter(v) ? v : null,
  font: v => { let f = cvFonts.get(v); if (f === undefined) { f = N.cvFont(v); if (cvFonts.size > 200) cvFonts.clear(); cvFonts.set(v, f); } return f; },
};
class CanvasRenderingContext2D {
  constructor(el, at) { if (!(el instanceof HTMLCanvasElement)) throw new TypeError('Illegal constructor'); hide(this, '_e', el); hide(this, '_at', at); hide(this, '_s', { ...cvProps, dash: [] }); hide(this, '_k', []); }
  isContextLost() { return false; }
  get canvas() { return this._e; } get _i() { return this._e[I]; }
  _reset() { this._s = { ...cvProps, dash: [] }; this._k = []; }
  save() { this._k.push({ ...this._s }); N.cvOp(this._i, 40, []); }
  restore() { if (this._k.length) { this._s = this._k.pop(); N.cvOp(this._i, 41, []); } }
  reset() { this._e._sz(); }
  resetTransform() { N.cvOp(this._i, 34, [1, 0, 0, 1, 0, 0]); }
  getTransform() { return new DOMMatrix(N.cvOp(this._i, 35, [])); }
  setLineDash(l) { l = Array.from(l, Number); if (l.every(v => v >= 0 && isFinite(v))) this._s.dash = l.length % 2 ? [...l, ...l] : [...l]; } getLineDash() { return [...this._s.dash]; }
  _play(o) { const i = this._i; for (const [k, ...a] of o) if (k === 'svg') N.cvSvg(i, a[0]); else if (k === 'add') { N.cvOp(i, 40, []); N.cvOp(i, 33, a[1]); this._play(a[0]); N.cvOp(i, 41, []); } else N.cvOp(i, cvOps[k], a); }
  // Lets the path of an object take the place of the own one for a moment.
  _with(p, f) { if (!(p instanceof Path2D)) return f(); const i = this._i; N.cvOp(i, 44, []); this._play(p._o); const r = f(); N.cvOp(i, 45, []); return r; }
  _paint(v) { return v instanceof CanvasGradient ? [v._g.k, v._g.a, v._g.s.map(s => s[0]), v._g.s.map(s => s[1]), 0] : v instanceof CanvasPattern ? [3, v._p.m, [], [v._p.r], v._p.s[I]] : [0, [], [], [v], 0]; }
  _st() { const s = this._s, r = [[s.lineWidth, s.miterLimit, s.lineDashOffset, s.globalAlpha, s.shadowBlur, s.shadowOffsetX, s.shadowOffsetY, s.imageSmoothingEnabled ? 1 : 0, ...s.dash], [s.lineCap, s.lineJoin, s.globalCompositeOperation, s.shadowColor, s.font, s.textAlign, s.textBaseline]]; if (s.filter !== 'none' || s.letterSpacing !== '0px' || s.wordSpacing !== '0px' || s.direction !== 'inherit') r[1].push(s.filter, s.letterSpacing, s.wordSpacing, s.direction); return r; }
  _draw(k, a, t, v) { const [n, q] = this._st(); N.cvDraw(this._i, k, a, t, n, q, ...this._paint(v)); }
  fill(p, r) { const own = p instanceof Path2D, d = () => this._draw(0, [cvRule(own ? r : p)], '', this._s.fillStyle); own ? this._with(p, d) : d(); }
  stroke(p) { const d = () => this._draw(1, [], '', this._s.strokeStyle); p ? this._with(p, d) : d(); }
  clip(p, r) { const own = p instanceof Path2D; this._with(p, () => N.cvOp(this._i, 42, [cvRule(own ? r : p)])); }
  fillRect(...a) { cvHas(a, 4); this._draw(2, [+a[0], +a[1], +a[2], +a[3]], '', this._s.fillStyle); }
  strokeRect(...a) { cvHas(a, 4); this._draw(3, [+a[0], +a[1], +a[2], +a[3]], '', this._s.strokeStyle); }
  clearRect(...a) { cvHas(a, 4); N.cvOp(this._i, 22, [+a[0], +a[1], +a[2], +a[3]]); }
  _text(k, a, v) { cvHas(a, 3); if (a[3] !== undefined && !(a[3] > 0)) return; this._draw(k, [+a[1], +a[2], a[3] === undefined ? 0 : +a[3]], String(a[0]), v); }
  fillText(...a) { this._text(4, a, this._s.fillStyle); } strokeText(...a) { this._text(5, a, this._s.strokeStyle); }
  measureText(...a) { cvHas(a, 1); const s = this._s, t = String(a[0]), q = [s.font, s.letterSpacing, s.wordSpacing, s.textBaseline, s.textAlign, s.direction]; return new TextMetrics(N.cvMeasure(...q.slice(0, 4), t), q, t); }
  drawImage(s, ...a) {
    if (![2, 4, 8].includes(a.length)) throw new TypeError('Valid arities are: [3, 5, 9].');
    s = cvSource(s); if (!s) return;
    const [n, q] = this._st(); N.cvImage(this._i, s[I], a.map(Number), n, q);
  }
  createLinearGradient(...a) { cvHas(a, 4); return new CanvasGradient(1, cvNums(a)); } createRadialGradient(...a) { cvHas(a, 6); a = cvNums(a); if (a[2] < 0 || a[5] < 0) cvErr('IndexSizeError', 'The radius is less than 0.'); return new CanvasGradient(2, a); } createConicGradient(...a) { cvHas(a, 3); return new CanvasGradient(4, cvNums(a)); }
  createPattern(s, r) {
    r = r === null || r === '' ? 'repeat' : String(r); if (!/^(repeat|repeat-x|repeat-y|no-repeat)$/.test(r)) cvErr('SyntaxError', `The provided type ('${r}') is not one of 'repeat', 'no-repeat', 'repeat-x', or 'repeat-y'.`);
    s = cvSource(s); if (!s) return null;
    // What is drawn on it later does not count.
    if (s instanceof HTMLCanvasElement) { const c = document.createElement('canvas'); c.width = s.width; c.height = s.height; c.getContext('2d').drawImage(s, 0, 0); s = c; }
    return new CanvasPattern(s, r);
  }
  createImageData(w, h) { return typeof w === 'object' ? new ImageData(w.width, w.height) : new ImageData(Math.abs(w | 0), Math.abs(h | 0)); }
  getImageData(...a) {
    cvHas(a, 4); let [x, y, w, h] = cvNums(a.slice(0, 4)).map(v => v | 0); if (!w || !h) cvErr('IndexSizeError', 'The source width or height is 0.');
    if (w < 0) { x += w; w = -w; } if (h < 0) { y += h; h = -h; } if (w * h > 1 << 26) throw new RangeError('Out of memory at ImageData creation');
    const b = N.cvGet(this._i, x, y, w, h); if (!b) cvErr('SecurityError', 'The canvas has been tainted by cross-origin data.'); return new ImageData(new Uint8ClampedArray(b), w, h);
  }
  putImageData(d, x, y, l = 0, t = 0, w = d.width, h = d.height) {
    [x, y, l, t, w, h] = [x, y, l, t, w, h].map(v => v | 0); if (w < 0) { l += w; w = -w; } if (h < 0) { t += h; h = -h; }
    N.cvPut(this._i, copyBuf(d.data), d.width, [x, y, l, t, l + w, t + h]);
  }
  isPointInPath(p, x, y, r) { if (!(p instanceof Path2D)) [x, y, r] = [p, x, y]; return this._with(p, () => N.cvOp(this._i, 43, [+x, +y, cvRule(r)])[0] === 1); }
  isPointInStroke(p, x, y) { if (!(p instanceof Path2D)) [x, y] = [p, x]; const s = this._s; return this._with(p, () => N.cvOp(this._i, 46, [+x, +y, s.lineWidth, s.miterLimit, s.lineDashOffset, ['butt', 'round', 'square'].indexOf(s.lineCap), ['miter', 'round', 'bevel'].indexOf(s.lineJoin), ...s.dash])[0] === 1); }
  getContextAttributes() { return { alpha: this._at.alpha, colorSpace: 'srgb', desynchronized: false, willReadFrequently: this._at.often }; } drawFocusIfNeeded() { }
}
const cvRule = r => { if (r !== undefined && r !== 'nonzero' && r !== 'evenodd') throw new TypeError(`The provided value '${r}' is not a valid enum value of type CanvasFillRule.`); return r === 'evenodd' ? 1 : 0; };
// What there is of a WebGL canvas that has been shown and emptied: a canvas of its size with nothing in it.
const cvNothing = s => { const c = document.createElement('canvas'); c.width = s.width; c.height = s.height; const x = c.getContext('2d'); if (!s._cx._attrs.alpha) x.fillRect(0, 0, c.width, c.height); return c; };
// The element with the pixels of something that can be drawn, or nothing if it is not there yet.
function cvSource(s) {
  if (s instanceof OffscreenCanvas || s instanceof ImageBitmap) s = s._c;
  if (s instanceof HTMLCanvasElement) { if (!s.width || !s.height) cvErr('InvalidStateError', 'The image argument is a canvas element with a width or height of 0.'); if (!s._cx) s.getContext('2d'); else if (s._cx._copy && !s._cx._copy()) return cvNothing(s); return s; }
  if (s instanceof HTMLVideoElement) return s;
  if (!(s instanceof HTMLImageElement)) throw new TypeError('The provided value is not of a supported type');
  const k = N.image(s[I]); if (k[0] === 0 && k[3]) cvErr('InvalidStateError', "The HTMLImageElement provided is in the 'broken' state."); return k[0] === 2 ? s : null;
}
for (const k in cvOps) {
  const args = cvArgs(k);
  if (cvOps[k] < 11) { if (k !== 'beginPath') hide(Path2D.prototype, k, { [k](...a) { this._o.push([k, ...args(a)]); } }[k]); hide(CanvasRenderingContext2D.prototype, k, { [k](...a) { N.cvOp(this._i, cvOps[k], args(a)); } }[k]); }
  else if (cvOps[k] >= 30) hide(CanvasRenderingContext2D.prototype, k, { [k](...a) { if (k === 'setTransform' && a.length < 6) { if (a.length > 1) throw new TypeError('6 arguments required.'); a = cvMat(a[0] || {}); } N.cvOp(this._i, cvOps[k], args(a)); } }[k]);
}
for (const k in cvProps) {
  const d = cvProps[k], ok = cvOk[k], paint = k.endsWith('Style');
  Object.defineProperty(CanvasRenderingContext2D.prototype, k, {
    get() { const v = this._s[k]; if (ok !== cvColor || typeof v !== 'string') return v; const m = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(v); return m ? '#' + m.slice(1).map(n => (+n).toString(16).padStart(2, '0')).join('') : v; },
    set(v) {
      if (typeof d === 'number') { v = +v; if (!isFinite(v) || ok && !ok(v)) return; }
      else if (typeof d === 'boolean') v = !!v;
      else if (!paint || !(v instanceof CanvasGradient || v instanceof CanvasPattern)) { v = String(v); if (ok && (v = ok(v)) === null) return; }
      this._s[k] = v;
    }, configurable: true, enumerable: true,
  });
}
const cvDim = (v, or) => { v >>>= 0; return v > 0x7fffffff ? or : v; };
const HTMLCanvasElement = html('HTMLCanvasElement', 'canvas', null, {
  get width() { const v = wholeIn(this.getAttribute('width')); return v >= 0 && v <= 0x7fffffff ? v : 300; }, set width(v) { this.setAttribute('width', cvDim(v, 300)); }, get height() { const v = wholeIn(this.getAttribute('height')); return v >= 0 && v <= 0x7fffffff ? v : 150; }, set height(v) { this.setAttribute('height', cvDim(v, 150)); },
  _sz() { if (this._cx && !this._br) { if (this._ctxKind && this._ctxKind !== '2d') { const as = [this.width, this.height].join(' '); if (as === this._cx._as) return; this._cx._as = as; [this._cx._dw, this._cx._dh] = N.wResize(this._cx._id, this.width, this.height, this._cx._attrs.alpha); } else { this._cx._reset(); N.cvSize(this[I], this.width, this.height, !this._cx._at.alpha); } } },
  getContext(t, o) {
    if (t === 'webgl' || t === 'experimental-webgl' || t === 'webgl2') {
      if (this._ctxKind && this._ctxKind !== (t === 'webgl2' ? 'webgl2' : 'webgl')) return null;
      if (this._ctxKind === (t === 'webgl2' ? 'webgl2' : 'webgl')) return this._cx;
      const p = o || {}, on = v => v === undefined || !!v, ai = { alpha: on(p.alpha), antialias: on(p.antialias), depth: on(p.depth), stencil: !!p.stencil, premultipliedAlpha: on(p.premultipliedAlpha), preserveDrawingBuffer: !!p.preserveDrawingBuffer, failIfMajorPerformanceCaveat: !!p.failIfMajorPerformanceCaveat, powerPreference: ['default', 'high-performance', 'low-power'].includes(p.powerPreference) ? p.powerPreference : 'default' };
      const w = this.width, h = this.height, is2 = t === 'webgl2';
      const id = N.wCreate(this[I], w, h, [ai.alpha ? 1 : 0, ai.depth ? 1 : 0, ai.stencil ? 1 : 0, ai.antialias ? 1 : 0, ai.premultipliedAlpha ? 1 : 0, ai.preserveDrawingBuffer ? 1 : 0], is2);
      if (!id) { deliver(this, new Event('webglcontextcreationerror')); return null; }
      hide(this, '_ctxKind', is2 ? 'webgl2' : 'webgl');
      hide(this, '_cx', is2 ? createWebGL2Context(this, id, ai, w, h) : createWebGLContext(this, id, ai, w, h));
      return this._cx;
    }
    if (t === 'bitmaprenderer') {
      if (this._ctxKind) return this._br || null;
      hide(this, '_ctxKind', t); hide(this, '_cx', new CanvasRenderingContext2D(this, { alpha: !(o && o.alpha === false) }));
      hide(this, '_br', hide(Object.create(ImageBitmapRenderingContext.prototype), '_of', this)); this._br._show(null); return this._br;
    }
    if (t !== '2d' || (this._ctxKind && this._ctxKind !== '2d')) return null;
    if (!this._cx) { hide(this, '_ctxKind', '2d'); hide(this, '_cx', new CanvasRenderingContext2D(this, { alpha: !(o && o.alpha === false), often: !!(o && o.willReadFrequently) })); this._sz(); } return this._cx;
  },
  toDataURL() { if (!this.width || !this.height) return 'data:,'; if (this._cx && this._cx._copy && !this._cx._copy()) return cvNothing(this).toDataURL(); const b = this._cx ? N.cvPng(this[I]) : N.blankPng(this.width, this.height); if (!b) throw new DOMException('Tainted canvases may not be exported.', 'SecurityError'); return 'data:image/png;base64,' + N.b64(b); }, toBlob(f) { const u = this.toDataURL(); setTimeout(() => f(u === 'data:,' ? null : new Blob([new Uint8Array(N.unb64(u.slice(22)))], { type: 'image/png' })), 0); }, captureStream() { throw new DOMException('Not supported', 'NotSupportedError'); }, transferControlToOffscreen() { throw new DOMException('Not supported', 'NotSupportedError'); },
});
class OffscreenCanvas extends EventTarget { constructor(w, h) { super(); const c = document.createElement('canvas'); c.width = w; c.height = h; hide(this, '_c', c); } get width() { return this._c.width; } set width(v) { this._c.width = v; } get height() { return this._c.height; } set height(v) { this._c.height = v; } getContext(t, o) { const x = this._c.getContext(t, o); if (x && x.canvas !== this) { hide(x, 'canvas', this); if (x instanceof CanvasRenderingContext2D) Object.setPrototypeOf(x, OffscreenCanvasRenderingContext2D.prototype); } return x; } transferToImageBitmap() { const c = this._c, b = new ImageBitmap(cvCopy(c, 0, 0, c.width, c.height, c.width, c.height)); if (c._br) c._br._show(null); c._sz(); return b; }  convertToBlob() { return new Promise(r => this._c.toBlob(r)); } }
class ImageBitmap { constructor(c) { if (!(c instanceof HTMLCanvasElement)) throw new TypeError('Illegal constructor'); hide(this, '_c', c); hide(this, '_own', null); } get width() { return this._c.width; } get height() { return this._c.height; } close() { emptied(this); } }
// Shows pictures that were made elsewhere, one after the other, in the size that they have.
class ImageBitmapRenderingContext {
  constructor() { throw new TypeError('Illegal constructor'); } get canvas() { return this._of; }
  _show(b) { const c = this._of, x = c._cx, w = b ? b.width : c.width, h = b ? b.height : c.height, as = w + ' ' + h; if (as === this._as) x.clearRect(0, 0, w, h); else { hide(this, '_as', as); N.cvSize(c[I], w, h, !x._at.alpha); } if (b) x.drawImage(b._c, 0, 0); }
  transferFromImageBitmap(bitmap) {
    if (!arguments.length || bitmap != null && !(bitmap instanceof ImageBitmap)) throw new TypeError("Failed to execute 'transferFromImageBitmap' on 'ImageBitmapRenderingContext': parameter 1 is not of type 'ImageBitmap'.");
    if (bitmap && !bitmap.width) cvErr('InvalidStateError', 'The input ImageBitmap has been detached');
    this._show(bitmap || null); if (bitmap) emptied(bitmap);
  }
}
const emptied = b => { b._own = null; b._c.width = b._c.height = 0; };
// The pixels of a canvas for another thread, or nothing if they are from another site; and a picture of them there.
const cvPixels = c => { const b = N.cvGet(cvSource(c)._cx._i, 0, 0, c.width, c.height); return b ? b instanceof ArrayBuffer ? b : copyBuf(b) : null; };
const bitmapOf = (d, w, h) => { const i = new ImageData(new Uint8ClampedArray(d), w, h), c = document.createElement('canvas'); c.width = w; c.height = h; c.getContext('2d').putImageData(i, 0, 0); return new ImageBitmap(c); };
// A part of something as a canvas of its own.
const cvCopy = (s, x, y, w, h, tw, th, flip) => { const c = document.createElement('canvas'); c.width = tw; c.height = th; const g = c.getContext('2d'); if (flip) g.setTransform(1, 0, 0, -1, 0, th); g.drawImage(s, x, y, w, h, 0, 0, tw, th); return c; };
async function createImageBitmap(s, ...a) {
  const o = a.length === 1 ? a[0] : a[4], [x, y, w, h] = a.length >= 4 ? a.map(v => v | 0) : [0, 0];
  if (w === 0 || h === 0) throw new RangeError('The crop rect width or height is 0.');
  // Colours that are not multiplied with their alpha are kept as they were, for WebGL. Only of whole pictures.
  const plain = o && o.premultiplyAlpha === 'none' && w === undefined && !o.resizeWidth && !o.resizeHeight, turn = !!o && o.imageOrientation === 'flipY'; let own = null;
  if (plain && s instanceof Blob) own = N.cvPlainOf(await s.arrayBuffer()); else if (plain && s instanceof ImageData) own = copyBuf(s.data);
  // Pages decode on the side. A worker is at the side already, and its document never loads pictures.
  if (s instanceof Blob && N.inWorker !== null) {
    const b = await s.arrayBuffer(), d = N.cvLook(b), c = document.createElement('canvas'); if (d) { c.width = d[0]; c.height = d[1]; c.getContext('2d'); }
    if (!d || !N.cvLoad(c[I], b)) cvErr('InvalidStateError', 'The source image could not be decoded.');
    s = c;
  } else if (s instanceof Blob) {
    const i = document.createElement('img'), u = URL.createObjectURL(s); i.src = u;
    try { await i.decode(); } catch { cvErr('InvalidStateError', 'The source image could not be decoded.'); } finally { URL.revokeObjectURL(u); }
    s = i;
  } else if (s instanceof ImageData) { const c = document.createElement('canvas'); c.width = s.width; c.height = s.height; c.getContext('2d').putImageData(s, 0, 0); s = c; }
  const e = cvSource(s); if (!e) cvErr('InvalidStateError', 'The image is not there yet.');
  if (plain && s instanceof ImageBitmap && s._own) own = s._own.slice(0);
  const cw = w ?? (e.videoWidth || e.naturalWidth || e.width), ch = h ?? (e.videoHeight || e.naturalHeight || e.height), rw = o && o.resizeWidth, rh = o && o.resizeHeight;
  if (plain && !own && e instanceof HTMLImageElement) own = N.cvPlain(e[I], cw, ch);
  const r = new ImageBitmap(cvCopy(e, x, y, cw, ch, rw || Math.round(rh ? cw * rh / ch : Math.abs(cw)), rh || Math.round(rw ? ch * rw / cw : Math.abs(ch)), turn));
  // One from another site gives nothing here, and WebGL refuses it later.
  if (plain && !own) { own = N.cvGet((turn ? cvCopy(e, x, y, cw, ch, cw, ch) : r._c)._cx._i, 0, 0, cw, ch); if (own && !(own instanceof ArrayBuffer)) own = copyBuf(own); }
  if (own && own.byteLength === cw * ch * 4) r._own = turn ? N.wTexels(new Uint8Array(own), [cw, ch, 0, 0, cw, ch, 0x1908, 0x1401, 1, 0]) : own;
  return r;
}
// A canvas that is not in a page draws just the same, but has a class of its own. It has nothing that could be focused.
class OffscreenCanvasRenderingContext2D { constructor(...of) { throw new TypeError('Illegal constructor'); } }
for (const k of [...Object.getOwnPropertyNames(CanvasRenderingContext2D.prototype), '_draw', '_i', '_paint', '_play', '_reset', '_st', '_text', '_with']) if (k !== 'constructor' && k !== 'drawFocusIfNeeded') Object.defineProperty(OffscreenCanvasRenderingContext2D.prototype, k, Object.getOwnPropertyDescriptor(CanvasRenderingContext2D.prototype, k));
for (const c of [CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D, CanvasGradient, CanvasPattern, ImageData, TextMetrics, Path2D, OffscreenCanvas, ImageBitmap, ImageBitmapRenderingContext]) Object.defineProperty(c.prototype, Symbol.toStringTag, { value: c.name, configurable: true });
def(G, { ImageBitmap, ImageBitmapRenderingContext, createImageBitmap, CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D, CanvasGradient, CanvasPattern, ImageData, TextMetrics, Path2D, OffscreenCanvas });
