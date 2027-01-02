// What the elements of SVG have of their own, beyond the shapes, lengths and lists that `geometry.js` makes.
// What an attribute is for a script: an object that stays the same and looks at the attribute each time.
{
const SVG_NUM = /[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/gi, numsOf = t => (t || '').match(SVG_NUM)?.map(Number) ?? [];
const consts = (C, pre, words) => words.split(' ').forEach((k, i) => { for (const o of [C, C.prototype]) defineProperty(o, pre + k, { value: i, enumerable: true }); });
// `get` and `set` get what the object was made with: the element, the attribute, and what else there is to know.
const svgOne = (n, get, set) => { const C = named[n] || iface(n); prop(C.prototype, 'baseVal', function () { return get(this._a); }, set && function (v) { set(this._a, v); }); prop(C.prototype, 'animVal', function () { return get(this._a); }); return C; };
const svgHas = (C, name, K, k, ...a) => { const s = F.inner(name + ' of SVG'); prop(C.prototype, name, function () { if (this[s] === undefined) hide(this, s, made1(K, [this, k, ...a])); return this[s]; }); };
const enumOf = v => { v = +v & 65535; return v; };
const SVGAnimatedEnumeration = svgOne('SVGAnimatedEnumeration', ([e, k, l, d]) => { if (typeof l === 'function') return l(e); const i = l.indexOf(N.attr(e[I], k)?.trim()); return i < 0 ? d : i + 1; }, ([e, k, l], v) => { v = enumOf(v); if (typeof l === 'function') return l(e, v); if (!l[v - 1]) throw new TypeError(`The enumeration value provided (${v}) is ${v ? 'larger than the largest allowed value' : '0, which is not settable'}.`); setAttr(e, k, l[v - 1]); });
// `i` is which of two numbers it is; the second is the first if it is not there.
const numAt = ([e, k, d, i = 0]) => { if (typeof d === 'function') return d(e, k); const l = numsOf(N.attr(e[I], k)); return l[i] ?? l[0] ?? d; }, numTo = ([e, k, d, i], v) => { if (i === undefined) return setAttr(e, k, String(v)); const l = [numAt([e, k, d, 0]), numAt([e, k, d, 1])]; l[i] = v; setAttr(e, k, l.join(' ')); };
const SVGAnimatedNumber = svgOne('SVGAnimatedNumber', numAt, (a, v) => { v = Math.fround(+v); if (!isFinite(v)) throw new TypeError('The provided float value is non-finite.'); numTo(a, v); });
const SVGAnimatedInteger = svgOne('SVGAnimatedInteger', a => numAt(a) | 0, (a, v) => numTo(a, v | 0));
const SVGAnimatedBoolean = svgOne('SVGAnimatedBoolean', ([e, k]) => N.attr(e[I], k) === 'true', ([e, k], v) => setAttr(e, k, String(!!v)));
// An address may be in an attribute of another name, too; `to` makes a text of what a script gives.
const SVGAnimatedString = svgOne('SVGAnimatedString', ([e, k, other]) => N.attr(e[I], k) ?? (other ? N.attr(e[I], other) : null) ?? '', ([e, k, other, to = String], v) => { v = to(v); setAttr(e, other && N.attr(e[I], k) === null && N.attr(e[I], other) !== null ? other : k, v); });
const svgHref = (C, to) => svgHas(C, 'href', SVGAnimatedString, 'href', 'xlink:href', to);
svgHas(SVGElement, 'className', SVGAnimatedString, 'class');
const SVGAnimatedRect = iface('SVGAnimatedRect'), viewRect = e => { const l = numsOf(N.attr(e[I], 'viewBox')); return l.length === 4 ? l : null; };
// The numbers of a view box; what a script writes to them goes to the attribute.
const boxOf = (e, own) => {
  const r = new DOMRect(...viewRect(e) ?? []); hide(r, '_on', e);
  ['x', 'y', 'width', 'height'].forEach((k, i) => defineProperty(r, k, { get: () => viewRect(e)?.[i] ?? 0, set: own ? v => { const l = viewRect(e) ?? [0, 0, 0, 0]; l[i] = +v; setAttr(e, 'viewBox', l.join(' ')); } : undefined, enumerable: false, configurable: true })); return r;
};
['baseVal', 'animVal'].forEach((k, i) => { const s = F.inner(k + ' of SVG'); prop(SVGAnimatedRect.prototype, k, function () { const e = this._a[0]; if (!this[s]) hide(this, s, boxOf(e, !i)); return this[s]; }); });
// ---- how a picture fits
const SVGPreserveAspectRatio = iface('SVGPreserveAspectRatio'); consts(SVGPreserveAspectRatio, 'SVG_PRESERVEASPECTRATIO_', 'UNKNOWN NONE XMINYMIN XMIDYMIN XMAXYMIN XMINYMID XMIDYMID XMAXYMID XMINYMAX XMIDYMAX XMAXYMAX'); consts(SVGPreserveAspectRatio, 'SVG_MEETORSLICE_', 'UNKNOWN MEET SLICE');
const FITS = ['', 'none', ...['Min', 'Mid', 'Max'].flatMap(y => ['Min', 'Mid', 'Max'].map(x => `x${x}Y${y}`))], fitOf = e => { const w = (N.attr(e[I], 'preserveAspectRatio') || '').trim().split(/\s+/), i = FITS.indexOf(w[0]); return [i > 0 ? i : 6, w[1] === 'slice' ? 2 : 1]; };
const fitTo = (e, i, v, most) => { v = enumOf(v); if (v < 1 || v > most) throw new TypeError(`The enumeration value provided (${v}) is not one of its values.`); const f = fitOf(e); f[i] = v; setAttr(e, 'preserveAspectRatio', `${FITS[f[0]]} ${f[1] === 2 ? 'slice' : 'meet'}`); };
def(SVGPreserveAspectRatio.prototype, { get align() { return fitOf(this._a[0])[0]; }, set align(v) { fitTo(this._a[0], 0, v, 10); }, get meetOrSlice() { return fitOf(this._a[0])[1]; }, set meetOrSlice(v) { fitTo(this._a[0], 1, v, 2); } });
const same = (n, K) => { const C = iface(n), get = function () { if (!this._v1) hide(this, '_v1', made1(K, this._a)); return this._v1; }; prop(C.prototype, 'baseVal', get); prop(C.prototype, 'animVal', get); return C; };
const SVGAnimatedPreserveAspectRatio = same('SVGAnimatedPreserveAspectRatio', SVGPreserveAspectRatio);
// ---- angles: in the attribute `orient`, or of their own in `_t`
const TURNED = { '': 1, deg: 1, rad: 180 / Math.PI, grad: .9 }, SVGAngle = iface('SVGAngle'), angleUnits = ['', '', 'deg', 'rad', 'grad']; consts(SVGAngle, 'SVG_ANGLETYPE_', 'UNKNOWN UNSPECIFIED DEG RAD GRAD');
const angleText = a => a._a[0] ? N.attr(a._a[0][I], a._a[1]) ?? '0' : a._a[1], angleSet = (a, t) => { if (a._a[0]) setAttr(a._a[0], a._a[1], t); else a._a[1] = t; };
const angleIn = a => { const m = /^\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)(deg|rad|grad|)\s*$/i.exec(angleText(a)); return m ? [+m[1], m[2] ? angleUnits.indexOf(low(m[2])) : 1] : [0, 1]; };
const angleUnit = u => { u = enumOf(u); if (!(u > 0 && u < 5)) throw new DOMException('Cannot set value with unknown or invalid units.', 'NotSupportedError'); return angleUnits[u]; };
def(SVGAngle.prototype, {
  get unitType() { return angleIn(this)[1]; }, get value() { const [v, u] = angleIn(this); return v * TURNED[angleUnits[u]]; }, set value(v) { const u = angleUnits[angleIn(this)[1]]; angleSet(this, +v / TURNED[u] + u); },
  get valueInSpecifiedUnits() { return angleIn(this)[0]; }, set valueInSpecifiedUnits(v) { angleSet(this, +v + angleUnits[angleIn(this)[1]]); }, get valueAsString() { const [v, u] = angleIn(this); return v + angleUnits[u]; },
  set valueAsString(v) { if (!/^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?(deg|rad|grad|)$/i.test(v)) throw new DOMException(`The value provided ('${v}') is invalid.`, 'SyntaxError'); angleSet(this, String(v)); },
  newValueSpecifiedUnits(u, v) { angleSet(this, +v + angleUnit(u)); }, convertToSpecifiedUnits(u) { const n = angleUnit(u); angleSet(this, this.value / TURNED[n] + n); },
});
const SVGAnimatedAngle = same('SVGAnimatedAngle', SVGAngle);
// ---- lists of numbers and of lengths
const SVGNumber = iface('SVGNumber'), numberOf = v => { const n = Object.create(SVGNumber.prototype); hide(n, '_n', v); hide(n, '_in', null); return n; };
def(SVGNumber.prototype, { get value() { return this._n; }, set value(v) { this._n = Math.fround(+v); anew(this); } });
const SVGNumberList = svgList('SVGNumberList', SVGNumber, t => numsOf(t).map(numberOf), n => String(n._n), n => numberOf(n._n));
const lengthOf = (e, axis, t) => { const l = made1(SVGLength, [e, null, axis, t]); hide(l, '_in', null); return l; };
// Which way a percentage of a list goes is in its name.
const SVGLengthList = svgList('SVGLengthList', SVGLength, t => (t.match(/[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?(?:%|[a-z]+)?/gi) ?? []).map(w => lengthOf(null, 'x', w)), l => l.valueAsString, l => lengthOf(l._a[0], l._a[2], l.valueAsString));
const lists = (n, K) => { const C = iface(n), get = function () { return held(this._a[0], this._a[1], K); }; prop(C.prototype, 'baseVal', get); prop(C.prototype, 'animVal', get); return C; };
const SVGAnimatedNumberList = lists('SVGAnimatedNumberList', SVGNumberList), SVGAnimatedLengthList = lists('SVGAnimatedLengthList', SVGLengthList);
class TextPart_ { constructor(v) { hide(this, '_w', v); hide(this, '_in', null); } }
const SVGStringList = svgList('SVGStringList', TextPart_, t => t.split(/[\s,]+/).filter(Boolean).map(w => new TextPart_(w)), p => p._w, p => p);
// Its parts are plain texts for a script.
{
  const P = SVGStringList.prototype, was = {}; for (const k of ['initialize', 'getItem', 'insertItemBefore', 'replaceItem', 'removeItem', 'appendItem']) was[k] = P[k];
  const inn = v => new TextPart_(String(v)), out = p => p._w;
  def(P, { initialize(v) { return out(Reflect.apply(was.initialize, this, [inn(v)])); }, getItem(i) { return out(Reflect.apply(was.getItem, this, [i])); }, insertItemBefore(v, i) { return out(Reflect.apply(was.insertItemBefore, this, [inn(v), i])); }, replaceItem(v, i) { return out(Reflect.apply(was.replaceItem, this, [inn(v), i])); }, removeItem(i) { return out(Reflect.apply(was.removeItem, this, [i])); }, appendItem(v) { return out(Reflect.apply(was.appendItem, this, [inn(v)])); } });
  const at = P._at; hide(P, '_at', function (i) { const v = Reflect.apply(at, this, [i]); return i < 0 || v === undefined ? v : v._w; });
}
// ---- classes of the elements, and what each of them has
const SVGUnitTypes = iface('SVGUnitTypes'); consts(SVGUnitTypes, 'SVG_UNIT_TYPE_', 'UNKNOWN USERSPACEONUSE OBJECTBOUNDINGBOX');
const svgNew = (n, base, tag) => { const C = { [n]: class extends base {} }[n]; if (tag) { svgProto[tag] = C; hide(G, n, C); } else { named[n] = C; hide(C.prototype, Symbol.toStringTag, n); } return C; };
const svgUnits = ['userSpaceOnUse', 'objectBoundingBox'], area = ' x:L:x:-10% y:L:y:-10% width:L:x:120% height:L:y:120%', inFilter = ' x:L:x:0% y:L:y:0% width:L:x:100% height:L:y:100% result:S';
const blends = 'normal multiply screen darken lighten overlay color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity', lit = ' kernelUnitLengthX=kernelUnitLength:N:0:0 kernelUnitLengthY=kernelUnitLength:N:0:1';
// What the letters mean: S text, N number, I whole number, B yes or no, L length, E one of a list, and NL, LL, A, P, V: numbers, lengths, an angle, how it fits and the view box.
const svgGive = (C, l) => {
  for (const w of l.trim().split(/\s+/)) {
    const [n, t, a, b] = w.split(':'), [name, k = name] = n.split('=');
    if (t === 'S') svgHas(C, name, SVGAnimatedString, k); else if (t === 'N') svgHas(C, name, SVGAnimatedNumber, k, +a || 0, b === undefined ? undefined : +b); else if (t === 'I') svgHas(C, name, SVGAnimatedInteger, k, +a || 0, b === undefined ? undefined : +b);
    else if (t === 'B') svgHas(C, name, SVGAnimatedBoolean, k); else if (t === 'L') svgHas(C, name, SVGAnimatedLength, k, a, b); else if (t === 'E') svgHas(C, name, SVGAnimatedEnumeration, k, a === 'units' ? svgUnits : a.split(','), +b || 1);
    else if (t === 'NL') svgHas(C, name, SVGAnimatedNumberList, k); else if (t === 'LL') svgHas(C, name, SVGAnimatedLengthList, k); else if (t === 'A') svgHas(C, name, SVGAnimatedAngle, k); else if (t === 'P') svgHas(C, name, SVGAnimatedPreserveAspectRatio, k); else svgHas(C, name, SVGAnimatedRect, k);
  }
};
const words = s => s.replace(/ /g, ',');
for (const [n, l] of Object.entries({
  Blend: `in1=in:S in2:S mode:E:${words(blends)}`, ColorMatrix: 'in1=in:S type:E:matrix,saturate,hueRotate,luminanceToAlpha values:NL', ComponentTransfer: 'in1=in:S', Composite: 'in1=in:S in2:S operator:E:over,in,out,atop,xor,arithmetic k1:N k2:N k3:N k4:N',
  ConvolveMatrix: `in1=in:S orderX=order:I:3:0 orderY=order:I:3:1 kernelMatrix:NL divisor:N:1 bias:N targetX:I targetY:I edgeMode:E:duplicate,wrap,none${lit} preserveAlpha:B`, DiffuseLighting: `in1=in:S surfaceScale:N:1 diffuseConstant:N:1${lit}`,
  DisplacementMap: 'in1=in:S in2:S scale:N xChannelSelector:E:R,G,B,A:4 yChannelSelector:E:R,G,B,A:4', DropShadow: 'in1=in:S dx:N:2 dy:N:2 stdDeviationX=stdDeviation:N:2:0 stdDeviationY=stdDeviation:N:2:1', Flood: '', GaussianBlur: 'in1=in:S stdDeviationX=stdDeviation:N:0:0 stdDeviationY=stdDeviation:N:0:1 edgeMode:E:duplicate,wrap,none:3',
  Image: 'preserveAspectRatio:P', Merge: '', Morphology: 'in1=in:S operator:E:erode,dilate radiusX=radius:N:0:0 radiusY=radius:N:0:1', Offset: 'in1=in:S dx:N dy:N', SpecularLighting: `in1=in:S surfaceScale:N:1 specularConstant:N:1 specularExponent:N:1${lit}`, Tile: 'in1=in:S',
  Turbulence: 'baseFrequencyX=baseFrequency:N:0:0 baseFrequencyY=baseFrequency:N:0:1 numOctaves:I:1 seed:N stitchTiles:E:stitch,noStitch:2 type:E:fractalNoise,turbulence:2',
})) svgGive(svgNew(`SVGFE${n}Element`, SVGElement, 'fe' + n), l + inFilter);
const SVGComponentTransferFunctionElement = svgNew('SVGComponentTransferFunctionElement', SVGElement); svgGive(SVGComponentTransferFunctionElement, 'type:E:identity,table,discrete,linear,gamma tableValues:NL slope:N:1 intercept:N amplitude:N:1 exponent:N:1 offset:N');
for (const k of 'RGBA') svgNew(`SVGFEFunc${k}Element`, SVGComponentTransferFunctionElement, 'feFunc' + k);
for (const [n, l] of [['DistantLight', 'azimuth:N elevation:N'], ['PointLight', 'x:N y:N z:N'], ['SpotLight', 'x:N y:N z:N pointsAtX:N pointsAtY:N pointsAtZ:N specularExponent:N:1 limitingConeAngle:N'], ['MergeNode', 'in1=in:S']]) svgGive(svgNew(`SVGFE${n}Element`, SVGElement, 'fe' + n), l);
for (const [t, pre, w] of [['feBlend', 'FEBLEND_MODE_', blends.toUpperCase().replace(/-/g, '_')], ['feColorMatrix', 'FECOLORMATRIX_TYPE_', 'MATRIX SATURATE HUEROTATE LUMINANCETOALPHA'], ['feComposite', 'FECOMPOSITE_OPERATOR_', 'OVER IN OUT ATOP XOR ARITHMETIC'], ['feConvolveMatrix', 'EDGEMODE_', 'DUPLICATE WRAP NONE'], ['feGaussianBlur', 'EDGEMODE_', 'DUPLICATE WRAP NONE'],
  ['feDisplacementMap', 'CHANNEL_', 'R G B A'], ['feMorphology', 'MORPHOLOGY_OPERATOR_', 'ERODE DILATE'], ['feTurbulence', 'TURBULENCE_TYPE_', 'FRACTALNOISE TURBULENCE'], ['feTurbulence', 'STITCHTYPE_', 'STITCH NOSTITCH']]) consts(svgProto[t], 'SVG_' + pre, 'UNKNOWN ' + w);
consts(SVGComponentTransferFunctionElement, 'SVG_FECOMPONENTTRANSFER_TYPE_', 'UNKNOWN IDENTITY TABLE DISCRETE LINEAR GAMMA');
for (const t of ['feGaussianBlur', 'feDropShadow']) def(svgProto[t].prototype, { setStdDeviation(x, y) { setAttr(this, 'stdDeviation', `${+x} ${+y}`); } });
svgNew('SVGMetadataElement', SVGElement, 'metadata'); svgNew('SVGMPathElement', SVGElement, 'mpath'); svgNew('SVGTextPathElement', SVGTextContentElement, 'textPath'); svgNew('SVGViewElement', SVGElement, 'view');
const spread = named.SVGGradientElement; for (const C of [...['a', 'use', 'image', 'pattern', 'feImage', 'mpath', 'textPath', 'filter'].map(t => svgProto[t]), spread]) svgHref(C); svgHref(svgProto.script, v => ttText(2, v, 'SVGScriptElement href'));
svgHas(SVGTextContentElement, 'textLength', SVGAnimatedLength, 'textLength', 'x', e => String(N.svgCount(e[I])[1])); svgHas(SVGTextContentElement, 'lengthAdjust', SVGAnimatedEnumeration, 'lengthAdjust', ['spacing', 'spacingAndGlyphs'], 1);
for (const [C, l] of [[svgProto.textPath, 'startOffset:L:x method:E:align,stretch spacing:E:auto,exact:2 side:E:left,right'], [svgProto.view, 'viewBox:V preserveAspectRatio:P'], [svgProto.filter, 'filterUnits:E:units:2 primitiveUnits:E:units:1' + area], [svgProto.mask, 'maskUnits:E:units:2 maskContentUnits:E:units:1' + area], [svgProto.clipPath, 'clipPathUnits:E:units:1'],
  [svgProto.pattern, 'patternUnits:E:units:2 patternContentUnits:E:units:1 viewBox:V preserveAspectRatio:P'], [spread, 'gradientUnits:E:units:2 spreadMethod:E:pad,reflect,repeat'], [svgProto.linearGradient, 'x1:L:x:0% y1:L:y:0% x2:L:x:100% y2:L:y:0%'], [svgProto.radialGradient, 'cx:L:x:50% cy:L:y:50% r:L:d:50% fr:L:d:0%'],
  [svgProto.marker, 'refX:L:x refY:L:y markerUnits:E:userSpaceOnUse,strokeWidth:2 markerWidth:L:x:3 markerHeight:L:y:3 orientAngle=orient:A viewBox:V preserveAspectRatio:P'], [svgProto.symbol, 'viewBox:V preserveAspectRatio:P'], [svgProto.image, 'preserveAspectRatio:P'], [SVGSVGElement, 'viewBox:V preserveAspectRatio:P'],
  [SVGTextPositioningElement, 'x:LL y:LL dx:LL dy:LL rotate:NL'], [svgProto.a, 'target:S'], [SVGGeometryElement, 'pathLength:N']]) svgGive(C, l);
for (const k of ['x', 'y']) svgHas(svgProto.radialGradient, 'f' + k, SVGAnimatedLength, 'f' + k, k, e => N.attr(e[I], 'c' + k) ?? '50%');
consts(spread, 'SVG_SPREADMETHOD_', 'UNKNOWN PAD REFLECT REPEAT'); consts(svgProto.marker, 'SVG_MARKERUNITS_', 'UNKNOWN USERSPACEONUSE STROKEWIDTH'); consts(svgProto.marker, 'SVG_MARKER_ORIENT_', 'UNKNOWN AUTO ANGLE'); consts(svgProto.textPath, 'TEXTPATH_METHODTYPE_', 'UNKNOWN ALIGN STRETCH'); consts(svgProto.textPath, 'TEXTPATH_SPACINGTYPE_', 'UNKNOWN AUTO EXACT'); consts(svgProto.textPath, 'TEXTPATH_SIDETYPE_', 'UNKNOWN LEFT RIGHT');
svgHas(svgProto.marker, 'orientType', SVGAnimatedEnumeration, 'orient', (e, to) => { const v = (N.attr(e[I], 'orient') || '').trim(); if (to === undefined) return v === 'auto' ? 1 : v === 'auto-start-reverse' ? 0 : 2; if (to !== 1 && to !== 2) throw new TypeError(`The enumeration value provided (${to}) is not one of its values.`); setAttr(e, 'orient', to === 1 ? 'auto' : '0'); });
def(svgProto.marker.prototype, { setOrientToAuto() { setAttr(this, 'orient', 'auto'); }, setOrientToAngle(a) { if (!(a instanceof SVGAngle)) throw new TypeError("Failed to execute 'setOrientToAngle' on 'SVGMarkerElement': parameter 1 is not of type 'SVGAngle'."); setAttr(this, 'orient', a.valueAsString); } });
// A share of the way may be a percentage.
svgHas(svgProto.stop, 'offset', SVGAnimatedNumber, 'offset', (e, k) => { const t = N.attr(e[I], k) || '', v = parseFloat(t) || 0; return /%\s*$/.test(t) ? v / 100 : v; });
for (const C of [SVGGraphicsElement, named.SVGAnimationElement]) for (const k of ['requiredExtensions', 'systemLanguage']) prop(C.prototype, k, function () { return held(this, k, SVGStringList); });
const svgTexts = (C, l) => { for (const k of l.split(' ')) reflect1(C, k, low(k), 's'); };
svgTexts(svgProto.a, 'download ping rel hreflang type'); reflect(svgProto.a, { referrerPolicy: policyOf });
def(svgProto.a.prototype, { get relList() { return this._rl || (hide(this, '_rl', new DOMTokenList(this, 'rel', S)), this._rl); }, set relList(v) { setAttr(this, 'rel', String(v)); } });
def(svgProto.image.prototype, crossOf); svgTexts(svgProto.script, 'type'); reflect(svgProto.image, { decoding: ['e', 'decoding', 'auto', 'sync async'] }); reflect1(svgProto.script, 'async', 'async', 'b'); def(svgProto.script.prototype, crossOf);
def(svgProto.image.prototype, { decode() { return new Promise((ok, no) => { const i = new G.Image(); i.src = this.href.baseVal; i.decode().then(ok, no); }); } });
svgTexts(svgProto.style, 'media title type'); def(svgProto.style.prototype, sheetOf); def(svgProto.style.prototype, { get disabled() { return !!this.sheet?.disabled; }, set disabled(v) { if (this.sheet) this.sheet.disabled = v; } });
// ---- shapes as paths
const shapePath = e => {
  const n = k => e[k].baseVal.value, arc = (x, y, rx, ry) => `M${x + rx} ${y}A${rx} ${ry} 0 0 1 ${x} ${y + ry}A${rx} ${ry} 0 0 1 ${x - rx} ${y}A${rx} ${ry} 0 0 1 ${x} ${y - ry}A${rx} ${ry} 0 0 1 ${x + rx} ${y}Z`;
  switch (e.localName) {
    case 'circle': return n('r') > 0 ? arc(n('cx'), n('cy'), n('r'), n('r')) : '';
    case 'ellipse': return n('rx') > 0 && n('ry') > 0 ? arc(n('cx'), n('cy'), n('rx'), n('ry')) : '';
    case 'line': return `M${n('x1')} ${n('y1')}L${n('x2')} ${n('y2')}`;
    case 'polyline': case 'polygon': { const l = numsOf(N.attr(e[I], 'points')); return l.length < 2 ? '' : 'M' + l.slice(0, l.length & ~1).join(' ') + (e.localName === 'polygon' ? 'Z' : ''); }
    case 'rect': {
      const x = n('x'), y = n('y'), w = n('width'), h = n('height'); if (!(w > 0 && h > 0)) return '';
      const [hx, hy] = ['rx', 'ry'].map(k => N.attr(e[I], k) !== null), rx = Math.min(hx ? n('rx') : hy ? n('ry') : 0, w / 2), ry = Math.min(hy ? n('ry') : hx ? n('rx') : 0, h / 2);
      if (!(rx > 0 && ry > 0)) return `M${x} ${y}H${x + w}V${y + h}H${x}Z`;
      return `M${x + rx} ${y}H${x + w - rx}A${rx} ${ry} 0 0 1 ${x + w} ${y + ry}V${y + h - ry}A${rx} ${ry} 0 0 1 ${x + w - rx} ${y + h}H${x + rx}A${rx} ${ry} 0 0 1 ${x} ${y + h - ry}V${y + ry}A${rx} ${ry} 0 0 1 ${x + rx} ${y}Z`;
    }
    default: return N.attr(e[I], 'd') || '';
  }
};
const shapeIn = (e, p, line) => {
  const P = new DOMPoint(p?.x, p?.y), c = new OffscreenCanvas(1, 1).getContext('2d'), s = getComputedStyle(e), path = new Path2D(shapePath(e));
  if (!line) return c.isPointInPath(path, P.x, P.y, s.fillRule);
  c.lineWidth = parseFloat(s.strokeWidth) || 0; if (!(parseFloat(s.strokeWidth) > 0)) return false;
  c.lineCap = s.strokeLinecap; c.lineJoin = s.strokeLinejoin; c.miterLimit = +s.strokeMiterlimit; if (s.strokeDasharray !== 'none') { c.setLineDash(s.strokeDasharray.split(',').map(parseFloat)); c.lineDashOffset = parseFloat(s.strokeDashoffset) || 0; } return c.isPointInStroke(path, P.x, P.y);
};
def(SVGGeometryElement.prototype, {
  isPointInFill(p = {}) { return shapeIn(this, p, false); }, isPointInStroke(p = {}) { return shapeIn(this, p, true); },
  getTotalLength() { return N.pathLen(shapePath(this), -1)[0]; }, getPointAtLength(l) { const p = N.pathLen(shapePath(this), +l); return new DOMPoint(p[1], p[2]); },
});
// ---- the drawing itself, and what moves in it.
consts(SVGSVGElement, 'SVG_ZOOMANDPAN_', 'UNKNOWN DISABLE MAGNIFY'); consts(svgProto.view, 'SVG_ZOOMANDPAN_', 'UNKNOWN DISABLE MAGNIFY');
const panOf = { get zoomAndPan() { return N.attr(this[I], 'zoomAndPan') === 'disable' ? 1 : 2; }, set zoomAndPan(v) { v = enumOf(v); if (v === 1 || v === 2) setAttr(this, 'zoomAndPan', v === 1 ? 'disable' : 'magnify'); } };
def(SVGSVGElement.prototype, panOf); def(svgProto.view.prototype, panOf);
def(SVGSVGElement.prototype, {
  get currentScale() { return this._cs ?? 1; }, set currentScale(v) { hide(this, '_cs', +v); }, get currentTranslate() { return this._ct || (hide(this, '_ct', new DOMPoint()), this._ct); },
  createSVGNumber() { return numberOf(0); }, createSVGLength() { return lengthOf(this, 'x', '0'); }, createSVGAngle() { return made1(SVGAngle, [null, '0']); },
  suspendRedraw(ms) { return 1; }, unsuspendRedraw(id) { }, unsuspendRedrawAll() { }, forceRedraw() { }, deselectAll() { selection.removeAllRanges(); },
  pauseAnimations() { hide(this, '_pa', true); N.smil(this[I], 2, 0); }, unpauseAnimations() { hide(this, '_pa', false); N.smil(this[I], 3, 0); }, animationsPaused() { return !!this._pa; },
  getCurrentTime() { return N.smil(this[I], 0, 0); }, setCurrentTime(s) { s = Math.fround(+s); if (!isFinite(s)) throw new TypeError('The provided float value is non-finite.'); N.smil(this[I], 1, Math.max(0, s)); },
});
const smil = named.SVGAnimationElement, seconds = t => { const m = /^\s*(\d+(?:\.\d+)?)\s*(h|min|s|ms|)\s*$/.exec(t || ''); return m ? m[1] * { h: 3600, min: 60, s: 1, '': 1, ms: .001 }[m[2]] : NaN; };
def(smil.prototype, {
  get targetElement() { const h = N.attr(this[I], 'href') || N.attr(this[I], 'xlink:href'); return h ? h[0] === '#' ? idIn(this, h.slice(1)) : null : this.parentElement; },
  getStartTime() { const t = N.smil(this[I], 6, 0); if (isNaN(t)) throw new DOMException('No current interval.', 'InvalidStateError'); return t; }, getCurrentTime() { const s = this.ownerSVGElement; return s ? s.getCurrentTime() : 0; },
  getSimpleDuration() { const t = seconds(N.attr(this[I], 'dur')); if (isNaN(t)) throw new DOMException('The simple duration is not determined on the given element.', 'NotSupportedError'); return t; },
  beginElement() { N.smil(this[I], 4, 0); }, beginElementAt(s) { N.smil(this[I], 4, +s || 0); }, endElement() { N.smil(this[I], 5, 0); }, endElementAt(s) { N.smil(this[I], 5, +s || 0); },
});
addHandlers(smil.prototype, ['begin', 'end', 'repeat']);
}
