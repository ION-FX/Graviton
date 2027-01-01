// Points and matrices of the Geometry Interfaces, and what SVG has of its own on top of them.
// A point is its four numbers in `_v`; a matrix is its sixteen in `_m`, column by column like in `matrix3d()`, and
// `_2` tells whether it is a flat one.
const num = (v, d) => v === undefined ? d : +v;
class DOMPointReadOnly {
  constructor(x, y, z, w) { hide(this, '_v', [num(x, 0), num(y, 0), num(z, 0), num(w, 1)]); }
  static fromPoint(p) { p = p ?? {}; return new this(p.x, p.y, p.z, p.w); }
  matrixTransform(m) { m = matrixOf(m)._m; const [x, y, z, w] = this._v, at = i => m[i] * x + m[i + 4] * y + m[i + 8] * z + m[i + 12] * w; return new DOMPoint(at(0), at(1), at(2), at(3)); }
  toJSON() { const [x, y, z, w] = this._v; return { x, y, z, w }; }
}
class DOMPoint extends DOMPointReadOnly { static fromPoint(p = undefined) { return Reflect.apply(super.fromPoint, this, [p]); } }
['x', 'y', 'z', 'w'].forEach((k, i) => { const get = Object.getOwnPropertyDescriptor({ get [k]() { return this._v[i]; } }, k).get; prop(DOMPointReadOnly.prototype, k, get); prop(DOMPoint.prototype, k, get, function (v) { this._v[i] = +v; anew(this); }); });
// Something that may be a part of a list of SVG has changed.
const anew = x => { const l = x._in; if (l) l._anew(x); };
class DOMQuad {
  constructor(...l) { hide(this, '_p', [0, 1, 2, 3].map(i => DOMPoint.fromPoint(l[i]))); }
  static fromRect(r) { const { x = 0, y = 0, width: w = 0, height: h = 0 } = r ?? {}; return new DOMQuad({ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h }); }
  static fromQuad(q) { q = q ?? {}; return new DOMQuad(q.p1, q.p2, q.p3, q.p4); }
  getBounds() { const of = k => this._p.map(p => p[k]), x = of('x'), y = of('y'), l = Math.min(...x), t = Math.min(...y); return new DOMRect(l, t, Math.max(...x) - l, Math.max(...y) - t); }
  toJSON() { const [p1, p2, p3, p4] = this._p; return { p1, p2, p3, p4 }; }
}
[1, 2, 3, 4].forEach(i => prop(DOMQuad.prototype, 'p' + i, Object.getOwnPropertyDescriptor({ get ['p' + i]() { return this._p[i - 1]; } }, 'p' + i).get));

const UNIT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], FLAT = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13 };
const flat16 = ([a, b, c, d, e, f]) => [a, b, 0, 0, c, d, 0, 0, 0, 0, 1, 0, e, f, 0, 1];
const times = (a, b) => { const r = []; for (let c = 0; c < 16; c += 4) for (let i = 0; i < 4; i++) r.push(a[i] * b[c] + a[i + 4] * b[c + 1] + a[i + 8] * b[c + 2] + a[i + 12] * b[c + 3]); return r; };
const shifted = (x, y, z) => { const m = [...UNIT]; m[12] = x; m[13] = y; m[14] = z; return m; }, scaled = (x, y, z) => { const m = [...UNIT]; m[0] = x; m[5] = y; m[10] = z; return m; };
const rad = d => d * Math.PI / 180, skewed = (x, y) => flat16([1, Math.tan(rad(y)), Math.tan(rad(x)), 1, 0, 0]);
// About an axis, by so many degrees.
const turned = (x, y, z, d) => {
  const l = Math.hypot(x, y, z); if (!l) return [...UNIT]; x /= l; y /= l; z /= l;
  const s = Math.sin(rad(d)), c = Math.cos(rad(d)), t = 1 - c;
  return [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0, t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0, t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0, 0, 0, 0, 1];
};
// By Gauss and Jordan; nothing if there is none.
const inverted = m => {
  const a = [0, 1, 2, 3].map(r => [m[r], m[r + 4], m[r + 8], m[r + 12], ...[0, 1, 2, 3].map(c => +(c === r))]);
  for (let c = 0; c < 4; c++) {
    let p = c; for (let r = c + 1; r < 4; r++) if (Math.abs(a[r][c]) > Math.abs(a[p][c])) p = r;
    const k = a[p][c]; if (!k || !Number.isFinite(k)) return null; [a[c], a[p]] = [a[p], a[c]]; a[c] = a[c].map(v => v / k);
    for (let r = 0; r < 4; r++) if (r !== c && a[r][c]) { const f = a[r][c]; a[r] = a[r].map((v, i) => v - f * a[c][i]); }
  }
  const r = []; for (let c = 0; c < 4; c++) for (let i = 0; i < 4; i++) r.push(a[i][c + 4] || 0); return r;
};
const LENGTHS = { px: 1, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, pt: 96 / 72, pc: 16 }, ANGLES = { deg: 1, rad: 180 / Math.PI, grad: .9, turn: 360 };
// The functions of `transform`, as `[name, numbers, matrix, flat]`; `svg` is how the attribute has them, without units.
// `null` if this is no such text.
function transformList(t, svg) {
  const out = []; t = String(t).trim(); if (!t || !svg && t === 'none') return out;
  const re = /\s*([a-z]\w*)\s*\(([^()]*)\)\s*,?/giy; let end = 0;
  for (let m; (m = re.exec(t)); end = re.lastIndex) {
    const n = svg ? m[1] : m[1].toLowerCase(), l = [], text = m[2].trim();
    for (const w of text ? text.split(svg ? /\s*,\s*|\s+(?=[-+.\d])|(?<=\d)(?=[-+])(?<!e)/i : /\s*,\s*/) : []) { const p = /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)([a-z]*)$/i.exec(w); if (!p || svg && p[2]) return null; l.push([+p[1], p[2].toLowerCase()]); }
    const all = (lo, hi, units) => l.length >= lo && l.length <= hi && l.every(([v, u]) => u ? units && units[u] : svg || !units || v === 0), v = l.map(([v, u]) => v * (LENGTHS[u] || ANGLES[u] || 1)), [a = 0, b, c, d] = v;
    const r = n === 'matrix' ? all(6, 6) && [flat16(v), true] : n === 'translate' ? all(1, 2, LENGTHS) && [shifted(a, b || 0, 0), true] : n === 'scale' ? all(1, 2) && [scaled(a, b ?? a, 1), true]
      : n === 'rotate' ? all(1, svg ? 3 : 1, ANGLES) && l.length !== 2 && [l.length > 1 ? times(times(shifted(b, c, 0), turned(0, 0, 1, a)), shifted(-b, -c, 0)) : turned(0, 0, 1, a), true]
      : n === 'skewX' || !svg && n === 'skewx' ? all(1, 1, ANGLES) && [skewed(a, 0), true] : n === 'skewY' || !svg && n === 'skewy' ? all(1, 1, ANGLES) && [skewed(0, a), true]
      : svg ? null : n === 'skew' ? all(1, 2, ANGLES) && [skewed(a, b || 0), true] : n === 'matrix3d' ? all(16, 16) && [v, false] : n === 'translate3d' ? all(3, 3, LENGTHS) && [shifted(a, b, c), false]
      : n === 'translatex' ? all(1, 1, LENGTHS) && [shifted(a, 0, 0), true] : n === 'translatey' ? all(1, 1, LENGTHS) && [shifted(0, a, 0), true] : n === 'translatez' ? all(1, 1, LENGTHS) && [shifted(0, 0, a), false]
      : n === 'scale3d' ? all(3, 3) && [scaled(a, b, c), false] : n === 'scalex' ? all(1, 1) && [scaled(a, 1, 1), true] : n === 'scaley' ? all(1, 1) && [scaled(1, a, 1), true] : n === 'scalez' ? all(1, 1) && [scaled(1, 1, a), false]
      : n === 'rotatex' ? all(1, 1, ANGLES) && [turned(1, 0, 0, a), false] : n === 'rotatey' ? all(1, 1, ANGLES) && [turned(0, 1, 0, a), false] : n === 'rotatez' ? all(1, 1, ANGLES) && [turned(0, 0, 1, a), true]
      : n === 'rotate3d' ? l.length === 4 && [turned(a, b, c, d), false] : n === 'perspective' ? all(1, 1, LENGTHS) && [UNIT.map((v, i) => i === 11 ? -1 / Math.max(a, 1) : v), false] : null;
    if (!r) return null; out.push([n, v, ...r]);
  }
  return end === t.length ? out : null;
}
const matrixText = t => { const l = transformList(t, false); if (!l) throw new DOMException(`Failed to parse '${t}'.`, 'SyntaxError'); return [l.reduce((m, f) => times(m, f[2]), UNIT), l.every(f => f[3])]; };
class DOMMatrixReadOnly {
  constructor(v) {
    let m = UNIT, flat = true;
    if (typeof v === 'string') [m, flat] = matrixText(v);
    else if (v !== undefined) {
      if (v instanceof DOMMatrixReadOnly) [m, flat] = [v._m, v._2];
      else { const l = Array.from(v, Number); if (l.length === 6) m = flat16(l); else if (l.length === 16) [m, flat] = [l, false]; else throw new TypeError(`Failed to construct '${new.target.name}': The sequence must contain 6 elements for a 2D matrix or 16 elements for a 3D matrix.`); }
    }
    hide(this, '_m', [...m]); hide(this, '_2', flat);
  }
  static fromMatrix(o) {
    o = o ?? {}; if (o instanceof DOMMatrixReadOnly) return new this(o);
    const m = UNIT.map((d, i) => num(o[`m${(i >> 2) + 1}${i % 4 + 1}`], undefined) ?? d);
    for (const k in FLAT) if (o[k] !== undefined) { const i = FLAT[k], v = +o[k], l = o[`m${(i >> 2) + 1}${i % 4 + 1}`]; if (l !== undefined && !Object.is(+l || 0, v || 0)) throw new TypeError(`The '${k}' property should equal the 'm${(i >> 2) + 1}${i % 4 + 1}' property.`); m[i] = v; }
    const deep = !isFlat(m); if (deep && o.is2D) throw new TypeError('The is2D member is set to true but the input matrix is a 3d matrix.');
    const r = new this(); hide(r, '_m', m); hide(r, '_2', !deep && (o.is2D ?? true)); return r;
  }
  static fromFloat32Array(a) { return new this(a); } static fromFloat64Array(a) { return new this(a); }
  get is2D() { return this._2; } get isIdentity() { return this._m.every((v, i) => v === UNIT[i]); }
  flipX() { const m = new DOMMatrix(this); for (let i = 0; i < 4; i++) m._m[i] *= -1; return m; } flipY() { const m = new DOMMatrix(this); for (let i = 4; i < 8; i++) m._m[i] *= -1; return m; }
  scaleNonUniform(x = 1, y = 1) { return new DOMMatrix(this).scaleSelf(x, y); }
  inverse() { return new DOMMatrix(this).invertSelf(); }
  transformPoint(p) { return DOMPointReadOnly.fromPoint(p).matrixTransform(this); }
  toFloat32Array() { return new Float32Array(this._m); } toFloat64Array() { return new Float64Array(this._m); }
  toJSON() { const o = {}; for (const k in FLAT) o[k] = this[k]; this._m.forEach((v, i) => { o[`m${(i >> 2) + 1}${i % 4 + 1}`] = v; }); o.is2D = this.is2D; o.isIdentity = this.isIdentity; return o; }
  toString() { const m = this._m; if (!m.every(Number.isFinite)) throw new DOMException("Failed to execute 'toString' on 'DOMMatrixReadOnly': DOMMatrix cannot be serialized with NaN or Infinity values.", 'InvalidStateError'); return this._2 ? `matrix(${Object.values(FLAT).map(i => m[i]).join(', ')})` : `matrix3d(${m.join(', ')})`; }
}
const isFlat = m => m.every((v, i) => i === 0 || i === 1 || i === 4 || i === 5 || i === 12 || i === 13 || v === UNIT[i]);
const matrixOf = m => m instanceof DOMMatrixReadOnly ? m : DOMMatrixReadOnly.fromMatrix(m);
const onto = (t, m, flat = true) => { t._m = times(t._m, m); t._2 &&= flat; return t; };
class DOMMatrix extends DOMMatrixReadOnly {
  static fromMatrix(o = undefined) { return Reflect.apply(super.fromMatrix, this, [o]); } static fromFloat32Array(a) { return new this(a); } static fromFloat64Array(a) { return new this(a); }
  multiplySelf(o) { o = matrixOf(o); return onto(this, o._m, o._2); }
  preMultiplySelf(o) { o = matrixOf(o); this._m = times(o._m, this._m); this._2 &&= o._2; return this; }
  translateSelf(x = 0, y = 0, z = 0) { return onto(this, shifted(+x, +y, +z), !+z); }
  scaleSelf(x = 1, y = x, z = 1, ox = 0, oy = 0, oz = 0) { onto(this, shifted(+ox, +oy, +oz), !+oz); onto(this, scaled(+x, +y, +z), +z === 1); return onto(this, shifted(-ox, -oy, -oz)); }
  scale3dSelf(k = 1, ox = 0, oy = 0, oz = 0) { return this.scaleSelf(k, k, k, ox, oy, oz); }
  rotateSelf(x = 0, y, z) { if (y === undefined && z === undefined) { z = x; x = y = 0; } x = num(x, 0); y = num(y, 0); z = num(z, 0); onto(this, turned(0, 0, 1, z)); if (y) onto(this, turned(0, 1, 0, y), false); if (x) onto(this, turned(1, 0, 0, x), false); return this; }
  rotateFromVectorSelf(x = 0, y = 0) { return onto(this, turned(0, 0, 1, Math.atan2(y, x) * 180 / Math.PI)); }
  rotateAxisAngleSelf(x = 0, y = 0, z = 0, d = 0) { return onto(this, turned(+x, +y, +z, +d), !+x && !+y); }
  skewXSelf(d = 0) { return onto(this, skewed(+d, 0)); } skewYSelf(d = 0) { return onto(this, skewed(0, +d)); }
  invertSelf() { const m = inverted(this._m); if (m) this._m = m; else { this._m.fill(NaN); this._2 = false; } return this; }
  setMatrixValue(t) { [this._m, this._2] = matrixText(t); this._m = [...this._m]; return this; }
}
for (const k of ['multiply', 'translate', 'scale', 'scale3d', 'rotate', 'rotateFromVector', 'rotateAxisAngle', 'skewX', 'skewY']) { const f = DOMMatrix.prototype[k + 'Self']; hide(DOMMatrixReadOnly.prototype, k, { [k](...a) { return f.apply(new DOMMatrix(this), a); } }[k]); }
for (const [k, i] of [...Object.entries(FLAT), ...UNIT.map((_, i) => [`m${(i >> 2) + 1}${i % 4 + 1}`, i])]) {
  const get = Object.getOwnPropertyDescriptor({ get [k]() { return this._m[i]; } }, k).get, deep = !Object.values(FLAT).includes(i);
  prop(DOMMatrixReadOnly.prototype, k, get); prop(DOMMatrix.prototype, k, get, function (v) { this._m[i] = +v; if (deep && +v !== UNIT[i]) this._2 = false; });
}

// ---- SVG
const svgKind = (n, statics) => { const C = iface(n); if (statics) for (const k in statics) { hide(C, k, statics[k]); hide(C.prototype, k, statics[k]); } return C; };
const UNITS = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc'];
const SVGLength = svgKind('SVGLength', Object.fromEntries('UNKNOWN NUMBER PERCENTAGE EMS EXS PX CM MM IN PT PC'.split(' ').map((k, i) => ['SVG_LENGTHTYPE_' + k, i])));
// An attribute that is a length, `[element, attribute, axis, what it is if it is not there]`; the axis tells what a percentage is of.
const viewOf = (e, axis) => { const s = e.ownerSVGElement ?? e, b = s.viewBox.baseVal, r = b && b.width && b.height ? b : s.getBoundingClientRect(); return axis === 'x' ? r.width : axis === 'y' ? r.height : Math.hypot(r.width, r.height) / Math.SQRT2; };
// How wide a drawing is itself is a part of what is around it, so that comes from what there is to see of it.
const wide = (e, k) => { const n = parseFloat(N.attr(e[I], k) ?? 100); return n ? e.getBoundingClientRect()[k] / n : 0; };
const perUnit = ([e, k, axis], u) => u === 2 ? e instanceof SVGSVGElement && !e.ownerSVGElement && (k === 'width' || k === 'height') ? wide(e, k) : viewOf(e, axis) / 100 : u === 3 || u === 4 ? (parseFloat(getComputedStyle(e).fontSize) || 16) * (u === 4 ? .5 : 1) : LENGTHS[UNITS[u]] || 1;
const lengthIn = ([e, k,, d]) => { const m = /^\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(%|[a-z]*)\s*$/i.exec((k ? N.attr(e[I], k) : null) ?? (typeof d === 'function' ? d(e) : d)); const u = m ? m[2] ? UNITS.indexOf(m[2].toLowerCase()) : 1 : 0; return u > 0 ? [+m[1], u] : [0, 1]; };
def(SVGLength.prototype, {
  get unitType() { return lengthIn(this._a)[1]; },
  get value() { const [v, u] = lengthIn(this._a); return v * perUnit(this._a, u); }, set value(v) { const u = this.unitType; this.valueInSpecifiedUnits = v / (perUnit(this._a, u) || 1); },
  get valueInSpecifiedUnits() { return lengthIn(this._a)[0]; }, set valueInSpecifiedUnits(v) { setAttr(this._a[0], this._a[1], +v + UNITS[this.unitType]); },
  get valueAsString() { const [v, u] = lengthIn(this._a); return v + UNITS[u]; }, set valueAsString(v) { setAttr(this._a[0], this._a[1], String(v)); },
  newValueSpecifiedUnits(u, v) { if (!(u > 0 && u < UNITS.length)) throw new DOMException('Cannot set value with unknown or invalid units.', 'NotSupportedError'); setAttr(this._a[0], this._a[1], +v + UNITS[u]); },
  convertToSpecifiedUnits(u) { if (!(u > 0 && u < UNITS.length)) throw new DOMException('Cannot convert to unknown or invalid units.', 'NotSupportedError'); this.newValueSpecifiedUnits(u, this.value / (perUnit(this._a, u) || 1)); },
});
const svgBoth = (n, make) => { const C = iface(n); prop(C.prototype, 'baseVal', function () { return make(this._a); }); prop(C.prototype, 'animVal', function () { return make(this._a); }); return C; };
const made1 = (C, a) => hide(Object.create(C.prototype), '_a', a);
const SVGAnimatedLength = svgBoth('SVGAnimatedLength', a => made1(SVGLength, a));
const svgLengths = (C, l) => { for (const w of l.split(' ')) { const [k, axis, d = '0'] = w.split(':'), s = F.inner(k + ' of SVG'); prop(C.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this[s] === undefined ? (hide(this, s, made1(SVGAnimatedLength, [this, k, axis, d])), this[s]) : this[s]; } }, k).get); } };

// The list in an attribute. What a script holds of it writes the attribute anew when it changes; `_l` are the parts, as long
// as the attribute is the one that they were read from.
const svgList = (n, C, read, text, copy) => {
  const L = iface(n), of = l => { const [e, k] = l._a, t = N.attr(e[I], k) || ''; if (l._t !== t) { hide(l, '_t', t); hide(l, '_l', read(t).map(x => part(l, x))); } return l._l; };
  const part = (l, x) => { hide(x, '_in', l); return x; }, put = l => { const [e, k] = l._a, t = l._l.map(x => text(x)).join(' '); hide(l, '_t', t); setAttr(e, k, t); };
  const own = x => { if (!(x instanceof C)) throw new TypeError(`parameter 1 is not of type '${C.name}'.`); return x._in && x._in._has(x) ? copy(x) : x; }, there = (l, i) => { i >>>= 0; if (i >= l.length) throw new DOMException(`The index provided (${i}) is greater than or equal to the maximum bound (${l.length}).`, 'IndexSizeError'); return i; };
  def(L.prototype, {
    get length() { return of(this).length; }, get numberOfItems() { return of(this).length; }, clear() { of(this).length = 0; put(this); },
    getItem(i) { const l = of(this); return l[there(l, i)]; }, initialize(x) { x = part(this, own(x)); of(this).splice(0, Infinity, x); put(this); return x; },
    insertItemBefore(x, i) { x = part(this, own(x)); of(this).splice(Math.min(i >>> 0, this.length), 0, x); put(this); return x; }, appendItem(x) { x = part(this, own(x)); of(this).push(x); put(this); return x; },
    replaceItem(x, i) { const l = of(this); i = there(l, i); x = part(this, own(x)); l[i] = x; put(this); return x; }, removeItem(i) { const l = of(this), [x] = l.splice(there(l, i), 1); hide(x, '_in', null); put(this); return x; },
  });
  hide(L.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]); hide(L.prototype, '_at', function (i) { const l = of(this); return i < 0 ? l.length : l[i]; }); hide(L.prototype, '_has', function (x) { return of(this).includes(x); }); hide(L.prototype, '_anew', function (x) { if (this._has(x)) put(this); }); return L;
};
const TURNS = ['', 'matrix', 'translate', 'scale', 'rotate', 'skewX', 'skewY'];
const SVGTransform = svgKind('SVGTransform', Object.fromEntries('UNKNOWN MATRIX TRANSLATE SCALE ROTATE SKEWX SKEWY'.split(' ').map((k, i) => ['SVG_TRANSFORM_' + k, i])));
const turn = (k, v, m) => { const t = Object.create(SVGTransform.prototype); hide(t, '_k', k); hide(t, '_n', v); hide(t, '_x', m); hide(t, '_in', null); return t; };
const turnTo = (t, k, v, m) => { hide(t, '_k', k); hide(t, '_n', v); hide(t, '_x', m); anew(t); };
def(SVGTransform.prototype, {
  get type() { return this._k; }, get matrix() { return new DOMMatrix(Object.values(FLAT).map(i => this._x[i])); }, get angle() { return this._k >= 4 ? this._n[0] : 0; },
  setMatrix(m) { m = matrixOf(m)._m; turnTo(this, 1, Object.values(FLAT).map(i => m[i]), m); }, setTranslate(x, y) { turnTo(this, 2, [+x, +y], shifted(+x, +y, 0)); }, setScale(x, y) { turnTo(this, 3, [+x, +y], scaled(+x, +y, 1)); },
  setRotate(d, x, y) { turnTo(this, 4, [+d, +x, +y], times(times(shifted(+x, +y, 0), turned(0, 0, 1, +d)), shifted(-x, -y, 0))); }, setSkewX(d) { turnTo(this, 5, [+d], skewed(+d, 0)); }, setSkewY(d) { turnTo(this, 6, [+d], skewed(0, +d)); },
});
const SVGTransformList = svgList('SVGTransformList', SVGTransform, t => (transformList(t, true) ?? []).map(([n, v, m]) => turn(TURNS.indexOf(n), v, m)),
  t => t._k ? `${TURNS[t._k]}(${t._n.join(' ')})` : '', t => turn(t._k, [...t._n], [...t._x]));
def(SVGTransformList.prototype, {
  createSVGTransformFromMatrix(m) { const t = turn(1, [], []); t.setMatrix(m); return t; },
  consolidate() { const n = this.length; if (!n) return null; const t = this.createSVGTransformFromMatrix(new DOMMatrix(flatOf(this._l.reduce((m, t) => times(m, t._x), UNIT)))); return this.initialize(t); },
});
const flatOf = m => Object.values(FLAT).map(i => m[i]);
// The same list each time, so that it can be told whether somebody holds a part of it.
const held = (e, k, C) => { const s = F.inner(k); if (e[s] === undefined) { const o = made1(C, [e, k]); if (o._at !== undefined) F.placed(o); hide(e, s, o); } return e[s]; };
const SVGAnimatedTransformList = svgBoth('SVGAnimatedTransformList', ([e, k]) => held(e, k, SVGTransformList));
const svgTransform = (C, name, k) => prop(C.prototype, name, function () { return made1(SVGAnimatedTransformList, [this, k]); });
const SVGPointList = svgList('SVGPointList', DOMPoint, t => { const l = t.match(/[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/gi) ?? [], r = []; for (let i = 0; i + 1 < l.length; i += 2) r.push(new DOMPoint(+l[i], +l[i + 1])); return r; },
  p => `${p._v[0]},${p._v[1]}`, p => new DOMPoint(p._v[0], p._v[1]));
