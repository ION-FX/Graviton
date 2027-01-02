// DOM and web platform classes on top of the native primitives in `N`.
// Every node is a NodeId on the native side; wrappers are created on demand.
(function (N, G) {
'use strict';
// No script can see these keys, or it could make an object that stands for any node or an event that seems to be real. So
// never hand one of them, or `wrap`, to a function that a page can replace.
const { secret } = N, { hasOwn, defineProperty, assign: assignTo } = Object;
const I = secret('id'), L = secret('listeners'), S = secret('state'), CH = secret('children'), CL = secret('classes'), CN = secret('nodes'), OBS = secret('observed'), ST = secret('style');
// For what is in another window, see `moves.js`: where that is, the same for a proxy, and where the class of a custom element is.
const TO = secret('to'), ME = secret('proxy'), BY = secret('class');
// The wrappers by the numbers of their nodes, without holes.
const W = [];
const F = N.F;
// Everything that the language itself brings along, before anything of the web is added.
const atFirst = Object.getOwnPropertyNames(G), bare = N.inWorker === null ? null : new Set(atFirst);
// `hide(o, k, v)` gives `o` a property that nobody lists, `def(o, props)` several. `prop(o, k, get, set)`
// is listed.
// `seen(o, k)` and `there(o, k)` are `o[k]` and `k in o` in the handlers of proxies: as whoever asks the proxy sees it. What a
// page has changed of the browser's classes is only there for the page.
const { hide, def, prop, seen, there } = F;
// What objects that have been `F.placed` have under numbers, without keeping it there: `_at` tells what is at one, or
// how much there is for -1.
F.places(function (i) { return this._at(i); });
// Attributes that the instances of a class keep in `_name`, without anybody seeing that. If there is no `to`, which makes
// a value of what a page wants to put there, only this script can change them: `this.name = 1` does it.
const kept = (C, l, to) => { for (const k of l.split(' ')) { const s = F.inner(k); F.kept(C.prototype, k, to && Object.getOwnPropertyDescriptor({ set [k](v) { this[s] = to(v); } }, k).set); } };
const tagProto = Object.create(null);
const defined = new Map(), tagOf = new Map(), upgrading = [];
// Whether there can be custom elements: some have been defined here, or have come from another window.
let living = false;
const str = v => v === null ? 'null' : String(v);

const wrap = id => id ? W[id] ?? make(id) : null;
const keep = (id, w) => { for (let i = W.length; i < id; i++) W[i] = undefined; W[id] = w; };
const make = id => born(id, protoOf(id));
function protoOf(id) {
  let p;
  switch (N.type(id)) {
    case 1: {
      const ns = N.ns(id);
      p = ns === 0 ? htmlProto(N.tag(id)) : ns === 1 ? (svgProto[N.tag(id)] || SVGElement).prototype : (ns === 2 ? MathMLElement : Element).prototype;
      break;
    }
    case 3: p = Text.prototype; break;
    case 4: p = CDATASection.prototype; break;
    case 7: p = ProcessingInstruction.prototype; break;
    case 8: p = Comment.prototype; break;
    case 9: p = (id === N.doc || N.docKind(id, false) === 'text/html' ? HTMLDocument : XMLDocument).prototype; break;
    case 10: p = DocumentType.prototype; break;
    default: p = N.host(id) ? ShadowRoot.prototype : DocumentFragment.prototype;
  }
  return p;
}
const htmlProto = t => (tagProto[t] || (t.includes('-') ? HTMLElement : HTMLUnknownElement)).prototype;
function born(id, p) {
  let w = Object.create(p);
  w[I] = id;
  if (p === FormProto) w = new Proxy(w, formParts); else if (p === SelectProto) w = new Proxy(w, selectParts); else if (p === HTMLDocument.prototype || p === XMLDocument.prototype) Object.defineProperty(w, 'location', docPlace);
  keep(id, w);
  return w;
}
// Puts native functions in the place of getters and methods.
const native = (o, get, fns = '') => {
  for (const k of get ? get.split(' ') : []) { const d = Object.getOwnPropertyDescriptor(o, k); Object.defineProperty(o, k, { get: F['get ' + k], set: F['set ' + k] || (d && d.set), enumerable: false, configurable: true }); }
  for (const k of fns ? fns.split(' ') : []) hide(o, k, F[k]);
};
// Extensions have scripts in the same document, each in a world of its own that has none of the objects
// of the others (`worlds.rs`). `away`: this is such a world, and not that of the page, which is where the
// document gets changed. `apart`: there are other worlds.
const away = N.world > 0, BASE = N.world * 0x1000000;
let apart = away;
// The next number for something that this world waits for. After the last one it begins again: the others are not ours.
const after = n => n + 1 < BASE + 0x1000000 ? n + 1 : BASE + 1;
const change = (...a) => N.far(0, 'change', a);
const ids = n => { if (n == null || n[I] === undefined) throw new TypeError('parameter is not of type \'Node\''); return n[I]; };
const wraps = a => { const l = []; for (let i = 0; i < a.length; i++) l[i] = wrap(a[i]); return l; };
// The form, picture or the like with a name, or the list of them.
const byName = k => { const l = [...document.getElementsByName(k)].filter(e => e instanceof HTMLElement && /^(form|img|embed|object)$/.test(e.localName) && e.getAttributeNS(null, 'name') === k); return l.length > 1 ? mkList(l) : l[0]; };

// ---------------------------------------------------------------- events
// Every event has this one itself, so that nobody can put something else in its place on the prototype.
const trust = { __proto__: null, get: Object.getOwnPropertyDescriptor({ get isTrusted() { return this[S].trusted; } }, 'isTrusted').get, enumerable: true, configurable: false };
class Event {
  constructor(type, o) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
    if (o === undefined || o === null) o = {}; else if (typeof o !== 'object' && typeof o !== 'function') throw new TypeError("Failed to construct 'Event': The provided value is not of type 'EventInit'.");
    this[S] = { type: String(type), bubbles: !!o.bubbles, cancelable: !!o.cancelable, composed: !!o.composed, target: null, cur: null, phase: 0, stop: false, now: false, prevented: false, time: N.now(), path: null, win: false, trusted: false, passive: false, raw: false };
    defineProperty(this, 'isTrusted', trust);
  }
  get type() { return this[S].type; }
  get bubbles() { return this[S].bubbles; }
  get cancelable() { return this[S].cancelable; }
  get composed() { return this[S].composed; }
  get target() { return this[S].target; }
  get srcElement() { return this[S].target; }
  get currentTarget() { return this[S].cur; }
  get eventPhase() { return this[S].phase; }
  get defaultPrevented() { return this[S].prevented; }
  get timeStamp() { return this[S].time; }
  get returnValue() { return !this[S].prevented; }
  set returnValue(v) { if (!v) this.preventDefault(); }
  get cancelBubble() { return this[S].stop; }
  set cancelBubble(v) { if (v) this[S].stop = true; }
  preventDefault() { const s = this[S]; if (s.cancelable && !s.passive) s.prevented = true; }
  stopPropagation() { this[S].stop = true; }
  stopImmediatePropagation() { this[S].stop = this[S].now = true; }
  composedPath() {
    const s = this[S], p = s.path;
    if (p === null) return s.cur ? [s.cur] : [];
    // What is in a closed tree is only for those who are in there as well.
    const from = s.cur && s.cur[I] || 0, l = []; for (let i = 0; i < p.length; i += 2) if (!shadows || !N.hides(p[i], from)) l[l.length] = wrap(p[i]);
    if (s.win) l[l.length] = G;
    return l;
  }
  initEvent(t, b = false, c = false) { t = String(t); const s = this[S]; if (s.phase === 0) assignTo(s, { type: t, bubbles: !!b, cancelable: !!c, target: null, stop: false, now: false, prevented: false, trusted: false, raw: false }); }
}
for (const [k, v] of [['NONE', 0], ['CAPTURING_PHASE', 1], ['AT_TARGET', 2], ['BUBBLING_PHASE', 3]]) { Event[k] = v; hide(Event.prototype, k, v); }
// The fields of an event are in its state too, with a dollar in front.
const fieldGets = {}, fieldOf = f => fieldGets[f] || (fieldGets[f] = function () { return this[S][f]; });
// The type of a field follows from what it is without being given. These numbers are whole.
const WHOLE = /^(detail|buttons?|location|(key|char)Code|(line|col)no|pointerId|twist|tilt[XY]|code|deltaMode|persistentDeviceId)$/;
const real = (v, k, name) => { v = +v; if (!Number.isFinite(v)) throw new TypeError(`Failed to construct '${name}': Failed to read the '${k}' property: The provided double value is non-finite.`); return v; };
const typed = { number: (v, k, name) => name !== 'CustomEvent' && WHOLE.test(k) ? v | 0 : real(v, k, name), string: v => String(v), boolean: v => !!v };
const isWin = v => v === G || typeof v === 'object' && v !== null && !!(brRefs.get(v) || {}).win;
const evClass = (name, base, fields, extra, more) => {
  const ks = Object.keys(fields), at = ks.map(k => '$' + k), as = ks.map(k => k === 'view' || k === 'relatedTarget' ? (v, k) => { if (v !== null && !(k === 'view' ? isWin(v) : v instanceof EventTarget || isWin(v) || foreign(v))) throw new TypeError(`Failed to construct '${name}': Failed to read the '${k}' property: it is not of the right type.`); return v; } : k === 'code' && name === 'KeyboardEvent' ? typed.string : typed[typeof fields[k]]);
  const C = { [name]: class extends base {
    constructor(t, o = undefined) { super(t, o); o = o || {}; const s = this[S]; for (let i = 0; i < ks.length; i++) { const k = ks[i], v = o[k]; s[at[i]] = v === undefined ? fields[k] : as[i] ? as[i](v, k, name) : v; } if (more) more(s, o); }
  } }[name];
  ks.forEach((k, i) => prop(C.prototype, k, fieldOf(at[i])));
  if (extra) def(C.prototype, extra);
  return C;
};
const SecurityPolicyViolationEvent = evClass('SecurityPolicyViolationEvent', Event, { documentURI: '', referrer: '', blockedURI: '', violatedDirective: '', effectiveDirective: '', originalPolicy: '', sourceFile: '', sample: '', disposition: 'enforce', statusCode: 0, lineNumber: 0, columnNumber: 0 });
// What has to be given to make one.
const mustHave = (name, ...l) => (s, o) => { for (const k of l) if (o[k] === undefined) throw new TypeError(`Failed to construct '${name}': Failed to read the '${k}' property from '${name}Init': Required member is undefined.`); };
const FormDataEvent = evClass('FormDataEvent', Event, { formData: null }, null, mustHave('FormDataEvent', 'formData'));
const CustomEvent = evClass('CustomEvent', Event, { detail: null }, { initCustomEvent(t, b = false, c = false, d = null) { this.initEvent(t, b, c); if (this[S].phase === 0) this[S].$detail = d; } });
const UIEvent = evClass('UIEvent', Event, { detail: 0, view: null }, { get which() { return this._wh; }, get _wh() { return this._which || 0; }, initUIEvent(t, b = false, c = false, view = null, detail = 0) { if (view !== null && !isWin(view)) throw new TypeError("Failed to execute 'initUIEvent' on 'UIEvent': parameter 4 is not of type 'Window'."); this.initEvent(t, b, c); if (this[S].phase === 0) assignTo(this[S], { $view: view, $detail: detail | 0 }); } });
const mods = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
// The keys that are only known by this function, by what they are called for the constructor.
const moreMods = ['AltGraph', 'CapsLock', 'Fn', 'FnLock', 'Hyper', 'NumLock', 'ScrollLock', 'Super', 'Symbol', 'SymbolLock'];
const modState = { getModifierState(k) { k = String(k); return { Control: this.ctrlKey, Shift: this.shiftKey, Alt: this.altKey, Meta: this.metaKey }[k] || (this[S].mods || '').includes(' ' + k + ' '); } };
const withMods = C => class extends C { constructor(t, o = undefined) { super(t, o); if (o) { const l = moreMods.filter(k => o['modifier' + k]); if (l.length) this[S].mods = ' ' + l.join(' ') + ' '; } } };
// Where the element that others are placed by begins: the target itself or the next one around it that has a `position`.
const layerOf = (e, side, by) => { for (; e instanceof Element; e = e.parentElement) if (getComputedStyle(e).position !== 'static') return e.getBoundingClientRect()[side] + by; return 0; };
const MouseEvent = evClass('MouseEvent', UIEvent, { clientX: 0, clientY: 0, screenX: 0, screenY: 0, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0, ...mods }, {
  get x() { return this.clientX; }, get y() { return this.clientY; },
  get pageX() { return this.clientX + G.scrollX; }, get pageY() { return this.clientY + G.scrollY; },
  get offsetX() { const t = this.target; return t && t.getBoundingClientRect ? this.clientX - t.getBoundingClientRect().left - (t.clientLeft || 0) : this.clientX; },
  get offsetY() { const t = this.target; return t && t.getBoundingClientRect ? this.clientY - t.getBoundingClientRect().top - (t.clientTop || 0) : this.clientY; },
  get layerX() { return this.pageX - layerOf(this.target, 'left', G.scrollX); }, get layerY() { return this.pageY - layerOf(this.target, 'top', G.scrollY); }, get _wh() { return !this.buttons && /^mouse(move|over|out|enter|leave)$/.test(this.type) ? 0 : this.button + 1; }, ...modState,
  initMouseEvent(t, b = false, c = false, view = null, detail = 0, sx = 0, sy = 0, x = 0, y = 0, ctrl, alt, shift, meta, button = 0, rel = null) { this.initUIEvent(t, b, c, view, detail); if (this[S].phase === 0) assignTo(this[S], { $screenX: sx, $screenY: sy, $clientX: x, $clientY: y, $ctrlKey: !!ctrl, $altKey: !!alt, $shiftKey: !!shift, $metaKey: !!meta, $button: button, $relatedTarget: rel }); },
});
const PointerEvent = evClass('PointerEvent', MouseEvent, { pointerId: 0, width: 1, height: 1, pressure: 0, tangentialPressure: 0, tiltX: 0, tiltY: 0, twist: 0, altitudeAngle: Math.PI / 2, azimuthAngle: 0, persistentDeviceId: 0, pointerType: '', isPrimary: false }, {
  // One event stands for all the places the pointer was at since the last one. Each of them is an event of its own here.
  getCoalescedEvents() {
    const s = this[S]; if (!s.trusted || !/^pointer(move|rawupdate)$/.test(s.type)) return [...s.all || []];
    if (!s.all) { const p = s.places || [s.$clientX, s.$clientY, s.$screenX, s.$screenY, s.$movementX, s.$movementY]; s.all = []; for (let i = 0; i < p.length; i += 6) { const e = new PointerEvent(s.type); assignTo(e[S], { ...s, bubbles: false, cancelable: false, cur: null, phase: 0, stop: false, now: false, prevented: false, path: null, places: null, all: [], $clientX: p[i], $clientY: p[i + 1], $screenX: p[i + 2], $screenY: p[i + 3], $movementX: p[i + 4], $movementY: p[i + 5] }); s.all[i / 6] = e; } }
    return [...s.all];
  }, getPredictedEvents() { return [...this[S].next || []]; },
}, (s, o) => { for (const [k, to] of [['coalescedEvents', 'all'], ['predictedEvents', 'next']]) { const v = o[k]; if (v === undefined) continue; s[to] = [...v]; for (const e of s[to]) if (!(e instanceof PointerEvent)) throw new TypeError(`Failed to construct 'PointerEvent': Failed to read the '${k}' property from 'PointerEventInit': Failed to convert value to 'PointerEvent'.`); } });
if (!N.secure()) { delete PointerEvent.prototype.getCoalescedEvents; delete PointerEvent.prototype.getPredictedEvents; }
const WheelEvent = evClass('WheelEvent', MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }, { get wheelDelta() { return -this.deltaY * 1.2 || 0; }, get wheelDeltaY() { return -this.deltaY * 1.2 || 0; }, get wheelDeltaX() { return -this.deltaX * 1.2 || 0; } });
class DataTransferItem {
  constructor(l, i) { hide(this, '_l', l); hide(this, '_i', i); }
  get kind() { return this._i.file ? 'file' : 'string'; } get type() { return this._i.type; }
  getAsString(f) { if (!this._i.file && f) { const v = this._i.data; queueMicrotask(() => f(v)); } } getAsFile() { return this._i.file instanceof File ? this._i.file : null; } webkitGetAsEntry() { const f = this.getAsFile(); return f && fileEntry(f); }
}
class DataTransferItemList {
  constructor(t) { hide(this, '_t', t); F.placed(this); } get length() { return this._t._d.length; } _at(i) { const l = this._t._d; return i < 0 ? l.length : l[i] && new DataTransferItem(this, l[i]); }
  add(d, t) { if (typeof d === 'string') this._t.setData(t, d); else this._t._d.push({ type: d.type, file: d }); return new DataTransferItem(this, this._t._d.at(-1)); }
  remove(i) { this._t._fl = null; this._t._d.splice(i, 1); } clear() { this._t._fl = null; this._t._d.length = 0; }
}
hide(DataTransferItemList.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
const dtType = t => { t = String(t).toLowerCase(); return t === 'text' ? 'text/plain' : t === 'url' ? 'text/uri-list' : t; };
class DataTransfer {
  constructor() { hide(this, '_d', []); hide(this, '_e', 'none'); hide(this, '_a', 'uninitialized'); }
  get dropEffect() { return this._e; } set dropEffect(v) { if (['none', 'copy', 'link', 'move'].includes(v)) this._e = v; }
  get effectAllowed() { return this._a; } set effectAllowed(v) { if (['none', 'copy', 'copyLink', 'copyMove', 'link', 'linkMove', 'move', 'all', 'uninitialized'].includes(v)) this._a = v; }
  get types() { const l = this._d.filter(i => !i.file).map(i => i.type); if (this._d.some(i => i.file)) l.push('Files'); return Object.freeze(l); }
  get files() { return this._fl || (this._fl = listOf(FileList, this._d.filter(i => i.file instanceof File).map(i => i.file))); } get items() { return new DataTransferItemList(this); }
  getData(t) { const i = this._d.find(i => !i.file && i.type === dtType(t)); return !i ? '' : String(t).toLowerCase() === 'url' ? i.data.split(/\r?\n/).find(l => l && l[0] !== '#') || '' : i.data; }
  setData(t, v) { this._fl = null; t = dtType(t); const i = this._d.find(i => !i.file && i.type === t); if (i) i.data = String(v); else this._d.push({ type: t, data: String(v) }); }
  clearData(t) { this._fl = null; hide(this, '_d', t === undefined ? this._d.filter(i => i.file) : this._d.filter(i => i.file || i.type !== dtType(t))); }
  setDragImage() { }
}
// What is being dragged across the page right now.
let carried = null;
const DragEvent = evClass('DragEvent', MouseEvent, { dataTransfer: null });
const effects = { none: [], copy: ['copy'], link: ['link'], move: ['move'], copyLink: ['copy', 'link'], copyMove: ['copy', 'move'], linkMove: ['link', 'move'] };
// Whether the source of the drag allows what the page wants to do with it.
const takes = () => !!carried && carried._e !== 'none' && (!effects[carried._a] || effects[carried._a].includes(carried._e));
function carry(t, target) {
  if (t === 'dragstart') {
    carried = new DataTransfer(); const l = target && target.closest && target.closest('a[href],img');
    if (l) carried.setData('text/uri-list', l.href || l.src);
  } else if (t === 'dragenter' || t === 'dragover') carried._e = (effects[carried._a] || ['copy'])[0] || 'none';
  return carried;
}
const KeyboardEvent = evClass('KeyboardEvent', UIEvent, { key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, ...mods }, { get _wh() { return this.keyCode; }, ...modState, initKeyboardEvent(t, b = false, c = false, view = null, key = '', loc = 0, ctrl, alt, shift, meta) { this.initUIEvent(t, b, c, view); if (this[S].phase === 0) assignTo(this[S], { $key: String(key), $location: loc, $ctrlKey: !!ctrl, $altKey: !!alt, $shiftKey: !!shift, $metaKey: !!meta }); } });
const InputEvent = evClass('InputEvent', UIEvent, { data: null, inputType: '', isComposing: false, dataTransfer: null }, { getTargetRanges() { return this._r || []; } });
const FocusEvent = evClass('FocusEvent', UIEvent, { relatedTarget: null });
class Touch {
  constructor(o) {
    if (!o || o.identifier === undefined || !(o.target instanceof EventTarget)) throw new TypeError(`Failed to construct 'Touch': Failed to read the '${o && o.identifier !== undefined ? 'target' : 'identifier'}' property from 'TouchInit': Required member is undefined.`);
    this._identifier = o.identifier | 0; this._target = o.target; for (const k of ['screenX', 'screenY', 'clientX', 'clientY', 'pageX', 'pageY', 'radiusX', 'radiusY', 'rotationAngle', 'force']) this['_' + k] = o[k] === undefined ? 0 : real(o[k], k, 'Touch');
  }
}
kept(Touch, 'identifier target screenX screenY clientX clientY pageX pageY radiusX radiusY rotationAngle force');
class TouchList { item(i) { return this[i >>> 0] ?? null; } }
kept(TouchList, 'length'); hide(TouchList.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
const touchList = l => { const t = Object.create(TouchList.prototype); l = [...l]; l.forEach((x, i) => { if (!(x instanceof Touch)) throw new TypeError("Failed to construct 'TouchEvent': Failed to convert value to 'Touch'."); t[i] = x; }); t._length = l.length; return t; };
const TouchEvent = evClass('TouchEvent', UIEvent, { touches: null, targetTouches: null, changedTouches: null, ...mods }, null, (s, o) => { for (const k of ['touches', 'targetTouches', 'changedTouches']) s['$' + k] = touchList(o[k] ?? []); });
const CompositionEvent = evClass('CompositionEvent', UIEvent, { data: '' }, { initCompositionEvent(t, b = false, c = false, view = null, data = '') { this.initUIEvent(t, b, c, view); if (this[S].phase === 0) this[S].$data = String(data); } });
// Only `createEvent` makes these.
const TextEvent = class TextEvent extends UIEvent { constructor(k) { if (k !== S) throw new TypeError('Illegal constructor'); super(''); this[S].$data = ''; } get data() { return this[S].$data; } initTextEvent(t, b = false, c = false, view = null, data = 'undefined') { this.initUIEvent(t, b, c, view); if (this[S].phase === 0) this[S].$data = String(data); } };
const ClipboardEvent = evClass('ClipboardEvent', Event, { clipboardData: null });
const MessageEvent = evClass('MessageEvent', Event, { data: null, origin: '', lastEventId: '', source: null, ports: Object.freeze([]) }, { initMessageEvent(t, b = false, c = false, data = null, origin = '', id = '', source = null, ports = []) { this.initEvent(t, b, c); if (this[S].phase === 0) assignTo(this[S], { $data: data, $origin: String(origin), $lastEventId: String(id), $source: source, $ports: Object.freeze([...ports]) }); } });
const ErrorEvent = evClass('ErrorEvent', Event, { message: '', filename: '', lineno: 0, colno: 0, error: undefined });
const PromiseRejectionEvent = evClass('PromiseRejectionEvent', Event, { promise: null, reason: undefined }, null, mustHave('PromiseRejectionEvent', 'promise'));
const PopStateEvent = evClass('PopStateEvent', Event, { state: null, hasUAVisualTransition: false });
const HashChangeEvent = evClass('HashChangeEvent', Event, { oldURL: '', newURL: '' });
const PageTransitionEvent = evClass('PageTransitionEvent', Event, { persisted: false });
// This one, too.
const BeforeUnloadEvent = class BeforeUnloadEvent extends Event { constructor(k, t = '', o = undefined) { if (k !== S) throw new TypeError('Illegal constructor'); super(t, o); } get returnValue() { return this[S].text || ''; } set returnValue(v) { this[S].text = String(v); } };
const ProgressEvent = evClass('ProgressEvent', Event, { lengthComputable: false, loaded: 0, total: 0 });
const StorageEvent = evClass('StorageEvent', Event, { key: null, oldValue: null, newValue: null, url: '', storageArea: null }, { initStorageEvent(t, b = false, c = false, key = null, old = null, now = null, url = '', area = null) { this.initEvent(t, b, c); if (this[S].phase === 0) assignTo(this[S], { $key: key, $oldValue: old, $newValue: now, $url: String(url), $storageArea: area }); } });
const SubmitEvent = evClass('SubmitEvent', Event, { submitter: null });
const CloseEvent = evClass('CloseEvent', Event, { wasClean: false, code: 0, reason: '' });
// Who sent it, if somebody asks.
const animOf = { get animation() { const s = this[S]; if (s.ofNo) { const [no, id] = s.ofNo; s.ofNo = null; s.anim = styles.get(no) ?? styled(id, false).find(a => a._num === no) ?? styleOver(wrap(id), no, s); } return s.anim ?? null; } }, animGiven = (s, o) => { if (o.animation != null) { if (!(o.animation instanceof Animation_)) throw new TypeError("Failed to read the 'animation' property: Failed to convert value to 'Animation'."); s.anim = o.animation; } };
const TransitionEvent = evClass('TransitionEvent', Event, { propertyName: '', elapsedTime: 0, pseudoElement: '' }, animOf, animGiven);
const AnimationEvent = evClass('AnimationEvent', Event, { animationName: '', elapsedTime: 0, pseudoElement: '' }, animOf, animGiven);
const MediaQueryListEvent = evClass('MediaQueryListEvent', Event, { matches: false, media: '' });
const ToggleEvent = evClass('ToggleEvent', Event, { oldState: '', newState: '', source: null });
const TrackEvent = evClass('TrackEvent', Event, { track: null });
const FontFaceSetLoadEvent = evClass('FontFaceSetLoadEvent', Event, { fontfaces: null }, null, (s, o) => { s.$fontfaces = Object.freeze([...o.fontfaces ?? []]); });
for (const [C, p, l] of [[WheelEvent, 'DOM_DELTA_', ['PIXEL', 'LINE', 'PAGE']], [KeyboardEvent, 'DOM_KEY_LOCATION_', ['STANDARD', 'LEFT', 'RIGHT', 'NUMPAD']]]) l.forEach((k, i) => { C[p + k] = i; hide(C.prototype, p + k, i); });
const evs = { DataTransfer, DataTransferItem, DataTransferItemList, Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, WheelEvent, DragEvent, KeyboardEvent, InputEvent, FocusEvent, TouchEvent, CompositionEvent, TextEvent, ClipboardEvent, MessageEvent, ErrorEvent, PromiseRejectionEvent, PopStateEvent, HashChangeEvent, PageTransitionEvent, SecurityPolicyViolationEvent, BeforeUnloadEvent, ProgressEvent, StorageEvent, SubmitEvent, CloseEvent, TransitionEvent, AnimationEvent, MediaQueryListEvent, ToggleEvent, TrackEvent, FontFaceSetLoadEvent, Touch, TouchList };

// Where an error was thrown, going by its trace.
// What a script has made is in no file, and then it is said to be in the page.
const placeOf = (e, file) => { const m = e && typeof e.stack === 'string' && /^ +at (?:.*\()?((?:https?|blob|data|file|graviton):[^\s()]*?|<anonymous>(?=:\d)):(\d+)(?::(\d+))?\)?$/m.exec(e.stack); return m ? [m[1] === '<anonymous>' ? file || N.baseUrl() : m[1], +m[2], +(m[3] || 0)] : null; };
// `file` is the script that could not be run, for errors without a trace.
function report(e, file) {
  if (reporting) return N.log('error', fmt(e));
  reporting = true;
  try {
    const at = placeOf(e, file), [filename, lineno, colno] = at || [file || '', 0, 0], message = e && e.message ? (e.name || 'Error') + ': ' + e.message : String(e), all = fmt(e) + (at || !file ? '' : ' in ' + file);
    const ev = new ErrorEvent('error', { message, error: e, filename, lineno, colno, cancelable: true }); ev[S].near = true;
    if (!deliver(G, ev)) N.log('caught', 'Uncaught, but the page knows: ' + all);
    else if (N.inWorker === null) N.log('error', 'Uncaught ' + all);
    else N.workerError(message, filename, lineno, all);
  } finally { reporting = false; }
}
let reporting = false;
// The same for a script of another origin, as the native side knows: the page was given that file to run it, not to
// read it, and what goes wrong in it tells what it says. So the user gets to know, and the page only that there was
// something. Only what the error has of its own is read: nothing that a page can replace must get hold of it.
const { getOwnPropertyDescriptor: ownDesc, hasOwn: ownHas } = Object;
function reportFar(e, file) {
  const d = e !== null && typeof e === 'object' ? ownDesc(e, 'message') : undefined;
  N.log('error', 'Uncaught ' + (d && ownHas(d, 'value') && typeof d.value === 'string' ? d.value : 'error') + ' in ' + file + ', a script of another origin');
  if (reporting) return; reporting = true;
  try { if (deliver(G, new ErrorEvent('error', { message: 'Script error.', error: null, cancelable: true })) && N.inWorker !== null) N.workerError('Script error.', '', 0, 'Script error.'); } finally { reporting = false; }
}
const fmt = e => e && e.stack !== undefined && e.message !== undefined ? e.stack && String(e.stack).includes(e.message) ? String(e.stack) : `${e.name}: ${e.message}\n${e.stack}` : inspect(e);

// Listeners are lists by type. Most types that pages send have none anywhere; `added` counts
// the listeners there have been, to notice new ones.
const heard = new Set();
let added = 0, shadows = false;
const none = l => l === undefined || l.length === 0;
class EventTarget {
  addEventListener(type, fn, o) {
    if (fn != null && typeof fn !== 'function' && typeof fn !== 'object') throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': parameter 2 is not of type 'Object'.");
    const t = this == null ? G : this, more = typeof o === 'object' && o !== null || typeof o === 'function';
    const cap = more ? !!o.capture : !!o, once = more && !!o.once, slow = more ? o.passive : undefined, sig = more ? o.signal : undefined;
    if (sig !== undefined && !(sig instanceof AbortSignal)) throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': member signal is not of type AbortSignal.");
    if (fn == null) return;
    const m = t[L] || hide(t, L, Object.create(null))[L];
    type = String(type);
    const l = m[type] || (m[type] = []);
    for (let i = 0; i < l.length; i++) if (l[i].fn === fn && l[i].cap === cap) return;
    if (sig && sig.aborted) return;
    l.push({ fn, cap, once, passive: slow === undefined ? slow : !!slow, gone: false });
    added++; if (type in newNames) this.addEventListener(newNames[type], noop);
    if (type === 'change' && t._listens !== undefined) t._listens();
    if (!heard.has(type)) { heard.add(type); N.listens(type); }
    if (type === 'slotchange') queueMicrotask(() => slotLook(t));
    if (sig) sig.addEventListener('abort', () => t.removeEventListener(type, fn, cap));
  }
  removeEventListener(type, fn, o) {
    const t = this == null ? G : this, m = t[L];
    if (!m) return;
    const cap = typeof o === 'object' && o !== null ? !!o.capture : !!o, l = m[type = String(type)];
    if (!l) return;
    for (let i = 0; i < l.length; i++) if (l[i].fn === fn && l[i].cap === cap) { l[i].gone = true; m[type] = l.filter((_, k) => k !== i); return; }
  }
  dispatchEvent(ev) {
    if (!(ev instanceof Event)) throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
    const t = this == null ? G : this; if (ev[S].raw) throw new DOMException("Failed to execute 'dispatchEvent' on 'EventTarget': The event provided is uninitialized.", 'InvalidStateError'); if (ev[S].phase === 0) ev[S].trusted = false;
    if (ev instanceof MouseEvent && ev.type === 'click' && t instanceof Element && (ev.bubbles || /^(a|area|button|input|label|summary)$/.test(t.localName))) {
      if (clicked(t, ev)) return !ev[S].prevented;
    }
    return dispatch(t, ev);
  }
}
// The click that a script sends: it does what a click does, with this event. Whatever goes wrong on the way, nothing may be
// left of it, or the next event of the page, of any kind, would be this click. Returns whether the event was sent.
let given = null;
function clicked(t, ev) { const id = t[I]; given = ev; try { N.click(id); return given === null; } finally { given = null; } }
// Whether an event comes from outside, not from a script that is still running. Then promises get
// their turn after each listener, while the event is still `window.event`.
let outer = false;
const outside = f => { const was = outer; outer = true; try { return f(); } finally { outer = was; } };
// The same for a function of the page that is called from outside, as for a frame or by an observer.
function callPage(f, self, ...args) { const was = outer; outer = false; try { return Reflect.apply(f, self, args); } catch (e) { reportOf(f, e); } finally { if (was) N.settle(); outer = was; } }
// The event that listeners are being told of, `window.event`.
let current;
// Counts what listeners have thrown.
let threw = 0;
// Old names of events, told to those who listen to them if nobody at the same place does to the new one.
const oldNames = { animationstart: 'webkitAnimationStart', animationiteration: 'webkitAnimationIteration', animationend: 'webkitAnimationEnd', transitionend: 'webkitTransitionEnd' }, newNames = { __proto__: null }, mixed = { __proto__: null }, noop = () => { };
for (const k in oldNames) { newNames[oldNames[k]] = k; mixed[oldNames[k].toLowerCase()] = oldNames[k]; }
// Listeners at the top of the page do not hold up scrolling unless they say so.
const swift = (t, type) => (type === 'wheel' || type === 'mousewheel' || type === 'touchstart' || type === 'touchmove') && (t === G || t === document || t === document.documentElement || t === document.body);
// How many events are on their way through the tree. A node that goes to another window meanwhile stays on the way.
// `left` has the objects of such nodes by their old numbers, and the listeners that they had: they still get it.
let ways = 0, left = null;
const heardBy = t => left === null ? t[L] : t[L] ?? left.get(t), wasAt = id => left === null ? wrap(id) : left.get(id)?.w || wrap(id);
function fire(t, ev, cap, both) {
  const s = ev[S], type = s.type; let l = left === null ? t[L] && t[L][type] : heardBy(t)?.[type];
  if (s.trusted && type in oldNames && (!l || !l.some(e => !e.gone && e.fn !== noop && (both || e.cap === cap)))) { l = heardBy(t)?.[oldNames[type]]; if (!l) return; s.type = oldNames[type]; try { fireAt(t, ev, cap, both, l); } finally { s.type = type; } return; }
  if (l) fireAt(t, ev, cap, both, l);
}
function fireAt(t, ev, cap, both, l) {
  const s = ev[S], seen = shadows && t[I] !== undefined && N.host(N.rootOf(t[I])) !== 0 ? undefined : ev;
  s.cur = t;
  for (let i = 0, n = l.length; i < n; i++) {
    const e = l[i];
    if (e.gone || (!both && e.cap !== cap)) continue;
    if (e.once) t.removeEventListener(s.type, e.fn, e.cap);
    s.passive = e.passive === undefined ? swift(t, s.type) : e.passive;
    const old = current, out = outer;
    outer = false;
    try {
      current = seen;
      if (typeof e.fn === 'function') e.fn.call(t, ev);
      else if (e.fn) { const f = e.fn.handleEvent; if (typeof f !== 'function') throw new TypeError("EventListener's 'handleEvent' is not a function"); f.call(e.fn, ev); }
    } catch (x) { threw++; reportOf(e.fn, x); }
    if (out) N.settle();
    outer = out;
    current = old;
    s.passive = false;
    if (s.now) return;
  }
}
// What else an event is about, like where the pointer comes from, if there are shadow trees that it can be in.
const besides = s => { const r = s.$relatedTarget; return shadows && typeof r === 'object' && r !== null && r[I] !== undefined ? r[I] : 0; };
// Nobody is to learn afterwards what is in a shadow tree.
const forget = (s, last, rel) => { if (shadows && (N.seenFrom(last, N.doc) !== last || rel !== 0 && N.seenFrom(rel, last) !== N.seenFrom(rel, N.doc))) { s.target = null; if ('$relatedTarget' in s) s.$relatedTarget = null; } };
function dispatch(t, ev) {
  const s = ev[S], type = s.type, id = t[I];
  if (s.phase) throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
  if (apart && !s.near && (id !== undefined || t === G)) { const l = N.hearers(type); if (l !== null) return dispatchAll(t, ev, l); }
  const rel = besides(s);
  if (id === undefined) { if (rel !== 0) s.$relatedTarget = wrap(N.seenFrom(rel, N.doc)); s.target = s.about || t; s.phase = 2; if (!s.stop) fire(t, ev, true); if (!s.stop) fire(t, ev, false); s.cur = null; s.phase = 0; s.stop = s.now = false; return !s.prevented; }
  if (!shadows && !heard.has(type)) { s.target = t; s.stop = s.now = false; return !s.prevented; }
  // Pairs of a node and the target as seen from there, and the window at the end.
  const way = N.path(id, s.composed, rel), n = way.length / 2, win = way[2 * n - 2] === N.doc && type !== 'load', end = win ? n + 1 : n;
  if (n === 0) return !s.prevented;
  const node = i => i === 0 ? t : i < n ? W[way[2 * i]] ?? left?.get(way[2 * i])?.w : G, seen = i => wasAt(way[2 * (i < n ? i : n - 1) + 1]);
  const tell = (i, cap) => { if (rel !== 0) s.$relatedTarget = wrap(N.seenFrom(rel, i < n ? way[2 * i] : N.doc)); s.target = seen(i); fire(node(i), ev, cap); };
  const hears = i => { const w = node(i), m = w && (left === null ? w[L] : heardBy(w)); return !!m && !none(m[type]); };
  let at = added, has = []; ways++;
  for (let i = 0; i < end; i++) has.push(hears(i));
  const now = i => at === added ? has[i] : hears(i);
  s.path = way; s.win = win;
  for (let i = end - 1; i >= 0 && !s.stop; i--) if (now(i)) { s.phase = i < n && way[2 * i] === way[2 * i + 1] ? 2 : 1; tell(i, true); }
  for (let i = 0; i < end && !s.stop; i++) {
    if (!now(i)) continue;
    const self = i < n && way[2 * i] === way[2 * i + 1];
    if (!self && !s.bubbles) continue;
    s.phase = self ? 2 : 3; tell(i, false);
  }
  s.target = seen(end - 1); if (--ways === 0) left = null; forget(s, way[2 * n - 1], rel);
  s.cur = null; s.phase = 0; s.path = null; s.stop = s.now = false;
  return !s.prevented;
}

// ---- the same with other worlds, where the listeners get an event of their own that says the same
const evNames = new Map(), evName = ev => { if (!evNames.size) for (const k in evs) evNames.set(evs[k].prototype, k); let p = ev; do p = Object.getPrototypeOf(p); while (p !== null && !evNames.has(p)); return evNames.get(p) || 'Event'; };
const NODE = 1, SELF = 2, COPY = 3, DATA = 4, WIN = 5;
// What stands for a value of this world in another one, and back.
function toFar(v) {
  if (v === null || typeof v !== 'object') return typeof v === 'function' || typeof v === 'symbol' ? null : v;
  if (v[I] !== undefined) return [NODE, v[I]];
  if (v === G) return [SELF];
  if (v instanceof DataTransfer) return [DATA, packed(v._d.map(i => ({ ...i })))[0], v._e, v._a];
  const w = brRefs.get(v); if (w && w.win && !w.inst) return [WIN, w.win];
  try { return [COPY, packed(v)[0]]; } catch { return null; }
}
function fromFar(v) {
  if (v === null || typeof v !== 'object') return v;
  switch (v[0]) {
    case NODE: return wrap(v[1]);
    case SELF: return G;
    case WIN: return windowOf(v[1]);
    case DATA: { const t = new DataTransfer(); hide(t, '_d', received(v[1]).data); hide(t, '_e', v[2]); hide(t, '_a', v[3]); return t; }
    default: return received(v[1]).data;
  }
}
let farNo = BASE;
function dispatchAll(t, ev, worlds) {
  const s = ev[S], type = s.type, id = t[I], alone = id === undefined;
  const rel = besides(s), way = alone ? NIL : N.path(id, s.composed, rel), n = way.length / 2, win = alone || way[2 * n - 2] === N.doc && type !== 'load', end = win ? n + 1 : n;
  if (!alone && n === 0) return !s.prevented;
  const no = farNo = after(farNo), far = []; let fields = null; ways++;
  for (const w of worlds) {
    const at = N.far(w, 'hears', [type, way, win]);
    if (!at) continue;
    if (fields === null) { fields = {}; for (const k of Object.keys(s)) if (k[0] === '$' && k !== '$view') fields[k] = toFar(s[k]); }
    N.far(w, 'open', [no, alone ? -1 : id, evName(ev), type, s.trusted, s.bubbles, s.cancelable, s.composed, s.time, way, win, !!s.about, fields]);
    far.push(w, new Set(at));
  }
  s.path = way; s.win = win;
  const own = i => alone || i < n && way[2 * i] === way[2 * i + 1];
  const step = (i, cap, both) => {
    s.phase = own(i) ? 2 : cap ? 1 : 3; s.target = alone ? s.about || t : wasAt(way[2 * (i < n ? i : n - 1) + 1]);
    const near = rel === 0 ? 0 : N.seenFrom(rel, i < n ? way[2 * i] : N.doc); if (near !== 0) s.$relatedTarget = wrap(near);
    const here = () => fire(i === 0 ? t : i < n ? wasAt(way[2 * i]) : G, ev, cap, both);
    // Extensions come before the page, which could keep the event from them.
    if (away) here();
    for (let k = 0; k < far.length && !s.now; k += 2) if (far[k + 1].has(i)) {
      const r = N.far(far[k], 'step', [no, i, cap, both, s.phase, (s.prevented ? 4 : 0) | (outer ? 8 : 0), near]);
      if (r & 1) s.stop = true; if (r & 2) s.now = true; if (r & 4) s.prevented = true;
    }
    if (!away && !s.now) here();
  };
  for (let i = end - 1; i >= 0 && !s.stop; i--) step(i, true, false);
  for (let i = 0; i < end && !s.stop; i++) if (s.bubbles || own(i)) step(i, false, false);
  s.target = alone ? s.about || t : wasAt(way[2 * n - 1]); if (--ways === 0) left = null; if (!alone) forget(s, way[2 * n - 1], rel);
  for (let k = 0; k < far.length; k += 2) N.far(far[k], 'shut', [no, s.target === null]);
  s.cur = null; s.phase = 0; s.path = null; s.stop = s.now = false;
  return !s.prevented;
}
// Events of other worlds that are on their way.
const opened = new Map();
const fromEvents = {
  // At which places of the way somebody listens here.
  hears([type, way, win]) {
    const n = way.length / 2, l = [], on = w => { const m = w && w[L]; return !!m && !none(m[type]); };
    for (let i = 0; i < n; i++) if (on(W[way[2 * i]])) l.push(i);
    if (win && on(G)) l.push(n);
    return l.length ? l : null;
  },
  open([no, , cls, type, trusted, bubbles, cancelable, composed, time, way, win, about, fields]) {
    const ev = new evs[cls](type, { bubbles, cancelable, composed }), s = ev[S];
    for (const k in fields) s[k] = fromFar(fields[k]);
    if ('$view' in s) s.$view = G;
    assignTo(s, { trusted, time, path: way, win });
    opened.set(no, { ev, way, about });
  },
  step([no, i, cap, both, phase, bits, near]) {
    const { ev, way, about } = opened.get(no), s = ev[S], n = way.length / 2, was = outer;
    s.phase = phase; s.target = n ? wrap(way[2 * (i < n ? i : n - 1) + 1]) : about ? document : G; s.prevented = !!(bits & 4); s.stop = s.now = false; if (near) s.$relatedTarget = wrap(near);
    outer = !!(bits & 8);
    try { fire(i < n ? wrap(way[2 * i]) : G, ev, cap, both); } finally { outer = was; }
    return (s.stop ? 1 : 0) | (s.now ? 2 : 0) | (s.prevented ? 4 : 0);
  },
  shut([no, gone]) { const o = opened.get(no); if (!o) return; opened.delete(no); const s = o.ev[S]; if (gone) { s.target = null; if ('$relatedTarget' in s) s.$relatedTarget = null; } s.cur = null; s.phase = 0; s.path = null; s.stop = s.now = false; },
};

// ---------------------------------------------------------------- mutation records
const MOs = new Set();
let moQueued = false;
// Who observes, by the numbers of the nodes: pairs of an observer and its options. The native side
// knows for which nodes to ask, and `asked` counts who wants children, attributes and texts.
const KIDS = 0, ATTRS = 1, TEXT = 2, asked = [0, 0, 0], regs = new Map();
const count = (o, by) => { if (o.childList) asked[KIDS] += by; if (o.attributes) asked[ATTRS] += by; if (o.characterData) asked[TEXT] += by; if (away) N.asks((asked[KIDS] ? 1 : 0) | (asked[ATTRS] ? 2 : 0) | (asked[TEXT] ? 4 : 0)); };
// The same for other worlds: a bit each. `FAR` stands for them all in the lists below.
let farAsks = 0; const FAR = {};
function regsAt(id, l) {
  let k = 0;
  for (let i = 1; i < l.length; i += 2) { const o = l[i], b = (o.childList ? 1 : 0) | (o.attributes ? 2 : 0) | (o.characterData ? 4 : 0); k |= o.subtree ? b * 9 : b; }
  if (l.length) regs.set(id, l); else regs.delete(id);
  N.observed(id, k);
}
// Pairs of an observer and its options for those who want to know about a change of a node, or null.
function askers(what, id, name) {
  const at = asked[what] ? N.askers(id, what) : null, far = (farAsks >> what & 1) !== 0;
  if (at === null) return far ? [FAR, FAR] : null;
  let l = null;
  for (const n of at) for (let r = regs.get(n), i = 0; i < r.length; i += 2) {
    const mo = r[i], o = r[i + 1], k = l === null ? -1 : l.indexOf(mo);
    if (n !== id && !o.subtree || (what === KIDS ? !o.childList : what === ATTRS ? !o.attributes || o.attributeFilter && !o.attributeFilter.includes(name) : !o.characterData)) continue;
    if (k < 0) (l || (l = [])).push(mo, o); else if (o.attributeOldValue || o.characterDataOldValue) l[k + 1] = o;
  }
  if (far) (l || (l = [])).push(FAR, FAR);
  return l;
}
function record(l, what, id, added, removed, prev, next, name, old) {
  if (l[l.length - 1] === FAR) {
    l.length -= 2;
    for (const w of N.askWorlds(what)) N.far(w, 'changed', [what, id, added, removed, prev ? prev[I] : 0, next ? next[I] : 0, name, old]);
    if (!l.length) return;
  }
  const t = wrap(id), type = what === KIDS ? 'childList' : what === ATTRS ? 'attributes' : 'characterData', a = N.nodes(added), d = N.nodes(removed);
  for (let i = 0; i < l.length; i += 2) {
    const o = l[i + 1];
    l[i]._q.push(moRecord(type, t, a, d, prev, next, name, null, (what === ATTRS ? o.attributeOldValue : o.characterDataOldValue) ? old : null));
  }
  if (!moQueued) { moQueued = true; queueMicrotask(flushMO); }
}
const NIL = [];
const attrNews = (l, id, name, old) => record(l, ATTRS, id, NIL, NIL, null, null, name, old);
// `slotchange`: once somebody listens in a shadow tree, the children of its host are observed. The
// first look is for slots that were put in just now, with what is already there.
function slotLook(t) {
  const r = t[I] === undefined ? null : t.getRootNode();
  if (!(r instanceof ShadowRoot)) return;
  if (!r._look) new MutationObserver(hide(r, '_look', () => {
    for (const s of r.querySelectorAll('slot')) {
      const l = wraps(N.assigned(s[I])), o = s._was || NIL;
      hide(s, '_was', l);
      if (l.length !== o.length || l.some((n, i) => n !== o[i])) deliver(s, new Event('slotchange', { bubbles: true }));
    }
  })._look).observe(r.host, { childList: true });
  r._look();
  // What a slot in there gets comes from outside.
  if (r.host.querySelector('slot')) slotLook(r.host);
}
function flushMO() {
  moQueued = false;
  for (const mo of [...MOs]) if (mo._q.length) { const q = mo.takeRecords(); try { mo._cb.call(mo, q, mo); } catch (e) { reportOf(mo._cb, e); } }
}
class MutationRecord {}
function moRecord(type, target, added, removed, prev, next, name, ns, old) {
  const r = Object.create(MutationRecord.prototype);
  r.type = type; r.target = target;
  r.addedNodes = brIsArray(added) ? mkList(added) : added; r.removedNodes = brIsArray(removed) ? mkList(removed) : removed;
  r.previousSibling = prev; r.nextSibling = next;
  r.attributeName = name; r.attributeNamespace = ns;
  r.oldValue = old; return r;
}
class MutationObserver {
  constructor(cb) { hide(this, '_cb', cb); hide(this, '_t', new Set()); hide(this, '_q', []); }
  observe(n, o) {
    const to = foreign(n); if (!to) ids(n); o = { ...o };
    if (o.attributes === undefined && (o.attributeFilter !== undefined || o.attributeOldValue !== undefined)) o.attributes = true;
    if (o.characterData === undefined && o.characterDataOldValue !== undefined) o.characterData = true;
    if (!o.childList && !o.attributes && !o.characterData) throw new TypeError("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
    if (!o.attributes && (o.attributeOldValue || o.attributeFilter !== undefined) || !o.characterData && o.characterDataOldValue) throw new TypeError("Failed to execute 'observe' on 'MutationObserver': The options object asks for more about something than whether it changes.");
    if (to) return farWatch(this, 'mo', to, o); const id = n[I], l = regs.get(id) || [], i = l.indexOf(this);
    if (i < 0) l.push(this, o); else { count(l[i + 1], -1); l[i + 1] = o; }
    count(o, 1); regsAt(id, l); this._t.add(n); MOs.add(this);
  }
  disconnect() { farRest(this); for (const n of this._t) { const l = regs.get(n[I]); count(l.splice(l.indexOf(this), 2)[1], -1); regsAt(n[I], l); } this._t.clear(); this._q.length = 0; MOs.delete(this); }
  takeRecords() { return this._q.splice(0); }
}

// ---------------------------------------------------------------- collections
class NodeList {
  item(i) { return this[i] || null; }
}
class HTMLCollection {
  item(i) { return this[i] || null; }
  namedItem(n) { n = String(n); if (n) for (const e of this) if (e.id === n || e.getAttribute('name') === n) return e; return null; }
}
class HTMLOptionsCollection extends HTMLCollection { get length() { return this.length; } set length(v) { this.length = v; } get selectedIndex() { return this.selectedIndex; } set selectedIndex(v) { this.selectedIndex = v; } add(o, b = null) { return this.add(o, b); } remove(i) { return this.remove(i); } }
class RadioNodeList extends NodeList { get value() { const r = [...this].find(e => e.type === 'radio' && e.checked); return r ? r.value : ''; } set value(v) { const r = [...this].find(e => e.type === 'radio' && e.value === String(v)); if (r) r.checked = true; } }
const radioList = l => Object.setPrototypeOf(mkList(l), RadioNodeList.prototype);
class HTMLFormControlsCollection extends HTMLCollection { namedItem(n) { const l = n === '' ? [] : [...this].filter(e => e.id === n || e.getAttribute('name') === n); return l.length > 1 ? radioList(l) : l[0] || null; } }
class HTMLAllCollection { item(i) { return isNaN(i) ? this.namedItem(i) : this[i] || null; } }
HTMLAllCollection.prototype.namedItem = HTMLCollection.prototype.namedItem;
for (const C of [NodeList, HTMLCollection, HTMLAllCollection, HTMLOptionsCollection, HTMLFormControlsCollection, RadioNodeList]) hide(C.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
for (const k of ['keys', 'values', 'entries', 'forEach']) hide(NodeList.prototype, k, Array.prototype[k]);
// Interfaces of objects that scripts get but can't make. They exist for `instanceof` and for
// tests of what the browser has.
const named = {};
function iface(name, base) {
  const C = { [name]: function () { throw new TypeError('Illegal constructor'); } }[name];
  if (base) { Object.setPrototypeOf(C, base); Object.setPrototypeOf(C.prototype, base.prototype); }
  Object.defineProperty(C, 'prototype', { writable: false });
  return named[name] = C;
}
function brand(name, o, base) { Object.setPrototypeOf(o, (named[name] || iface(name, base)).prototype); return o; }
// What is in such a list is `_l`, or what that says at the moment if it is a function.
function listType(name) {
  const C = iface(name); def(C.prototype, { item(i) { return this._at(i >>> 0) ?? null; }, get length() { return this._at(-1); } });
  hide(C.prototype, '_at', function (i) { const l = typeof this._l === 'function' ? this._l() : this._l; return i < 0 ? l.length : l[i]; }); hide(C.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]); return C; }
function listOf(C, a) { const l = Object.create(C.prototype); F.placed(l); hide(l, '_l', a); return l; }
// The sheets of a document or what hangs below a shadow root.
const sheetsOf = r => {
  let at = -1, texts = -1, l;
  return r._sl || hide(r, '_sl', listOf(StyleSheetList, () => { if (N.epoch() !== at || N.styleTexts() !== texts) { l = [...r.querySelectorAll('style,link[rel~=stylesheet]')].map(e => e.sheet).filter(Boolean); at = N.epoch(); texts = N.styleTexts(); } return l; }))._sl;
};
const StyleSheetList = listType('StyleSheetList'), CSSRuleList = listType('CSSRuleList'), FileList = listType('FileList'), DOMRectList = listType('DOMRectList'), DOMStringMap = iface('DOMStringMap'), ValidityState = iface('ValidityState');
const mkList = N.list;
/** One of a document's collections, always the same object: `document.forms.login`. */
function collected(d, sel, tag) {
  const all = d._lists || (hide(d, '_lists', {}), d._lists);
  return all[sel] || (all[sel] = found(d, sel, tag));
}
// `get` finds what is in the collection at the moment: a list with the prototype `proto`.
// The one list of elements that `e` has under `k`, which is always up to date.
const collect = (e, k, get) => e[k] ?? hide(e, k, live(HTMLCollection.prototype, () => N.list(get(), HTMLCollection.prototype)))[k];
// `tells`: also what the list itself has beyond its places. `call`: what a call of the collection gives.
function live(proto, get, tells = false, call) {
  // `own`: whether a script gave it properties.
  let at = -1, own = false, l;
  const cur = () => { if (N.epoch() !== at) { l = get(); at = l === farLast ? -1 : N.epoch(); } return l; }, names = proto.namedItem;
  // Whether `k` is the number of a place, and what has the name `k`.
  const place = k => typeof k === 'string' && /^(0|[1-9]\d{0,9})$/.test(k), called = k => names && typeof k === 'string' && k && !(k in proto) && names.call(cur(), k) || null;
  let t; if (call === undefined) t = Object.create(proto); else { t = Object.setPrototypeOf(() => { }, proto); delete t.length; delete t.name; }
  return new Proxy(t, {
    apply(t, self, a) { return call(cur(), a); }, preventExtensions: () => false,
    get(t, k) {
      const v = cur()[k];
      if (own && Object.hasOwn(t, k) && !Object.hasOwn(l, k)) return t[k];
      return v !== undefined ? v : there(t, k) ? seen(t, k) : names && typeof k === 'string' ? names.call(l, k) || undefined : undefined;
    },
    defineProperty(t, k, d) { if (place(k) || !Object.hasOwn(t, k) && called(k)) return false; own = true; return Reflect.defineProperty(t, k, d); },
    has(t, k) { return k in cur() || there(t, k) || !!called(k); },
    deleteProperty(t, k) { return place(k) ? !Object.hasOwn(cur(), k) : !(Object.hasOwn(t, k) ? !Reflect.deleteProperty(t, k) : called(k)); },
    // The places, then the names, then what a script put there.
    ownKeys(t) { const l = tells ? Object.getOwnPropertyNames(cur()).filter(k => k !== 'length') : Object.keys(cur()); if (names) { const s = new Set(l); for (const e of cur()) { const i = e.id, n = e.namespaceURI === HTML_NS ? e.getAttribute('name') : ''; if (i) s.add(i); if (n) s.add(n); } return [...s, ...Reflect.ownKeys(t).filter(k => !s.has(k))]; } return own ? [...l, ...Reflect.ownKeys(t)] : l; },
    getOwnPropertyDescriptor(t, k) {
      if (k !== 'length' && Object.hasOwn(cur(), k)) return { value: l[k], configurable: true, enumerable: place(k), writable: false };
      if (own && Object.hasOwn(t, k)) return Reflect.getOwnPropertyDescriptor(t, k);
      const e = called(k); return e ? { value: e, configurable: true, enumerable: false, writable: false } : undefined;
    },
  });
}
// `tag`: the name that `sel` stands for. It is the whole one, and selectors do not know prefixes.
const found = (n, sel, tag) => live(HTMLCollection.prototype, () => tag !== undefined && N.prefixed() ? N.byNames(n[I], false, '', tag, HTMLCollection.prototype) : N.found(n[I], sel, HTMLCollection.prototype));
// Selectors for the names of tags.
const tagSels = new Map();
const tagSel = t => { let s = tagSels.get(t); if (s === undefined) { s = t === '*' ? t : CSS.escape(t); if (tagSels.size < 500) tagSels.set(t, s); } return s; };

// ---------------------------------------------------------------- nodes
const SPECIAL = 1, CUSTOM = 2;
// Callbacks of custom elements. As the standard has it, an operation on the document finishes
// first and then runs what it caused. An element has one queue for all operations: one that
// is moved by the callback of an element around it still gets each callback once, in order.
const queues = new Map();
let touched = null;
// What: the name of a callback, the arguments of attributeChangedCallback or the class to upgrade to.
function react(w, what) { const q = queues.get(w); if (q) q.push(what); else queues.set(w, [what]); (touched || (touched = [])).push(w); }
function begin() { const was = touched; touched = null; return was; }
function end(was) {
  const l = touched; touched = was;
  if (l) for (const w of l) {
    const q = queues.get(w);
    if (!q) continue;
    while (q.length) {
      const r = q.shift();
      if (typeof r === 'function') { if (w[S] !== 'custom') upgrade(w, r, q); }
      else if (w[S] !== 'custom') continue;
      else if (w[BY] !== undefined) relay(w, r);
      else if (r.k !== undefined) { if (typeof w[r.k] === 'function') try { w[r.k](...r.a); } catch (e) { report(e); } }
      else if (typeof r !== 'string') attrCall(w, ...r);
      else if (typeof w[r] === 'function') try { w[r](); } catch (e) { report(e); }
    }
    if (queues.get(w) === q) queues.delete(w);
  }
}
// One operation made of several.
function whole(f) { if (!living) return f(); const was = begin(); try { return f(); } finally { end(was); } }
function removeNode(id, by) { if (away) return change('remove', id); const o = begin(); removeNodeIn(id, by); end(o); }
function removeNodeIn(id, by) {
  const p = N.parent(id);
  if (!p) return;
  const l = askers(KIDS, p), a = l && N.prev(id), b = l && N.next(id);
  const was = living && N.connected(id);
  if (by) N.actFor(by);
  N.remove(id);
  if (l) record(l, KIDS, p, NIL, [id], wrap(a), wrap(b), null, null);
  if (was) for (const c of N.customs(id)) { const w = wrap(c); if (w[S] === 'custom') react(w, 'disconnectedCallback'); }
}
const parseDoc = (h, ...x) => { N.others(); return N.parseDoc(h, ...x); };
function customIn(id) { return living ? N.customs(id) : []; }
// What came out of text: a fragment whose custom elements will be upgraded in this operation.
// `shades`: whether templates in it can be shadow trees.
function parsed(id, s, shades = false) { if (shades && /shadowrootmode/i.test(s)) shadows = true; const f = N.parse(id, s, shades), r = living ? N.rootOf(id, true) : 0; if (r && (r === N.doc || N.type(r) !== 9)) for (const c of N.customs(f)) { const D = defined.get(N.tag(c)); if (D) react(wrap(c), D); } return wrap(f); }
function connect(id) {
  const w = wrap(id);
  if (w[S] === 'custom') react(w, 'connectedCallback'); else { const D = defined.get(N.tag(id)); if (D) react(w, D); }
}
// Throws if `n` cannot be in `p`, before `b` or in the place of `old`.
function fits(p, n, b, old) {
  const no = N.wrong(p, n, b, old); if (no !== 0) fitted(no);
}
function fitted(no) {
  if (no === 0) return;
  throw no === 1 ? new DOMException('The new child cannot be there.', 'HierarchyRequestError') : new DOMException('The node before which the new node is to be inserted is not a child of this node.', 'NotFoundError');
}
// The node that is to be a child, by its number.
const kidId = (p, n) => { if (n != null && n[I] !== undefined) return n[I]; if (n instanceof Attr) fits(p, p, 0, 0); return ids(n); };
// `by`: the world of the extension that wants it, if one does. Only the call that makes the change counts as its own.
function insert(parent, node, before, by) {
  if (node?.[I] === undefined && foreign(node)) { const o = begin(); try { insert(parent, bringIn(ids(parent), node, before ? idHere(before) : 0, 0), before, by); } finally { end(o); } return node; }
  const p = parent[I], n = kidId(p, node), b = before ? before[I] ?? idHere(before) : 0;
  if (away) {
    fits(p, n, b, 0);
    change('insert', p, n, b);
    return node;
  }
  // How it went: whether scripts are among what came, and the custom elements.
  if (by) N.actFor(by);
  const r = N.put(p, n, b);
  if (r === 0) return node;
  if (r !== -1) {
    if (typeof r === 'number') N.runInserted();
    else { const o = begin(); for (let i = 1; i < r.length; i++) connect(r[i]); end(o); if (r[0]) N.runInserted(); }
    return node;
  }
  fits(p, n, b, 0);
  if (n === b) return node;
  const frag = N.type(n) === 11;
  const list = frag ? N.kids(n) : [n];
  if (!list.length) return node;
  const o = living ? begin() : 0;
  if (!frag) removeNodeIn(n);
  const from = frag ? askers(KIDS, n) : null, to = askers(KIDS, p), prev = to && wrap(b ? N.prev(b) : N.last(p));
  if (by) N.actFor(by);
  const flags = N.insert(p, list, b);
  if (from) record(from, KIDS, n, NIL, list, null, null, null, null);
  if (to) record(to, KIDS, p, list, NIL, prev, before || null, null, null);
  if (flags & CUSTOM) for (const id of list) for (const c of N.customs(id)) connect(c);
  if (o !== 0) end(o);
  if (flags & SPECIAL) N.runInserted();
  return node;
}
// The children of one that is in another window now, for lists that scripts have had since it was here. Not kept.
let farLast;
const farList = (n, all) => farLast = N.list([...farAsk(n, all ? 'childNodes' : 'children', 0)], (all ? NodeList : HTMLCollection).prototype);
const toNode = x => typeof x === 'object' && (x instanceof Node || isNode(x)) ? x : document.createTextNode(str(x));
function toFrag(a) {
  if (a.length === 1) return toNode(a[0]);
  const f = document.createDocumentFragment();
  for (const x of a) f.appendChild(toNode(x));
  return f;
}
// Classes of nodes that nothing can be made of with `new`.
const unmade = new Set();
class Node extends EventTarget {
  constructor() { super(); if (unmade.has(new.target)) throw new TypeError('Illegal constructor'); }
  get nodeName() { const id = this[I]; if (id === undefined) return this[AN]; const t = N.type(id); return t === 1 ? this.tagName : { 3: '#text', 4: '#cdata-section', 8: '#comment', 9: '#document', 11: '#document-fragment' }[t] || this.target || this.name; }
  set nodeValue(v) { if (this[AN] !== undefined) putAttr(this, v ?? ''); else if (isText(this)) this.data = v ?? ''; }
  get childNodes() { if (this[I] === undefined && this[AN] === undefined) throw new TypeError('Illegal invocation'); return this[CN] || (hide(this, CN, live(NodeList.prototype, () => this[AN] !== undefined ? N.list(NIL, NodeList.prototype) : this[I] === undefined ? farList(this, true) : N.childList(this[I], true, NodeList.prototype))), this[CN]); }
  get baseURI() { if (this[AN] !== undefined) return (this.ownerElement || document).baseURI; const d = N.docOf(ids(this)); return d === N.doc ? N.baseUrl() : N.docKind(d, true); }
  set textContent(v) {
    v = v == null ? '' : String(v); if (this[AN] !== undefined) return putAttr(this, v);
    const t = N.type(this[I]);
    if (isText(this)) { this.data = v; return; }
    if (t === 9 || t === 10) return;
    clear(this, v ? this.ownerDocument.createTextNode(v) : null);
  }
  appendChild(n) { return insert(this, n, null); }
  insertBefore(n, b) { if (b === undefined && arguments.length < 2) throw new TypeError("Failed to execute 'insertBefore' on 'Node': 2 arguments required, but only " + arguments.length + ' present.'); return insert(this, n, b ?? null); }
  removeChild(n) {
    const id = ids(this); if (N.parent(idHere(n)) !== id) throw new DOMException('The node to be removed is not a child of this node.', 'NotFoundError');
    removeNode(n[I]);
    return n;
  }
  replaceChild(n, o) {
    const p = ids(this), old = idHere(o);
    if (foreign(n)) { const was = begin(); try { this.replaceChild(bringIn(p, n, 0, old), o); } finally { end(was); } return o; }
    const id = kidId(p, n); fits(p, id, 0, old);
    // It goes away before anything else happens, and that is told by itself.
    if (n === o) { const next = o.nextSibling; whole(() => { removeNode(old); insert(this, n, next); }); return o; }
    swap(this, old, N.type(id) === 11 ? N.kids(id) : [id], n); return o;
  }
  cloneNode(deep = false) {
    if (this[AN] !== undefined) return mkAttr(this[AN], attrValue(this), null, this.namespaceURI);
    const id = ids(this); if (N.type(id) === 11 && N.host(id)) throw new DOMException('A shadow tree cannot be copied.', 'NotSupportedError');
    const n = N.clone(id, !!deep, 0); if (N.type(id) === 9) N.docIs(n, this.contentType, this.URL);
    const c = wrap(n); if (living) customElements.upgrade(c); return c;
  }
  compareDocumentPosition(n) {
    if (n === this) return 0; const to = foreign(n); if (to) return 33 | (N.win < to.win ? 4 : 2);
    const x = n instanceof Attr ? n : null, y = this instanceof Attr ? this : null, e = x ? x.ownerElement : n, f = y ? y.ownerElement : this;
    if (e && e === f && x && y) return 32 | (N.attrs(e[I]).indexOf(x.name) < N.attrs(e[I]).indexOf(y.name) ? 2 : 4);
    const a = f ? ids(f) : 0, b = e ? ids(e) : 0;
    if (!a || !b || N.rootOf(a) !== N.rootOf(b)) return 33 | ((a || 0) < (b || 0) ? 4 : 2);
    if (a !== b ? N.contains(a, b) : x !== null) return x === null || !y ? 20 : 4;
    if (a !== b ? N.contains(b, a) : y !== null) return 10;
    return N.order(a, b) < 0 ? 4 : 2;
  }
  isSameNode(n) { if (n != null && !isNode(n)) ids(n); return n === this; }
  isEqualNode(n) { if (this[AN] !== undefined) return n instanceof Attr && n.localName === this.localName && n.namespaceURI === this.namespaceURI && attrValue(n) === attrValue(this); if (n instanceof Attr) return false; const id = ids(this); return n != null && (foreign(n) ? N.sameAs(id, lookOf(n, true)) : N.same(id, ids(n))); }
  getRootNode(o = undefined) { return this[AN] !== undefined ? this : wrap(N.rootOf(ids(this), !!(o && o.composed))); }
  normalize() {
    if (this[AN] !== undefined) return; ids(this); for (let c = this.firstChild, n; c; c = n) {
      n = c.nextSibling; const id = c[I], t = N.type(id);
      if (t !== 3) { if (t === 1) c.normalize(); continue; }
      let len = c.length; if (!len) { removeNode(id); continue; }
      // What was in one of the others is in this one from now on.
      for (; n && n.nodeType === 3; n = c.nextSibling) { const l = n.length, i = N.index(n[I]); if (l) c.appendData(n.data); N.shift(n[I], 0, 0xffffffff, id, len); N.shift(this[I], i, i, id, len); len += l; removeNode(n[I]); }
    }
  }
  lookupPrefix(ns) {
    ns = ns === null || ns === '' ? null : String(ns); if (ns === null) return null;
    for (let e = spaceFrom(this); e; e = e.parentElement) {
      if (e.namespaceURI === ns && e.prefix !== null) return e.prefix;
      const a = N.attrs(e[I]); for (let i = 0; i < a.length; i += 2) if (a[i].startsWith('xmlns:') && a[i + 1] === ns) return a[i].slice(6);
    }
    return null;
  }
  isDefaultNamespace(n) { return (n === '' || n === undefined ? null : n) === this.lookupNamespaceURI(null); }
  lookupNamespaceURI(p) {
    p = p === '' || p == null ? null : String(p); const from = spaceFrom(this); if (!from) return null; if (p === 'xml') return spaces.xml; if (p === 'xmlns') return spaces.xmlns;
    for (let e = from; e; e = e.parentElement) {
      if (e.namespaceURI !== null && e.prefix === p) return e.namespaceURI;
      const v = N.attr(e[I], p === null ? 'xmlns' : 'xmlns:' + p); if (v !== null) return v || null;
    }
    return null;
  }
}
// The element whose namespaces are those of a node.
const spaceFrom = n => { if (n instanceof Attr) return n.ownerElement; const t = N.type(ids(n)); return t === 1 ? n : t === 9 ? n.documentElement : t === 10 || t === 11 ? null : n.parentElement; };
native(Node.prototype, 'nodeType nodeValue parentNode parentElement firstChild lastChild nextSibling previousSibling ownerDocument isConnected textContent', 'hasChildNodes contains');
['ELEMENT_NODE', 'ATTRIBUTE_NODE', 'TEXT_NODE', 'CDATA_SECTION_NODE', 'ENTITY_REFERENCE_NODE', 'ENTITY_NODE', 'PROCESSING_INSTRUCTION_NODE', 'COMMENT_NODE', 'DOCUMENT_NODE', 'DOCUMENT_TYPE_NODE', 'DOCUMENT_FRAGMENT_NODE', 'NOTATION_NODE'].forEach((k, i) => { Node[k] = i + 1; hide(Node.prototype, k, i + 1); });
['DISCONNECTED', 'PRECEDING', 'FOLLOWING', 'CONTAINS', 'CONTAINED_BY', 'IMPLEMENTATION_SPECIFIC'].forEach((k, i) => { k = 'DOCUMENT_POSITION_' + k; Node[k] = 1 << i; hide(Node.prototype, k, 1 << i); });
// Puts `list`, the children of the fragment `node` or itself, in the place of a child: one change for those who observe it.
function swap(parent, old, list, node) {
  const p = parent[I]; if (away) { const next = N.next(old) === node[I] ? node.nextSibling : wrap(N.next(old)); change('remove', old); insert(parent, node, next); return; }
  const o = living ? begin() : 0, frag = N.type(node[I]) === 11; let b = N.next(old); if (b === node[I]) b = N.next(b);
  if (!frag) removeNodeIn(node[I]);
  const l = askers(KIDS, p), from = frag && list.length ? askers(KIDS, node[I]) : null, prev = l && wrap(N.prev(old)), was = living && N.connected(old);
  N.remove(old); if (was) for (const c of N.customs(old)) { const w = wrap(c); if (w[S] === 'custom') react(w, 'disconnectedCallback'); }
  const flags = list.length ? N.insert(p, list, b) : 0;
  if (from) record(from, KIDS, node[I], NIL, list, null, null, null, null);
  if (l) record(l, KIDS, p, list, [old], prev, wrap(b), null, null);
  if (flags & CUSTOM) for (const id of list) for (const c of N.customs(id)) connect(c);
  if (o !== 0) end(o); if (flags & SPECIAL) N.runInserted();
}
// Takes all children out, and puts `node` in, or what is in it if that is a fragment.
function clear(p, node = null, by) {
  if (away) { change('clear', p[I]); if (node) insert(p, node, null); return; }
  const id = p[I], o = living ? begin() : 0, frag = node !== null && N.type(node[I]) === 11, list = node === null ? NIL : frag ? N.kids(node[I]) : [node[I]];
  if (node !== null && !frag && N.parent(node[I]) !== id) removeNodeIn(node[I]);
  const l = askers(KIDS, id), gone = l ? N.kids(id) : NIL, c = living && N.connected(id) ? N.customs(id, true) : NIL;
  if (by) N.actFor(by);
  N.clear(id); for (const x of c) { const w = wrap(x); if (w[S] === 'custom') react(w, 'disconnectedCallback'); }
  const from = frag && list.length ? askers(KIDS, node[I]) : null, flags = list.length ? N.insert(id, list, 0) : 0;
  if (from) record(from, KIDS, node[I], NIL, list, null, null, null, null);
  if (l && (gone.length || list.length)) record(l, KIDS, id, list, gone, null, null, null, null);
  if (flags & CUSTOM) for (const x of list) for (const c of N.customs(x)) connect(c);
  if (o !== 0) end(o); if (flags & SPECIAL) N.runInserted();
}

const childLike = (o, beside = true) => { def(o, childMixin); if (beside) native(o, 'nextElementSibling previousElementSibling'); };
const childMixin = {
  remove() { removeNode(this[I]); },
  before(...a) { const p = this.parentNode; if (!p) return; let n = this.previousSibling; while (n && a.includes(n)) n = n.previousSibling; const f = toFrag(a); insert(p, f, n ? n.nextSibling : p.firstChild); },
  after(...a) { const p = this.parentNode; if (!p) return; let n = this.nextSibling; while (n && a.includes(n)) n = n.nextSibling; insert(p, toFrag(a), n); },
  replaceWith(...a) { const p = this.parentNode; if (!p) return; let n = this.nextSibling; while (n && a.includes(n)) n = n.nextSibling; const f = toFrag(a); if (this.parentNode === p) p.replaceChild(f, this); else insert(p, f, n); },
};
const badSel = s => new DOMException(`'${s}' is not a valid selector.`, 'SyntaxError');
const parentLike = o => { def(o, parentMixin); native(o, 'firstElementChild lastElementChild childElementCount', 'querySelector querySelectorAll'); };
const parentMixin = {
  append(...a) { if (a.length) insert(this, toFrag(a), null); },
  prepend(...a) { if (a.length) insert(this, toFrag(a), this.firstChild); },
  replaceChildren(...a) {
    const f = a.length ? toFrag(a) : null;
    if (foreign(f)) { const o = begin(); try { this.replaceChildren(bringIn(ids(this), f, 0, 0)); } finally { end(o); } return; }
    if (f) fits(ids(this), kidId(this[I], f), 0, 0); clear(this, f);
  },
  moveBefore(n, b) {
    if (arguments.length < 2) throw new TypeError(`Failed to execute 'moveBefore' on 'Node': 2 arguments required, but only ${arguments.length} present.`);
    const p = ids(this), at = b == null ? 0 : idHere(b); if (foreign(n)) throw new DOMException('The node is not in the same tree as its new parent.', 'HierarchyRequestError');
    const id = kidId(p, n), t = N.type(id); if (N.rootOf(p, true) !== N.rootOf(id, true)) throw new DOMException('The node is not in the same tree as its new parent.', 'HierarchyRequestError');
    fits(p, id, at, 0); if (t !== 1 && !isText(n) || t === 3 && N.type(p) === 9) throw new DOMException('This node cannot be moved.', 'HierarchyRequestError');
    if (n !== b) insert(this, n, b ?? null);
  },
  get children() { return this[CH] || (hide(this, CH, live(HTMLCollection.prototype, () => this[I] === undefined ? farList(this, false) : N.childList(this[I], false, HTMLCollection.prototype))), this[CH]); },
};
const byMixin = {
  // A name with a prefix is looked for as it is written, and one with capital letters may be of SVG or XML.
  getElementsByTagName(t) { t = String(t); if (t !== '*' && /[A-Z:]/.test(t) || N.inXml(ids(this))) return live(HTMLCollection.prototype, () => N.byNames(this[I], false, '', t, HTMLCollection.prototype)); const s = tagSel(t); return this === document ? collected(this, s, t) : found(this, s, t); },
  getElementsByTagNameNS(ns, t) { ns = ns === null || ns === undefined ? '' : String(ns); t = String(t); ids(this); return live(HTMLCollection.prototype, () => N.byNames(this[I], true, ns, t, HTMLCollection.prototype)); },
  getElementsByClassName(c) { const s = String(c).split(/[\t\n\f\r ]+/).filter(Boolean).map(x => '.' + CSS.escape(x)).join(''); return s === '' ? live(HTMLCollection.prototype, () => N.list(NIL, HTMLCollection.prototype)) : found(this, s); },
};

// The text of a node becomes `v`, where `come` characters are in the place of `gone` at `at`.
const putData = (id, v, at, gone, come, by) => { if (away) return change('data', id, v, at, gone, come); const l = askers(TEXT, id), o = l && N.data(id); if (by) N.actFor(by); N.setData(id, v, at, gone, come); if (l) record(l, TEXT, id, NIL, NIL, null, null, null, o); };
class CharacterData extends Node {
  set data(v) { v = v === null ? '' : String(v); putData(ids(this), v, 0, this.data.length, v.length); }
  get length() { return this.data.length; }
  appendData(s) { s = String(s); const d = this.data; putData(this[I], d + s, d.length, 0, s.length); }
  _at(o) { o = o >>> 0; if (o > this.length) throw new DOMException(`The offset ${o} is greater than the node's length (${this.length}).`, 'IndexSizeError'); return o; }
  insertData(o, s) { this.replaceData(o, 0, s); }
  deleteData(o, c) { this.replaceData(o, c, ''); }
  replaceData(o, c, s) { const d = this.data; o = this._at(o); c = Math.min(c >>> 0, d.length - o); s = String(s); putData(this[I], d.slice(0, o) + s + d.slice(o + c), o, c, s.length); }
  substringData(o, c) { return this.data.substr(this._at(o), c >>> 0); }
}
native(CharacterData.prototype, 'data');
childLike(CharacterData.prototype);
class Text extends CharacterData {
  constructor(s = '') { super(); return adopt(N.createText(String(s)), new.target); }
  get wholeText() { const is = n => n && (n.nodeType === 3 || n.nodeType === 4); let n = this, p, s = ''; while (is(p = n.previousSibling)) n = p; for (; is(n); n = n.nextSibling) s += n.data; return s; }
  get assignedSlot() { return wrap(N.slotOf(this[I])); }
  splitText(o) {
    o = this._at(o); const d = this.data, t = this.ownerDocument.createTextNode(d.slice(o)), p = this.parentNode;
    if (p) { insert(p, t, this.nextSibling); const i = N.index(this[I]) + 1; N.shift(this[I], o + 1, 0xffffffff, t[I], 1); N.shift(p[I], i, i, p[I], i + 1); }
    putData(this[I], d.slice(0, o), o, d.length - o, 0); return t;
  }
}
class CDATASection extends Text {}
class Comment extends CharacterData { constructor(s = '') { super(); return adopt(N.createComment(String(s)), new.target); } }
class ProcessingInstruction extends CharacterData { get target() { return N.piTo(ids(this)); } get sheet() { return null; } }
class DocumentType extends Node { get name() { return N.data(ids(this)).split('\0')[0]; } get publicId() { return N.data(ids(this)).split('\0')[1] || ''; } get systemId() { return N.data(ids(this)).split('\0')[2] || ''; } }
childLike(DocumentType.prototype, false);
class DocumentFragment extends Node {
  constructor() { super(); return adopt(N.createFragment(), new.target); }
}
native(DocumentFragment.prototype, '', 'getElementById');
parentLike(DocumentFragment.prototype);
function adopt(id, C) { const w = Object.create(C.prototype); w[I] = id; keep(id, w); return w; }

const AN = secret('name'), AV = secret('value'), AE = secret('element'), AS = secret('space');
const mkAttr = (n, v, e, ns = null) => new Attr(n, v, e, ns, S);
const spaces = { xlink: 'http://www.w3.org/1999/xlink', xml: 'http://www.w3.org/XML/1998/namespace', xmlns: 'http://www.w3.org/2000/xmlns/' };
// The attributes of the element that was asked last, as loops ask again and again.
let attrsOf = null, attrList = null;
// The nodes of attributes that somebody has, so that there is one for each. One that goes away keeps what it said.
const heldAttrs = new WeakMap();
const holdAttr = (e, n, a) => { let m = heldAttrs.get(e); if (!m) heldAttrs.set(e, m = new Map()); m.set(n, a); return a; };
const attrNode = (e, n) => { const a = heldAttrs.get(e)?.get(n); return a !== undefined && a[AE] === e ? a : holdAttr(e, n, mkAttr(n, '', e)); };
const freeAttr = (e, n, v) => { const m = heldAttrs.get(e), a = m && m.get(n); if (a) { a[AS] = a.namespaceURI; a[AV] = v; a[AE] = null; m.delete(n); } };
const badName = (what, n) => new DOMException(`'${n}' is not a valid ${what} name.`, 'InvalidCharacterError');
const okAttr = n => { if (n === '' || /[\t\n\f\r \0=\/>]/.test(n)) throw badName('attribute', n); };
const okTag = n => /^[A-Za-z][^\t\n\f\r \0\/>]*$/.test(n) || /^[:_\x80-\uffff][A-Za-z0-9\-.:_\x80-\uffff]*$/.test(n);
const low = s => /[A-Z]/.test(s) ? /[^\0-\x7f]/.test(s) ? s.replace(/[A-Z]+/g, x => x.toLowerCase()) : s.toLowerCase() : s;
const need = (C, f, a, n) => { if (a.length < n) throw new TypeError(`Failed to execute '${f}' on '${C}': ${n} argument${n > 1 ? 's' : ''} required, but only ${a.length} present.`); };
// A namespace, empty for none, and the two parts of a name in it, if they go together.
function named2(ns, q, attr) {
  ns = ns == null ? '' : String(ns); q = String(q); const i = q.indexOf(':'), p = i < 0 ? '' : q.slice(0, i), l = i < 0 ? q : q.slice(i + 1), what = attr ? 'attribute' : 'element';
  if (i >= 0 && (p === '' || /[\t\n\f\r \0\/>]/.test(p))) throw badName(what, q); if (attr) okAttr(l); else if (!okTag(l)) throw badName(what, q);
  const x = q === 'xmlns' || p === 'xmlns'; if (p && !ns || p === 'xml' && ns !== spaces.xml || x !== (ns === spaces.xmlns)) throw new DOMException(`The namespace '${ns}' does not go with the name '${q}'.`, 'NamespaceError');
  return [ns, p, l];
}
class Attr extends Node {
  constructor(n, v, e, ns, k) { if (k !== S) throw new TypeError('Illegal constructor'); super(); this[AN] = n; this[AV] = v; this[AE] = e; this[AS] = ns; }
  get name() { return this[AN]; } get prefix() { const i = this.namespaceURI === null ? -1 : this[AN].indexOf(':'); return i < 0 ? null : this[AN].slice(0, i); } get localName() { return this.namespaceURI === null ? this[AN] : this[AN].slice(this[AN].indexOf(':') + 1); }
  get namespaceURI() { const e = this[AE]; return e && N.attr(e[I], this[AN]) !== null ? N.attrSpace(e[I], this[AN]) || null : this[AS]; } get specified() { return true; }
  get value() { return attrValue(this); } set value(v) { putAttr(this, v); }
  get ownerElement() { return attrHolder(this); }
}
const attrHolder = a => { const e = a[AE]; return e && N.attr(e[I], a[AN]) !== null ? e : null; }, attrValue = a => { const e = attrHolder(a); return e ? N.attr(e[I], a[AN]) : a[AV]; };
const putAttr = (a, v) => { v = String(v); let e = attrHolder(a); if (e) { v = ttAttr(e, a.namespaceURI || '', a.localName, v); e = attrHolder(a); } a[AV] = v; if (e) setAttr(e, a[AN], v); };
// What the native functions of `Node` tell about an attribute, see `farAsk()`.
const attrParts = {
  __proto__: null, nodeType: () => 2, nodeValue: attrValue, textContent: attrValue, ownerDocument: a => a[AE] ? a[AE].ownerDocument : document, hasChildNodes: () => false, contains: (a, n) => n === a, isConnected: a => { const e = attrHolder(a); return !!e && e.isConnected; },
  parentNode: () => null, parentElement: () => null, firstChild: () => null, lastChild: () => null, nextSibling: () => null, previousSibling: () => null,
};
class NamedNodeMap {
  item(i) { return this[i] || null; }
  getNamedItem(n) { return this._e.getAttributeNode(n); }
  setNamedItem(a) { return this._e.setAttributeNode(a); }
  getNamedItemNS(ns, n) { return this._e.getAttributeNodeNS(ns, n); } setNamedItemNS(a) { return this._e.setAttributeNode(a); }
  removeNamedItemNS(ns, n) { const a = this.getNamedItemNS(ns, n); if (!a) throw new DOMException(`No item with name '${n}' was found.`, 'NotFoundError'); return this._e.removeAttributeNode(a); }
  removeNamedItem(n) { const a = this.getNamedItem(n); if (!a) throw new DOMException(`No item with name '${n}' was found.`, 'NotFoundError'); return this._e.removeAttributeNode(a); }
}
hide(NamedNodeMap.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);

const tokens = { rel: ['stylesheet', 'preload', 'modulepreload', 'icon', 'alternate', 'manifest', 'preconnect', 'dns-prefetch', 'noopener', 'noreferrer', 'opener'], sandbox: 'allow-downloads allow-forms allow-modals allow-pointer-lock allow-popups allow-popups-to-escape-sandbox allow-same-origin allow-scripts allow-top-navigation allow-top-navigation-by-user-activation'.split(' ') };
class DOMTokenList {
  constructor(e, a, k) { if (k !== S) throw new TypeError('Illegal constructor'); hide(this, '_e', e); hide(this, '_a', a); F.placed(this); }
  _at(i) { return i < 0 ? this.length : N.wordAt(this._e[I], this._a, i) ?? undefined; }
  _g() { return N.wordList(this._e[I], this._a); }
  // Adds or removes words.
  _w(t, on) { t = t.length === 1 ? this._c(t[0]) : t.map(this._c).join(' '); const v = t === '' ? null : N.words(this._e[I], this._a, t, on); if (v !== null) setAttr(this._e, this._a, v); }
  _s(l) { const v = l.join(' '); if (v !== N.attr(this._e[I], this._a) && (v || N.attr(this._e[I], this._a) !== null)) this._e.setAttribute(this._a, v); }
  _c(t) { t = String(t); const b = N.badWord(t); if (b === 1) throw new DOMException('The token provided must not be empty.', 'SyntaxError'); if (b) throw new DOMException('The token provided contains whitespace.', 'InvalidCharacterError'); return t; }
  get length() { return N.wordAt(this._e[I], this._a, -1); }
  get value() { return N.attr(this._e[I], this._a) || ''; }
  set value(v) { this._e.setAttribute(this._a, v); }
  item(i) { return this._g()[i >>> 0] || null; }
  contains(t) { return N.hasWord(this._e[I], this._a, String(t)); }
  add(...t) { this._w(t, true); }
  remove(...t) { this._w(t, false); }
  toggle(t, f) { t = this._c(t); const h = N.hasWord(this._e[I], this._a, t), on = f === undefined ? !h : !!f; if (on !== h) this._w([t], on); return on; }
  // Which is wrong is looked at first for both: an empty word, then one with spaces.
  replace(a, b) { a = String(a); b = String(b); if (a === '' || b === '') this._c(''); this._c(a); this._c(b); const l = this._g(), i = l.indexOf(a); if (i < 0) return false; l[i] = b; this._s([...new Set(l)]); return true; }
  supports(t) { const l = tokens[this._a]; if (!l) throw new TypeError(`Failed to execute 'supports' on 'DOMTokenList': DOMTokenList has no supported tokens.`); return l.includes(String(t).toLowerCase()); }
  toString() { return this.value; }
}
// The functions of arrays, as the standard has it; core-js puts them in if they are not.
for (const k of ['keys', 'entries', 'values', 'forEach', Symbol.iterator]) hide(DOMTokenList.prototype, k, Array.prototype[k]);

const kebab = k => k === 'cssFloat' ? 'float' : k.startsWith('--') ? k : k.replace(/[A-Z]/g, c => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
// What a style has in its state: an element, functions to get, set and list properties, whether it is
// only for reading, what to do after changes, and the rule.
class CSSStyleDeclaration { _at(i) { const l = this[S].names(); return i < 0 ? l.length : l[i]; } }
const noChange = () => { throw new DOMException('Styles that are computed cannot be changed.', 'NoModificationAllowedError'); };
const cssPut = (t, p, v, i) => { const s = t[S]; if (s.ro) noChange(); s.set(p, v === null ? '' : String(v), i); };
hide(CSSStyleDeclaration.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
def(CSSStyleDeclaration.prototype, {
  getPropertyValue(p) { return this[S].get(String(p)); },
  getPropertyPriority(p) { const s = this[S]; return s.ro ? '' : N.stylePrio(s.e[I], String(p)); },
  setProperty(p, v, pr) { const s = this[S], i = String(pr ?? '').toLowerCase(); if (s.ro || !i || i === 'important') cssPut(this, String(p), v, !!i); },
  removeProperty(p) { const s = this[S], o = s.get(p = String(p)); cssPut(this, p, '', false); return o; },
  item(i) { return this[S].names()[i >>> 0] || ''; },
  get length() { return this[S].names().length; },
  get cssText() { const s = this[S]; return s.ro ? '' : cssWhole(this, N.css(s.e[I])); },
  set cssText(v) { const s = this[S]; if (s.ro) noChange(); setAttr(s.e, 'style', cssWhole(this, v === null ? '' : '' + v), true); if (s.save) s.save(); },
  get parentRule() { return this[S].rule; },
});
class CSSStyleProperties extends CSSStyleDeclaration {}
class CSSFontFaceDescriptors extends CSSStyleDeclaration {}
class CSSPageDescriptors extends CSSStyleDeclaration {}
class CSSPositionTryDescriptors extends CSSStyleDeclaration {}
// What a `@position-try` may say. Anything else there does not count, and nothing is important.
const placeProps = ['margin', 'inset', 'place-self', 'align-self', 'justify-self', 'position-anchor', 'position-area', 'top', 'right', 'bottom', 'left', ...['', 'min-', 'max-'].flatMap(m => ['width', 'height', 'block-size', 'inline-size'].map(s => m + s)), ...['top', 'right', 'bottom', 'left'].map(s => 'margin-' + s), ...['margin-', 'inset-'].flatMap(m => ['block', 'inline'].flatMap(a => [m + a, `${m + a}-start`, `${m + a}-end`]))];
const okPlace = new Set(placeProps), onlyPlace = e => { for (const p of N.styleNames(e[I])) if (!okPlace.has(p) || N.stylePrio(e[I], p)) N.styleSet(e[I], p, '', false); };
const cssWhole = (t, v) => t instanceof CSSStyleProperties || t instanceof CSSPositionTryDescriptors ? N.styleText(v) : N.descText(v);
// Each property by all its names: `backgroundColor` and `background-color`, `webkitFilter`, `WebkitFilter` and `-webkit-filter`.
const cssHas = (C, l) => {
  const one = (k, p) => defineProperty(C.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this[S].get(p); }, set [k](v) { cssPut(this, p, v, false); } }, k));
  for (const p of l) { const k = p === 'float' ? 'cssFloat' : p.replace(/-[a-z]/g, m => m[1].toUpperCase()); if (p[0] === '-') one('w' + k.slice(1), p); one(k, p); if (k !== p) one(p, p); }
};
if (!bare) {
  cssHas(CSSStyleProperties, N.cssAll());
  cssHas(CSSFontFaceDescriptors, 'font-family src font-style font-weight font-width font-stretch font-display unicode-range font-feature-settings font-variation-settings font-language-override ascent-override descent-override line-gap-override size-adjust'.split(' '));
  cssHas(CSSPositionTryDescriptors, placeProps);
  cssHas(CSSPageDescriptors, 'size page-orientation margin margin-top margin-right margin-bottom margin-left'.split(' '));
}
function mkStyle(C, e, get, set, names, ro, save = null, rule = null) {
  const t = Object.create(C.prototype); F.placed(t);
  t[S] = { e, get, set, names, ro, save, rule }; return t;
}
// 1 for smooth and 2 for at once. Without a word about it, the style of what scrolls has the say.
const gentle = o => ['smooth', 'instant'].indexOf(o.behavior) + 1;
const mkRect = r => new DOMRect(r[0], r[1], r[2], r[3]);
class DOMRectReadOnly {
  constructor(x = 0, y = 0, w = 0, h = 0) { this._x = x; this._y = y; this._width = w; this._height = h; }
  get left() { return Math.min(this._x, this._x + this._width); } get right() { return Math.max(this._x, this._x + this._width); }
  get top() { return Math.min(this._y, this._y + this._height); } get bottom() { return Math.max(this._y, this._y + this._height); }
  toJSON() { const { x, y, width, height, top, right, bottom, left } = this; return { x, y, width, height, top, right, bottom, left }; }
  static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
}
class DOMRect extends DOMRectReadOnly { static fromRect(r = undefined) { return Reflect.apply(super.fromRect, this, [r]); } }

// `own`: a style that a script sets as such, which no policy of the page forbids. `by` as in `insert`.
const setAttr = (e, n, v, own = false, by = 0) => {
  if (away) return change('attr', e[I], n, v);
  const id = e[I], custom = e[S] === 'custom', l = askers(ATTRS, id, n), old = l || custom ? N.attr(id, n) : null;
  const opens = n === 'open' && N.tag(id) === 'details' && N.attr(id, n) === null;
  if (by !== 0) N.actFor(by);
  const flags = own ? N.setCss(id, v) : N.setAttr(id, n, v);
  if (opens) unfold(e, true);
  if (n.charCodeAt(0) === 111 && n.charCodeAt(1) === 110 && n !== 'onreadystatechange') attrHandler(e, n, v, by);
  if (l) attrNews(l, id, n, old);
  if (custom) attrCb(e, n, old, v);
  if (flags) N.runInserted();
  // A canvas starts anew, whoever sets its size.
  if ((n === 'width' || n === 'height') && e._cx) e._sz();
};
const dropAttr = (e, n, by) => {
  const id = e[I], old = N.attr(id, n);
  if (old === null) return;
  if (away) return change('bare', id, n);
  const l = askers(ATTRS, id, n);
  if (by) N.actFor(by);
  N.removeAttr(id, n);
  if (n === 'open' && N.tag(id) === 'details') unfold(e, false);
  if (n.startsWith('on')) attrHandler(e, n, null);
  freeAttr(e, n, old); if (l) attrNews(l, id, n, old);
  if (e[S] === 'custom') attrCb(e, n, old, null);
};
const attrCall = (e, n, o, v) => { if (e[BY] !== undefined) return relay(e, [n, o, v]); if (observes(e, n)) try { e.attributeChangedCallback(n, o, v, null); } catch (x) { report(x); } };
const observes = (e, n) => { if (e[BY] !== undefined) return brIncludes(e[BY].obs, n); const D = e.constructor[OBS]; return D && D.includes(n) && e.attributeChangedCallback; };
// An attribute that the element doesn't observe leaves its waiting callbacks alone.
const attrCb = (e, n, o, v) => { if (!queues.has(e)) return attrCall(e, n, o, v); if (!observes(e, n)) return; const was = begin(); react(e, [n, o, v]); end(was); };
// How HTML reads a whole number and any other one in an attribute: what is before it can only be blank, what follows is
// ignored. NaN if there is none.
const wholeIn = v => { const m = /^[\t\n\f\r ]*([+-]?\d+)/.exec(v); return m ? +m[1] + 0 : NaN; };
const realIn = v => { const m = /^[\t\n\f\r ]*([+-]?(\d+(\.\d*)?|\.\d+)(e[+-]?\d+)?)/i.exec(v); return m && isFinite(m[1]) ? +m[1] : NaN; };
const tooSmall = (p, v) => { throw new DOMException(`Failed to set the '${p}' property: The value provided (${v}) is out of range.`, 'IndexSizeError'); };
// Properties that stand for attributes: text (`l`: null is none), text or null, whether it is there, address; a word of
// `ok`, or else `d` without one and `bad` with another; whole numbers that are any (`i`), not negative (`w`), more than 0
// (`p`, `q`), not negative or -1 (`m`), from `ok[0]` to `ok[1]` (`c`); any number (`f`), or one that is more than 0 (`g`).
const getsAttr = {
  s: a => function () { return N.attr(this[I], a) || ''; }, n: a => function () { return N.attr(this[I], a); }, b: a => function () { return N.attr(this[I], a) !== null; },
  u: a => function () { const v = N.attr(this[I], a); return v === null ? '' : N.resolve(v) || v; },
  e: (a, d = '', ok, bad = d) => { ok = ok.split(' '); return function () { let v = N.attr(this[I], a); return v === null ? d : ok.includes(v = low(v)) ? v : bad; }; },
  f: (a, d) => function () { const v = realIn(N.attr(this[I], a)); return isNaN(v) ? d : v; }, g: (a, d) => function () { const v = realIn(N.attr(this[I], a)); return v > 0 ? v : d; },
  i: (a, d = 0) => function () { const v = wholeIn(N.attr(this[I], a)); return v >= -2147483648 && v <= 2147483647 ? v : d; },
  w: (a, d = 0) => function () { const v = wholeIn(N.attr(this[I], a)); return v >= 0 && v <= 2147483647 ? v : d; },
  p: (a, d) => function () { const v = wholeIn(N.attr(this[I], a)); return v > 0 && v <= 2147483647 ? v : d; },
  c: (a, d, ok) => function () { const v = wholeIn(N.attr(this[I], a)); return v >= 0 ? Math.min(Math.max(v, ok[0]), ok[1]) : d; },
};
getsAttr.l = getsAttr.s; getsAttr.q = getsAttr.p; getsAttr.m = getsAttr.w;
const unsigned = (v, d) => (v >>>= 0) > 2147483647 ? d : v;
const setsAttr = {
  b: a => function (v) { v ? setAttr(this, a, '') : this.removeAttribute(a); }, n: a => function (v) { v == null ? this.removeAttribute(a) : setAttr(this, a, String(v)); }, s: a => function (v) { setAttr(this, a, str(v)); },
  l: a => function (v) { setAttr(this, a, v === null ? '' : String(v)); }, i: a => function (v) { setAttr(this, a, String(v | 0)); }, w: (a, d = 0) => function (v) { setAttr(this, a, String(unsigned(v, d))); },
  p: (a, d) => function (v) { if (!(v >>>= 0)) tooSmall(a, v); setAttr(this, a, String(unsigned(v, d))); }, q: (a, d) => function (v) { setAttr(this, a, String(unsigned(v, d) || d)); },
  m: a => function (v) { if ((v |= 0) < 0) tooSmall(a, v); setAttr(this, a, String(v)); },
  f: a => function (v) { if (!isFinite(v = +v)) throw new TypeError(`Failed to set the '${a}' property: The provided double value is non-finite.`); setAttr(this, a, String(v)); },
  g: a => function (v) { if (!isFinite(v = +v)) throw new TypeError(`Failed to set the '${a}' property: The provided double value is non-finite.`); if (v > 0) setAttr(this, a, String(v)); },
};
setsAttr.c = setsAttr.w;
// Many elements have the same ones.
const reflected = {};
function reflect1(C, name, attr, type, dflt, ok, bad) {
  const k = type + attr + ' ' + dflt + ' ' + ok + ' ' + bad, s = setsAttr[type] ? type : 's', w = '=' + s + attr + (/[wpqc]/.test(s) ? dflt : '');
  prop(C.prototype, name, reflected[k] || (reflected[k] = getsAttr[type](attr, dflt, ok, bad)), reflected[w] || (reflected[w] = setsAttr[s](attr, dflt)));
}
const reflect = (C, spec) => { for (const p in spec) { const v = spec[p]; if (typeof v === 'string') reflect1(C, p, p.toLowerCase(), v); else reflect1(C, p, v[1] || p.toLowerCase(), ...v.length > 1 ? [v[0], ...v.slice(2)] : v); } };
// What several elements have. The word for no answer to `crossorigin` is null.
const policyOf = ['e', 'referrerpolicy', '', 'no-referrer no-referrer-when-downgrade same-origin origin strict-origin origin-when-cross-origin strict-origin-when-cross-origin unsafe-url'], priorityOf = ['e', 'fetchpriority', 'auto', 'high low'];
const crossOf = { get crossOrigin() { const v = N.attr(this[I], 'crossorigin'); return v === null ? null : low(v) === 'use-credentials' ? 'use-credentials' : 'anonymous'; }, set crossOrigin(v) { v == null ? this.removeAttribute('crossorigin') : setAttr(this, 'crossorigin', String(v)); } };
class Element extends Node {
  _n(n) { n = String(n); return N.ns(this[I]) === 0 && !N.inXml(this[I]) ? low(n) : n; }
  // Attributes are kept by their full names: `xlink:href` if it was written like that.
  _ns(ns, n) { return N.attrIn(ids(this), ns == null ? '' : String(ns), String(n)); }
  getAttributeNS(ns, n) { n = this._ns(ns, n); return n === null ? null : N.attr(this[I], n); }
  setAttributeNS(ns, n, v) {
    need('Element', 'setAttributeNS', arguments, 3); const [s, p, l] = named2(ns, n, true); v = ttAttr(this, s, l, v);
    const old = this._ns(s, l); if (old !== null) return setAttr(this, old, v);
    n = String(n); N.setSpace(this[I], n, s); setAttr(this, n, v);
  }
  removeAttribute(n) { dropAttr(this, this._n(n)); }
  removeAttributeNS(ns, n) { n = this._ns(ns, n); if (n !== null) dropAttr(this, n); }
  hasAttributeNS(ns, n) { return this._ns(ns, n) !== null; }
  getAttributeNodeNS(ns, n) { n = this._ns(ns, n); return n === null ? null : attrNode(this, n); } setAttributeNodeNS(a) { return this.setAttributeNode(a); }
  hasAttributes() { return N.attrs(this[I]).length > 0; }
  toggleAttribute(n, f) { n = this._n(n); okAttr(n); const h = N.attr(this[I], n) !== null; if (f === undefined ? h : !f) { if (h) dropAttr(this, n); return false; } if (!h) setAttr(this, n, ''); return true; }
  getAttributeNames() { return N.attrs(this[I]).filter((_, i) => !(i & 1)); }
  getAttributeNode(n) { n = this._n(n); return N.attr(this[I], n) === null ? null : attrNode(this, n); }
  setAttributeNode(a) {
    if (!(a instanceof Attr)) throw new TypeError("Failed to execute 'setAttributeNode' on 'Element': parameter 1 is not of type 'Attr'.");
    const ns = a.namespaceURI, v = ttAttr(this, ns || '', a.localName, a.value), e = a.ownerElement; if (e === this) return a; if (e) throw new DOMException('The attribute is in use by another element.', 'InUseAttributeError'); const had = ns === null && N.attr(this[I], a.name) !== null ? a.name : this._ns(ns, a.localName), old = had === null ? null : attrNode(this, had);
    if (old) { old[AV] = old.value; old[AS] = old.namespaceURI; old[AE] = null; heldAttrs.get(this).delete(had); if (had !== a.name) N.removeAttr(this[I], had); }
    a[AE] = this; holdAttr(this, a.name, a); if (ns !== null) N.setSpace(this[I], a.name, ns); setAttr(this, a.name, v); return old;
  }
  removeAttributeNode(a) { if (!(a instanceof Attr)) throw new TypeError("Failed to execute 'removeAttributeNode' on 'Element': parameter 1 is not of type 'Attr'."); if (a.ownerElement !== this) throw new DOMException('The attribute is not one of this element.', 'NotFoundError'); dropAttr(this, a.name); return a; }
  get attributes() {
    if (attrsOf === this) return attrList;
    attrList = live(NamedNodeMap.prototype, () => {
      const a = N.attrs(this[I]), m = Object.create(NamedNodeMap.prototype); hide(m, 'length', a.length / 2);
      const html = N.ns(this[I]) === 0 && !N.inXml(this[I]);
      for (let i = 0; i < a.length; i += 2) { m[i / 2] = attrNode(this, a[i]); if (!(a[i] in m) && !(html && /[A-Z]/.test(a[i]))) hide(m, a[i], m[i / 2]); }
      return m;
    }, true);
    hide(attrList, '_e', this); attrsOf = this; return attrList;
  }
  get slot() { return N.attr(this[I], 'slot') || ''; } set slot(v) { setAttr(this, 'slot', str(v)); }
  get classList() { return this[CL] || (hide(this, CL, new DOMTokenList(this, 'class', S)), this[CL]); } set classList(v) { this.className = v; }
  get part() { return new DOMTokenList(this, 'part', S); } set part(v) { this.setAttribute('part', v); }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) { fillWith(this, ttText(0, v === null ? '' : v, 'Element innerHTML')); }
  setHTMLUnsafe(v) { need('Element', 'setHTMLUnsafe', arguments, 1); fillWith(this, ttText(0, v, 'Element setHTMLUnsafe'), true); }
  getHTML(o) { return withShadows(this, o); }
  get outerHTML() { return N.html(this[I], true); }
  set outerHTML(v) { v = ttText(0, v === null ? '' : v, 'Element outerHTML'); const p = this.parentNode; if (!p) return; if (p.nodeType === 9) throw new DOMException("Failed to set the 'outerHTML' property on 'Element': This element's parent is of type '#document', which is not an element node.", 'NoModificationAllowedError'); whole(() => { insert(p, parsed(p[I], v), this); removeNodeIn(this[I]); }); }
  insertAdjacentHTML(w, h) {
    need('Element', 'insertAdjacentHTML', arguments, 2); w = String(w).toLowerCase(); h = ttText(0, h, 'Element insertAdjacentHTML');
    const out = w === 'beforebegin' || w === 'afterend', c = out ? this.parentNode : this;
    if (!c || c.nodeType === 9) throw new DOMException('The element has no parent.', 'NoModificationAllowedError');
    whole(() => this._adj(w, parsed(c[I], h)));
  }
  _adj(w, n) {
    switch (w) {
      case 'beforebegin': if (!this.parentNode) return null; insert(this.parentNode, n, this); break;
      case 'afterbegin': insert(this, n, this.firstChild); break;
      case 'beforeend': insert(this, n, null); break;
      case 'afterend': if (!this.parentNode) return null; insert(this.parentNode, n, this.nextSibling); break;
      default: throw new DOMException(`The value provided ('${w}') is not one of 'beforebegin', 'afterbegin', 'beforeend', or 'afterend'.`, 'SyntaxError');
    }
  }
  insertAdjacentElement(w, e) { if (typeOf(e) !== 1) throw new TypeError('parameter 2 is not of type \'Element\''); return this._adj(String(w).toLowerCase(), e) === null ? null : e; }
  insertAdjacentText(w, t) { this._adj(String(w).toLowerCase(), document.createTextNode(t)); }
  webkitMatchesSelector(s) { return this.matches(s); }
  getBoundingClientRect() { return mkRect(N.rect(this[I])); }
  getClientRects() { return listOf(DOMRectList, N.rects(this[I]).map(mkRect)); }
  checkVisibility(o) {
    if (!N.rects(this[I]).length || o && (o.visibilityProperty || o.checkVisibilityCSS) && N.computed(this[I], '', 'visibility') !== 'visible') return false;
    if (o && (o.opacityProperty || o.checkOpacity)) for (let n = this[I]; n; n = N.parent(n)) if (N.type(n) === 1 && +N.computed(n, '', 'opacity') === 0) return false;
    return true;
  }
  get clientTop() { return N.metrics(this[I], 5); } get clientLeft() { return N.metrics(this[I], 4); }
  get clientWidth() { return N.metrics(this[I], 6); } get clientHeight() { return N.metrics(this[I], 7); }
  get scrollWidth() { return N.metrics(this[I], 8); } get scrollHeight() { return N.metrics(this[I], 9); }
  get scrollTop() { return N.scroll(this[I], 1); } set scrollTop(v) { N.scrollTo(this[I], NaN, +v || 0, 0); }
  get scrollLeft() { return N.scroll(this[I], 0); } set scrollLeft(v) { N.scrollTo(this[I], +v || 0, NaN, 0); }
  scrollTo(x, y) { const o = typeof x === 'object' && x ? x : { left: x, top: y }; N.scrollTo(this[I], o.left === undefined ? NaN : +o.left, o.top === undefined ? NaN : +o.top, gentle(o)); }
  scroll(x, y) { this.scrollTo(x, y); }
  scrollBy(x, y) { const o = typeof x === 'object' && x ? x : { left: x, top: y }, n = this[I]; N.scrollTo(n, N.scroll(n, 0) + (+o.left || 0), N.scroll(n, 1) + (+o.top || 0), gentle(o)); }
  scrollIntoView(o) { const c = typeof o === 'object' && o ? o : { block: o === false ? 'end' : 'start' }; N.scrollIntoView(this[I], c.block || 'start', c.inline || 'nearest', gentle(c)); }
  scrollIntoViewIfNeeded() { N.scrollIntoView(this[I], 'nearest', 'nearest', 0); }
  attachShadow(o) {
    const id = ids(this), bad = "Failed to execute 'attachShadow' on 'Element': "; let how = 0;
    if (o == null || o.mode === undefined) throw new TypeError(bad + "Failed to read the 'mode' property from 'ShadowRootInit': Required member is undefined.");
    if (o.clonable) how |= 4; if (o.delegatesFocus) how |= 2; const mode = String(o.mode); if (o.serializable) how |= 8; if (mode === 'closed') how |= 1; else if (mode !== 'open') throw new TypeError(`${bad}Failed to read the 'mode' property from 'ShadowRootInit': The provided value '${mode}' is not a valid enum value of type ShadowRootMode.`);
    if (!N.canHost(id)) throw new DOMException(bad + 'This element does not support attachShadow', 'NotSupportedError');
    const old = rootIn(this);
    if (old !== null) {
      // One from the text of the page is for the script that asks for it first.
      const was = N.shade(old[I]); if (!(was & 16) || (was & 1) !== (how & 1)) throw new DOMException(bad + 'Shadow root cannot be created on a host which already hosts a shadow tree.', 'NotSupportedError');
      N.shade(old[I], was & 15); whole(() => clear(old)); return old;
    }
    shadows = true;
    if (away) change('shadows');
    N.attachShadow(id, how); return rootIn(this);
  }
  get shadowRoot() { const r = rootIn(this); return r !== null && !N.closed(r[I]) ? r : null; }
  get assignedSlot() { return wrap(N.slotOf(this[I])); }
  animate(kf, o) { const a = new Animation_(new KeyframeEffect(this, kf, o)); if (o && o.id) a.id = String(o.id); a.play(); return a; }
  getAnimations(o) { const deep = !!(o && o.subtree); return [...styled(this[I], deep), ...movingBy(e => e === this || deep && N.contains(this[I], e[I]))]; }
  setPointerCapture() { N.capture(this[I]); } releasePointerCapture() { if (this.hasPointerCapture()) N.capture(0); } hasPointerCapture() { return N.captured() === this[I]; }
  requestFullscreen() { return fsEnter(this, ''); } webkitRequestFullscreen() { fsEnter(this, 'webkit').catch(() => { }); } webkitRequestFullScreen() { this.webkitRequestFullscreen(); }
  requestPointerLock(options) {
    if (this == null || this[I] === undefined || N.type(this[I]) !== 1) throw new TypeError("Failed to execute 'requestPointerLock' on 'Element': Illegal invocation");
    const el = this;
    return new Promise((ok, no) => {
      queueMicrotask(() => {
        const fail = (name, msg) => { deliver(document, new Event('pointerlockerror')); no(new DOMException(msg, name)); };
        if (!N.connected(el[I])) return fail('SecurityError', 'The element is not connected to a document.');
        if (document._plId === el[I]) return ok();
        if (!N.recent()) return fail('NotAllowedError', 'A user gesture is required to request Pointer Lock.');
        // What a sandbox leaves this frame is known on the native side, which says no here.
        if (!N.observed(el[I], 128)) return fail('NotAllowedError', 'The sandboxed frame is not allowed to lock the pointer.');
        const mo = document._plMo; if (mo) mo.disconnect();
        hide(document, '_plId', el[I]);
        deliver(document, new Event('pointerlockchange'));
        if (document.documentElement && typeof MutationObserver === 'function') {
          const m = new MutationObserver(() => {
            const id = document._plId || 0;
            if (id && (!N.connected(id) || N.computed(id, '', 'display') === 'none')) document._plExit();
          });
          m.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['style', 'class', 'hidden'] });
          hide(document, '_plMo', m);
        }
        ok();
      });
    });
  }
  computedStyleMap() { const c = getComputedStyle(this); return { get: p => ({ toString: () => c.getPropertyValue(p), value: parseFloat(c.getPropertyValue(p)) }) }; }
}
native(Element.prototype, 'tagName localName prefix namespaceURI id className', 'getAttribute hasAttribute setAttribute matches closest');
N.link(I, W, make, s => { throw badSel(s); }, (e, n, v) => {
  okAttr(n); setAttr(e, n, ttAttr(e, '', n, v));
}, NodeList.prototype, farAsk);
childLike(Element.prototype); parentLike(Element.prototype); def(Element.prototype, byMixin);
const ariaNames = [];
for (const a of ['role', 'ariaLabel', 'ariaHidden', 'ariaExpanded', 'ariaSelected', 'ariaChecked', 'ariaDisabled', 'ariaCurrent', 'ariaPressed', 'ariaModal', 'ariaLive', 'ariaValueNow', 'ariaValueText',
  ...'Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy ColCount ColIndex ColIndexText ColSpan Description HasPopup Invalid KeyShortcuts Level MultiLine MultiSelectable Orientation Placeholder PosInSet ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan SetSize Sort ValueMax ValueMin'.split(' ').map(n => 'aria' + n)])
  { reflect1(Element, a, a === 'role' ? a : 'aria-' + a.slice(4).toLowerCase(), 'n'); ariaNames.push(a); }

const offView = (x, y) => x < 0 || y < 0 || x > N.view(0) || y > N.view(1);
// An element in a shadow tree that `t` is not in counts as its host.
const seenFrom = (t, e) => { for (let r; e && (r = e.getRootNode()) instanceof ShadowRoot; e = r.host) for (let s = t; s instanceof ShadowRoot; s = s.host.getRootNode()) if (s === r) return e; return e; };
// The shadow tree of `e`, or null. `e` keeps it, as scripts may have given it something.
const rootIn = e => { const id = N.shadow(e[I]); return id === 0 ? null : e._sr ?? hide(e, '_sr', wrap(id))._sr; };
// Puts what `s` says in the place of what is in `n`.
function fillWith(n, s, shades) {
  if (n instanceof HTMLTemplateElement) { const f = wrap(N.parse(n[I], s, !!shades)), t = n.content; clear(t); insert(t, f, null); return; }
  whole(() => { const f = parsed(N.host(n[I]) || n[I], s, shades); clear(n); insert(n, f, null); });
}
// What is in `n` as text, with the shadow trees that let themselves be written, or that `o` names.
function withShadows(n, o) {
  const l = o && o.shadowRoots !== undefined ? [...o.shadowRoots] : [], all = !!(o && o.serializableShadowRoots);
  if (!all && !l.length || !shadows) return n.innerHTML;
  const kids = n => { let t = ''; for (const c of (n.localName === 'template' && n.content || n).childNodes) t += one(c); return t; }, tree = n => {
    const s = n.nodeType === 1 ? rootIn(n) : null; if (!s || !(all && s.serializable || l.includes(s))) return '';
    return `<template shadowrootmode="${s.mode}"${s.delegatesFocus ? ' shadowrootdelegatesfocus=""' : ''}${s.serializable ? ' shadowrootserializable=""' : ''}${s.clonable ? ' shadowrootclonable=""' : ''}>${kids(s)}</template>`;
  }, one = n => {
    if (n.nodeType !== 1) { const d = document.createElement('div'); if (n.nodeType === 3 && n.parentNode && /^(style|script|xmp|iframe|noembed|noframes|plaintext)$/.test(n.parentNode.localName)) return n.data; d.append(n.cloneNode()); return d.innerHTML; }
    const t = N.html(N.clone(n[I], false, -1), true), end = t.endsWith(`</${n.localName}>`) ? n.localName.length + 3 : 0; return end ? t.slice(0, -end) + tree(n) + kids(n) + t.slice(-end) : t;
  };
  return tree(n) + kids(n);
}
class ShadowRoot extends DocumentFragment {
  getAnimations() { return animsIn(this); }
  get host() { return wrap(N.host(this[I])); }
  get mode() { return N.shade(this[I]) & 1 ? 'closed' : 'open'; } get delegatesFocus() { return (N.shade(this[I]) & 2) !== 0; }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) { fillWith(this, ttText(0, v === null ? '' : v, 'ShadowRoot innerHTML')); }
  setHTMLUnsafe(v) { need('ShadowRoot', 'setHTMLUnsafe', arguments, 1); fillWith(this, ttText(0, v, 'ShadowRoot setHTMLUnsafe'), true); } getHTML(o) { return withShadows(this, o); } get slotAssignment() { return 'named'; } get clonable() { return (N.shade(this[I]) & 4) !== 0; } get serializable() { return (N.shade(this[I]) & 8) !== 0; }
  get activeElement() { let a = N.focus(); while (a && N.rootOf(a) !== this[I]) a = N.host(N.rootOf(a)); return a ? wrap(a) : null; }
  get fullscreenElement() { return fsSeen(this); } set fullscreenElement(v) { }
  get adoptedStyleSheets() { return adopted(this); }
  set adoptedStyleSheets(l) { setAdopted(this, l); }
  elementFromPoint(x, y) { return document.elementFromPoint.call(this, x, y); } elementsFromPoint(x, y) { return document.elementsFromPoint.call(this, x, y); }
  get styleSheets() { return sheetsOf(this); }
}
// Scripts also push to the list.
function adopted(root) {
  if (!root._ass) {
    const l = [];
    hide(root, '_raw', l); hide(root, '_told', () => { const a = l.filter(Boolean); a.forEach(s => s._roots.add(root)); N.adopted(root[I] === N.doc ? 0 : root[I], a.filter(s => !s._off).map(s => s._text())); });
    hide(root, '_ass', new Proxy(l, { set(t, k, v) { const old = t[k]; t[k] = v; if (old !== v) root._told(); return true; } }));
  }
  return root._ass;
}
function setAdopted(root, l) { l = [...l]; adopted(root); root._raw.splice(0, Infinity, ...l); root._told(); }

// `onclick`-style handlers, as attributes and properties.
const H = secret('handlers');
// `code`: it is from an attribute.
function setHandler(t, type, fn, code = false) {
  const m = t[H] || (hide(t, H, {}), t[H]);
  const ok = typeof fn === 'function' || fn && typeof fn === 'object';
  if (!code && m[type] && m[type].code && t[I] !== undefined) N.mute(t[I], 'on' + type);
  // A new one takes the turn of the old one.
  if (ok && m[type]) { m[type].fn = fn; m[type].code = code; m[type].raw = code; return; }
  const event = mixed[type] || type;
  if (m[type]) t.removeEventListener(event, m[type].wrap);
  delete m[type];
  if (!ok) return;
  const w = function (ev) {
    if (own.code && asleep(t)) return;
    const fn = handlerIn(own); if (!fn) return;
    const r = type === 'error' && t === G && ev instanceof ErrorEvent ? fn.call(t, ev.message, ev.filename, ev.lineno, ev.colno, ev.error) : typeof fn === 'function' ? fn.call(this, ev) : fn.handleEvent(ev);
    if (type === 'beforeunload' && ev instanceof BeforeUnloadEvent) { if (r != null) { ev.preventDefault(); ev.returnValue ||= r; } } else if (r === false || (type === 'error' && t === G && r === true)) ev.preventDefault();
  };
  const own = m[type] = { fn, wrap: w, code, raw: code };
  EventTarget.prototype.addEventListener.call(t, event, w);
}
// What is in an attribute becomes a function when somebody wants it, and `fn` is what makes it until then.
const handlerIn = o => { if (o.raw) { o.raw = false; try { o.fn = o.fn(); } catch (x) { o.fn = null; report(x); } } return o.fn; };
// Handlers that the body has for the window.
const ofWindow = 'load scroll resize error blur focus hashchange popstate beforeunload unload message messageerror pagehide pageshow storage online offline languagechange beforeprint afterprint unhandledrejection rejectionhandled'.split(' ');
// Makes a text into code that the policy of the page has been asked about in another way. Not what belongs to an
// extension: `chrome.js` has taken `Function` away there.
const Func = Function;
let texts = true;
// `line`: which line of the page the first one of the text is said to be, if it is a handler.
const mayText = () => { if (!texts) throw new EvalError("Refused to evaluate a string as JavaScript because 'unsafe-eval' is not allowed in extensions."); };
const compile = (a, b, line) => {
  mayText();
  // What is let through must not be left over for the page, if this fails before it is asked for.
  N.passEval(true); if (line !== undefined) N.linesFrom(line, true);
  try { return b === undefined ? new Func(a) : new Func(a, b); } finally { N.passEval(false); if (line !== undefined) N.linesFrom(0, false); }
};
// What an attribute says is no code while the element is in a document without scripts, such as that of a `DOMParser`.
const asleep = t => t[I] !== undefined && N.docOf(t[I]) !== N.doc;
// `came`: it is a handler where the element has come from, or of what it is a copy of, and stays one in case that the element
// goes on to where it may be.
function attrHandler(e, n, code, by, came = false) {
  const t = ((e instanceof HTMLBodyElement || e instanceof G.HTMLFrameSetElement) && ofWindow.includes(n.slice(2))) ? asleep(e) ? null : G : e;
  if (!t) return;
  if (code === null) return setHandler(t, n.slice(2), null);
  const id = e[I], known = n in e;
  if (by) N.actFor(by);
  if (!N.mayHandle(id, came ? '' : n, code, known)) return;
  setHandler(t, n.slice(2), () => {
    const a = t === G && n === 'onerror' ? 'event, source, lineno, colno, error' : 'event';
    // By itself it has to be what a function can have in it.
    // The engine puts two lines before it, and there is one more here.
    compile(a, code, -1); const f = `return function ${n}(${a}) {\n${code}\n}`; if (t === G) return compile(f, undefined, -2)();
    const form = N.formOf(id);
    return form ? compile('d,f,e', `with(d){with(f){with(e){${f}}}}`, -2)(document, wrap(form), e) : compile('d,e', `with(d){with(e){${f}}}`, -2)(document, e);
  }, true);
}
const handlersOf = l => { for (const id of l) { const e = wrap(id), a = N.attrs(id); for (let i = 0; i < a.length; i += 2) if (a[i].startsWith('on')) attrHandler(e, a[i], a[i + 1]); } };
// The same for copies and for nodes that have come from elsewhere, with the names of those that said something there. Whether they do here as well is up to the policy of this page.
// Without `came` they are new ones.
const handlersIn = (l, came = true) => { for (const [id, n] of l) attrHandler(wrap(id), n, N.attr(id, n), 0, came); };
const handlers = 'abort animationcancel animationend animationiteration animationstart auxclick beforeinput beforetoggle blur cancel canplay canplaythrough change click close contextlost contextmenu contextrestored copy cuechange cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus formdata gotpointercapture input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart lostpointercapture mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerrawupdate pointerup progress ratechange reset resize scroll scrollend securitypolicyviolation seeked seeking select selectionchange selectstart slotchange stalled submit suspend timeupdate toggle transitioncancel transitionend transitionrun transitionstart volumechange waiting webkitanimationend webkitanimationiteration webkitanimationstart webkittransitionend wheel'.split(' ').filter(k => k !== 'pointerrawupdate' || N.secure());
const onProps = [Object.create(null), Object.create(null)];
// Three may be asked for on a prototype too, see `JS_GuardProperties()`: then they are nothing.
const lenient = { __proto__: null, readystatechange: 1, mouseenter: 1, mouseleave: 1 }, isProto = o => o != null && hasOwn(o, 'constructor');
const handlerOf = (t, h) => { const m = t[H], o = m && m[h]; return o && !(o.code && asleep(t)) ? handlerIn(o) : null; };
// Classes share them. Each kind is written on its own, as what a function wants for `this` belongs to where it is written:
// those that may be asked for on anything, those of nodes, those of the rest, and those of the window, which can do without.
const onAny = h => [function () { return this == null || isProto(this) || !(this instanceof EventTarget) ? undefined : handlerOf(this, h); }, function (v) { if (this != null && !isProto(this)) setHandler(this, h, v); }];
const onNode = h => [function () { return handlerOf(this, h); }, function (v) { setHandler(this, h, v); }];
const onRest = h => [function () { return handlerOf(this, h); }, function (v) { setHandler(this, h, v); }];
const wrongWindow = t => { if (t != null && t !== G) throw new TypeError('Illegal invocation'); };
const onWindow = h => h in lenient ? [function () { return this == null || this === G ? handlerOf(G, h) : undefined; }, function (v) { if (this == null || this === G) setHandler(G, h, v); }] : [function () { wrongWindow(this); return handlerOf(G, h); }, function (v) { wrongWindow(this); setHandler(G, h, v); }];
const onProp = (h, node) => { const l = onProps[+node]; return l[h] || (l[h] = (node && h in lenient ? onAny : node ? onNode : onRest)(h)); };
const addHandlers = (proto, list) => { const node = proto instanceof Node; for (const h of list) { const [g, s] = proto === G ? onWindow(h) : onProp(h, node); prop(proto, 'on' + h, g, s); } };

const putStyle = (id, p, v, i) => { if (away) return change('style', id, p, v, i); const l = askers(ATTRS, id, 'style'), o = l && N.attr(id, 'style'); if (N.styleSet(id, p, v, i) && l) attrNews(l, id, 'style', o); };
const elemMixin = {
  get style() { return this[ST] || (hide(this, ST, mkStyle(CSSStyleProperties, this, p => N.styleGet(this[I], p), (p, v, i) => putStyle(this[I], p, v, i), () => N.styleNames(this[I]), false)), this[ST]); },
  set style(v) { setAttr(this, 'style', '' + v, true); },
  get dataset() {
    const e = this, k = p => 'data-' + p.replace(/[A-Z]/g, c => '-' + c.toLowerCase());
    return this._ds || (hide(this, '_ds', new Proxy(Object.create(DOMStringMap.prototype), {
      get: (t, p) => (typeof p === 'string' && (!p.includes('-') || !/-[a-z]/.test(p)) ? N.attr(e[I], k(p)) : null) ?? seen(t, p),
      set: (t, p, v) => { if (p.includes('-') && /-[a-z]/.test(p)) throw new DOMException(`'${p}' is not a valid property name.`, 'SyntaxError'); setAttr(e, k(p), str(v)); return true; },
      has: (t, p) => there(t, p) || typeof p === 'string' && N.attr(e[I], k(p)) !== null,
      deleteProperty: (t, p) => (e.removeAttribute(k(p)), true),
      ownKeys: () => e.getAttributeNames().filter(a => a.startsWith('data-')).map(a => a.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())),
      getOwnPropertyDescriptor: (t, p) => { const v = typeof p === 'string' ? N.attr(e[I], k(p)) : null; return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true }; },
    })), this._ds);
  },
  get tabIndex() { const v = wholeIn(this.getAttribute('tabindex')); return !(v >= -2147483648 && v <= 2147483647) ? (/^(a|button|input|select|textarea|iframe|summary)$/.test(N.tag(this[I])) ? 0 : -1) : v; },
  set tabIndex(v) { this.setAttribute('tabindex', v | 0); },
  focus(o) {
    const r = rootIn(this); if (r === null || !r.delegatesFocus) return N.setFocus(this[I], !(o && o.preventScroll), o && o.focusVisible !== undefined ? o.focusVisible ? 1 : 2 : 0);
    if (!r.activeElement) for (const e of r.querySelectorAll('*')) if (e.focus) { e.focus(o); if (r.activeElement) return; }
  },
  blur() { if (N.focus() === this[I]) N.setFocus(0, false, 0); },
  // Setting it does not change the attribute, which another value of comes before it again.
  get nonce() { return N.nonce(this[I]); }, set nonce(v) { N.setNonce(this[I], '' + v); },
  get autofocus() { return this.hasAttribute('autofocus'); }, set autofocus(v) { this.toggleAttribute('autofocus', !!v); },
};
class ElementInternals {
  constructor(e) { hide(this, '_e', e); hide(this, '_v', null); hide(this, '_f', {}); hide(this, '_m', ''); this._states = new Set(); }
  get shadowRoot() { return rootIn(this._e); }
  get form() { return Reflect.get(formOwner, 'form', this._e); } get labels() { return Reflect.get(formOwner, 'labels', this._e); }
  setFormValue(v) { this._v = v === undefined ? null : v; }
  // What the element has to say in a form.
  _put(d) { const v = this._v, n = this._e.getAttribute('name'); if (v instanceof FormData) for (const [k, x] of v) d.append(k, x); else if (n && v !== null) d.append(n, v); }
  setValidity(f = {}, m = '') { this._f = { ...f }; this._m = String(m); }
  get validity() { const v = Object.create(ValidityState.prototype); let bad = false; for (const k of ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError']) bad = (v[k] = !!this._f[k]) || bad; v.valid = !bad; return v; }
  get validationMessage() { return this.validity.valid ? '' : this._m; } get willValidate() { return !this._e.hasAttribute('disabled'); }
  checkValidity() { return !this.willValidate || this.validity.valid || (deliver(this._e, new Event('invalid', { cancelable: true })), false); }
  reportValidity() { const r = this.checkValidity(); if (!r) N.notify(this._m); return r; }
}
named.ElementInternals = ElementInternals;
// What the element is for those who cannot see it, unless its attributes say so.
for (const a of ariaNames) prop(ElementInternals.prototype, a, function () { return this._ar?.[a] ?? null; }, function (v) { (this._ar || hide(this, '_ar', {})._ar)[a] = v == null ? null : String(v); });
const setInner = (e, v) => {
  clear(e);
  v.split('\n').forEach((t, i) => { if (i) e.appendChild(document.createElement('br')); if (t) e.appendChild(document.createTextNode(t)); });
};
const { get: getText0, set: setText0 } = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent'), getText = e => Reflect.apply(getText0, e, []), setText = (e, v) => Reflect.apply(setText0, e, [v]);
class HTMLElement extends Element {
  constructor() {
    super();
    const top = upgrading[upgrading.length - 1];
    if (top && top.D === new.target) { upgrading[upgrading.length - 1] = null; Object.setPrototypeOf(top.el, new.target.prototype); return top.el; }
    const n = tagOf.get(new.target); if (n !== undefined) { const w = adopt(N.create(n, 0), new.target); hide(w, S, 'custom'); return w; }
    throw new TypeError('Illegal constructor');
  }
  get innerText() { return N.innerText(this[I]); }
  set innerText(v) { setInner(this, v === null ? '' : String(v)); }
  get outerText() { return this.innerText; } set outerText(v) { this.replaceWith(String(v)); }
  get offsetLeft() { return N.metrics(this[I], 0); } get offsetTop() { return N.metrics(this[I], 1); }
  get offsetWidth() { return N.metrics(this[I], 2); } get offsetHeight() { return N.metrics(this[I], 3); }
  get offsetParent() { return wrap(N.metrics(this[I], 10)); }
  click() { clicked(this, new PointerEvent('click', { bubbles: true, cancelable: true, composed: true, view: G, pointerId: -1, pointerType: '', isPrimary: false })); }
  get hidden() { return this.hasAttribute('hidden'); } set hidden(v) { this.toggleAttribute('hidden', !!v); }
  get contentEditable() { const v = this.getAttribute('contenteditable'); return v === null ? 'inherit' : v === '' ? 'true' : v.toLowerCase(); } set contentEditable(v) { if (v === 'inherit') this.removeAttribute('contenteditable'); else this.setAttribute('contenteditable', v); }
  get isContentEditable() { return N.hostOf(this[I]) !== 0; }
  get draggable() { const v = (this.getAttribute('draggable') || '').toLowerCase(); return v === 'true' || v !== 'false' && (this.localName === 'img' || this.localName === 'a' && this.hasAttribute('href')); } set draggable(v) { this.setAttribute('draggable', !!v); }
  attachInternals() { if (!defined.has(this.localName) || this.hasAttribute('is')) throw new DOMException("Failed to execute 'attachInternals' on 'HTMLElement': Unable to attach ElementInternals to non-custom elements.", 'NotSupportedError'); if (this._ei) throw new DOMException('ElementInternals for the specified element was already attached.', 'NotSupportedError'); return hide(this, '_ei', new ElementInternals(this))._ei; }
  showPopover(o) { popShow(this, o && o.source); } hidePopover() { popHide(this); }
  togglePopover(o) { const on = pops.includes(this), to = typeof o === 'boolean' ? o : o && o.force; if (on && to !== true) popHide(this); else if (!on && to !== false) popShow(this, o && o.source); return pops.includes(this); }
  get popover() { return popKind(this); } set popover(v) { if (v == null) { popHide(this); this.removeAttribute('popover'); } else this.setAttribute('popover', v); }
}
def(HTMLElement.prototype, elemMixin);
def(HTMLElement.prototype, { get translate() { return !this.closest('[translate=no]'); }, set translate(v) { this.setAttribute('translate', v ? 'yes' : 'no'); }, get spellcheck() { return this.getAttribute('spellcheck') !== 'false'; }, set spellcheck(v) { this.setAttribute('spellcheck', !!v); } });
reflect(HTMLElement, { autocapitalize: 's', title: 's', lang: 's', dir: ['e', 'dir', '', 'ltr rtl auto'], accessKey: 's', inert: 'b', enterKeyHint: ['e', 'enterkeyhint', '', 'enter done go next previous search send'], inputMode: ['e', 'inputmode', '', 'none text tel url email numeric decimal search'] });
addHandlers(HTMLElement.prototype, handlers); addHandlers(Element.prototype, ['fullscreenchange', 'fullscreenerror']); addHandlers(ShadowRoot.prototype, ['slotchange']);
class HTMLUnknownElement extends HTMLElement {}

const html = (name, tags, spec, body, base) => {
  const C = { [name]: class extends (base || HTMLElement) {} }[name];
  if (spec) reflect(C, spec);
  if (body) def(C.prototype, body);
  for (const t of tags.split(' ')) if (t) tagProto[t] = C;
  hide(G, name, C);
  return C;
};
const urlProps = {};
for (const k of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin', 'username', 'password']) {
  // Of an address that is none, this much is known.
  const none = k === 'protocol' ? ':' : '', d = { get: function () { try { return new URL(this.href)[k]; } catch { return none; } } };
  if (k !== 'origin') d.set = function (v) { try { const u = new URL(this.href); u[k] = v; this.href = u.href; } catch { } };
  Object.defineProperty(urlProps, k, { ...d, configurable: true, enumerable: true });
}
const HTMLAnchorElement = html('HTMLAnchorElement', 'a', { href: 'u', target: 's', rel: 's', download: 's', hreflang: 's', type: 's', ping: 's', referrerPolicy: policyOf }, { toString() { return this.href; }, get text() { return this.textContent; }, set text(v) { this.textContent = v; }, get relList() { return new DOMTokenList(this, 'rel', S); }, set relList(v) { this.rel = v; } });
def(HTMLAnchorElement.prototype, urlProps);
def(html('HTMLAreaElement', 'area', { href: 'u', target: 's', alt: 's', referrerPolicy: policyOf }, { toString() { return this.href; }, get relList() { return new DOMTokenList(this, 'rel', S); }, set relList(v) { this.rel = v; } }).prototype, urlProps);
const HTMLBodyElement = html('HTMLBodyElement', 'body');
// A document without a window has nothing that they could be for.
const forWindow = C => { for (const h of ofWindow) prop(C.prototype, 'on' + h, function () { return this.ownerDocument === document ? G['on' + h] : null; }, function (v) { if (this.ownerDocument === document) G['on' + h] = v; }); };
forWindow(HTMLBodyElement);
html('HTMLHtmlElement', 'html'); html('HTMLHeadElement', 'head'); html('HTMLDivElement', 'div'); html('HTMLSpanElement', 'span'); html('HTMLParagraphElement', 'p'); html('HTMLHeadingElement', 'h1 h2 h3 h4 h5 h6'); html('HTMLBRElement', 'br'); html('HTMLHRElement', 'hr'); html('HTMLPreElement', 'pre listing xmp');
html('HTMLUListElement', 'ul'); html('HTMLOListElement', 'ol', { start: ['i', 'start', 1], reversed: 'b', type: 's' }); html('HTMLLIElement', 'li', { value: 'i' }); html('HTMLDListElement', 'dl'); html('HTMLQuoteElement', 'blockquote q', { cite: 'u' }); html('HTMLPictureElement', 'picture'); html('HTMLModElement', 'ins del'); html('HTMLTimeElement', 'time', { dateTime: 's' }); html('HTMLDataElement', 'data', { value: 's' });
for (const t of 'section article aside nav main header footer address b strong i em u s small sub sup code kbd samp var mark abbr cite dfn bdi bdo wbr dd dt figure figcaption hgroup summary noscript center ruby rt rp search big tt acronym basefont nobr noembed noframes plaintext rb rtc strike'.split(' ')) tagProto[t] = HTMLElement;
html('HTMLTitleElement', 'title', null, { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
html('HTMLBaseElement', 'base', { href: 'u', target: 's' });
html('HTMLMetaElement', 'meta', { name: 's', content: 's', httpEquiv: ['s', 'http-equiv'], media: 's' });
const sheetOf = { get sheet() { return !N.connected(this[I]) ? looseSheet(this) : !N.sheetBarred(this[I]) ? this._sh || (hide(this, '_sh', new CSSStyleSheet(KEY, this)), this._sh) : null; } };
// In a document without a window only scripts see a sheet, so it holds the rules itself: some put text in one to see what a rule comes to.
const looseSheet = e => {
  if (e.localName !== 'style' || !e.isConnected || !/^(text\/css)?$/i.test(e.getAttribute('type') || '')) { if (e._lo) hide(e, '_lo', null); return null; }
  const t = e.textContent; if (!e._lo || e._lo[0] !== t) { const s = new CSSStyleSheet(KEY, e); hide(s, '_l', splitRules(t)); hide(e, '_lo', [t, s]); } return e._lo[1];
};
def(html('HTMLStyleElement', 'style', { media: 's', type: 's' }, { get disabled() { return !!this.sheet?.disabled; }, set disabled(v) { if (this.sheet) this.sheet.disabled = v; } }).prototype, sheetOf);
def(html('HTMLLinkElement', 'link', { href: 'u', rel: 's', media: 's', type: 's', as: ['e', 'as', '', 'fetch audio audioworklet document embed font frame iframe image json manifest object paintworklet report script serviceworker sharedworker style track video worker xslt'], integrity: 's', disabled: 'b', fetchPriority: priorityOf, hreflang: 's', referrerPolicy: policyOf, imageSrcset: 's', imageSizes: 's' }, { set relList(v) { this.rel = v; }, get relList() { const l = new DOMTokenList(this, 'rel', S); hide(l, 'supports', t => ['stylesheet', 'preload', 'modulepreload', 'icon', 'prefetch', 'preconnect'].includes(String(t).toLowerCase())); return l; }, get sizes() { return new DOMTokenList(this, 'sizes', S); }, set sizes(v) { this.setAttribute('sizes', v); } }).prototype, sheetOf);
const HTMLScriptElement = html('HTMLScriptElement', 'script', { src: 'u', type: 's', defer: 'b', noModule: 'b', integrity: 's', charset: 's', referrerPolicy: policyOf, fetchPriority: priorityOf, htmlFor: ['s', 'for'], event: 's' }, { get text() { let s = ''; for (const c of this.childNodes) if (c.nodeType === 3 || c.nodeType === 4) s += c.data; return s; }, set text(v) { setText(this, ttScript(this, v, 'text')); }, get textContent() { return getText(this); }, set textContent(v) { setText(this, ttScript(this, v == null ? '' : v, 'textContent')); }, get innerText() { return N.innerText(this[I]); }, set innerText(v) { setInner(this, ttScript(this, v === null ? '' : v, 'innerText')); }, get async() { return this.hasAttribute('async') || N.dynScript(this[I]); }, set async(v) { this.toggleAttribute('async', !!v); N.setAsync(this[I], !!v); } });
HTMLScriptElement.supports = function supports(t) { return t === 'classic' || t === 'module' || t === 'importmap'; };
const HTMLTemplateElement = html('HTMLTemplateElement', 'template', { shadowRootMode: ['e', 'shadowrootmode', '', 'open closed'], shadowRootDelegatesFocus: 'b', shadowRootClonable: 'b', shadowRootSerializable: 'b' }, { get content() { return wrap(N.content(this[I])); } });
html('HTMLSlotElement', 'slot', { name: 's' }, {
  assignedNodes(o) { const l = wraps(N.assigned(this[I])); return o && o.flatten ? (l.length ? l : [...this.childNodes]).flatMap(n => n.localName === 'slot' && n.getRootNode() instanceof ShadowRoot ? n.assignedNodes(o) : [n]) : l; },
  assignedElements(o) { return this.assignedNodes(o).filter(n => n.nodeType === 1); }, assign() { },
});
const HTMLImageElement = html('HTMLImageElement', 'img', { alt: 's', src: 'u', srcset: 's', sizes: 's', loading: ['e', 'loading', 'eager', 'lazy'], decoding: ['e', 'decoding', 'auto', 'sync async'], fetchPriority: priorityOf, useMap: 's', isMap: 'b', name: 's', referrerPolicy: policyOf }, {
  get x() { return this.getBoundingClientRect().x; }, get y() { return this.getBoundingClientRect().y; },
  get naturalWidth() { return N.image(this[I])[1]; }, get naturalHeight() { return N.image(this[I])[2]; }, get complete() { return N.image(this[I])[0] !== 1; }, get currentSrc() { return N.image(this[I])[3]; },
  get width() { return N.metrics(this[I], 2) || this.naturalWidth || wholeIn(this.getAttribute('width')) || 0; }, set width(v) { this.setAttribute('width', unsigned(v, 0)); },
  get height() { return N.metrics(this[I], 3) || this.naturalHeight || wholeIn(this.getAttribute('height')) || 0; }, set height(v) { this.setAttribute('height', unsigned(v, 0)); },
  decode() { return new Promise((ok, no) => { const s = N.image(this[I])[0]; if (s === 2) ok(); else if (s === 1) { this.addEventListener('load', () => ok(), { once: true }); this.addEventListener('error', () => no(new DOMException('The source image cannot be decoded.', 'EncodingError')), { once: true }); } else no(new DOMException('The source image cannot be decoded.', 'EncodingError')); }); },
});
html('HTMLSourceElement', 'source', { src: 'u', srcset: 's', sizes: 's', media: 's', type: 's' });
html('HTMLIFrameElement', 'iframe', { src: 'u', name: 's', allow: 's', srcdoc: 's', width: 's', height: 's', allowFullscreen: 'b', referrerPolicy: policyOf, loading: ['e', 'loading', 'eager', 'lazy'], align: 's', frameBorder: 's', scrolling: 's', marginWidth: 'l', marginHeight: 'l' }, {
  get contentWindow() { return inFrame(this); },
  // Same-origin frames expose their real document through the frame bridge; foreign and opaque ones give null.
  get contentDocument() { if (!N.connected(this[I])) return null; const st = winDocState(N.frame(this[I])); return st ? st.doc : null; }, get sandbox() { return new DOMTokenList(this, 'sandbox', S); }, set sandbox(v) { this.setAttribute('sandbox', v); } });
// These two are the address of code, and markup.
for (const [C, k, t, n] of [[HTMLScriptElement, 'src', 2, 'HTMLScriptElement src'], [G.HTMLIFrameElement, 'srcdoc', 0, 'HTMLIFrameElement srcdoc']]) prop(C.prototype, k, Object.getOwnPropertyDescriptor(C.prototype, k).get, Object.getOwnPropertyDescriptor({ set [k](v) { setAttr(this, k, ttText(t, v, n)); } }, k).set);
html('HTMLEmbedElement', 'embed', { src: 'u', type: 's' }); const HTMLObjectElement = html('HTMLObjectElement', 'object', { data: 'u', type: 's' }, { get contentDocument() { return null; }, get contentWindow() { return null; } });
__MEDIA__
html('HTMLDetailsElement', 'details', { open: 'b', name: 's' });
// `toggle` comes a little later, and once for all changes until then.
function toggled(e, on, by) {
  const t = { was: e._tg ? e._tg.was : on ? 'closed' : 'open' }; hide(e, '_tg', t);
  mTask(() => { if (e._tg !== t) return; hide(e, '_tg', null); deliver(e, new ToggleEvent('toggle', { oldState: t.was, newState: on ? 'open' : 'closed', source: by })); });
}
const beforeToggle = (e, on, by) => deliver(e, new ToggleEvent('beforetoggle', { cancelable: on, oldState: on ? 'closed' : 'open', newState: on ? 'open' : 'closed', source: by }));
// Of several with the same name only one is open.
function unfold(e, on) {
  toggled(e, on); const n = on && e.getAttribute('name');
  if (n) for (const d of e.getRootNode().querySelectorAll('details[open][name]')) if (d !== e && d.getAttribute('name') === n) d.removeAttribute('open');
}
const idIn = (e, id) => { const r = e.getRootNode(); return id && r.getElementById ? r.getElementById(id) : null; };
// ---- popovers: those that are open, the last one on top
const pops = [];
const popKind = e => { const v = e.getAttribute('popover'); return v === null ? null : /^(auto)?$/i.test(v) ? 'auto' : /^hint$/i.test(v) ? 'hint' : 'manual'; };
// Only what is in the page itself can open there.
const inPage = e => N.connected(e[I]);
const popGone = () => { for (const e of pops.filter(e => !inPage(e))) { pops.splice(pops.indexOf(e), 1); N.pop(e[I], false, 0); } };
// The open one that a node is in, or that a button in there belongs to.
const popOf = n => { let p = n ? pops.findLast(p => p.contains(n)) : undefined; const b = n && n.closest && n.closest('[popovertarget]'), t = b && popTarget(b); if (t && pops.indexOf(t) > pops.indexOf(p)) p = t; return p; };
const popTarget = b => b._pt || idIn(b, b.getAttribute('popovertarget')) || null;
// Closes all that a click elsewhere closes, except for `p` and those it was opened from.
function popClear(p, focus) { const keep = new Set(); for (; p && !keep.has(p); p = p._up) keep.add(p); for (const e of pops.filter(e => !keep.has(e) && popKind(e) !== 'manual').reverse()) popHide(e, focus); }
function popShow(e, by) {
  const k = popKind(e); popGone();
  if (!k) throw new DOMException("Not supported on elements that do not have a valid value for the 'popover' attribute.", 'NotSupportedError');
  if (pops.includes(e)) return;
  if (!inPage(e) || e instanceof HTMLDialogElement && e.open) throw new DOMException('Invalid on popover elements which are disconnected or open dialogs.', 'InvalidStateError');
  if (!beforeToggle(e, true, by ?? null) || !popKind(e) || !inPage(e) || pops.includes(e)) return;
  const up = popOf(e.parentNode) || popOf(by); if (k !== 'manual') popClear(up, false);
  hide(e, '_up', up); hide(e, '_pf', document.activeElement); pops.push(e); N.pop(e[I], true, by && !foreign(by) && by[I] || 0);
  const f = e.autofocus ? e : e.querySelector('[autofocus]'); if (f) f.focus(); toggled(e, true, by ?? null);
}
function popHide(e, focus = true) {
  popGone(); if (!pops.includes(e)) return;
  for (const q of pops.filter(q => q._up === e).reverse()) popHide(q, focus);
  beforeToggle(e, false); if (!pops.includes(e)) return;
  pops.splice(pops.indexOf(e), 1); N.pop(e[I], false, 0);
  const f = e._pf; if (focus && f && f !== document.body && inPage(f) && e.contains(document.activeElement)) f.focus({ preventScroll: true });
  toggled(e, false);
}
html('HTMLDialogElement', 'dialog', { open: 'b' }, {
  get returnValue() { return this._rv || ''; }, set returnValue(v) { hide(this, '_rv', String(v)); },
  _open(modal) {
    if (this.open) { if (N.isModal(this[I]) === modal) return; throw new DOMException('The dialog is already open.', 'InvalidStateError'); }
    if (modal && !inPage(this)) throw new DOMException('The element is not in a Document.', 'InvalidStateError');
    if (!beforeToggle(this, true) || this.open || modal && !inPage(this)) return;
    hide(this, '_pf', document.activeElement); this.open = true; if (modal) { popClear(null, false); N.modal(this[I], true); } toggled(this, true);
    if (this.autofocus) return this.focus(); const l = [...this.querySelectorAll('a[href],button,input,select,textarea,summary,iframe,[tabindex],[contenteditable]')];
    for (const e of [...this.querySelectorAll('[autofocus]'), ...l, this]) { e.focus(); if (document.activeElement === e) return; }
    if (modal && document.activeElement) document.activeElement.blur();
  },
  show() { this._open(false); }, showModal() { this._open(true); },
  close(v) {
    if (!this.open) return; beforeToggle(this, false); if (!this.open) return; const modal = N.isModal(this[I]), f = this._pf, a = document.activeElement;
    if (v !== undefined) this.returnValue = v; this.open = false; N.modal(this[I], false);
    // The focus goes back to where it was before.
    if (f && f !== document.body && inPage(f) && (modal || this.contains(a))) f.focus({ preventScroll: true });
    mTask(() => deliver(this, new Event('close'))); toggled(this, false);
  }, requestClose(v) { if (this.open && deliver(this, new Event('cancel', { cancelable: true }))) this.close(v); },
});
html('HTMLProgressElement', 'progress', { max: ['g', 'max', 1] }, { get value() { return Math.min(Math.max(realIn(this.getAttribute('value')) || 0, 0), this.max); }, set value(v) { if (!isFinite(v = +v)) throw new TypeError("Failed to set the 'value' property on 'HTMLProgressElement': The provided double value is non-finite."); this.setAttribute('value', v); }, get position() { return this.hasAttribute('value') ? this.value / this.max : -1; } });
html('HTMLMeterElement', 'meter', { min: ['f', 'min', 0], max: ['f', 'max', 1], low: ['f', 'low', 0], high: ['f', 'high', 1], optimum: ['f', 'optimum', .5] }, { get value() { return parseFloat(this.getAttribute('value')) || 0; }, set value(v) { this.setAttribute('value', v); } });

// ---- forms
const formOwner = { get form() { return wrap(N.formOf(this[I])); }, get labels() { const id = this.id; return mkList([...(id ? document.querySelectorAll(`label[for="${CSS.escape(id)}"]`) : []), ...(this.closest('label') ? [this.closest('label')] : [])]); } };
const mail = /^[\w.!#$%&'*+\/=?^`{|}~-]+@[a-z\d](?:[a-z\d-]{0,61}[a-z\d])?(?:\.[a-z\d](?:[a-z\d-]{0,61}[a-z\d])?)*$/i;
const isUrl = v => { try { return !!new URL(v); } catch { return false; } };
const validity = {
  // Hidden, switched off and read-only controls are never wrong.
  get willValidate() { return !(N.off(this[I]) || /^(hidden|reset|button)$/.test(this.type) || this.readOnly && !/^(checkbox|radio|range|color|file)$/.test(this.type) || this.closest('datalist')); },
  get validity() {
    const v = this.value, t = this.type, a = k => this.getAttribute(k), will = this.willValidate, words = /^(text|search|tel|url|email|password|textarea)$/.test(t), n = will && !words ? spanOf(this) : null;
    const r = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooShort: false, tooLong: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false, customError: !!this._cv };
    if (will) {
      r.valueMissing = this.required && (t === 'checkbox' ? !this.checked : t === 'radio' ? !radioGroup(this).some(x => x.checked) : !v);
      const all = t === 'email' && this.multiple ? v.split(',') : [v];
      if (v && t === 'email') r.typeMismatch = !all.every(x => mail.test(x)); else if (v && t === 'url') r.typeMismatch = !isUrl(v);
      const pat = words && t !== 'textarea' && a('pattern'); if (pat && v) try { const x = new RegExp('^(?:' + pat + ')$', 'v'); r.patternMismatch = !all.every(v => x.test(v)); } catch { }
      if (words && v && N.typed(this[I])) { r.tooShort = this.minLength > v.length; r.tooLong = this.maxLength >= 0 && this.maxLength < v.length; }
      if (n && v) { r.rangeUnderflow = n.now < n.lo; r.rangeOverflow = n.now > n.hi; const k = (n.now - n.base) / n.step; r.stepMismatch = n.step > 0 && Math.abs(k - Math.round(k)) > 1e-7 * Math.max(1, Math.abs(k)); }
      r.badInput = !v && !!cleans[t] && N.typed(this[I]) && N.value(this[I]) !== '';
    }
    r.valid = !Object.values(r).some(Boolean);
    return assignTo(Object.create(ValidityState.prototype), r);
  },
  get validationMessage() {
    const v = this.validity, t = this.type; if (v.valid) return '';
    return this._cv || (v.valueMissing ? t === 'checkbox' ? 'Please tick this box if you want to proceed.' : t === 'radio' ? 'Please select one of these options.' : t.startsWith('select') ? 'Please select an item in the list.' : 'Please fill out this field.' : v.badInput ? 'Please enter a valid value.'
      : v.typeMismatch ? t === 'email' ? 'Please enter an email address.' : 'Please enter a URL.' : v.tooShort ? `Please use at least ${this.minLength} characters.` : v.rangeUnderflow ? `Value must be ${this.min} or later.`.replace(/or later/, /^(number|range)$/.test(t) ? 'or more' : '$&')
      : v.rangeOverflow ? `Value must be ${this.max} or earlier.`.replace(/or earlier/, /^(number|range)$/.test(t) ? 'or less' : '$&') : v.stepMismatch ? 'Please enter a valid value.' : 'Please match the requested format.' + (this.title ? ' ' + this.title : ''));
  },
  setCustomValidity(m) { hide(this, '_cv', String(m)); N.touch(this[I]); },
  checkValidity() { return !this.willValidate || this.validity.valid || void deliver(this, new Event('invalid', { cancelable: true })) || false; },
  reportValidity() { return report1([this]); },
};
// Tells all controls that are wrong, and the user about the first one.
function report1(l) {
  const bad = l.filter(e => e.willValidate && !e.validity.valid);
  const mute = bad.map(e => !deliver(e, new Event('invalid', { cancelable: true }))), e = bad[mute.indexOf(false)];
  if (e) { e.focus(); N.notify(e.validationMessage); } return !bad.length;
}
// What the value of some inputs can be: anything else counts as nothing.
const DAY = 864e5, isDay = v => { const m = /^(\d{4,6})-(\d\d)-(\d\d)$/.exec(v); return !!m && +m[1] > 0 && +m[2] > 0 && +m[2] < 13 && +m[3] > 0 && +m[3] <= new Date(Date.UTC(2000 + m[1] % 400, +m[2], 0)).getUTCDate(); };
const isTime = v => /^([01]\d|2[0-3]):[0-5]\d(:[0-5]\d(\.\d{1,3})?)?$/.test(v), toDay = n => new Date(n).toISOString().slice(0, 10);
const toTime = n => { const t = new Date((n % DAY + DAY) % DAY).toISOString().slice(11, 23); return t.endsWith('.000') ? t.endsWith(':00.000') ? t.slice(0, 5) : t.slice(0, 8) : t; };
const week1 = y => { const d = Date.UTC(y, 0, 4); return d - (new Date(d).getUTCDay() + 6) % 7 * DAY; };
const cleans = {
  number: (e, v) => /^-?(\d+(\.\d+)?|\.\d+)(e[+-]?\d+)?$/i.test(v) && isFinite(v) ? v : '', range: (e, v) => N.near(e[I], /^-?(\d+(\.\d+)?|\.\d+)(e[+-]?\d+)?$/i.test(v) ? +v : NaN),
  color: (e, v) => /^#[\da-f]{6}$/i.test(v) ? v.toLowerCase() : (/^rgb\((\d+), (\d+), (\d+)\)$/.exec(N.color(v)) || [0, 0, 0, 0]).slice(1).reduce((s, c) => s + (+c).toString(16).padStart(2, '0'), '#'), date: (e, v) => isDay(v) ? v : '', time: (e, v) => isTime(v) ? v : '', month: (e, v) => isDay(v + '-01') ? v : '',
  week: (e, v) => { const m = /^(\d{4,6})-W(\d\d)$/.exec(v); return m && +m[2] > 0 && week1(+m[1]) + (m[2] - 1) * 7 * DAY < week1(+m[1] + 1) ? v : ''; }, 'datetime-local': (e, v) => { const [d, t] = v.split(/[T ]/); return isDay(d) && t && isTime(t) ? d + 'T' + t : ''; },
  email: (e, v) => e.multiple ? v.split(',').map(x => x.trim()).join(',') : v.trim(), url: (e, v) => v.trim(),
};
// Values as numbers and back, and how far a step goes.
const asNumber = {
  number: [v => +v, String, 1, 1], range: [v => +v, String, 1, 1], date: [v => Date.parse(v), toDay, DAY, 1], time: [v => Date.parse('1970-01-01T' + v + 'Z'), toTime, 1000, 60], 'datetime-local': [v => Date.parse(v + 'Z'), n => toDay(n) + 'T' + toTime(n), 1000, 60],
  month: [v => (v.slice(0, -3) - 1970) * 12 + +v.slice(-2) - 1, n => toDay(Date.UTC(1970, n, 1)).slice(0, 7), 1, 1], week: [v => week1(+v.slice(0, -4)) + (v.slice(-2) - 1) * 7 * DAY, n => { const y = new Date(n + 3 * DAY).getUTCFullYear(); return `${y}-W${String(Math.round((n - week1(y)) / DAY / 7) + 1).padStart(2, '0')}`; }, 7 * DAY, 1],
};
function spanOf(e) {
  const t = e.type, k = asNumber[t]; if (!k) return null; const get = a => { const v = e.getAttribute(a), c = v === null ? '' : t === 'range' ? cleans.number(e, v) : cleans[t](e, v); return c === '' ? NaN : k[0](c); };
  const lo = get('min'), hi = get('max'), base = isNaN(lo) ? get('value') : lo, s = (e.getAttribute('step') || '').trim();
  return { now: e.value === '' ? NaN : k[0](e.value), lo, hi, base: isNaN(base) ? t === 'week' ? -3 * DAY : 0 : base, step: /^any$/i.test(s) ? 0 : (+s > 0 ? +s : k[3]) * k[2] };
}
const textSel = {
  get selectionStart() { return N.sel(this[I])[0]; }, set selectionStart(v) { N.setSel(this[I], v, Math.max(v, N.sel(this[I])[1]), false); },
  get selectionEnd() { return N.sel(this[I])[1]; }, set selectionEnd(v) { N.setSel(this[I], Math.min(v, N.sel(this[I])[0]), v, false); },
  get selectionDirection() { return N.sel(this[I])[2] ? 'backward' : 'forward'; }, set selectionDirection(v) { this.setSelectionRange(this.selectionStart, this.selectionEnd, v); },
  select() { N.setSel(this[I], 0, this.value.length, false); this.focus(); },
  setSelectionRange(a, b, d) { N.setSel(this[I], a, b, d === 'backward'); },
  setRangeText(t, a, b, how = 'preserve') {
    const v = this.value, s = N.sel(this[I]); t = String(t); if (a === undefined) [a, b] = s; a = Math.min(a, v.length); b = Math.min(b, v.length);
    this.value = v.slice(0, a) + t + v.slice(b); const z = a + t.length, keep = (o, end) => o <= a ? o : o >= b ? o + z - b : end;
    N.setSel(this[I], ...{ select: [a, z], start: [a, a], end: [z, z] }[how] || [keep(s[0], a), keep(s[1], z)], false);
  },
};
const radioGroup = e => { const n = e.getAttribute('name'); return n ? [...(e.form || document).querySelectorAll('input[type=radio]')].filter(x => x.getAttribute('name') === n && x.form === e.form) : [e]; };
const encodings = 'application/x-www-form-urlencoded multipart/form-data text/plain', formAction = { get formAction() { const v = this.getAttribute('formaction'); return v ? N.resolve(v) || v : document.URL; }, set formAction(v) { this.setAttribute('formaction', v); } };
const ofSubmit = { formNoValidate: ['b', 'formnovalidate'], formMethod: ['e', 'formmethod', '', 'get post dialog', 'get'], formEnctype: ['e', 'formenctype', '', encodings, encodings.split(' ')[0]], formTarget: ['s', 'formtarget'] };
const HTMLInputElement = html('HTMLInputElement', 'input', { webkitdirectory: 'b', name: 's', placeholder: 's', defaultValue: ['s', 'value'], defaultChecked: ['b', 'checked'], disabled: 'b', readOnly: 'b', required: 'b', multiple: 'b', min: 's', max: 's', step: 's', pattern: 's', autocomplete: 's', accept: 's', alt: 's', src: 'u', maxLength: ['m', 'maxlength', -1], minLength: ['m', 'minlength', -1], size: ['p', 'size', 20], ...ofSubmit }, {
  get type() { const t = low(this.getAttribute('type') || 'text'); return ['text', 'search', 'tel', 'url', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number', 'range', 'color', 'checkbox', 'radio', 'file', 'submit', 'image', 'reset', 'button', 'hidden'].includes(t) ? t : 'text'; }, set type(v) { this.setAttribute('type', v); },
  get value() { const t = this.type; if (t === 'checkbox' || t === 'radio') return this.getAttribute('value') ?? 'on'; if (t === 'file') { const f = fileList(this)[0]; return f ? 'C:\\fakepath\\' + f.name : ''; } const v = N.value(this[I]), c = cleans[t]; return c ? c(this, v) : v; }, set value(v) { v = v == null ? '' : String(v); const t = this.type, c = cleans[t]; if (t === 'file') { if (v) throw new DOMException("Failed to set the 'value' property on 'HTMLInputElement': This input element accepts a filename, which may only be programmatically set to the empty string.", 'InvalidStateError'); fileSet(this, []); } else if (t === 'checkbox' || t === 'radio' || t === 'hidden') this.setAttribute('value', v); else N.setValue(this[I], c ? c(this, v) : v); },
  get checked() { return N.checked(this[I]); }, set checked(v) { if (v && this.type === 'radio') for (const r of radioGroup(this)) if (r !== this) N.setChecked(r[I], false); N.setChecked(this[I], !!v); },
  get indeterminate() { return N.mixed(this[I]); }, set indeterminate(v) { N.setMixed(this[I], !!v); },
  get valueAsNumber() { const k = asNumber[this.type], v = this.value; return k && v !== '' ? k[0](v) : NaN; }, set valueAsNumber(v) { const k = asNumber[this.type]; this.value = k && !isNaN(v) ? k[1](+v) : ''; },
  get valueAsDate() { const v = this.value; return !v || !/^(date|month|week|time)$/.test(this.type) ? null : this.type === 'month' ? new Date(v) : new Date(this.valueAsNumber); }, set valueAsDate(d) { if (this.type === 'month') this.value = d ? d.toISOString().slice(0, 7) : ''; else this.valueAsNumber = d ? +d : NaN; },
  get files() { return this.type === 'file' ? fileList(this) : null; }, set files(v) { if (v === null || this.type !== 'file') return; if (!(v instanceof FileList)) throw new TypeError("Failed to set the 'files' property on 'HTMLInputElement': Failed to convert value to 'FileList'."); fileSet(this, v); }, get list() { return document.getElementById(this.getAttribute('list') || ''); },
  stepUp(n = 1) {
    const t = this.type, k = asNumber[t]; if (!k) throw new DOMException('This form element is not steppable.', 'InvalidStateError'); if (/^(number|range)$/.test(t)) { this.value = N.stepped(this[I], n); return; }
    const s = spanOf(this), v = (isNaN(s.now) ? 0 : s.now) + n * (s.step || k[2] * k[3]); this.value = k[1](v < s.lo ? s.lo : v > s.hi ? s.hi : v);
  }, stepDown(n = 1) { this.stepUp(-n); }, showPicker() { if (this.type !== 'file') return; if (!N.recent()) throw new DOMException("Failed to execute 'showPicker' on 'HTMLInputElement': HTMLInputElement::showPicker() requires a user gesture.", 'NotAllowedError'); filePick(this); },
});
const HTMLTextAreaElement = html('HTMLTextAreaElement', 'textarea', { name: 's', placeholder: 's', disabled: 'b', readOnly: 'b', required: 'b', rows: ['q', 'rows', 2], cols: ['q', 'cols', 20], maxLength: ['m', 'maxlength', -1], minLength: ['m', 'minlength', -1], autocomplete: 's', wrap: 's' }, { get type() { return 'textarea'; }, get value() { return N.value(this[I]); }, set value(v) { N.setValue(this[I], v == null ? '' : String(v)); }, get defaultValue() { return this.textContent; }, set defaultValue(v) { this.textContent = v; }, get textLength() { return this.value.length; } });
const HTMLSelectElement = html('HTMLSelectElement', 'select', { name: 's', disabled: 'b', required: 'b', multiple: 'b', size: 'w', autocomplete: 's' }, {
  get type() { return this.multiple ? 'select-multiple' : 'select-one'; },
  get options() { const s = this; if (s._ops) return s._ops; const l = live(HTMLOptionsCollection.prototype, () => N.nodes(N.options(this[I]), HTMLOptionsCollection.prototype)); return hide(s, '_ops', new Proxy(l, { get(t, k) { return k === 'selectedIndex' ? s.selectedIndex : k === 'add' ? (o, b) => s.add(o, b) : k === 'remove' ? i => s.remove(i) : t[k]; }, set(t, k, v) { if (k === 'length') { while (s.options.length > v) s.options[s.options.length - 1].remove(); while (s.options.length < v) s.append(document.createElement('option')); } else if (k === 'selectedIndex') s.selectedIndex = v; else if (typeof k === 'string' && /^\d+$/.test(k)) { const old = s.options[k]; if (v == null) { if (old) old.remove(); } else if (!(v instanceof HTMLOptionElement)) throw new TypeError("Failed to set an indexed property on 'HTMLOptionsCollection': parameter 2 is not of type 'HTMLOptionElement'."); else if (old) old.replaceWith(v); else { while (s.options.length < k) s.append(document.createElement('option')); s.append(v); } } return true; } }))._ops; },
  get length() { return N.options(this[I]).length; }, set length(n) { this.options.length = n; }, namedItem(n) { return this.options.namedItem(n); }, get selectedOptions() { return collect(this, '_so', () => [...this.options].filter(o => o.selected)); },
  get selectedIndex() { return N.options(this[I]).indexOf(N.selected(this[I])); }, set selectedIndex(i) { N.select(this[I], N.options(this[I])[i] || 0); },
  get value() { const o = wrap(N.selected(this[I])); return o ? o.value : ''; }, set value(v) { v = String(v); const o = [...this.options].find(o => o.value === v); N.select(this[I], o ? o[I] : 0); },
  add(o, b) { insert(this, o, typeof b === 'number' ? this.options[b] || null : b || null); }, item(i) { return this.options[i] || null; }, remove(i) { if (i === undefined) childMixin.remove.call(this); else if (this.options[i]) this.options[i].remove(); }, showPicker() { },
});
const HTMLOptionElement = html('HTMLOptionElement', 'option', { disabled: 'b', defaultSelected: ['b', 'selected'] }, {
  get value() { return this.getAttribute('value') ?? this.text; }, set value(v) { this.setAttribute('value', v); }, get text() { return this.textContent.trim().replace(/\s+/g, ' '); }, set text(v) { this.textContent = v; }, get label() { return this.getAttribute('label') || this.text; }, set label(v) { this.setAttribute('label', v); },
  get index() { const s = this.closest('select'); return s ? N.options(s[I]).indexOf(this[I]) : 0; }, get selected() { const s = this.closest('select'); return s && !s.multiple ? N.selected(s[I]) === this[I] : N.checked(this[I]); }, set selected(v) { const s = this.closest('select'); if (s && !s.multiple && v) N.select(s[I], this[I]); else N.setChecked(this[I], !!v); }, get form() { const s = this.closest('select'); return s && s.form; },
});
html('HTMLOptGroupElement', 'optgroup', { label: 's', disabled: 'b' }); html('HTMLDataListElement', 'datalist', null, { get options() { return collect(this, '_opts', () => [...this.querySelectorAll('option')]); } }); html('HTMLLegendElement', 'legend', null, { get form() { const p = this.parentNode; return p && p.localName === 'fieldset' ? p.form : null; } });
const HTMLButtonElement = html('HTMLButtonElement', 'button', { name: 's', value: 's', disabled: 'b', type: ['e', 'type', 'submit', 'reset button'], ...ofSubmit });
const HTMLLabelElement = html('HTMLLabelElement', 'label', { htmlFor: ['s', 'for'] }, { get control() { const f = this.getAttribute('for'), l = 'button,input:not([type=hidden]),meter,output,progress,select,textarea', c = f === null ? this.querySelector(l) : idIn(this, f); return c && (c.matches(l) || c.constructor.formAssociated) ? c : null; }, get form() { const c = this.control; return c && c.form; } });
// These have a value or parts, but are never wrong.
const neverWrong = { get form() { return wrap(N.formOf(this[I])); }, get willValidate() { return false; }, get validationMessage() { return ''; }, get validity() { const r = Object.fromEntries('valueMissing typeMismatch patternMismatch tooLong tooShort rangeUnderflow rangeOverflow stepMismatch badInput'.split(' ').map(k => [k, false])); r.customError = !!this._cv; r.valid = !this._cv; return assignTo(Object.create(ValidityState.prototype), r); }, checkValidity() { return true; }, reportValidity() { return true; }, setCustomValidity(m) { hide(this, '_cv', String(m)); } };
def(html('HTMLFieldSetElement', 'fieldset', { name: 's', disabled: 'b' }, { get type() { return 'fieldset'; }, get elements() { return live(HTMLCollection.prototype, () => N.list([...this.querySelectorAll('button,fieldset,input,object,output,select,textarea')], HTMLCollection.prototype)); } }).prototype, neverWrong);
def(html('HTMLOutputElement', 'output', { name: 's' }, { get type() { return 'output'; }, get value() { return this.textContent; }, set value(v) { hide(this, '_dv', this.defaultValue); this.textContent = v; }, get defaultValue() { return this._dv ?? this.textContent; }, set defaultValue(v) { if (this._dv === undefined) this.textContent = v; else hide(this, '_dv', String(v)); }, get htmlFor() { return new DOMTokenList(this, 'for', S); }, set htmlFor(v) { this.setAttribute('for', v); } }).prototype, neverWrong);
for (const t of ['output', 'progress', 'meter']) def(tagProto[t].prototype, { get labels() { return Reflect.get(formOwner, 'labels', this); } });
for (const C of [HTMLInputElement, HTMLTextAreaElement, HTMLSelectElement, HTMLButtonElement]) { def(C.prototype, formOwner); def(C.prototype, validity); }
const popBy = { get popoverTargetElement() { return popTarget(this); }, set popoverTargetElement(e) { hide(this, '_pt', e || undefined); this.toggleAttribute('popovertarget', !!e); }, get popoverTargetAction() { const v = (this.getAttribute('popovertargetaction') || '').toLowerCase(); return v === 'show' || v === 'hide' ? v : 'toggle'; }, set popoverTargetAction(v) { this.setAttribute('popovertargetaction', v); } };
for (const C of [HTMLInputElement, HTMLButtonElement]) { def(C.prototype, popBy); def(C.prototype, formAction); }
def(HTMLObjectElement.prototype, neverWrong);
// A picture that sends the form has a size.
for (const [k, i] of [['width', 2], ['height', 3]]) prop(HTMLInputElement.prototype, k, function () { return this.type === 'image' ? N.metrics(this[I], i) || wholeIn(this.getAttribute(k)) || 0 : 0; }, function (v) { this.setAttribute(k, unsigned(v, 0)); });
def(HTMLInputElement.prototype, textSel); def(HTMLTextAreaElement.prototype, textSel);
const HTMLFormElement = html('HTMLFormElement', 'form', { name: 's', target: 's', method: ['e', 'method', 'get', 'post dialog'], enctype: ['e', 'enctype', encodings.split(' ')[0], encodings], encoding: ['e', 'enctype', encodings.split(' ')[0], encodings], noValidate: ['b', 'novalidate'], autocomplete: ['e', 'autocomplete', 'on', 'off on'], rel: 's', acceptCharset: ['s', 'accept-charset'] }, {
  get relList() { return new DOMTokenList(this, 'rel', S); }, set relList(v) { this.rel = v; },
  get action() { return this.getAttribute('action') ? N.resolve(this.getAttribute('action')) : location.href; }, set action(v) { this.setAttribute('action', v); },
  get elements() {
    const f = this; return f._els || hide(f, '_els', live(HTMLFormControlsCollection.prototype, () => N.list([...f.getRootNode().querySelectorAll('button,fieldset,input,object,output,select,textarea')].filter(e => (e.type !== 'image' || e.localName !== 'input') && (e.form === undefined ? e.closest('form') : e.form) === f), HTMLFormControlsCollection.prototype)))._els;
  },
  get length() { return this.elements.length; },
  submit() { submitForm(this, null); },
  requestSubmit(b = null) {
    if (!inPage(this)) return;
    if (b && !/^(submit|image)$/.test(b.type)) throw new TypeError('The specified element is not a submit button.'); if (b && b.form !== this) throw new DOMException('The specified element is not owned by this form element.', 'NotFoundError');
    N.tried([...this.elements].map(e => e[I])); if (!this.noValidate && !(b && b.formNoValidate) && !this.reportValidity()) return; if (deliver(this, new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: b || null }))) submitForm(this, b);
  },
  reset() { if (!deliver(this, new Event('reset', { bubbles: true, cancelable: true }))) return; for (const e of this.elements) if (e.type === 'file') fileSet(e, []); else if (e instanceof HTMLOutputElement) { const v = e.defaultValue; hide(e, '_dv', undefined); e.textContent = v; } else N.resetControl(e[I]); },
  checkValidity() { return [...this.elements].map(e => !e.checkValidity || e.checkValidity()).every(Boolean); },
  reportValidity() { return report1([...this.elements].filter(e => e.willValidate !== undefined)); },
});
// A form has its controls under their numbers and names, `form[0]` and `form.email`, and a `select` has its options.
// `at` gives what has a number, `size` how many there are and `called` what has a name; `sets`: scripts can put something else there.
prop(HTMLFormElement.prototype, 'encoding', ...Object.values(Object.getOwnPropertyDescriptor({ get encoding() { return this.enctype; }, set encoding(v) { this.enctype = v; } }, 'encoding')).slice(0, 2));
const FormProto = HTMLFormElement.prototype, SelectProto = HTMLSelectElement.prototype;
for (const p of [FormProto, SelectProto]) hide(p, Symbol.iterator, Array.prototype[Symbol.iterator]);
const placed = k => typeof k === 'string' && /^(0|[1-9]\d{0,9})$/.test(k);
// One whose node is in another window has nothing itself but what a page has given it, and the rest is there.
const parts = (at, size, called, sets, more) => ({
  get(t, k, r) { return t[I] === undefined && typeof k === 'string' && !there(t, k) ? farAsk(t, k, 0) : placed(k) ? at(r, k) : typeof k !== 'string' || there(t, k) ? seen(t, k, r) : called(r, k); },
  has(t, k) { return t[I] === undefined ? there(t, k) : placed(k) ? +k < size(wrap(t[I])) : there(t, k) || typeof k === 'string' && called(wrap(t[I]), k) !== undefined; },
  ownKeys(t) { return t[I] === undefined ? Reflect.ownKeys(t) : [...Array.from({ length: size(wrap(t[I])) }, (_, i) => String(i)), ...Reflect.ownKeys(t)]; },
  getOwnPropertyDescriptor(t, k) {
    const d = Reflect.getOwnPropertyDescriptor(t, k); if (d || typeof k !== 'string' || t[I] === undefined) return d;
    const n = placed(k), v = n ? at(wrap(t[I]), k) : there(t, k) ? undefined : called(wrap(t[I]), k); return v === undefined ? undefined : { value: v, writable: n && sets, enumerable: n, configurable: true };
  },
  ...more,
});
const formParts = parts((f, k) => f.elements[k], f => f.elements.length, (f, k) => {
  const l = [...f.elements].filter(e => e.id === k || e.getAttribute('name') === k); return l.length > 1 ? radioList(l) : l[0];
}, false, { defineProperty(t, k, d) { return !placed(k) && Reflect.defineProperty(t, k, d); } });
const selectParts = parts((s, k) => wrap(N.options(s[I])[k]) || undefined, s => N.options(s[I]).length, () => undefined, true, {
  defineProperty(t, k, d) { if (!placed(k)) return Reflect.defineProperty(t, k, d); if (!('value' in d)) return false; wrap(t[I]).options[k] = d.value; return true; },
});
function submitForm(f, b) {
  const fd = new FormData(f, b), action = (b && b.getAttribute('formaction')) ? N.resolve(b.getAttribute('formaction')) : f.action;
  // The button can say otherwise than the form.
  const own = (k, a) => (b && b.getAttribute('form' + a) || f.getAttribute(a) || k).toLowerCase(), method = own('get', 'method'), type = own('', 'enctype');
  const base = document.querySelector('base[target]'), target = b && b.getAttribute('formtarget') || f.getAttribute('target') || base && base.getAttribute('target') || '';
  if (/^javascript:/i.test(action)) return N.maySend(action) ? runAddress(action) : undefined;
  if (method === 'dialog') { const d = f.closest('dialog'); if (d) d.close(b ? b.value : undefined); return; }
  const crlf = v => v.replace(/\r\n?|\n/g, '\r\n'), l = fd._l.map(([k, v]) => [crlf(k), typeof v === 'string' ? crlf(v) : v]), q = new URLSearchParams(l.map(([k, v]) => [k, typeof v === 'string' ? v : v.name]));
  if (method === 'post') {
    if (type === 'multipart/form-data') { fd._l.splice(0, fd._l.length, ...l); const [ct, body] = multipart(fd); N.navigate(action, false, 'POST', ct, blobWire(body), target); }
    else if (type === 'text/plain') N.navigate(action, false, 'POST', type, enc(l.map(([k, v]) => `${k}=${typeof v === 'string' ? v : v.name}\r\n`).join('')).buffer, target);
    else N.navigate(action, false, 'POST', 'application/x-www-form-urlencoded', enc(q.toString()).buffer, target);
  } else { const u = new URL(action); u.search = q.toString(); N.navigate(u.href, false, 'get', '', null, target); }
}

// ---- tables
// The row or cell at `i`, for a new one (`more`) or one to delete; -1 is the end.
const rowAt = (l, i, more) => { i = Math.trunc(i) || 0; if (i < -1 || i > l.length - 1 + more && i !== -1) throw new DOMException('The index is not in the allowed range.', 'IndexSizeError'); return l[i === -1 && !more ? l.length - 1 : i] || null; };
const rowsOf = e => collect(e, '_rows', () => [...e.children].filter(c => c.localName === 'tr'));
const part = (t, n) => [...t.children].find(c => c.localName === n) || null;
html('HTMLTableElement', 'table', null, { get rows() { return collect(this, '_rows', () => { const l = [...this.children].flatMap(c => c.localName === 'tr' ? [c] : /^t(body|head|foot)$/.test(c.localName) ? [...c.children].filter(r => r.localName === 'tr') : []), of = r => ({ thead: 0, tfoot: 2 })[r.parentNode.localName] ?? 1; return l.map((r, i) => [r, of(r), i]).sort((a, b) => a[1] - b[1] || a[2] - b[2]).map(r => r[0]); }); }, get tBodies() { return collect(this, '_tb', () => [...this.children].filter(c => c.localName === 'tbody')); }, get tHead() { return part(this, 'thead'); }, set tHead(e) { this.deleteTHead(); if (e) this.insertBefore(e, [...this.children].find(c => !/^(caption|colgroup)$/.test(c.localName)) || null); }, get tFoot() { return part(this, 'tfoot'); }, set tFoot(e) { this.deleteTFoot(); if (e) this.append(e); }, get caption() { return part(this, 'caption'); }, set caption(e) { this.deleteCaption(); if (e) this.prepend(e); },
  createCaption() { return this.caption || (this.caption = document.createElement('caption'), this.caption); }, deleteCaption() { const e = this.caption; if (e) e.remove(); }, deleteTHead() { const e = this.tHead; if (e) e.remove(); }, createTFoot() { return this.tFoot || this.appendChild(document.createElement('tfoot')); }, deleteTFoot() { const e = this.tFoot; if (e) e.remove(); }, createTBody() { return this.appendChild(document.createElement('tbody')); }, createTHead() { return this.tHead || (this.tHead = document.createElement('thead'), this.tHead); }, insertRow(i = -1) { const l = this.rows, r = rowAt(l, i, 1), b = r || l[l.length - 1]; return (b ? b.parentNode : [...this.tBodies].pop() || this.createTBody()).insertBefore(document.createElement('tr'), r); }, deleteRow(i) { const r = rowAt(this.rows, i, 0); if (r) r.remove(); } });
html('HTMLTableSectionElement', 'tbody thead tfoot', null, { get rows() { return rowsOf(this); }, insertRow(i = -1) { return this.insertBefore(document.createElement('tr'), rowAt(this.rows, i, 1)); }, deleteRow(i) { const r = rowAt(this.rows, i, 0); if (r) r.remove(); } });
html('HTMLTableRowElement', 'tr', null, { get cells() { return collect(this, '_cells', () => [...this.children].filter(c => /^t[dh]$/.test(c.localName))); }, get rowIndex() { const t = this.closest('table'); return t ? [...t.rows].indexOf(this) : -1; }, get sectionRowIndex() { const p = this.parentNode; return p && p.rows ? [...p.rows].indexOf(this) : -1; }, insertCell(i = -1) { return this.insertBefore(document.createElement('td'), rowAt(this.cells, i, 1)); }, deleteCell(i) { const c = rowAt(this.cells, i, 0); if (c) c.remove(); } });
html('HTMLTableCellElement', 'td th', { colSpan: ['c', 'colspan', 1, [1, 1000]], rowSpan: ['c', 'rowspan', 1, [0, 65534]], scope: ['e', 'scope', '', 'row col rowgroup colgroup'] }, { get cellIndex() { const p = this.parentNode; return p && p.cells ? [...p.cells].indexOf(this) : -1; } });
html('HTMLTableColElement', 'col colgroup', { span: ['c', 'span', 1, [1, 1000]] }); html('HTMLTableCaptionElement', 'caption');
html('HTMLMapElement', 'map', { name: 's' }, { get areas() { return collect(this, '_areas', () => [...this.querySelectorAll('area')]); } }); html('HTMLMenuElement', 'menu'); html('HTMLFontElement', 'font', { color: 'l' });
// Those that nobody should use any more.
html('HTMLDirectoryElement', 'dir', { compact: 'b' }); html('HTMLParamElement', 'param', { name: 's', value: 's', type: 's', valueType: 's' });
html('HTMLMarqueeElement', 'marquee', { behavior: ['e', 'behavior', 'scroll', 'scroll slide alternate'], direction: ['e', 'direction', 'left', 'left right up down'], bgColor: 's', height: 's', width: 's', hspace: 'w', vspace: 'w', scrollAmount: ['w', 'scrollamount', 6], scrollDelay: ['w', 'scrolldelay', 85], trueSpeed: 'b' }, {
  get loop() { const v = wholeIn(this.getAttribute('loop')); return v > 0 ? v : -1; }, set loop(v) { if ((v |= 0) < -1 || !v) tooSmall('loop', v); this.setAttribute('loop', v); }, start() { }, stop() { },
});
html('HTMLFrameElement', 'frame', { name: 's', scrolling: 's', src: 'u', frameBorder: 's', longDesc: 'u', noResize: 'b', marginHeight: 'l', marginWidth: 'l' }, { get contentDocument() { return null; }, get contentWindow() { return null; } });
forWindow(html('HTMLFrameSetElement', 'frameset', { cols: 's', rows: 's' }));
for (const C of [HTMLImageElement, HTMLScriptElement, HTMLMediaElement, G.HTMLLinkElement]) def(C.prototype, crossOf);
for (const C of [HTMLIFrameElement, HTMLObjectElement, G.HTMLEmbedElement]) def(C.prototype, { getSVGDocument() { const d = this.contentDocument; return d && d.contentType === 'image/svg+xml' ? d : null; } });
['NONE', 'LOADING', 'LOADED', 'ERROR'].forEach((k, i) => { for (const o of [G.HTMLTrackElement, G.HTMLTrackElement.prototype]) defineProperty(o, k, { value: i, enumerable: true }); });
// What earlier versions of HTML had, and the standard still wants to be there: `!` is there or not, `#` a number, `+` one
// that can be negative, `~` text that null is none of, `@` an address; after `=` the attribute, if that is called otherwise.
for (const l of `Anchor coords charset name rev shape|Area coords download ping rel !noHref shape|Body ~text ~link ~vLink ~aLink ~bgColor background|BR clear|DList !compact|Div align|Embed width height align name|Font face size|Heading align|HR align color !noShade size width|Html version|IFrame @longDesc|Image @lowsrc align #hspace #vspace @longDesc ~border|Input align useMap dirName|TextArea dirName|Legend align|LI type|Link charset rev target|Menu !compact|Meta scheme|Object name useMap width height align archive code !declare #hspace #vspace standby @codeBase codeType ~border|OList !compact|Paragraph align|Pre +width|Table align border frame rules summary width ~bgColor ~cellPadding ~cellSpacing|TableCaption align|TableCol align ch=char chOff=charoff vAlign width|TableCell headers align axis height width ch=char chOff=charoff !noWrap vAlign ~bgColor abbr|TableRow align ch=char chOff=charoff vAlign ~bgColor|TableSection align ch=char chOff=charoff vAlign|UList !compact type|Mod @cite dateTime|Source #width #height`.split('|')) {
  const [n, ...w] = l.split(' '), C = G[`HTML${n}Element`]; for (const p of w) { const t = { '!': 'b', '#': 'w', '+': 'i', '@': 'u', '~': 'l' }[p[0]], [k, a = k.toLowerCase()] = (t ? p.slice(1) : p).split('='); reflect1(C, k, a, t || 's'); }
}

__GEOMETRY__
class SVGElement extends Element {
  get ownerSVGElement() { return this.parentElement && this.parentElement.closest('svg'); }
  get viewportElement() { return this.ownerSVGElement; }
}
def(SVGElement.prototype, elemMixin); addHandlers(SVGElement.prototype, handlers);
class SVGGraphicsElement extends SVGElement {
  getBBox() { const b = N.svgBox(this[I]); if (b.length) return new DOMRect(b[0], b[1], b[2], b[3]); const r = this.getBoundingClientRect(); return new DOMRect(0, 0, r.width, r.height); }
  getScreenCTM() { const b = N.svgBox(this[I]); if (b.length) return new DOMMatrix(b.slice(4)); const r = this.getBoundingClientRect(); return new DOMMatrix([1, 0, 0, 1, r.x, r.y]); }
  getCTM() { const s = this.ownerSVGElement, m = this.getScreenCTM(); if (!s) return new DOMMatrix(); const r = s.getBoundingClientRect(); return new DOMMatrix([m.a, m.b, m.c, m.d, m.e - r.x, m.f - r.y]); }
}
class SVGGeometryElement extends SVGGraphicsElement { }
class SVGTextContentElement extends SVGGraphicsElement {
  getNumberOfChars() { return N.svgCount(this[I])[0]; } getComputedTextLength() { return N.svgCount(this[I])[1]; }
  getSubStringLength(i, n) { const w = N.svgPart(this[I], i >>> 0, n >>> 0); if (w < 0) svgNoChar(i); return w; }
  getStartPositionOfChar(i) { const l = svgChar(this, i); return new DOMPoint(l[4], l[5]); } getEndPositionOfChar(i) { const l = svgChar(this, i); return new DOMPoint(l[6], l[7]); }
  getExtentOfChar(i) { const l = svgChar(this, i); return new DOMRect(l[0], l[1], l[2], l[3]); } getRotationOfChar(i) { return svgChar(this, i)[8]; }
  getCharNumAtPosition(p = {}) { return N.svgAt(this[I], +p.x || 0, +p.y || 0); }
  selectSubString(i, n) {
    i >>>= 0; n >>>= 0; if (i >= N.svgCount(this[I])[0]) svgNoChar(i);
    // Where each letter is in the text of the page: spaces next to each other are one, and there are none at the ends.
    const at = [], w = document.createTreeWalker(this, 4); let space = null;
    for (let t = w.nextNode(); t; t = w.nextNode()) for (let k = 0; k < t.data.length; k++) if (/[ \t\n\r]/.test(t.data[k])) { if (at.length) space ??= [t, k]; } else { if (space) at.push(space); space = null; at.push([t, k]); }
    if (!at[i]) return;
    const z = at[Math.min(i + n, at.length) - 1]; if (n) selection.setBaseAndExtent(at[i][0], at[i][1], z[0], z[1] + 1); else selection.collapse(at[i][0], at[i][1]);
  }
}
const svgNoChar = i => { throw new DOMException(`The charnum provided (${i >>> 0}) is greater than or equal to the maximum bound.`, 'IndexSizeError'); };
const svgChar = (e, i) => { const l = N.svgLetter(e[I], i >>> 0); if (!l.length) svgNoChar(i); return l; };
['UNKNOWN', 'SPACING', 'SPACINGANDGLYPHS'].forEach((k, i) => { for (const o of [SVGTextContentElement, SVGTextContentElement.prototype]) defineProperty(o, 'LENGTHADJUST_' + k, { value: i, enumerable: true }); });
class SVGTextPositioningElement extends SVGTextContentElement { }
class SVGSVGElement extends SVGGraphicsElement { createSVGPoint() { return new DOMPoint(); } createSVGMatrix() { return new DOMMatrix(); } createSVGTransform() { return turn(2, [0, 0], [...UNIT]); } createSVGTransformFromMatrix(m) { const t = this.createSVGTransform(); t.setMatrix(m); return t; } createSVGRect() { return new DOMRect(); } getElementById(id) { return this.querySelector('#' + CSS.escape(id)); } }
class SVGPathElement extends SVGGeometryElement {}
class SVGUseElement extends SVGGraphicsElement {}
class MathMLElement extends Element {}
def(MathMLElement.prototype, elemMixin); addHandlers(MathMLElement.prototype, handlers);
const svgProto = assignTo(Object.create(null), { svg: SVGSVGElement, path: SVGPathElement, use: SVGUseElement });
for (const [base, names] of [[SVGGraphicsElement, 'G A Image Defs Switch ForeignObject Symbol'], [SVGTextPositioningElement, 'Text TSpan'], [SVGGeometryElement, 'Circle Rect Line Ellipse Polyline Polygon'], [SVGElement, 'ClipPath Mask Pattern Marker LinearGradient RadialGradient Stop Filter Title Desc Style Script Animate AnimateTransform AnimateMotion Set']])
  for (const n of names.split(' ')) { const N = `SVG${n}Element`; hide(G, N, svgProto[n === 'TSpan' ? 'tspan' : n === 'G' || n === 'A' ? n.toLowerCase() : n[0].toLowerCase() + n.slice(1)] = { [N]: class extends base {} }[N]); }
for (const [n, base, l] of [['SVGGradientElement', SVGElement, 'linearGradient radialGradient'], ['SVGAnimationElement', SVGElement, 'animate animateTransform animateMotion set']]) { iface(n, base); for (const t of l.split(' ')) { Object.setPrototypeOf(svgProto[t], named[n]); Object.setPrototypeOf(svgProto[t].prototype, named[n].prototype); } }
for (const [C, l] of [[SVGSVGElement, 'x:x y:y width:x:100% height:y:100%'], ...['rect', 'image', 'use', 'foreignObject', 'pattern'].map(t => [svgProto[t], 'x:x y:y width:x height:y' + (t === 'rect' ? ' rx:x ry:y' : '')]), [svgProto.circle, 'cx:x cy:y r:d'], [svgProto.ellipse, 'cx:x cy:y rx:x ry:y'], [svgProto.line, 'x1:x y1:y x2:x y2:y']]) svgLengths(C, l);
svgTransform(SVGGraphicsElement, 'transform', 'transform'); svgTransform(svgProto.clipPath, 'transform', 'transform'); svgTransform(svgProto.pattern, 'patternTransform', 'patternTransform'); svgTransform(named.SVGGradientElement, 'gradientTransform', 'gradientTransform');
for (const t of ['polyline', 'polygon']) for (const k of ['points', 'animatedPoints']) prop(svgProto[t].prototype, k, function () { return held(this, 'points', SVGPointList); });
__SVG__

// ---------------------------------------------------------------- document
// What `createEvent` can make. That it can't make a `TouchEvent` tells pages that there is no touchscreen.
const oldEvents = { event: Event, events: Event, beforeunloadevent: BeforeUnloadEvent, htmlevents: Event, svgevents: Event, customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, uievent: UIEvent, uievents: UIEvent, keyboardevent: KeyboardEvent, messageevent: MessageEvent, compositionevent: CompositionEvent, textevent: TextEvent, dragevent: DragEvent, focusevent: FocusEvent, hashchangeevent: HashChangeEvent, storageevent: StorageEvent };
class CaretPosition { constructor() { throw new TypeError('Illegal constructor'); } get offsetNode() { return this._r.startContainer; } get offset() { return this._r.startOffset; } getClientRect() { return this._r.getBoundingClientRect(); } }
const SVG_NS = 'http://www.w3.org/2000/svg', isSvgRoot = r => r !== null && r.namespaceURI === SVG_NS && r.localName === 'svg';
// The element with the title of a document, or null. An SVG image has its own kind, right inside the root.
function titleOf(d) {
  const r = d.documentElement; if (!isSvgRoot(r)) { for (const t of d.querySelectorAll('title')) if (t.namespaceURI === HTML_NS) return t; return null; }
  for (const c of r.children) if (c.namespaceURI === SVG_NS && c.localName === 'title') return c; return null;
}
// Of several texts each has to be trusted, or all of them together.
const docWrite = (d, a, line) => {
  let t = '', sure = a.length > 0; for (let i = 0; i < a.length; i++) { const x = ttOf(a[i], 0); if (x === undefined) sure = false; t += x ?? String(a[i]); }
  if (!sure) t = ttText(0, t, line ? 'Document writeln' : 'Document write'); if (line) t += '\n';
  ids(d); if (d.contentType !== 'text/html') throw new DOMException("Failed to execute 'write' on 'Document': Only HTML documents support write().", 'InvalidStateError');
  if (d === document && !N.write(t)) { d.open(); N.write(t); }
};
class Document extends Node {
  constructor() { super(); if (unmade.has(new.target)) throw new TypeError('Illegal constructor'); const d = Object.defineProperty(born(parseDoc('', false), new.target.prototype), 'location', docPlace); N.docIs(d[I], 'application/xml', document.URL); return d; }
  set body(b) { const o = this.body; if (o) o.replaceWith(b); else this.documentElement.appendChild(b); }
  get doctype() { let n = N.first(this[I]); while (n && N.type(n) !== 10) n = N.next(n); return wrap(n); }
  get title() { const t = titleOf(this); return t ? t.textContent.trim().replace(/\s+/g, ' ') : ''; }
  set title(v) {
    const r = this.documentElement; let t = titleOf(this); if (!isSvgRoot(r) && r?.namespaceURI !== HTML_NS) return;
    if (t === null) { if (isSvgRoot(r)) t = r.insertBefore(this.createElementNS(SVG_NS, 'title'), r.firstChild); else if (this.head) t = this.head.appendChild(this.createElement('title')); else return; }
    t.textContent = v;
  }
  createElement(t, o) {
    t = String(t); const d = ids(this), xml = d !== N.doc && N.inXml(d); if (!xml) t = low(t);
    if (!tagProto[t] && !okTag(t)) throw badName('tag', t);
    if (xml) return this.contentType === 'application/xhtml+xml' ? ofDoc(this, wrap(N.create(t, 0))) : spaced(this, '', '', t);
    const D = d === N.doc && defined.get(t);
    if (D) { try { return new D(); } catch (e) { report(e); } }
    const e = born(N.create(t, 0), htmlProto(t)); return d === N.doc ? e : ofDoc(this, e);
  }
  createElementNS(ns, q) { need('Document', 'createElementNS', arguments, 2); const [s, p, l] = named2(ns, q, false); if (s === HTML_NS && p === '' && ids(this) === N.doc) { const D = defined.get(l); if (D) return this.createElement(l); } return spaced(this, s, p, l); }
  createTextNode(s) { need('Document', 'createTextNode', arguments, 1); const n = born(N.createText(String(s)), Text.prototype); return this[I] === N.doc ? n : ofDoc(this, n); }
  createComment(s) { need('Document', 'createComment', arguments, 1); return ofDoc(this, wrap(N.createComment(String(s)))); }
  createProcessingInstruction(t, d) {
    need('Document', 'createProcessingInstruction', arguments, 2); t = String(t); d = String(d); if (!xmlName.test(t)) throw badName('target', t); if (d.includes('?>')) throw new DOMException("The data cannot have '?>' in it.", 'InvalidCharacterError');
    const id = N.createComment(d); N.asPi(id, t); return ofDoc(this, wrap(id));
  }
  createCDATASection(s) {
    need('Document', 'createCDATASection', arguments, 1); s = String(s); if (this.contentType === 'text/html') throw new DOMException('This operation is not supported for HTML documents.', 'NotSupportedError'); if (s.includes(']]>')) throw new DOMException("The data cannot have ']]>' in it.", 'InvalidCharacterError');
    const id = N.createText(s); N.asCdata(id); return ofDoc(this, wrap(id));
  }
  createDocumentFragment() { return ofDoc(this, wrap(N.createFragment())); }
  createAttributeNS(ns, n) { need('Document', 'createAttributeNS', arguments, 2); const [s] = named2(ns, n, true); return mkAttr(String(n), '', null, s || null); }
  createAttribute(n) { need('Document', 'createAttribute', arguments, 1); n = String(n); okAttr(n); return mkAttr(N.inXml(ids(this)) ? n : low(n), '', null); }
  createEvent(t) { need('Document', 'createEvent', arguments, 1); const C = oldEvents[low(String(t))]; if (!C) throw new DOMException(`The provided event type ('${t}') is invalid.`, 'NotSupportedError'); const e = C === TextEvent || C === BeforeUnloadEvent ? new C(S) : new C(''); e[S].raw = true; return e; }
  static parseHTMLUnsafe(h) { need('Document', 'parseHTMLUnsafe', arguments, 1); h = ttText(0, h, 'Document parseHTMLUnsafe'); if (/shadowrootmode/i.test(h)) shadows = true; return newDoc(parseDoc(h, true, true), 'text/html', 'about:blank'); }
  createRange() { const r = new Range(); if (this !== document) r[S].put([this, 0, this, 0]); return r; }
  createTreeWalker(r, w, f) { need('Document', 'createTreeWalker', arguments, 1); if (foreign(r)) return r.ownerDocument.createTreeWalker(r, w, f); return new TreeWalker(S, r, w, f); }
  createNodeIterator(r, w, f) { need('Document', 'createNodeIterator', arguments, 1); if (foreign(r)) return r.ownerDocument.createNodeIterator(r, w, f); return new NodeIterator(S, r, w, f); }
  importNode(n, d = false) {
    need('Document', 'importNode', arguments, 1); if (n instanceof Attr) return n.cloneNode();
    if (foreign(n)) {
      ids(this); const b = askFor(foreign(n), 'copy', { deep: typeof d === 'object' && d !== null ? !d.selfOnly : !!d }), [l, on, s] = N.unpack(b); if (s) shadows = true;
      if (this !== document) N.home(l[0], this[I]); if (on.length) handlersIn(on); const c = wrap(l[0]); if (this === document && living) customElements.upgrade(c); return c;
    }
    const t = N.type(ids(n)); if (t === 9 || t === 11 && N.host(n[I])) throw new DOMException('This node cannot be copied into a document.', 'NotSupportedError');
    if (typeof d === 'object' && d !== null) d = !d.selfOnly; const c = wrap(N.clone(n[I], !!d, ids(this))); if (this === document && living) customElements.upgrade(c); return c;
  }
  adoptNode(n) {
    need('Document', 'adoptNode', arguments, 1); if (n instanceof Attr) { const e = n.ownerElement; if (e) e.removeAttributeNode(n); return n; } if (foreign(n)) { ids(this); const o = begin(); try { come(n, 2, this); } finally { end(o); } return n; } const id = ids(n), t = N.type(id); if (t === 9) throw new DOMException('A document cannot be adopted.', 'NotSupportedError');
    if (t === 11 && N.host(id)) throw new DOMException('A shadow tree cannot be adopted.', 'HierarchyRequestError'); if (n.parentNode) removeNode(id); N.home(id, ids(this)); return n;
  }
  getElementsByName(n) { const s = `[name="${CSS.escape(n)}"]`; return live(NodeList.prototype, () => N.found(this[I], s, NodeList.prototype)); }
  elementFromPoint(x, y) { return offView(x, y) ? null : seenFrom(this, wrap(N.hit(+x, +y))); }
  elementsFromPoint(x, y) { return offView(x, y) ? [] : [...new Set(wraps(N.hits(+x, +y)).map(e => seenFrom(this, e)))]; }
  get activeElement() { let f = N.focus(); while (f) { const r = N.rootOf(f), h = N.host(r); if (!h) break; f = h; } return f ? wrap(f) : this.body; }
  hasFocus() { return N.hasFocus(); }
  get cookie() { return N.cookie(); } set cookie(v) { N.setCookie(String(v)); }
  get URL() { return ids(this) === N.doc ? location.href : N.docKind(this[I], true) || 'about:blank'; } get documentURI() { return this.URL; } get domain() { return location.hostname || N.origin() === 'null' ? location.hostname : new URL(N.origin()).hostname; } set domain(v) { } get referrer() { return N.referrer(); }
  get readyState() { return this === document ? N.ready() : 'complete'; } get compatMode() { return (ids(this) === N.doc ? N.quirks() : this.contentType === 'text/html' && !this.doctype) ? 'BackCompat' : 'CSS1Compat'; } get characterSet() { return ids(this) === N.doc ? N.charset() : 'UTF-8'; } get charset() { return this.characterSet; } get inputEncoding() { return this.characterSet; } get contentType() { return ids(this) === N.doc ? 'text/html' : N.docKind(this[I], false) || 'text/html'; } get lastModified() { return new Date().toLocaleString('en-US'); }
  get visibilityState() { return N.visible() ? 'visible' : 'hidden'; } get hidden() { return !N.visible(); } get prerendering() { return false; } get wasDiscarded() { return false; }
  get currentScript() { const id = N.curScript(); return id !== 0 && N.host(N.rootOf(id)) !== 0 ? null : wrap(id); } get defaultView() { return this === document ? G : null; } get scrollingElement() { if (this.compatMode !== 'BackCompat') return this.documentElement; const b = this.body; return b && N.tag(b[I]) === 'body' && !(/auto|scroll|hidden/.test(getComputedStyle(b).overflow) && !/visible|clip/.test(getComputedStyle(this.documentElement).overflow)) ? b : null; }
  get styleSheets() { return sheetsOf(this); }
  get adoptedStyleSheets() { return adopted(this); } set adoptedStyleSheets(l) { setAdopted(this, l); }
  // Counts as false and undefined, as the standard has it: scripts compare values with it.
  get all() { if (!('_all' in this)) hide(this, '_all', N.undetectable(live(HTMLAllCollection.prototype, () => N.found(this[I], '*', HTMLAllCollection.prototype), false, (l, a) => a.length && a[0] !== undefined ? l.item(a[0]) : null))); return this._all; }
  get forms() { return collected(this, 'form'); } get images() { return collected(this, 'img'); } get links() { return collected(this, 'a[href],area[href]'); } get scripts() { return collected(this, 'script'); } get embeds() { return collected(this, 'embed'); } get anchors() { return collected(this, 'a[name]'); }
  get fonts() { return fontSet; } get implementation() { ids(this); return this._impl || (hide(this, '_impl', hide(Object.create(DOMImplementation.prototype), '_d', this)), this._impl); } get designMode() { return 'off'; } set designMode(v) { } get dir() { return this.documentElement.dir; } set dir(v) { this.documentElement.dir = v; } get fullscreenElement() { return fsSeen(this); } set fullscreenElement(v) { } get webkitFullscreenElement() { return fsSeen(this); } get webkitCurrentFullScreenElement() { return fsSeen(this); } get webkitIsFullScreen() { return !!fsSeen(this); } get fullscreen() { return !!fsSeen(this); } set fullscreen(v) { } get fullscreenEnabled() { return this === document; } set fullscreenEnabled(v) { } get webkitFullscreenEnabled() { return this === document; } get pictureInPictureEnabled() { return false; } get pointerLockElement() { const id = this._plId || 0; return id && N.connected(id) ? wrap(id) : null; } get timeline() { return timeline; } get featurePolicy() { return this._fp ?? hide(this, '_fp', brand('FeaturePolicy', {}))._fp; }
  write(...a) { docWrite(this, a, false); } writeln(...a) { docWrite(this, a, true); }
  open(...a) { if (a.length > 2) return G.open(...a); if (this === document && N.openDoc()) for (const t of [G, this]) { for (const l of Object.values(t[L] || {})) for (const x of l) x.gone = true; delete t[L]; delete t[H]; } return this; } close() { if (this === document) N.closeDoc(); }
  execCommand(c, ui, v) { return command(c, v); }
  queryCommandSupported(c) { c = String(c).toLowerCase(); return c in commands || c === 'copy' || c === 'cut' || c === 'selectall'; } queryCommandEnabled(c) { return this.queryCommandSupported(c); } queryCommandState() { return false; } queryCommandIndeterm(c) { return false; } queryCommandValue(c) { return ''; }
  clear() { } captureEvents() { } releaseEvents() { } get plugins() { return this.embeds; } get applets() { return collected(this, 'applet:not(*)'); } get rootElement() { const e = this.documentElement; return e instanceof SVGSVGElement ? e : null; }
  getSelection() { return selection; } caretRangeFromPoint(x, y) { const p = N.placeAt(x, y); if (!p.length) return null; const r = new Range(); r.setStart(wrap(p[0]), p[1]); r.collapse(true); return r; } caretPositionFromPoint(x, y) { const r = this.caretRangeFromPoint(x, y); return r && hide(Object.create(CaretPosition.prototype), '_r', r); } exitPointerLock() { this._plExit(); } _plExit() { const id = document._plId || 0; if (!id) return; const mo = document._plMo; if (mo) { mo.disconnect(); hide(document, '_plMo', null); } hide(document, '_plId', 0); N.observed(0, 129); deliver(document, new Event('pointerlockchange')); } _plSync(id) { const had = document._plId || 0, mo = document._plMo; if (mo) { mo.disconnect(); hide(document, '_plMo', null); } hide(document, '_plId', id || 0); if (had !== (id || 0)) deliver(document, new Event('pointerlockchange')); } exitFullscreen() { return fsLeave(); } webkitExitFullscreen() { fsLeave().catch(() => { }); } webkitCancelFullScreen() { this.webkitExitFullscreen(); } evaluate() { throw new DOMException('XPath is not supported', 'NotSupportedError'); } getAnimations() { return animsIn(this); } hasStorageAccess() { return Promise.resolve(true); } requestStorageAccess() { return Promise.resolve(); } startViewTransition(f) { const p = Promise.resolve().then(() => typeof f === 'function' ? f() : f && f.update && f.update()); return { updateCallbackDone: p, ready: p, finished: p, skipTransition() { } }; }
}
native(Document.prototype, 'documentElement head body', 'getElementById'); parentLike(Document.prototype); def(Document.prototype, byMixin);
for (const [k, a] of [['fgColor', 'text'], ['linkColor', 'link'], ['vlinkColor', 'vLink'], ['alinkColor', 'aLink'], ['bgColor', 'bgColor']]) prop(Document.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this.body?.[a] ?? ''; } }, k).get, function (v) { if (this.body) this.body[a] = v; });
addHandlers(Document.prototype, [...handlers, 'readystatechange', 'visibilitychange', 'fullscreenchange', 'fullscreenerror', 'webkitfullscreenchange', 'webkitfullscreenerror', 'pointerlockchange', 'pointerlockerror']);
const HTML_NS = 'http://www.w3.org/1999/xhtml', xmlName = /^[:A-Z_a-z\xc0-\xd6\xd8-\xf6\xf8-\u02ff\u0370-\u037d\u037f-\u1fff\u200c\u200d\u2070-\u218f\u2c00-\u2fef\u3001-\udfff\uf900-\ufdcf\ufdf0-\ufffd][:A-Z_a-z\xc0-\xd6\xd8-\xf6\xf8-\u02ff\u0370-\u037d\u037f-\u1fff\u200c\u200d\u2070-\u218f\u2c00-\u2fef\u3001-\udfff\uf900-\ufdcf\ufdf0-\ufffd\-.0-9\xb7\u0300-\u036f\u203f\u2040]*$/;
// A new node belongs to the document that has made it.
const ofDoc = (d, n) => { if (ids(d) !== N.doc) N.home(n[I], d[I]); return n; };
// An element in a namespace. The usual ones are known by their number.
function spaced(d, s, p, l) {
  const k = [HTML_NS, 'http://www.w3.org/2000/svg', 'http://www.w3.org/1998/Math/MathML'].indexOf(s), id = N.create(l, k < 0 ? 3 : k); if (p !== '' || k < 0 && s !== '') N.named(id, s, p);
  return ofDoc(d, wrap(id));
}
class HTMLDocument extends Document {}
class XMLDocument extends Document {}
// Each document has this itself, and nothing can take its place.
const docPlace = { ...Object.getOwnPropertyDescriptor({ get location() { return this === document ? location : this._place || null; }, set location(v) { if (this === document) location.href = v; } }, 'location'), configurable: false };
const document = wrap(N.doc);
// What `with (element)`, and so the code in an attribute like `onclick`, does not take for a variable.
for (const [C, l] of [[Element, 'after append before prepend remove replaceChildren replaceWith slot'], [CharacterData, 'after before remove replaceWith'], [DocumentType, 'after before remove replaceWith'], [DocumentFragment, 'append prepend replaceChildren'], [Document, 'append fullscreen prepend replaceChildren']])
  defineProperty(C.prototype, Symbol.unscopables, { value: assignTo(Object.create(null), Object.fromEntries(l.split(' ').map(k => [k, true]))), configurable: true });
for (const C of [Node, CharacterData, CDATASection, ProcessingInstruction, DocumentType, HTMLDocument, XMLDocument, Element, SVGElement, MathMLElement, ShadowRoot]) unmade.add(C);
for (const t in svgProto) for (let C = svgProto[t]; C !== SVGElement; C = Object.getPrototypeOf(C)) unmade.add(C);
const newDoc = (id, kind, url) => { N.docIs(id, kind, url); return wrap(id); };
class DOMImplementation {
  constructor() { throw new TypeError('Illegal constructor'); }
  createHTMLDocument(t) { const d = newDoc(parseDoc('<!doctype html><html><head></head><body></body></html>'), 'text/html', 'about:blank'); if (t !== undefined) d.head.appendChild(d.createElement('title')).appendChild(d.createTextNode(t)); return d; }
  createDocument(ns, q, dt = null) {
    need('DOMImplementation', 'createDocument', arguments, 2); if (dt !== null && !(dt instanceof DocumentType)) throw new TypeError("Failed to execute 'createDocument' on 'DOMImplementation': parameter 3 is not of type 'DocumentType'.");
    ns = ns == null ? '' : String(ns); q = q === null ? '' : String(q); const d = born(parseDoc('', false), XMLDocument.prototype); N.docIs(d[I], ns === HTML_NS ? 'application/xhtml+xml' : ns === 'http://www.w3.org/2000/svg' ? 'image/svg+xml' : 'application/xml', document.URL);
    const e = q === '' ? null : d.createElementNS(ns, q); if (dt) d.appendChild(dt); if (e) d.appendChild(e); return d;
  }
  createDocumentType(q, p, s) { need('DOMImplementation', 'createDocumentType', arguments, 3); q = String(q); if (/[\t\n\f\r \0>]/.test(q)) throw badName('doctype', q); return ofDoc(this._d, wrap(N.createDoctype(`${q}\0${p}\0${s}`))); }
  hasFeature() { return true; }
}
const impl = document.implementation;
const docOf = (s, t, url = document.URL) => newDoc(t === 'text/html' ? parseDoc(s) : parseDoc(s, true), t, url);
class DOMParser {
  parseFromString(s, t) {
    need('DOMParser', 'parseFromString', arguments, 2); t = String(t); if (!['text/html', 'text/xml', 'application/xml', 'application/xhtml+xml', 'image/svg+xml'].includes(t)) throw new TypeError(`Failed to execute 'parseFromString' on 'DOMParser': The provided value '${t}' is not a valid enum value of type SupportedType.`);
    return docOf(ttText(0, s, 'DOMParser parseFromString'), t);
  }
}
class XMLSerializer { serializeToString(n) { if (foreign(n) && typeOf(n) !== 9) { const [l] = N.unpack(lookOf(n, true)); return N.xml(l[0]); } return N.xml(n[I]); } }

const { NodeFilter } = { NodeFilter() { throw new TypeError('Illegal constructor'); } }; def(NodeFilter, { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_ATTRIBUTE: 2, SHOW_CDATA_SECTION: 8, SHOW_ENTITY_REFERENCE: 16, SHOW_ENTITY: 32, SHOW_PROCESSING_INSTRUCTION: 64, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_TYPE: 512, SHOW_DOCUMENT_FRAGMENT: 1024, SHOW_NOTATION: 2048 });
class TreeWalker {
  constructor(k, r, w = 0xffffffff, f = null) {
    if (k !== S) throw new TypeError('Illegal constructor'); ids(r); if (f !== null && typeof f !== 'function' && typeof f !== 'object') throw new TypeError("parameter 3 is not of type 'NodeFilter'.");
    this[S] = { root: r, what: w === null ? 0xffffffff : w >>> 0, filter: f, at: r, busy: false };
  }
  get root() { return this[S].root; } get whatToShow() { return this[S].what; } get filter() { return this[S].filter; } get currentNode() { return this[S].at; } set currentNode(n) { ids(n); this[S].at = n; }
  _t(id) {
    const s = this[S]; if (s.busy) throw new DOMException('The filter is at work already.', 'InvalidStateError'); if (!((1 << (N.type(id) - 1)) & s.what)) return 3;
    const f = s.filter; if (!f) return 1; s.busy = true; try { if (typeof f === 'function') return f(wrap(id)) & 65535; const g = f.acceptNode; if (typeof g !== 'function') throw new TypeError("Failed to execute 'acceptNode' on 'NodeFilter': The provided callback is not callable."); return g.call(f, wrap(id)) & 65535; } finally { s.busy = false; }
  }
  nextNode() {
    let n = this.currentNode[I], r = 1; const root = this.root[I];
    for (;;) {
      let c;
      while (r !== 2 && (c = N.first(n))) { n = c; r = this._t(n); if (r === 1) return this.currentNode = wrap(n); }
      let t = n, s = 0;
      while (t && t !== root) { if ((s = N.next(t))) { n = s; break; } t = N.parent(t); }
      if (!s) return null;
      r = this._t(n);
      if (r === 1) return this.currentNode = wrap(n);
    }
  }
  previousNode() {
    let n = this.currentNode[I]; const root = this.root[I];
    while (n !== root) {
      let s = N.prev(n);
      while (s) { n = s; let r = this._t(n), c; while (r !== 2 && (c = N.last(n))) { n = c; r = this._t(n); } if (r === 1) return this.currentNode = wrap(n); s = N.prev(n); }
      n = N.parent(n);
      if (!n || n === root && this._t(n) !== 1) return null;
      if (this._t(n) === 1) return this.currentNode = wrap(n);
    }
    return null;
  }
  parentNode() { let n = this.currentNode[I]; while (n && n !== this.root[I]) { n = N.parent(n); if (n && this._t(n) === 1) return this.currentNode = wrap(n); } return null; }
  // What is skipped is looked through, as if its children were in its place.
  _c(on, into) {
    const at = this.currentNode[I], root = this.root[I];
    for (let n = into(at); n;) {
      const r = this._t(n), c = r === 3 ? into(n) : 0; if (r === 1) return this.currentNode = wrap(n);
      if (c) { n = c; continue; }
      for (let s; !(s = on(n)); ) { n = N.parent(n); if (!n || n === root || n === at) return null; }
      n = on(n);
    }
    return null;
  }
  _s(on, into) {
    const root = this.root[I]; let n = this.currentNode[I];
    if (n === root) return null;
    for (;;) {
      for (let s = on(n); s;) { n = s; const r = this._t(n); if (r === 1) return this.currentNode = wrap(n); s = r === 2 ? 0 : into(n); if (!s) s = on(n); }
      n = N.parent(n); if (!n || n === root || this._t(n) === 1) return null;
    }
  }
  firstChild() { return this._c(N.next, N.first); } lastChild() { return this._c(N.prev, N.last); }
  nextSibling() { return this._s(N.next, N.first); } previousSibling() { return this._s(N.prev, N.last); }
}
// Where it is moves when nodes go away: the native side takes care of that until the end is reached.
let walks = 0;
class NodeIterator {
  constructor(k, r, w, f) { hide(this, '_w', new TreeWalker(k, r, w, f)); hide(this, '_k', ++walks); hide(this, '_n', r); hide(this, '_b', true); }
  get root() { return this._w.root; } get whatToShow() { return this._w.whatToShow; } get filter() { return this._w.filter; }
  _at() { const a = N.walked(this._k); if (a) { this._n = wrap(a[0]); this._b = a[1] !== 0; } return this._n; }
  get referenceNode() { return this._at(); } get pointerBeforeReferenceNode() { this._at(); return this._b; }
  _go(on) {
    const root = this.root[I]; let n = this._at()[I], b = this._b;
    for (;;) {
      if (b === on) b = !on;
      else {
        let m = 0;
        if (on) { m = N.first(n); for (let p = n; !m && p && p !== root; p = N.parent(p)) m = N.next(p); }
        else if (n !== root) { m = N.prev(n); if (m) for (let c; (c = N.last(m)); ) m = c; else m = N.parent(n); }
        if (!m) { N.walk(this._k, 0, 0, b); return null; }
        n = m;
      }
      if (this._w._t(n) === 1) break;
    }
    N.walk(this._k, root, n, b); this._b = b; return this._n = wrap(n);
  }
  nextNode() { return this._go(true); } previousNode() { return this._go(false); } detach() { }
}

__EDIT__
// ---------------------------------------------------------------- custom elements
function upgrade(el, D, q) {
  const a = N.attrs(el[I]), l = [];
  for (let i = 0; i < a.length; i += 2) l.push([a[i], null, a[i + 1]]);
  if (N.connected(el[I])) l.push('connectedCallback');
  q.unshift(...l);
  hide(el, S, 'custom');
  upgrading.push({ el, D });
  try { new D(); } catch (e) { hide(el, S, 'failed'); q.length = 0; report(e); } finally { upgrading.pop(); }
}
const whenDef = new Map(), goodName = n => /^[a-z][^A-Z\s]*-[^A-Z\s]*$/.test(n);
class CustomElementRegistry {
  define(n, C) {
    n = String(n);
    if (!goodName(n)) throw new DOMException(`"${n}" is not a valid custom element name`, 'SyntaxError');
    if (defined.has(n)) throw new DOMException(`the name "${n}" has already been used with this registry`, 'NotSupportedError');
    if (typeof C !== 'function') throw new TypeError('parameter 2 is not of type \'Function\'');
    const o = C.observedAttributes;
    hide(C, OBS, o ? [...o].map(String) : []); const off = C.disabledFeatures; if (off !== undefined && [...off].map(String).includes('shadow')) N.noShade(n);
    defined.set(n, C); living = true; if (!tagOf.has(C)) tagOf.set(C, n); const l = N.define(n, shadows) || N.customs(N.doc).filter(e => N.tag(e) === n);
    if (l.length) whole(() => { for (const e of l) { const w = wrap(e); if (w[S] !== 'custom') react(w, C); } });
    const p = whenDef.get(n); if (p) { p.ok(C); whenDef.delete(n); }
  }
  get(n) { return defined.get(String(n)); } getName(C) { return tagOf.get(C) ?? null; }
  whenDefined(n) { if (!goodName(n)) return Promise.reject(new DOMException(`"${n}" is not a valid custom element name`, 'SyntaxError')); if (defined.has(n)) return Promise.resolve(defined.get(n)); let p = whenDef.get(n); if (!p) { p = {}; p.p = new Promise(ok => p.ok = ok); whenDef.set(n, p); } return p.p; }
  upgrade(r) { whole(() => { for (const c of customIn(r[I])) { const w = wrap(c), D = defined.get(N.tag(c)); if (D && w[S] !== 'custom') react(w, D); } }); }
}

// ---------------------------------------------------------------- stylesheets
const KEY = Symbol('internal');
const splitRules = (css, how = 0) => N.splitRules(css, how);
// Rules that do not count cannot be added. `all` gives the others if it matters what `@namespace` says.
const goodRule = (t, how, all) => { t = String(t); const l = splitRules((/\|(?!=)/.test(t) ? all().filter(r => /^@namespace/i.test(r)).join('') : '') + t, how); if (!l.length || splitRules(t, 2).length !== 1) throw new DOMException(`Failed to parse the rule '${t}'.`, 'SyntaxError'); return t; };
// A rule is its text; changing one writes the text back into the sheet.
class CSSRule {
  get cssText() { return N.ruleText(this._t, this._within); } set cssText(v) { } get parentStyleSheet() { return this._p ? this._p.parentStyleSheet : this._s; } get parentRule() { return this._p; } get type() { return this._ty; } get _ty() { return 0; }
  _edit(t) { const p = this._p, old = this._t; this._t = t; if (p) { p._kids()[this._i] = t; p._save(); } else if (this._s) this._s._swap(this, old, t); }
  // What it is in, if that says something about its text: 1 for a rule with selectors, 2 for `@scope`, 3 for keyframes.
  get _within() { for (let p = this._p; p; p = p._p) { if (p instanceof CSSStyleRule) return 1; if (p instanceof CSSScopeRule) return 2; } return 0; }
  // Its declarations, and how to put others there.
  _own() { return this._body; } _dress(s) { this._edit(`${this._pre} { ${s} }`); }
  get _pre() { const t = this._t, b = t.indexOf('{'); return (b < 0 ? t.replace(/;$/, '') : t.slice(0, b)).trim(); }
  get _body() { const t = this._t, b = t.indexOf('{'); return b < 0 ? '' : t.slice(b + 1, t.lastIndexOf('}')).trim(); }
  get _arg() { return this._pre.replace(/^@[\w-]+\s*/, ''); }
  _d(k) { const m = new RegExp('(?:^|[;{\\s])' + k + '\\s*:\\s*([^;]*)').exec(this._body); return m ? m[1].trim() : null; }
}
['STYLE', 'CHARSET', 'IMPORT', 'MEDIA', 'FONT_FACE', 'PAGE', 'KEYFRAMES', 'KEYFRAME', '', 'NAMESPACE', 'COUNTER_STYLE', 'SUPPORTS', '', 'FONT_FEATURE_VALUES'].forEach((k, i) => { if (k) { CSSRule[k + '_RULE'] = i + 1; hide(CSSRule.prototype, k + '_RULE', i + 1); } });
const ruleStyle = { get style() {
  if (this._st) return this._st;
  // The names hold until something changes: loops ask for all of them each time.
  let names = null; const e = document.createElement('i'), place = this instanceof CSSPositionTryRule, save = () => { names = null; if (place) onlyPlace(e); this._dress(N.attr(e[I], 'style') || ''); }; N.setCss(e[I], this._own()); if (place) onlyPlace(e);
  const C = this instanceof CSSFontFaceRule ? CSSFontFaceDescriptors : this instanceof CSSPageRule ? CSSPageDescriptors : this instanceof CSSPositionTryRule ? CSSPositionTryDescriptors : CSSStyleProperties;
  const st = mkStyle(C, e, p => N.styleGet(e[I], p), (p, v, i) => { if (!(place && (i || !okPlace.has(p.toLowerCase()))) && N.styleSet(e[I], p, v, i)) save(); }, () => names || (names = N.styleNames(e[I])), false, save, this);
  hide(this, '_st', st); return st;
}, set style(v) { this.style.cssText = v; } };
// What rules with others in them have, as texts in `_l` and as rules in `_c`.
const rulesIn = r => r._c || (hide(r, '_c', listOf(CSSRuleList, r._kids().map((t, i) => r._mk(t, i)))), r._c);
const saveRules = (r, s = '') => r._edit(`${r._pre} {\n${s}${s && !/;\s*$/.test(s) ? ';' : ''}${r._l.join('\n')}\n}`);
// Whoever has the list sees what becomes of it, and the rules in it know where they are now.
const moveRules = (r, i, n, ...l) => { const c = r._c; if (c) { for (const x of c._l.splice(i, n, ...l.map(t => r._mk(t, i)))) x._p = x._s = null; c._l.forEach((x, k) => { x._i = k; }); } r._save(); };
const putRule = (r, t, i) => { const l = r._kids(); if (i > l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); l.splice(i, 0, t = r._good(t)); moveRules(r, i, 0, t); };
const dropRule = (r, i) => { const l = r._kids(); if (i >= l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); l.splice(i, 1); moveRules(r, i, 1); };
class CSSGroupingRule extends CSSRule {
  // What the rules in it are in. Declarations next to them are a rule as well, but those of a rule with selectors are its `style`.
  get _holds() { return this._within; }
  _kids() { if (!this._l) { const l = N.inBlock(this._body, this._holds); if (this._styled || l[0].length === 1 || !this._holds) l.shift(); hide(this, '_l', l); } return this._l; }
  _own() { return N.inBlock(this._body, this._holds)[0].slice(1); } _dress(s) { this._kids(); saveRules(this, s); }
  _save() { saveRules(this, this._styled ? this._own() : ''); } get cssRules() { return rulesIn(this); }
  _mk(t, i) { return mkRule(t, this._s, this, i); } _good(t) { t = String(t); if (this._holds) { const l = N.inBlock(t, this._holds); if (l.length === 1 && l[0].length > 1) return l[0]; } return goodRule(t, 1, () => []); }
  insertRule(t, i = 0) { putRule(this, t, i); return i; } deleteRule(i) { dropRule(this, i); }
}
class CSSStyleRule extends CSSGroupingRule {
  get _ty() { return 1; } get _holds() { return 1; } get _styled() { return true; }
  get selectorText() { return N.ruleSel(this._pre, this._within); } set selectorText(v) { if (splitRules(v + '{}', 1).length === 1) this._edit(`${v} { ${this._body} }`); }
}
def(CSSStyleRule.prototype, ruleStyle);
class CSSNestedDeclarations extends CSSRule { _own() { return this._t.slice(1); } _dress(s) { this._edit(';' + s); } }
def(CSSNestedDeclarations.prototype, ruleStyle);
class CSSConditionRule extends CSSGroupingRule { get conditionText() { return this._arg; } }
class CSSMediaRule extends CSSConditionRule { get _ty() { return 4; } get conditionText() { return this.media.mediaText; } get media() { return this._md || hide(this, '_md', mkMedia(() => this._arg, v => this._edit(`@media ${v} { ${this._body} }`)))._md; } set media(v) { this.media.mediaText = v; } }
class CSSSupportsRule extends CSSConditionRule { get _ty() { return 12; } }
class CSSContainerRule extends CSSConditionRule { get conditionText() { return N.contText(this._arg); } get containerName() { return /^(?!not\b)[\w-]*/.exec(this._arg)[0]; } get containerQuery() { return this.conditionText.slice(this.containerName.length).trim(); } }
class CSSScopeRule extends CSSGroupingRule {
  get _holds() { return 2; }
  // What is in the first round bracket of `t`, if it begins with one, and what comes after that.
  _in(t) { if (t[0] !== '(') return [null, t]; let n = 0, i = 0; do { n += t[i] === '(' ? 1 : t[i] === ')' ? -1 : 0; i++; } while (n && i < t.length); return [t.slice(1, i - 1).trim(), t.slice(i).trim()]; }
  get start() { return this._in(this._arg)[0]; } get end() { const m = /^to\s*(?=\()/i.exec(this._in(this._arg)[1]); return m ? this._in(this._in(this._arg)[1].slice(m[0].length))[0] : null; }
}
class CSSLayerBlockRule extends CSSGroupingRule { get name() { return this._arg; } }
class CSSLayerStatementRule extends CSSRule { get nameList() { return this._arg.split(',').map(n => n.trim()); } }
class CSSKeyframeRule extends CSSRule { get _ty() { return 8; } get _within() { return 3; } get keyText() { return N.keyText(this._pre); } set keyText(v) { v = N.keyText(String(v)); if (!/^[\d.]+%(, [\d.]+%)*$/.test(v)) throw new DOMException('This is not when a keyframe can be.', 'SyntaxError'); this._edit(`${v} { ${this._body} }`); } }
def(CSSKeyframeRule.prototype, ruleStyle);
class CSSKeyframesRule extends CSSRule {
  _save() { saveRules(this); } get cssRules() { return rulesIn(this); }
  get _ty() { return 7; } get name() { return N.wordOf(this._arg); } set name(v) { this._edit(`@keyframes ${CSS.escape(v)} { ${this._body} }`); } get length() { return this._kids().length; }
  _mk(t, i) { return newRule(CSSKeyframeRule, t, this._s, this, i); } _good(t) { return String(t); } _kids() { return this._l || (hide(this, '_l', splitRules(this._body, 2)), this._l); }
  _at(i) { return i < 0 ? this.length : this.cssRules[i]; } _no(k) { k = N.keyText(k); return [...this.cssRules].findLastIndex(r => r.keyText === k); }
  findRule(k) { return this.cssRules[this._no(k)] || null; } appendRule(t) { putRule(this, t, this.length); } deleteRule(k) { const i = this._no(String(k)); if (i >= 0) dropRule(this, i); }
}
hide(CSSKeyframesRule.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
class CSSFontFaceRule extends CSSRule { get _ty() { return 5; } }
def(CSSFontFaceRule.prototype, ruleStyle);
class CSSImportRule extends CSSRule { get _ty() { return 3; } get href() { const m = /^(?:url\(\s*)?["']?([^"')\s]*)/.exec(this._arg); return m ? m[1] : ''; } get media() { return mkMedia(() => this._arg.replace(/^(?:url\([^)]*\)|"[^"]*"|'[^']*')\s*/, ''), () => { }); } set media(v) { } get styleSheet() { return null; } }
class CSSPropertyRule extends CSSRule { get name() { return this._arg; } get syntax() { return (this._d('syntax') || '').replace(/^["']|["']$/g, ''); } get inherits() { return this._d('inherits') === 'true'; } get initialValue() { return this._d('initial-value'); } }
class CSSPageRule extends CSSGroupingRule { get _styled() { return true; } _kids() { return this._l || hide(this, '_l', super._kids().filter(t => t[0] === '@'))._l; } get _ty() { return 6; } get selectorText() { return this._arg; } set selectorText(v) { this._edit(`@page ${v} { ${this._body} }`); } }
def(CSSPageRule.prototype, ruleStyle);
// Another place for a box.
class CSSPositionTryRule extends CSSRule { get name() { return /^@[\w-]+\s*((?:\\[\da-f]{1,6}\s?|\\.|[^\\{\s])*)/is.exec(this._t)[1]; } }
def(CSSPositionTryRule.prototype, ruleStyle);
class CSSNamespaceRule extends CSSRule { get _ty() { return 10; } get prefix() { const m = /^([\w-]+)\s+(?:url\(|["'])/.exec(this._arg); return m && m[1] !== 'url' ? m[1] : ''; } get namespaceURI() { const m = /(?:url\(\s*)?["']?([^"')\s]*)["']?\s*\)?$/.exec(this._arg); return m ? m[1] : ''; } }
class CSSCounterStyleRule extends CSSRule {
  get _ty() { return 11; } get name() { return this._arg; } set name(v) { v = String(v); if (/^-?[a-z_][\w-]*$/i.test(v) && v.toLowerCase() !== 'none') this._edit(`@counter-style ${v} { ${this._body} }`); }
  // What cannot be added as a rule changes nothing.
  _put(k, v) { const l = this._body.split(';').map(p => p.trim()).filter(p => p && p.split(':')[0].trim() !== k), t = `@counter-style ${this._arg} { ${[...l, `${k}: ${v}`].join('; ')}; }`; if (!/[;{}]/.test(v) && splitRules(t, 2).length === 1) this._edit(t); }
}
for (const k of ['system', 'symbols', 'additiveSymbols', 'negative', 'prefix', 'suffix', 'range', 'pad', 'speakAs', 'fallback']) prop(CSSCounterStyleRule.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this._d(kebab(k)) || ''; } }, k).get, Object.getOwnPropertyDescriptor({ set [k](v) { this._put(kebab(k), String(v)); } }, k).set);
const atRules = { page: CSSPageRule, namespace: CSSNamespaceRule, 'counter-style': CSSCounterStyleRule, media: CSSMediaRule, supports: CSSSupportsRule, container: CSSContainerRule, scope: CSSScopeRule, keyframes: CSSKeyframesRule, '-webkit-keyframes': CSSKeyframesRule, 'font-face': CSSFontFaceRule, import: CSSImportRule, property: CSSPropertyRule, 'position-try': CSSPositionTryRule };
function newRule(C, t, s, p, i) { const r = Object.create(C.prototype); if (C === CSSKeyframesRule) F.placed(r); hide(r, '_t', t); hide(r, '_s', s); hide(r, '_p', p); hide(r, '_i', i); return r; }
function mkRule(t, s, p, i) {
  let C = t[0] === ';' ? CSSNestedDeclarations : CSSStyleRule;
  if (t[0] === '@') { const n = /^@([\w-]*)/.exec(t)[1].toLowerCase(); C = n === 'layer' ? t.includes('{') ? CSSLayerBlockRule : CSSLayerStatementRule : atRules[n] || CSSRule; }
  return newRule(C, t, s, p, i);
}
class MediaList {
  _at(i) { const l = this._all(); return i < 0 ? l.length : l[i]; }
  get mediaText() { return this._all().join(', '); } set mediaText(v) { this._set(String(v)); } toString() { return this.mediaText; }
  _all() { return N.mediaList(this._get()); } get length() { return this._all().length; } item(i) { return this._all()[i] || null; }
  appendMedium(m) { const l = this._all(), n = N.mediaList(String(m)); if (n.length === 1 && !l.includes(n[0])) this.mediaText = [...l, n[0]].join(', '); }
  deleteMedium(m) { const l = this._all(), n = N.mediaList(String(m)); if (n.length !== 1) return; if (!l.includes(n[0])) throw new DOMException('The medium is not in the list.', 'NotFoundError'); this.mediaText = l.filter(x => x !== n[0]).join(', '); }
}
hide(MediaList.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
class StyleSheet { constructor() { throw new TypeError('Illegal constructor'); } }
function mkMedia(get, set) { const m = new MediaList(); F.placed(m); hide(m, '_get', get); hide(m, '_set', set); return m; }
class CSSStyleSheet {
  constructor(k, owner) { hide(this, '_o', k === KEY ? owner : null); hide(this, '_l', k === KEY ? null : []); hide(this, '_roots', new Set()); hide(this, '_r', null); hide(this, '_c', null); hide(this, '_g', -1); hide(this, '_m', k !== KEY && k && k.media ? String(k.media.mediaText ?? k.media) : ''); hide(this, '_off', k !== KEY && !!(k && k.disabled)); }
  _list() { return this._l || N.sheetList(this._o[I]); }
  // Those of other sites are for the eyes of the user, unless the site says something else.
  _open(what) { if (!this._l && N.sheetShut(this._o[I])) throw new DOMException(`Failed to ${what} 'CSSStyleSheet': Cannot access rules`, 'SecurityError'); }
  // Somebody may go through thousands of rules and change each, so nothing here looks at all their texts.
  _swap(rule, old, t) {
    const r = this._known(); let i = rule._i;
    if (r && r[i] !== rule) { const at = r.indexOf(rule); if (at >= 0) i = rule._i = at; else this._r = this._c = null; }
    const l = this._l; if (!l) return N.sheetSwap(this._o[I], i, old, t);
    if (l[i] === old || (i = l.indexOf(old)) >= 0) { l[i] = t; this._push(); }
  }
  // The rules hold until the running script ends or changes the text, so that a loop over them doesn't build them anew each time.
  _known() { return this._r && this._g === N.styleTexts() ? this._r : null; }
  _put(i, n, ...l) {
    i >>>= 0; const r = this._known(); if (!r) { this._r = this._c = null; return; }
    // Whoever has the list sees what becomes of it.
    for (const x of r.splice(i, n, ...l.map(t => mkRule(t, this, null, i)))) x._s = null;
  }
  get cssRules() {
    this._open("read the 'cssRules' property from");
    if (!this._known()) { this._g = N.styleTexts(); this._r = this._list().map((t, i) => mkRule(t, this, null, i)); this._c = null; Promise.resolve().then(() => { this._r = this._c = null; }); }
    return this._c || (this._c = listOf(CSSRuleList, this._r));
  }
  _push() { for (const r of this._roots) if (r._raw.includes(this)) r._told(); }
  _text() { return this._m ? `@media ${this._m}{${this._list().join('\n')}}` : this._list().join('\n'); }
  get ownerNode() { return this._o; } get rules() { return this.cssRules; } get href() { return this._o ? this._o.href || null : null; } get type() { return 'text/css'; } get disabled() { return this._l ? !!this._off : N.sheetOff(this._o[I]); } set disabled(v) { if (!this._l) N.sheetOff(this._o[I], !!v); else { hide(this, '_off', !!v); this._push(); } } get media() { return mkMedia(() => this._o ? this._o.media || '' : this._m, v => { if (this._o) this._o.media = v; else { this._m = v; this._push(); } }); } set media(v) { this.media.mediaText = v; } get title() { return this._o && this._o.title || null; } get ownerRule() { return null; } get parentStyleSheet() { return null; }
  insertRule(r, i = 0) {
    this._open("execute 'insertRule' on"); r = goodRule(r, 0, () => this._list());
    if (this._l) { if (i > this._l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); this._l.splice(i, 0, r); this._push(); }
    else if (!N.sheetIns(this._o[I], i, r)) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError');
    this._put(i, 0, r); return i;
  }
  deleteRule(i) { this._open("execute 'deleteRule' on"); this._put(i, 1); if (this._l) { this._l.splice(i, 1); this._push(); } else N.sheetDel(this._o[I], i); } removeRule(i = 0) { this.deleteRule(i); } addRule(s, b, i) { this.insertRule(`${s}{${b}}`, i === undefined ? this._list().length : i); return -1; }
  replaceSync(t) { this._r = this._c = null; this._l = splitRules(String(t)); this._push(); } replace(t) { this.replaceSync(t); return Promise.resolve(this); }
}
const CSS = { escape(s) { s = String(s); let o = ''; for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c === 0) o += '\ufffd'; else if (c < 32 || c === 127 || (i === 0 && c >= 48 && c <= 57) || (i === 1 && c >= 48 && c <= 57 && s[0] === '-')) o += '\\' + c.toString(16) + ' '; else if (c >= 128 || c === 45 && s.length > 1 || c === 95 || (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)) o += s[i]; else o += '\\' + s[i]; } return o; }, supports(a, b) { return b === undefined ? N.cssSupports(String(a)) || N.cssSupports(`(${a})`) : N.cssSupports(`(${a}:${b})`); }, px: v => ({ value: v, unit: 'px', toString: () => v + 'px' }), registerProperty(d) { if (d === null || typeof d !== 'object') throw new TypeError("Failed to execute 'registerProperty' on 'CSS': The provided value is not of type 'PropertyDefinition'."); const { inherits, initialValue, name, syntax = '*' } = d; if (inherits === undefined || name === undefined) throw new TypeError(`Failed to execute 'registerProperty' on 'CSS': Failed to read the '${inherits === undefined ? 'inherits' : 'name'}' property from 'PropertyDefinition': Required member is undefined.`); const n = String(name); if (!/^--./.test(n)) throw new DOMException('Custom property names must start with \'--\'.', 'SyntaxError'); const r = N.cssRegister(n, String(syntax), !!inherits, initialValue !== undefined, initialValue === undefined ? '' : String(initialValue)); if (r) throw new DOMException(r === 2 ? 'The name provided has already been registered.' : 'The initial value provided does not parse for the given syntax.', r === 2 ? 'InvalidModificationError' : 'SyntaxError'); }, highlights };
let cssListed; const nothing = () => { };
// All names, and after them those of the variables that the element has.
function allNames(id) { let at = -1, texts = -1, l; return () => { if (N.epoch() !== at || N.styleTexts() !== texts) { const own = N.cssVars(id); l = cssListed || (cssListed = N.cssNames()); if (own.length) l = [...l, ...own]; at = N.epoch(); texts = N.styleTexts(); } return l; }; }
function getComputedStyle(e, ps) {
  const to = foreign(e); if (to) return brVal(brAsk(to.win, { op: 'call', t: 'win', k: 'getComputedStyle', args: [brPack(e, to.win), ps] }));
  const id = ids(e); ps = ps ? String(ps) : '';
  return mkStyle(CSSStyleProperties, e, p => N.computed(id, ps, p), nothing, allNames(id), true);
}
const faceLooks = { style: 'normal', weight: 'normal', stretch: 'normal', unicodeRange: 'U+0-10FFFF', variant: 'normal', featureSettings: 'normal', variationSettings: 'normal', display: 'auto', ascentOverride: 'normal', descentOverride: 'normal', lineGapOverride: 'normal', sizeAdjust: '100%' };
class FontFace {
  constructor(f, s, d) {
    assignTo(this, { ...faceLooks, family: String(f), ...d });
    hide(this, '_s', s); this._status = 'unloaded'; this._loaded = new Promise((ok, no) => hide(this, '_d', [ok, no])); this._loaded.catch(() => { });
    if (typeof s !== 'string') this._have(copyBuf(s)) || this._end('error', new DOMException('Invalid font data in ArrayBuffer.', 'SyntaxError'));
  }
  get loaded() { return this._loaded; }
  load() { if (this._status === 'unloaded') { this._status = 'loading'; if (fontSet.has(this)) { hide(this, '_w', true); fontSet._n++; fontSet._begin(); soon(() => fontSet._news(true)); } this._get(); } return this._loaded; }
  _end(s, r) { this._status = s; if (this._w) { this._w = false; fontSet._n--; soon(() => fontSet._news(false)); } this._d[+(s === 'error')](r); return true; }
  _have(b) { if (!N.isFont(b)) return false; hide(this, '_b', b); if (this._e) this._put(); return this._end('loaded', this); }
  // Whoever adds a font that is there draws with it right away, so it does not come by its address.
  _put() {
    const e = this._e || (hide(this, '_e', document.createElement('style')), this._e), u = this._b ? 'font:' + ++fontNo : '';
    e.textContent = `@font-face{font-family:"${this._family}";src:${u ? `url(${u})` : this._s};font-weight:${this._weight};font-style:${this._style};font-stretch:${this._stretch};unicode-range:${this._unicodeRange};ascent-override:${this._ascentOverride};descent-override:${this._descentOverride};line-gap-override:${this._lineGapOverride};size-adjust:${this._sizeAdjust}}`; if (!e.parentNode) document.head.appendChild(e); if (u) N.giveFont(u, this._b);
  }
  async _get() {
    if (/\blocal\(/.test(this._s) && !/\burl\(/.test(this._s)) return this._end('loaded', this);
    for (const m of this._s.matchAll(/url\(\s*(["']?)(.*?)\1\s*\)/g)) try { const r = await fetch(m[2], undefined, FACE); if (r.ok && this._have(await r.arrayBuffer())) return; } catch { }
    this._end('error', new DOMException('A network error occurred.', 'NetworkError'));
  }
}
let fontNo = 0;
// Only when the page has been laid out is it known which fonts it needs.
class FontFaceSet extends EventTarget {
  constructor() { super(); hide(this, '_f', new Set()); hide(this, '_c', new Map()); hide(this, '_rd', null); hide(this, '_dn', false); hide(this, '_n', 0); hide(this, '_had', null); }
  _wait(f) { return new Promise(ok => { const t = () => N.fontsBusy(true) || this._n > 0 ? setTimeout(t, 40) : (f && f(), ok(this)); setTimeout(t); }); }
  // The same one until fonts are needed again.
  get ready() { if (!this._rd) if (this.status === 'loaded' && document.readyState === 'complete' && !N.fontsBusy(true)) { this._dn = true; this._rd = Promise.resolve(this); } else this._rd = this._wait(() => { this._dn = true; }); return this._rd; }
  _begin() { if (this._dn) this._rd = null; this._dn = false; } get status() { return this._n > 0 || N.fontsBusy(false) ? 'loading' : 'loaded'; }
  _news(on) {
    const l = this._all(), at = s => l.filter(f => f.status === s);
    if (on) { if (this._had) return; this._begin(); this._had = new Set([...at('loaded'), ...at('error')]); return deliver(this, new FontFaceSetLoadEvent('loading')); }
    const had = this._had; if (!had || this.status === 'loading') return; this._had = null;
    const fresh = s => at(s).filter(f => !had.has(f)), bad = fresh('error'); deliver(this, new FontFaceSetLoadEvent('loadingdone', { fontfaces: fresh('loaded') })); if (bad.length) deliver(this, new FontFaceSetLoadEvent('loadingerror', { fontfaces: bad }));
  } get size() { return this._all().length; }
  // Faces of style sheets, and those that were added.
  _faces(f, t, ask) {
    const l = N.fontFaces(f, t, ask), o = [];
    for (let i = 0; i < l.length; i += 6) {
      const [family, weight, style, status, stretch, unicodeRange] = l.slice(i), k = [family, weight, style, i].join();
      let c = [...this._f].find(a => a.family === family && String(a.weight) === weight && a.style === style) || this._c.get(k);
      if (!c) { c = Object.create(FontFace.prototype); assignTo(c, { ...faceLooks, stretch, unicodeRange, family, style, weight }); hide(c, '_s', ''); hide(c, 'load', () => this.load(`${style} ${weight.split(' ')[0]} 16px "${family}"`).then(() => c)); c._loaded = this._wait().then(() => c); this._c.set(k, c); }
      if (!this._f.has(c)) c.status = status;
      if (!o.includes(c)) o.push(c);
    }
    return o;
  }
  _all() { const l = this._faces('', '', false); for (const f of this._f) if (!l.includes(f)) l.push(f); return l; }
  async load(f, t = ' ') { let l; for (let i = 0; i < 20 && (l = this._faces(String(f), String(t), true)).some(f => f.status === 'loading'); i++) await this._wait(); if (l.some(f => f.status === 'error')) throw new DOMException('A network error occurred.', 'NetworkError'); return l; }
  check(f, t = ' ') { return this._faces(String(f), String(t), false).every(f => f.status === 'loaded'); }
  add(f) { if (!this._f.has(f)) { this._f.add(f); f._put(); } return this; }
  delete(f) { if (this._f.has(f)) { f._e.remove(); hide(f, '_e', null); } return this._f.delete(f); } clear() { for (const f of [...this._f]) this.delete(f); } has(f) { return this._all().includes(f); } forEach(c, t) { this._all().forEach(f => c.call(t, f, f, this)); } values() { return this._all().values(); } keys() { return this.values(); } entries() { return this._all().map(f => [f, f]).values(); }
}
hide(FontFaceSet.prototype, Symbol.iterator, FontFaceSet.prototype.values);
const fontSet = new FontFaceSet(); addHandlers(FontFaceSet.prototype, ['loading', 'loadingdone', 'loadingerror']);

// What animations go by: the time of the frame that is being made, or of the last one that could have been.
let lineAt = 0, framing = false;
const lineNow = () => { if (!framing) { const t = performance.now(); lineAt += Math.max(0, Math.floor((t - lineAt) * 0.06)) / 0.06; } return lineAt; };
class AnimationTimeline { constructor() { throw new TypeError('Illegal constructor'); } get currentTime() { return lineNow(); } get duration() { return null; } }
class DocumentTimeline extends AnimationTimeline { }
const timeline = Object.create(DocumentTimeline.prototype), AnimationPlaybackEvent = evs.AnimationPlaybackEvent = evClass('AnimationPlaybackEvent', Event, { currentTime: null, timelineTime: null });
// How long something takes, in `_d.o`, with what the engine gets of it in `_d.css`; `_a` is the animation that plays it.
class AnimationEffect {
  constructor() { throw new TypeError('Illegal constructor'); }
  getTiming() { const o = this._d.o; return { delay: +o.delay || 0, direction: o.direction || 'normal', duration: o.duration ?? 'auto', easing: o.easing || 'linear', endDelay: +o.endDelay || 0, fill: o.fill || 'auto', iterationStart: +o.iterationStart || 0, iterations: o.iterations ?? 1 }; }
  getComputedTiming() { const o = this.getTiming(), d = +o.duration || 0, n = d * o.iterations; return this._a ? this._a._timing() : { ...o, duration: d, fill: o.fill === 'auto' ? 'none' : o.fill, activeDuration: n, endTime: Math.max(0, o.delay + n + o.endDelay), localTime: null, progress: null, currentIteration: null }; }
  updateTiming(n) { assignTo(this._d.o, n); this._again(); }
  _again() { const a = this._a; if (a && (a._st === 'running' || a._st === 'paused')) a._run(a.currentTime); }
}
class KeyframeEffect extends AnimationEffect {
  constructor(el, kf, o) {
    const e = Object.create(new.target.prototype); hide(e, '_a', null);
    if (el instanceof KeyframeEffect) { hide(e, '_el', el._el); hide(e, '_d', { css: el._d.css, o: { ...el._d.o } }); hide(e, '_kf', el._kf); hide(e, '_at', el._at); return e; }
    if (el != null && !(el instanceof Element)) throw new TypeError("Failed to construct 'KeyframeEffect': parameter 1 is not of type 'Element'.");
    hide(e, '_el', el ?? null); hide(e, '_d', { css: '', o: typeof o === 'number' ? { duration: o } : { ...o } }); e.setKeyframes(kf); return e;
  }
  get target() { return this._el; } set target(v) { if (v !== null && !(v instanceof Element)) throw new TypeError("Failed to set the 'target' property on 'KeyframeEffect': Failed to convert value to 'Element'."); this._el = v; this._again(); }
  get pseudoElement() { return this._d.o.pseudoElement ?? null; } set pseudoElement(v) { if (v !== null && !/^:/.test(v = String(v))) throw new DOMException(`Failed to set the 'pseudoElement' property on 'KeyframeEffect': '${v}' is not a valid pseudo-element.`, 'SyntaxError'); this._d.o.pseudoElement = v; this._again(); }
  get composite() { return this._d.o.composite ?? 'replace'; } set composite(v) { if (/^(replace|add|accumulate)$/.test(v)) { this._d.o.composite = String(v); this._again(); } }
  getKeyframes() { return this._kf.map((f, i) => ({ offset: f.offset ?? null, computedOffset: this._at[i], easing: 'linear', composite: 'auto', ...f })); }
  setKeyframes(kf) {
    if (kf && !Array.isArray(kf)) {
      // Lists by property, each spread evenly; `offset` and `easing` go with the frames that come of it.
      const by = new Map(), list = k => kf[k] == null ? [] : [].concat(kf[k]), off = list('offset'), ease = list('easing');
      for (const k of Object.keys(kf)) if (!['offset', 'easing', 'composite'].includes(k)) list(k).forEach((v, i, l) => { const at = l.length > 1 ? i / (l.length - 1) : 1; if (!by.has(at)) by.set(at, { offset: off.length ? null : at }); by.get(at)[k] = v; });
      kf = [...by].sort((a, b) => a[0] - b[0]).map(([, f], i) => { if (off[i] != null) f.offset = off[i]; if (ease.length) f.easing = ease[i % ease.length]; return f; });
    }
    kf = kf || [];
    const at = kf.map(f => f.offset ?? null), last = at.length - 1;
    if (last >= 0) at[last] ??= 1;
    if (last > 0) at[0] ??= 0;
    for (let i = 1, k; i < last; i++) if (at[i] === null) { for (k = i; at[k] === null; k++); at[i] = at[i - 1] + (at[k] - at[i - 1]) / (k - i + 1); }
    hide(this, '_kf', kf); hide(this, '_at', at); this._d.css = kf.map((f, i) => { const b = Object.entries(f).filter(([k]) => !['offset', 'easing', 'composite'].includes(k)).map(([k, v]) => `${kebab(k === 'cssOffset' ? 'offset' : k)}:${v}`); if (f.easing) b.push(`animation-timing-function:${f.easing}`); return `${at[i] * 100}%{${b.join(';')}}`; }).join(''); this._again();
  }
}
const nowhere = () => document.createElement('i'), movingBy = ok => [...new Set(anims.values())].filter(a => (a._st === 'running' || a._st === 'paused') && ok(a._el));
const Animation_ = class Animation extends EventTarget {
  constructor(effect = null, line = timeline) {
    super(); if (effect !== null && !(effect instanceof KeyframeEffect)) throw new TypeError("Failed to construct 'Animation': parameter 1 is not of type 'AnimationEffect'.");
    if (effect) hide(effect, '_a', this); const el = effect && effect._el || nowhere();
    hide(this, '_el', el); hide(this, '_d', effect ? effect._d : { css: '', o: {} }); this._id = ''; this._effect = effect; this._timeline = line;
    hide(this, '_mk', () => { this._finished = new Promise((a, b) => { this._ok = a; this._no = b; }); this._finished.catch(() => { }); });
    hide(this, '_ok', null); hide(this, '_no', null); this._mk(); this._ready = Promise.resolve(this); hide(this, '_st', 'idle'); hide(this, '_rate', 1); hide(this, '_t0', null); hide(this, '_hold', null); hide(this, '_n', 0); hide(this, '_tm', 0);
    (el._an || (hide(el, '_an', []), el._an)).push(this);
  }
  get _dur() { return +this._d.o.duration || 0; }
  get _end() { const o = this._d.o; return Math.max(0, (+o.delay || 0) + (this._dur ? this._dur * (o.iterations ?? 1) : 0) + (+o.endDelay || 0)); }
  _timing() { const o = this._d.o, d = this._dur, n = o.iterations ?? 1, c = this.currentTime, t = c === null ? null : Math.min(Math.max(0, c - (+o.delay || 0)), d * n), i = t === null ? null : d ? Math.min(Math.floor(t / d), Math.ceil(n) - 1) : 0, p = d ? t / d - i : 1, r = (o.direction || '').startsWith('alternate') ? o.direction === 'alternate' ^ i % 2 ^ 1 : o.direction === 'reverse'; return { ...o, duration: d, iterations: n, delay: +o.delay || 0, activeDuration: d * n, endTime: this._end, localTime: c, currentIteration: i, progress: t === null ? null : r ? 1 - p : p }; }
  // Starts over in the engine so that the animation is at `at` milliseconds now.
  _run(at) {
    const { css, o } = this._d, r = Math.abs(this._rate) || 1, old = this._n; anims.delete(old); clearTimeout(this._tm);
    if (this._rate < 0) at = this._end - at;
    // Of elements that are not shown the engine tells nothing.
    if (this._st === 'running' && this._rate && this._end - at < 2e9) this._tm = setTimeout(() => { if (this._st === 'running') this.finish(); }, (this._end - at) / r + 200);
    if (o.pseudoElement || this._el[I] === undefined) return;
    this._n = N.animate(this._el[I], css, this._dur / r / 1000, ((+o.delay || 0) - at) / r / 1000, o.easing || 'linear', o.iterations ?? 1, (o.direction || 'normal') + (this._rate < 0 ? ' reverse' : '') + (this._hold !== null ? ' paused' : ''), o.fill || 'none', old); anims.set(this._n, this);
  }
  _from(at) {
    const l = this._el._an; if (!l.includes(this)) l.push(this);
    if (this._st === 'finished') this._mk();
    this._st = 'running'; this._hold = this._rate ? null : at; this._t0 = lineNow() - at / (this._rate || 1);
    if (this._rate > 0 && at >= this._end) return this.finish();
    this._run(at);
  }
  play() {
    let at = this._st === 'idle' ? null : this.currentTime; const end = this._end;
    if (at === null || (this._rate < 0 ? at <= 0 || at > end : at < 0 || at >= end)) at = this._rate < 0 ? end : 0;
    if (this._dur) return this._from(at);
    if (this._st === 'finished') this._mk();
    this._st = 'running'; this._hold = null; this._t0 = lineNow(); this._run(0); queueMicrotask(() => this.finish());
  }
  pause() { if (this._st === 'finished') return; const at = this.currentTime ?? 0; this._st = 'paused'; this._hold = at; this._t0 = null; this._run(at); }
  reverse() { this._speed(-this._rate); this.play(); }
  _speed(v) { const at = this.currentTime; this._rate = v; if (this._st === 'running') { this._hold = null; this._from(at); } }
  get playState() { return this._st; } get pending() { return false; } persist() { } get replaceState() { return 'active'; }
  get overallProgress() { const c = this.currentTime, z = this._end; return c === null ? null : z === Infinity ? 0 : z ? Math.min(Math.max(c / z, 0), 1) : c < 0 ? 0 : 1; }
  get playbackRate() { return this._rate; } set playbackRate(v) { this._speed(+v); } updatePlaybackRate(v) { this._speed(+v); }
  get currentTime() { return this._st === 'idle' ? null : this._hold ?? (lineNow() - this._t0) * this._rate; }
  set currentTime(v) { if (v === null) return; v = +v; if (this._st === 'idle' || this._st === 'paused') { this._st = 'paused'; this._hold = v; this._run(v); } else this._from(v); }
  get startTime() { return this._t0; }
  set startTime(v) { if (v === null) return this.pause(); this._hold = null; this._from((lineNow() - v) * this._rate); this._t0 = +v; }
  commitStyles() { const c = getComputedStyle(this._el); for (const f of this._effect ? this._effect._kf : []) for (const k in f) if (!['offset', 'easing', 'composite'].includes(k)) { const p = kebab(k === 'cssOffset' ? 'offset' : k); this._el.style.setProperty(p, c.getPropertyValue(p)); } }
  _drop(e) { anims.delete(this._n); clearTimeout(this._tm); const l = this._el._an, i = l.indexOf(this); if (i >= 0 && !/forwards|both/.test(this._d.o.fill || '')) { l.splice(i, 1); } if (!/forwards|both/.test(this._d.o.fill || '') || e === 'cancel') if (this._el[I] !== undefined) N.cancelAnim(this._el[I], this._n); }
  // `done` if the engine has got to the end by itself.
  get ready() { return this._ready; } get finished() { return this._finished; }
  finish(done) { if (this._st === 'finished' || this._st === 'idle') return; this._hold = null; if (!done && /forwards|both/.test(this._d.o.fill || '')) this._run(this._rate < 0 ? 0 : this._end); this._st = 'finished'; this._hold = this._rate < 0 ? 0 : this._end; this._drop('finish'); this._ok(this); this._tell('finish', this._hold); }
  _tell(t, at) { queueMicrotask(() => queueMicrotask(() => deliver(this, new AnimationPlaybackEvent(t, { currentTime: at, timelineTime: lineNow() })))); }
  cancel() { if (this._st === 'idle') return; const was = this._st; this._st = 'idle'; this._hold = this._t0 = null; this._drop('cancel'); if (was !== 'finished') this._no(new DOMException('The user aborted a request.', 'AbortError')); this._tell('cancel', null); }
};
addHandlers(Animation_.prototype, ['finish', 'cancel', 'remove']);
const anims = new Map();
// Those that come from styles are made when somebody asks for them. `_num` is what the engine knows them by.
const styles = new Map();
const styleGo = {
  _run(at) { this._t0 = N.steerAnim(this._num, this._hold !== null ? 1 : 2, at / 1000) * 1000; if (this._hold !== null) this._t0 = null; },
  _drop(e) { if (e === 'cancel' || !/forwards|both/.test(this._d.o.fill || '')) styles.delete(this._num); if (e === 'cancel') N.steerAnim(this._num, 0, 0); else if (!this._over) N.steerAnim(this._num, 2, this._end / 1000); },
};
const styleClass = (name, by) => {
  const C = { [name]: class extends Animation_ { constructor(k, el, e, no) { if (k !== S) throw new TypeError('Illegal constructor'); super(e); hide(this, '_nm', ''); hide(this, '_num', no); hide(this, '_over', false); } } }[name];
  prop(C.prototype, by, function () { return this._nm; }); hide(C.prototype, '_run', styleGo._run); hide(C.prototype, '_drop', styleGo._drop); return C;
};
const CSSAnimation = styleClass('CSSAnimation', 'animationName'), CSSTransition = styleClass('CSSTransition', 'transitionProperty');
function styled(n, deep) {
  return N.styleAnims(n, deep).map(l => {
    const [no, id, ps, tr, name, start, held, done, dur, delay, count, direction, fill, ease, ...f] = l, was = styles.get(+no); if (was) return was;
    const el = wrap(+id), by = new Map(), moves = tr === 'true'; for (let i = 0; i < f.length; i += 3) { const at = +f[i]; if (!by.has(at)) by.set(at, { offset: at, easing: moves ? 'linear' : ease, composite: 'auto' }); by.get(at)[f[i + 1].replace(/-(.)/g, (_, c) => c.toUpperCase())] = f[i + 2]; }
    const e = new KeyframeEffect(el, null, { duration: dur * 1000, delay: delay * 1000, iterations: +count, direction, fill, easing: moves ? ease : 'linear', ...ps && { pseudoElement: ps } });
    e.setKeyframes([...by].sort((a, b) => a[0] - b[0]).map(x => x[1]));
    const a = new (moves ? CSSTransition : CSSAnimation)(S, el, e, +no); el._an.splice(el._an.indexOf(a), 1); a._nm = name; a._t0 = start * 1000; a._st = held ? 'paused' : 'running'; a._hold = held ? (held - start) * 1000 : null;
    if (done === 'true') { a._st = 'finished'; a._hold = a._end; a._ok(a); } styles.set(+no, a); return a;
  });
}
// One that is over already, as far as its last event tells.
const styleOver = (el, no, s) => { const moves = s.$animationName === undefined, a = new (moves ? CSSTransition : CSSAnimation)(S, el, new KeyframeEffect(el, null, { duration: s.$elapsedTime * 1000, ...s.$pseudoElement && { pseudoElement: s.$pseudoElement } }), no); el._an.splice(el._an.indexOf(a), 1); a._nm = moves ? s.$propertyName : s.$animationName; const gone = s.type.endsWith('cancel'); a._st = gone ? 'idle' : 'finished'; if (!gone) { a._hold = a._end; a._ok(a); } return a; };
const animsIn = root => { const here = e => N.connected(e[I]) && N.rootOf(e[I]) === root[I]; return [...styled(0, true).filter(a => here(a._el)), ...movingBy(here)]; };
// An event says that one of them has come to its end, or has been taken away.
const styleNews = (no, kind) => { const a = styles.get(no); if (!a || a._st !== 'running' && a._st !== 'paused') return; a._over = true; if (kind) a.cancel(); else a.finish(true); a._over = false; };

// ---------------------------------------------------------------- observers
const ROs = new Set(), IOs = new Set();
class ResizeObserverEntry {}
class ResizeObserverSize { get inlineSize() { return this._w; } get blockSize() { return this._h; } }
const boxSize = (w, h) => { const s = Object.create(ResizeObserverSize.prototype); hide(s, '_w', w); hide(s, '_h', h); return Object.freeze([s]); };
class ResizeObserver {
  constructor(cb) { hide(this, '_cb', cb); hide(this, '_t', new Map()); }
  observe(e) { const to = foreign(e); if (to) return farWatch(this, 'ro', to); ids(e); hide(this, '_f', null); this._t.set(e, NIL); ROs.add(this); N.watch(); } unobserve(e) { const to = foreign(e); if (to) return farUnwatch(this, to); hide(this, '_f', null); this._t.delete(e); if (!this._t.size) ROs.delete(this); } disconnect() { farRest(this); hide(this, '_f', null); this._t.clear(); ROs.delete(this); }
}
class IntersectionObserverEntry {}
class IntersectionObserver {
  constructor(cb, o = {}) { hide(this, '_cb', cb); hide(this, '_t', new Map()); this._root = o.root || null; this._rootMargin = o.rootMargin || '0px 0px 0px 0px'; this._thresholds = [].concat(o.threshold ?? 0).map(Number).sort((a, b) => a - b); if (!this._thresholds.length) this._thresholds.push(0); const m = this._rootMargin.trim().split(/\s+/); hide(this, '_m', [m[0], m[1] ?? m[0], m[2] ?? m[0], m[3] ?? m[1] ?? m[0]].map(s => [parseFloat(s) || 0, s.endsWith('%')])); hide(this, '_q', []); }
  observe(e) { const to = foreign(e); if (to) return farWatch(this, 'io', to, aimOf(this)); ids(e); if (!this._t.has(e)) { this._t.set(e, -1); hide(this, '_f', null); } IOs.add(this); N.watch(); } unobserve(e) { const to = foreign(e); if (to) return farUnwatch(this, to); hide(this, '_f', null); this._t.delete(e); if (!this._t.size) IOs.delete(this); } disconnect() { farRest(this); hide(this, '_f', null); this._t.clear(); IOs.delete(this); } takeRecords() { return this._q.splice(0); }
}
// ---- how long everything takes
const POs = new Set(), byStart = (a, b) => a.startTime - b.startTime, stage = i => N.stage(i);
const ofType = (l, t) => l.filter(e => e.entryType === String(t)), ofName = (l, n, t) => l.filter(e => e.name === String(n) && (t === undefined || e.entryType === String(t)));
class PerformanceObserverEntryList { getEntries() { return this._l.slice(); } getEntriesByName(n, t) { return ofName(this._l, n, t); } getEntriesByType(t) { return ofType(this._l, t); } }
named.PerformanceObserverEntryList = PerformanceObserverEntryList; named.CaretPosition = CaretPosition;
// What can be observed here. Of the rest scripts ask whether it is in this list.
const watchable = Object.freeze(bare ? ['mark', 'measure', 'resource'] : ['event', 'first-input', 'mark', 'measure', 'navigation', 'paint', 'resource', 'visibility-state']);
class PerformanceObserver {
  static get supportedEntryTypes() { return watchable; }
  constructor(cb) { if (typeof cb !== 'function') throw new TypeError("Failed to construct 'PerformanceObserver': parameter 1 is not of type 'Function'."); hide(this, '_f', cb); hide(this, '_k', new Set()); hide(this, '_l', []); hide(this, '_ty', ''); hide(this, '_d', 104); hide(this, '_n', 0); }
  observe(o) {
    const no = t => `Failed to execute 'observe' on 'PerformanceObserver': ${t}`, many = o?.entryTypes !== undefined, how = many ? 'entryTypes' : 'type';
    if (!o || !many && o.type === undefined) throw new TypeError(no('An observe() call must include either entryTypes or type arguments.'));
    if (many && (o.type !== undefined || o.buffered !== undefined || o.durationThreshold !== undefined)) throw new TypeError(no('An observe() call must not include both entryTypes and other arguments.'));
    if (this._ty && this._ty !== how) throw new DOMException(no('This PerformanceObserver has performed observe({type:...}), therefore it cannot perform observe({entryTypes:...}), or the other way round.'), 'InvalidModificationError');
    const l = (many ? [...o.entryTypes].map(String) : [String(o.type)]).filter(t => watchable.includes(t));
    if (!l.length) return;
    hide(this, '_ty', how);
    // What has been there before is only for those who ask for it.
    look(); if (many) this._k = new Set(l); else this._k.add(l[0]);
    if (l.includes('event')) this._d = Math.max(16, o.durationThreshold === undefined ? 104 : +o.durationThreshold || 0);
    POs.add(this);
    if (!many && o.buffered) for (const e of buffered(l[0])) this._add(e);
    if (l.includes('resource')) arm();
  }
  _add(e) { if (this._l.push(e) === 1) soon(() => { const l = this.takeRecords().sort(byStart); if (l.length) callPage(this._f, this, hide(Object.create(PerformanceObserverEntryList.prototype), '_l', l), this, this._n++ ? {} : { droppedEntriesCount: 0 }); }); }
  disconnect() { POs.delete(this); this._l = []; this._k.clear(); } takeRecords() { const l = this._l; this._l = []; return l; }
}
const inform = e => { for (const o of POs) if (o._k.has(e.entryType) && !(e.entryType === 'event' && e.duration < o._d)) o._add(e); return e; };
// Only this script makes them, except for marks.
let making = false;
class PerformanceEntry { constructor() { if (!making) throw new TypeError('Illegal constructor'); making = false; } toJSON() { return { ...this._e }; } }
const entry = (C, e) => hide(Object.create(C.prototype), '_e', e);
class PerformanceMark extends PerformanceEntry {
  constructor(n, o) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'PerformanceMark': 1 argument required, but only 0 present.");
    making = true; super(); if (o != null && typeof o !== 'object') throw new TypeError("Failed to construct 'PerformanceMark': The provided value is not of type 'PerformanceMarkOptions'.");
    if (o && o.startTime !== undefined) { const t = +o.startTime; if (!isFinite(t) || t < 0) throw new TypeError("Failed to construct 'PerformanceMark': The start time is not a time."); o = { startTime: t, detail: o.detail }; }
    if (!bare && String(n) in performance.timing) throw new DOMException(`Failed to construct 'PerformanceMark': '${n}' is part of the PerformanceTiming interface, and cannot be used as a mark name.`, 'SyntaxError');
    hide(this, '_e', { name: String(n), entryType: 'mark', startTime: (o && o.startTime) ?? N.now(), duration: 0, detail: structuredClone((o && o.detail) ?? null) });
  }
}
class PerformanceMeasure extends PerformanceEntry { } class PerformancePaintTiming extends PerformanceEntry { } class VisibilityStateEntry extends PerformanceEntry { } class PerformanceLongTaskTiming extends PerformanceEntry { }
class PerformanceEventTiming extends PerformanceEntry { get target() { const e = this._to; return e && document.contains(e) ? e : null; } }
class PerformanceResourceTiming extends PerformanceEntry { } class PerformanceNavigationTiming extends PerformanceResourceTiming { }
class PerformanceServerTiming { constructor() { throw new TypeError('Illegal constructor'); } toJSON() { return { ...this._e }; } }
for (const C of [PerformanceEventTiming, PerformancePaintTiming, PerformanceResourceTiming, PerformanceNavigationTiming]) def(C.prototype, { toJSON() { return { ...this._e }; } });
for (const [C, l] of [[PerformanceEntry, 'name entryType startTime duration'], [PerformanceMark, 'detail'], [PerformanceMeasure, 'detail'], [PerformancePaintTiming, 'paintTime presentationTime'], [PerformanceEventTiming, 'processingStart processingEnd cancelable interactionId'], [PerformanceServerTiming, 'name duration description'],
  [PerformanceResourceTiming, 'initiatorType deliveryType nextHopProtocol renderBlockingStatus contentType contentEncoding workerStart redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd secureConnectionStart requestStart responseStart firstInterimResponseStart finalResponseHeadersStart responseEnd transferSize encodedBodySize decodedBodySize responseStatus serverTiming'],
  [PerformanceNavigationTiming, 'unloadEventStart unloadEventEnd domInteractive domContentLoadedEventStart domContentLoadedEventEnd domComplete loadEventStart loadEventEnd type redirectCount activationStart criticalCHRestart notRestoredReasons']])
  for (const k of l.split(' ')) prop(C.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this._e[k]; } }, k).get);
// What a server says of its own times: `db;dur=5.5;desc="a b", cache`.
const serverTimes = s => {
  const l = [], word = /\s*([^\s,;="]+)\s*/y, value = /=\s*(?:"((?:[^"\\]|\\.)*)"|([^\s,;"]*))[^,;]*/y; let i = 0;
  const take = r => { r.lastIndex = i; const m = r.exec(s); if (m !== null) i = r.lastIndex; return m; };
  while (i < s.length) {
    const n = take(word), t = { name: n && n[1], duration: 0, description: '' }, had = new Set();
    while (s[i] === ';') {
      i++; const k = take(word), v = take(value); if (k === null) continue;
      const name = k[1].toLowerCase(), x = v === null ? '' : v[1] !== undefined ? v[1].replace(/\\(.)/g, '$1') : v[2];
      if (had.has(name)) continue; had.add(name);
      if (name === 'dur') t.duration = parseFloat(x) || 0; else if (name === 'desc') t.description = x;
    }
    if (n !== null) l.push(entry(PerformanceServerTiming, t));
    i = s.indexOf(',', i) + 1; if (i === 0) break;
  }
  return l;
};
// What a file or the page itself has to say, in the order that `told` in `timing.rs` gives it.
const fileOf = ([name, initiatorType, nextHopProtocol, contentType, contentEncoding, server, startTime, redirectStart, redirectEnd, fetchStart, domainLookupStart, domainLookupEnd, connectStart, connectEnd, secureConnectionStart, requestStart, responseStart, responseEnd, transferSize, encodedBodySize, decodedBodySize, responseStatus, cached, held, , workerStart = 0], entryType) =>
  ({ name, entryType, startTime, duration: responseEnd - startTime, initiatorType, deliveryType: cached ? 'cache' : '', nextHopProtocol, renderBlockingStatus: held ? 'blocking' : 'non-blocking', contentType, contentEncoding, workerStart, redirectStart, redirectEnd, fetchStart, domainLookupStart, domainLookupEnd, connectStart, secureConnectionStart, connectEnd, requestStart, responseStart, firstInterimResponseStart: 0, finalResponseHeadersStart: responseStart, responseEnd, transferSize, encodedBodySize, decodedBodySize, responseStatus, serverTiming: serverTimes(server) });
// How far the page has come, in milliseconds after its start; 0 is not yet.
const STAGES = ['domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd'], KINDS = ['navigate', 'reload', 'back_forward'];
const pageNow = () => { const t = N.visited(), e = fileOf(t ?? ['', '', '', '', '', '', ...Array(18).fill(0)], 'navigation'); e.name = location.href; e.initiatorType = 'navigation'; e.duration = stage(5); e.unloadEventStart = 0; e.unloadEventEnd = 0; STAGES.forEach((k, i) => { e[k] = stage(i); }); e.type = KINDS[N.opened()]; e.redirectCount = t ? t[24] : 0; e.activationStart = 0; e.criticalCHRestart = 0; e.notRestoredReasons = null; return e; };
// There is one for each page, which says more and more as the page goes on.
let visited = null, states = [];
const visit = () => visited || (visited = Object.defineProperty(Object.create(PerformanceNavigationTiming.prototype), '_e', { get: pageNow }));
const stateOf = (name, startTime) => entry(VisibilityStateEntry, { name, entryType: 'visibility-state', startTime, duration: 0 });
const stated = () => { if (!states.length) states.push(stateOf(document.visibilityState, 0)); return states; };
// The files, as many as there is room for, and those that wait for room, which a page can make when it hears of that.
let marks = [], files = [], waiting = [], from = 0, room = 250, full = false, painted = 0, slow = [];
const roomless = () => {
  while (waiting.length) {
    const was = waiting.length; if (files.length >= room) deliver(performance, new Event('resourcetimingbufferfull'));
    while (waiting.length && files.length < room) files.push(waiting.shift());
    if (was <= waiting.length) waiting = [];
  }
  full = false; arm();
};
const look = () => {
  const [n, l] = N.timings(from); from = n;
  for (const a of l) { const e = inform(entry(PerformanceResourceTiming, fileOf(a, 'resource'))); if (files.length < room && !full) files.push(e); else { waiting.push(e); if (!full) { full = true; soon(roomless); } } }
  while (!bare && painted < 2 && N.firstPaint(painted) > 0) { const t = N.firstPaint(painted); noted(entry(PerformancePaintTiming, { name: ['first-paint', 'first-contentful-paint'][painted++], entryType: 'paint', startTime: t, duration: 0, paintTime: t, presentationTime: t })); }
};
// Has `timed` called for the next file if somebody waits for it, or else when there is no room any more.
const arm = () => { const heard = [...POs].some(o => o._k.has('resource')); if (heard || files.length < room) N.timed(from + (heard ? 0 : room - files.length)); else if (performance[H]?.resourcetimingbufferfull || performance[L]?.resourcetimingbufferfull?.length) N.timed(from); };
const buffered = t => t === 'resource' ? files : t === 'event' ? slow : t === 'visibility-state' ? stated() : t === 'navigation' ? stage(5) ? [visit()] : [] : ofType(marks, t);
const allEntries = () => { look(); return bare ? [...files, ...marks] : [visit(), ...stated(), ...files, ...marks]; };
const noted = e => { marks.push(e); if (marks.length > 10000) marks.shift(); return inform(e); };
// ---- how long it takes until what somebody does can be seen
const COUNTED = new Set('auxclick click contextmenu dblclick mousedown mouseenter mouseleave mouseout mouseover mouseup pointerover pointerenter pointerdown pointerup pointercancel pointerout pointerleave gotpointercapture lostpointercapture touchstart touchend touchcancel keydown keypress keyup beforeinput input compositionstart compositionupdate compositionend dragstart dragend dragenter dragleave dragover drop'.split(' '));
const counts = new Map(); for (const k of COUNTED) counts.set(k, 0);
const eventCounts = brand('EventCounts', {}); def(named.EventCounts.prototype, { get(k) { return counts.get(String(k)); }, has(k) { return counts.has(String(k)); }, keys() { return counts.keys(); }, values() { return counts.values(); }, entries() { return counts.entries(); }, forEach(f, t) { counts.forEach((v, k) => f.call(t, v, k, this)); } });
prop(named.EventCounts.prototype, 'size', Object.getOwnPropertyDescriptor({ get size() { return counts.size; } }, 'size').get); hide(named.EventCounts.prototype, Symbol.iterator, named.EventCounts.prototype.entries);
let unseen = [], firstIn = false, acts = 0, act = 0, actNo = 100 + Math.floor(Math.random() * 9900);
// Which of what the user does it belongs to: a key or a click with all that comes of it.
const actOf = t => { if (t === 'pointerdown' || t === 'keydown') { acts++; act = actNo += 7; } return /^(pointerdown|pointerup|click|keydown|keyup)$/.test(t) ? act : 0; };
const counted = (ev, on, f) => {
  const s = ev[S], n = counts.get(s.type); if (n === undefined || bare) return f();
  counts.set(s.type, n + 1); const interactionId = actOf(s.type), start = N.now(), startTime = Math.min(s.time, start);
  try { return f(); } finally { unseen.push([{ name: s.type, entryType: 'event', startTime, duration: 0, processingStart: start, processingEnd: N.now(), cancelable: s.cancelable, interactionId }, on]); if (!N.nextPaint()) seenAt(N.now()); else if (unseen.length > 1000) seenAt(N.now()); }
};
const seenAt = at => {
  const l = unseen; unseen = [];
  for (const [e, on] of l) {
    e.duration = Math.max(0, Math.round((at - e.startTime) / 8) * 8);
    const of = e => hide(entry(PerformanceEventTiming, e), '_to', on instanceof Node ? on : null);
    if (!firstIn && /^(pointerdown|mousedown|click|keydown)$/.test(e.name)) { firstIn = true; noted(of({ ...e, entryType: 'first-input' })); }
    if (e.duration < 16) continue;
    const x = inform(of(e)); if (e.duration >= 104 && slow.length < 150) slow.push(x);
  }
};
class ReportingObserver { observe() { } disconnect() { } takeRecords() { return []; } }
// What an observer looks at, for the native side: elements, their numbers and what they were
// like at the last look. Kept until the observer gets other targets.
const looking = o => { if (!o._f) { const e = [...o._t.keys()]; hide(o, '_f', { e, n: e.map(e => e[I]), was: [...o._t.values()] }); } return o._f; };
const roEntry = (target, x, y, w, h, bw, bh, dw, dh) => assignTo(Object.create(ResizeObserverEntry.prototype), { target, contentRect: new DOMRectReadOnly(x, y, w, h), contentBoxSize: boxSize(w, h), borderBoxSize: boxSize(bw, bh), devicePixelContentBoxSize: boxSize(dw, dh) });
const ioEntry = (target, isIntersecting, intersectionRatio, box, part, root) => assignTo(Object.create(IntersectionObserverEntry.prototype), { target, isIntersecting, intersectionRatio, boundingClientRect: new DOMRectReadOnly(...box), intersectionRect: new DOMRectReadOnly(...part), rootBounds: new DOMRectReadOnly(...root), time: performance.now() });
function observe() {
  let any = false;
  for (const ro of [...ROs]) {
    const f = looking(ro), r = N.sizes(f.n, f.was.map(w => w.length ? w[0] : -1), f.was.map(w => w.length ? w[1] : -1)), out = [];
    for (let i = 0; i < r.length; i += 7) {
      const e = f.e[r[i]], w = r[i + 1], h = r[i + 2], bw = r[i + 3], bh = r[i + 4];
      ro._t.set(e, f.was[r[i]] = [w, h]);
      const dpr = G.devicePixelRatio; out.push(roEntry(e, r[i + 5], r[i + 6], w, h, bw, bh, w * dpr, h * dpr));
    }
    if (out.length) { any = true; callPage(ro._cb, ro, out, ro); }
  }
  const all = IOs.size ? [0, 0, N.view(0), N.view(1)] : null, px = (m, b) => m[1] ? m[0] / 100 * b : m[0];
  for (const io of [...IOs]) {
    const [x, y, w, h] = io.root && io.root[I] !== undefined && io.root !== document ? N.rect(io.root[I]) : all, m = io._m;
    const R = [x - px(m[3], w), y - px(m[0], h), x + w + px(m[1], w), y + h + px(m[2], h)];
    const out = [], f = looking(io), th = io.thresholds, r = N.inter(f.n, f.was, th, io.root ? io.root[I] || 0 : 0, R);
    for (let i = 0; i < r.length; i += 11) {
      const e = f.e[r[i]], st = r[i + 1], shown = st > 0, ratio = r[i + 2], [x, y, w, h, l, t, rr, b] = r.slice(i + 3, i + 11);
      io._t.set(e, f.was[r[i]] = st);
      out.push(ioEntry(e, shown && (ratio >= io.thresholds[0]), ratio, [x, y, w, h], shown ? [l, t, rr - l, b - t] : [], [R[0], R[1], R[2] - R[0], R[3] - R[1]]));
    }
    // It is told in a task of its own, after all that this picture was about.
    if (out.length) { if (!io._q.length) soon(() => { const l = io.takeRecords(); if (l.length) callPage(io._cb, io, l, io); }); io._q.push(...out); }
  }
  return any;
}

// ---------------------------------------------------------------- detached trees
// Before a garbage collection that finds out which of them are still in somebody's hands. Whoever
// has a node has the whole tree, with all listeners, and those who observe a part of it. So for the
// moment the wrappers of a tree hold on to each other, in place of their numbers, and nobody else
// here holds them: an observer that was forgotten must not keep what it looked at.
function loosen(roots) {
  const of = new Map(), trees = [], cand = [];
  for (const r of roots) {
    const g = { all: [], back: [] }, refs = [], lost = [];
    for (const id of N.tree(r)) {
      const w = W[id], l = regs.get(id); if (!w) continue;
      W[id] = undefined; of.set(id, g); g.all.push(w); refs.push([id, new WeakRef(w)]);
      if (!l) continue;
      regs.delete(id); g.back.push(() => regs.set(id, l));
      for (let i = 0; i < l.length; i += 2) { const mo = l[i]; lost.push([id, l[i + 1]]); mo._t.delete(w); if (!mo._t.size) MOs.delete(mo); g.back.push(() => { mo._t.add(w); MOs.add(mo); }); }
    }
    trees.push(g); cand.push([r, refs, lost]);
  }
  for (const set of [ROs, IOs]) for (const o of [...set]) {
    hide(o, '_f', null);
    for (const [e, v] of [...o._t]) { const g = of.get(e[I]); if (g) { o._t.delete(e); g.back.push(() => { o._t.set(e, v); set.add(o); }); } }
    if (!o._t.size) set.delete(o);
  }
  for (const [n, a] of [...styles]) if (of.has(a._el[I])) styles.delete(n);
  for (const [n, a] of [...anims]) { const g = of.get(a._el[I]); if (g) { anims.delete(n); g.back.push(() => anims.set(n, a)); } }
  for (const g of trees) for (const w of g.all) w[I] = g;
  return cand;
}
function fasten(cand) {
  const dead = [];
  for (const [r, refs, lost] of cand) {
    const w = refs.length && refs[0][1].deref();
    if (!w) { for (const [id, o] of lost) { count(o, -1); N.observed(id, 0); } dead.push(r); continue; }
    const g = w[I];
    refs.forEach(([id], i) => { g.all[i][I] = id; W[id] = g.all[i]; });
    g.back.forEach(f => f());
  }
  return dead;
}

// ---------------------------------------------------------------- errors, abort, encoding
const codes = { IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5, NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InUseAttributeError: 10, InvalidStateError: 11, SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15, TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21, QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25 };
// Its objects are errors, but the class does not come from `Error`.
const newError = Reflect.construct;
class DOMException { constructor(m = '', n = 'Error') { const e = newError(Error, [], new.target); e.message = String(m); return hide(e, '_n', typeof n === 'string' ? n : 'Error'); } get name() { return this._n; } get code() { return codes[this._n] || 0; } }
Object.setPrototypeOf(DOMException.prototype, Error.prototype);
// `DOMException.ABORT_ERR` and so on.
'INDEX_SIZE DOMSTRING_SIZE HIERARCHY_REQUEST WRONG_DOCUMENT INVALID_CHARACTER NO_DATA_ALLOWED NO_MODIFICATION_ALLOWED NOT_FOUND NOT_SUPPORTED INUSE_ATTRIBUTE INVALID_STATE SYNTAX INVALID_MODIFICATION NAMESPACE INVALID_ACCESS VALIDATION TYPE_MISMATCH SECURITY NETWORK ABORT URL_MISMATCH QUOTA_EXCEEDED TIMEOUT INVALID_NODE_TYPE DATA_CLONE'.split(' ').forEach((k, i) => { DOMException[k += '_ERR'] = i + 1; hide(DOMException.prototype, k, i + 1); });
class AbortSignal extends EventTarget {
  get aborted() { return !!this._a; } get reason() { return this._r; } throwIfAborted() { if (this._a) throw this._r; }
  static abort(r) { const s = new AbortSignal(); abortSig(s, r); return s; } static timeout(ms) { const s = new AbortSignal(); setTimeout(() => abortSig(s, new DOMException('signal timed out', 'TimeoutError')), ms); return s; }
  static any(l) { const s = new AbortSignal(); for (const x of l) { if (x.aborted) { abortSig(s, x.reason); break; } x.addEventListener('abort', () => abortSig(s, x.reason)); } return s; }
}
addHandlers(AbortSignal.prototype, ['abort']);
function abortSig(s, r) { if (s._a) return; hide(s, '_a', true); hide(s, '_r', r === undefined ? new DOMException('signal is aborted without reason', 'AbortError') : r); deliver(s, new Event('abort')); }
class AbortController { constructor() { this._signal = new AbortSignal(); } abort(r) { abortSig(this._signal, r); } }
const enc = s => new Uint8Array(N.utf8(String(s).toWellFormed()));
// What has been given away is empty, and nothing can be made of it any more.
const bytes = b => (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) && !b.byteLength ? new Uint8Array(0) : b instanceof ArrayBuffer ? new Uint8Array(b) : ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : new Uint8Array(b);
const copyBuf = b => { const u = bytes(b); return u.buffer.slice(u.byteOffset, u.byteOffset + u.byteLength); };
class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return enc(s); } encodeInto(s, d) { const e = enc(s); let n = Math.min(e.length, d.length); while (n && (e[n] & 0xc0) === 0x80) n--; d.set(e.subarray(0, n)); return { read: n < e.length ? N.decode(copyBuf(e.subarray(0, n)), 'utf-8+', false).length : String(s).length, written: n }; } }
const charset = l => { const e = N.encoding(String(l)); if (e === null || e === 'replacement') throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${l}') is invalid.`); return e.toLowerCase(); };
class TextDecoder {
  constructor(l = 'utf-8', o) { hide(this, '_l', charset(l)); this._fatal = !!(o && o.fatal); this._ignoreBOM = !!(o && o.ignoreBOM); hide(this, '_p', null); hide(this, '_on', false); }
  get encoding() { return this._l; }
  decode(b, o) {
    if (b !== undefined && !(b instanceof ArrayBuffer || ArrayBuffer.isView(b) || typeof SharedArrayBuffer === 'function' && b instanceof SharedArrayBuffer)) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': parameter 1 is not of type 'ArrayBuffer'.");
    const l = this._l, more = !!(o && o.stream), p = this._p; let u = b === undefined ? new Uint8Array(0) : bytes(b);
    if (p) { const j = new Uint8Array(p.length + u.length); j.set(p); j.set(u, p.length); u = j; this._p = null; }
    if (more) { let n = l === 'utf-8' ? N.half(copyBuf(u.subarray(-3))) : /^(shift_jis|gb|big5|euc-|iso-2022)/.test(l) ? N.unfinished(copyBuf(u), l) : 0; if (/^utf-16/.test(l)) { n = u.length % 2; const h = u[u.length - n - (l === 'utf-16le' ? 1 : 2)]; if (h >= 0xd8 && h < 0xdc) n += 2; } if (n) { this._p = u.slice(u.length - n); u = u.subarray(0, u.length - n); } }
    let r = N.decode(copyBuf(u), l === 'utf-8' ? 'utf-8+' : l, this._fatal);
    if (r === null) { this._p = null; this._on = false; throw new TypeError('The encoded data was not valid.'); }
    // Only the very start can have a mark.
    if (r) { if (!this._on && !this._ignoreBOM && r.charCodeAt(0) === 0xfeff) r = r.slice(1); this._on = true; } if (!more) this._on = false; return r;
  }
}
const btoa = s => { s = String(s); const u = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c > 255) throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError'); u[i] = c; } return N.b64(u.buffer); };
const atob = s => { s = String(s).replace(/[\t\n\f\r ]/g, ''); if (s.length % 4 === 0) s = s.replace(/={1,2}$/, ''); if (/[^A-Za-z0-9+/]/.test(s) || s.length % 4 === 1) throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError'); const u = new Uint8Array(N.unb64(s)); let o = ''; for (let i = 0; i < u.length; i += 8192) o += String.fromCharCode.apply(null, u.subarray(i, i + 8192)); return o; };

// ---------------------------------------------------------------- URL
// Text for an address: half a character is none.
const usv = v => String(v).toWellFormed();
// What Web IDL gives a class that is a list of pairs. An iterator looks at each step into the list as it is then.
const pairsOf = (C, list) => {
  const next = { next() {
    const s = this?._pi; if (s === undefined) throw new TypeError('Illegal invocation');
    const e = list(s.on)[s.i]; if (e === undefined) return { value: undefined, done: true };
    s.i++; return { value: s.what === 2 ? [e[0], e[1]] : e[s.what], done: false };
  } }.next;
  const P = Object.create(Iterator.prototype); Object.defineProperty(P, 'next', { value: next, writable: true, enumerable: true, configurable: true }); Object.defineProperty(P, Symbol.toStringTag, { value: C.name + ' Iterator', configurable: true });
  const start = (on, what) => { const it = Object.create(P); hide(it, '_pi', { on, what, i: 0 }); return it; };
  def(C.prototype, { entries() { return start(this, 2); }, keys() { return start(this, 0); }, values() { return start(this, 1); } });
  hide(C.prototype, Symbol.iterator, C.prototype.entries);
};
class URLSearchParams {
  constructor(i) {
    hide(this, '_l', []); hide(this, '_u', null);
    if (i == null) return;
    if (typeof i === 'object' && typeof i[Symbol.iterator] === 'function') for (const e of i) { const [k, v, ...x] = e; if (x.length || e.length < 2) throw new TypeError("Failed to construct 'URLSearchParams': Sequence initializer must only contain pair elements"); this._l.push([usv(k), usv(v)]); }
    else if (typeof i === 'object' || typeof i === 'function') { const m = new Map(); for (const k of Object.keys(i)) m.set(usv(k), usv(i[k])); this._l.push(...m); }
    else this._p(usv(i));
  }
  _p(s) { this._l.length = 0; for (const p of s.replace(/^\?/, '').split('&')) if (p) { const e = p.indexOf('='); const d = x => N.unpct(x.replace(/\+/g, ' ')); this._l.push(e < 0 ? [d(p), ''] : [d(p.slice(0, e)), d(p.slice(e + 1))]); } }
  _c() { if (this._u) this._u._sq(this.toString()); }
  append(k, v) { this._l.push([usv(k), usv(v)]); this._c(); } delete(k, v) { k = usv(k); const f = this._l.filter(e => e[0] !== k || (v !== undefined && e[1] !== String(v))); this._l.length = 0; this._l.push(...f); this._c(); }
  get(k) { const e = this._l.find(e => e[0] === String(k)); return e ? e[1] : null; } getAll(k) { return this._l.filter(e => e[0] === String(k)).map(e => e[1]); } has(k, v) { return this._l.some(e => e[0] === String(k) && (v === undefined || e[1] === String(v))); }
  set(k, v) { k = usv(k); v = usv(v); const i = this._l.findIndex(e => e[0] === k); if (i < 0) this._l.push([k, v]); else { this._l[i][1] = v; for (let j = this._l.length - 1; j > i; j--) if (this._l[j][0] === k) this._l.splice(j, 1); } this._c(); }
  sort() { this._l.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this._c(); } get size() { return this._l.length; }
  forEach(f, t) { for (const [k, v] of this._l) f.call(t, v, k, this); }
  toString() { const e = s => encodeURIComponent(s.toWellFormed()).replace(/%20/g, '+').replace(/[!'()~]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase()); return this._l.map(([k, v]) => e(k) + '=' + e(v)).join('&'); }
}
pairsOf(URLSearchParams, o => o._l);
class URL {
  constructor(u, b) { const p = N.url(usv(u), b === undefined ? '' : usv(b)); if (!p) throw new TypeError(`Failed to construct 'URL': Invalid URL`); hide(this, '_p', p); }
  // Parts: href, protocol, username, password, hostname, port, pathname, search, hash, origin.
  _set(i, v) { const p = N.urlSet(this._p[0], i, usv(v)); if (p) { hide(this, '_p', p); if (this._sp && i !== 8) this._sp._p(p[7]); } }
  _sq(q) { const p = N.urlSet(this._p[0], 7, q); if (p) hide(this, '_p', p); }
  get href() { return this._p[0]; } set href(v) { const p = N.url(usv(v), ''); if (!p) throw new TypeError('Invalid URL'); hide(this, '_p', p); if (this._sp) this._sp._p(p[7]); }
  get host() { return this._p[4] + (this._p[5] ? ':' + this._p[5] : ''); } set host(v) { this._set(10, v); }
  get origin() { return this._p[9]; }
  get searchParams() { if (!this._sp) { hide(this, '_sp', new URLSearchParams(this._p[7])); hide(this._sp, '_u', this); } return this._sp; }
  toString() { return this._p[0]; } toJSON() { return this._p[0]; }
  static canParse(u, b) { return !!N.url(usv(u), b === undefined ? '' : usv(b)); } static parse(u, b) { try { return new URL(u, b); } catch { return null; } }
  static createObjectURL(b) { b = nearBlob(b); const u = 'blob:' + N.origin() + '/' + uuid(); if (b instanceof MediaSource) { msUrls.set(u, b); return u; } N.blobPut(u, blobWire(b), b.type); return u; } static revokeObjectURL(u) { u = String(u); msUrls.delete(u); if ([...document.getElementsByTagName('iframe')].some(f => f.src === u)) setTimeout(() => N.blobDel(u), 2000); else N.blobDel(u); }
}
['protocol', 'username', 'password', 'hostname', 'port', 'pathname', 'search', 'hash'].forEach((k, i) => prop(URL.prototype, k, function () { return this._p[i + 1]; }, function (v) { this._set(i + 1, v); }));

// ---------------------------------------------------------------- blobs, forms, fetch
__FILES__
class FormData {
  constructor(f, sub) {
    hide(this, '_l', []);
    if (!f) return;
    for (const e of sub && sub.type === 'image' ? [...f.elements, sub] : f.elements) {
      const n = e.getAttribute('name'), t = e.type;
      if (t === 'image') { const p = n ? n + '.' : '', [x, y] = sub._xy || [0, 0]; this.append(p + 'x', x); this.append(p + 'y', y); continue; }
      if (!n || N.off(e[I]) || /^(button|reset)$/.test(t) || (t === 'submit' && e !== sub) || ((t === 'checkbox' || t === 'radio') && !e.checked)) continue;
      if (e.localName === 'select') { for (const o of e.options) if (o.selected && !N.off(o[I])) this.append(n, o.value); } else if (t === 'file') { for (const x of e.files.length ? e.files : [new File([], '', { type: 'application/octet-stream' })]) this.append(n, x); } else if (t === 'hidden' && /^_charset_$/i.test(n)) this.append(n, 'UTF-8'); else if (/^(input|textarea|button)$/.test(e.localName)) this.append(n, e.value);
    }
    for (const c of customIn(f[I])) { const e = wrap(c); if (e._ei && e._ei.willValidate && e._ei.form === f) e._ei._put(this); }
    deliver(f, new FormDataEvent('formdata', { bubbles: true, formData: this }));
  }
  append(k, v, n) { v = nearBlob(v); if (arguments.length < 2 || n !== undefined && !(v instanceof Blob)) throw new TypeError("Failed to execute 'append' on 'FormData': parameter 2 is not of type 'Blob'."); this._l.push([String(k), v instanceof Blob ? (v instanceof File && n === undefined ? v : new File([v], n || 'blob', { type: v.type })) : String(v)]); }
  set(k, v, n) { const i = this._l.findIndex(e => e[0] === String(k)); this.delete(k); this.append(k, v, n); if (i >= 0) this._l.splice(i, 0, this._l.pop()); } delete(k) { const f = this._l.filter(e => e[0] !== String(k)); this._l.length = 0; this._l.push(...f); }
  get(k) { const e = this._l.find(e => e[0] === String(k)); return e ? e[1] : null; } getAll(k) { return this._l.filter(e => e[0] === String(k)).map(e => e[1]); } has(k) { return this._l.some(e => e[0] === String(k)); } forEach(f, t) { for (const [k, v] of this._l) f.call(t, v, k, this); }
}
pairsOf(FormData, o => o._l);
function multipart(fd) {
  const b = '----GravitonForm' + Math.random().toString(36).slice(2), p = [];
  for (const [k, v] of fd) { const q = s => String(s).replace(/"/g, '%22').replace(/\r\n?|\n/g, '%0D%0A'); p.push(`--${b}\r\nContent-Disposition: form-data; name="${q(k)}"`); if (typeof v === 'string') p.push(`\r\n\r\n${v.replace(/\r\n?|\n/g, '\r\n')}\r\n`); else p.push(`; filename="${q(v.name)}"\r\nContent-Type: ${v.type || 'application/octet-stream'}\r\n\r\n`, v, '\r\n'); }
  p.push(`--${b}--\r\n`);
  return ['multipart/form-data; boundary=' + b, new Blob(p)];
}
// A method as it is sent. `bad` makes what is thrown for one that scripts cannot use.
const methodOf = (m, bad) => { m = String(m); if (!/^[!#$%&'*+\-.^_`|~0-9a-z]+$/i.test(m)) throw bad(`'${m}' is not a valid HTTP method.`, 'SyntaxError'); if (/^(connect|trace|track)$/i.test(m)) throw bad(`'${m}' HTTP method is unsupported.`, 'SecurityError'); return /^(delete|get|head|options|post|put)$/i.test(m) ? m.toUpperCase() : m; };
class Headers {
  constructor(i) {
    hide(this, '_m', new Map(i instanceof Headers ? i._m : undefined)); if (i === undefined || i instanceof Headers) return; if (typeof i !== 'object' || i === null) throw new TypeError("Failed to construct 'Headers': The provided value is not of type '(record<ByteString, ByteString> or sequence<sequence<ByteString>>)'.");
    for (const e of (typeof i[Symbol.iterator] === 'function' ? i : Object.entries(i))) { const [k, v, ...x] = e; if (x.length || e.length < 2) throw new TypeError("Failed to construct 'Headers': Invalid value"); this.append(k, v); }
  }
  _k(k) { k = String(k).toLowerCase(); if (!/^[!#$%&'*+\-.^_`|~0-9a-z]+$/.test(k)) throw new TypeError(`Invalid name: ${k}`); return k; } _w(v) { v = String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, ''); if (/[\0\n\r\u0100-\uffff]/.test(v)) throw new TypeError('Invalid value'); return v; }
  append(k, v) { k = this._k(k); v = this._w(v); this._m.set(k, this._m.has(k) ? this._m.get(k) + ', ' + v : v); } set(k, v) { this._m.set(this._k(k), this._w(v)); } get(k) { const v = this._m.get(this._k(k)); return v === undefined ? null : v; } has(k) { return this._m.has(this._k(k)); } delete(k) { this._m.delete(this._k(k)); } getSetCookie() { return []; }
  forEach(f, t) { for (const [k, v] of this) f.call(t, v, k, this); }
}
pairsOf(Headers, o => [...o._m].sort((a, b) => a[0] < b[0] ? -1 : 1));
// Streams. What a stream consists of is in its `_str`: chunks with their sizes in `q`, reads that wait in `w`.
// `end`: nothing will be added any more, `done`: and everything has been read.
const pledge = () => { const d = {}; d.p = new Promise((ok, no) => { d.ok = ok; d.no = no; }); d.p.catch(() => { }); return d; };
const attempt = f => { try { return Promise.resolve(f()); } catch (e) { return Promise.reject(e); } };
const queueing = (o, n) => { const h = o && o.highWaterMark !== undefined ? +o.highWaterMark : n; if (!(h >= 0)) throw new RangeError('Invalid highWaterMark'); return { hwm: h, sz: (o && o.size) || (() => 1) }; };
class ReadableStreamDefaultController {
  get desiredSize() { const s = this._s._str; return s.err ? null : s.done ? 0 : s.hwm - s.size; }
  enqueue(v) {
    const t = this._s, s = t._str; if (s.end || s.err) throw new TypeError('Nothing can be added to a stream that is closed'); const w = s.w.shift(); if (w) w.ok({ value: v, done: false });
    else { let n = 0; try { n = +(0, s.sz)(v); } catch (e) { t._fail(e); throw e; } s.q.push([v, n]); s.size += n; } t._pull();
  }
  close() { const s = this._s._str; if (s.end || s.err) throw new TypeError('The stream is closed already'); s.end = true; if (!s.q.length) this._s._fin(); } error(e) { this._s._fail(e); }
}
const readerOf = (r, s) => { if (s.locked) throw new TypeError('ReadableStream is locked'); hide(r, '_s', s); hide(r, '_d', pledge()); s._str.lock = r; if (s._str.err) r._d.no(s._str.err.e); else if (s._str.done) r._d.ok(); };
// What the two kinds of readers have in common.
const readers = {
  get closed() { return this._d.p; }, cancel(r = undefined) { return this._s ? this._s._cancel(r) : Promise.reject(new TypeError('The reader has been released')); },
  releaseLock() { const t = this._s; if (!t) return; const e = new TypeError('The reader has been released'); this._s = null; t._str.lock = null; this._d.no(e); this._d = pledge(); this._d.no(e); for (const w of t._str.w.splice(0)) w.no(e); },
};
class ReadableStreamDefaultReader { constructor(s) { readerOf(this, s); } read() { return this._s ? this._s._read() : Promise.reject(new TypeError('The reader has been released')); } }
class ReadableStreamBYOBReader {
  constructor(s) { readerOf(this, s); }
  async read(v) {
    const t = this._s; if (!t) throw new TypeError('The reader has been released'); const { value, done } = await t._read(), u = bytes(v), n = done ? 0 : Math.min(value.length, u.length); if (n) u.set(value.subarray(0, n)); if (n && n < value.length) { t._str.q.unshift([value.subarray(n), value.length - n]); t._str.size += value.length - n; }
    return { value: v instanceof DataView ? new DataView(v.buffer, v.byteOffset, n) : new v.constructor(v.buffer, v.byteOffset, n / v.BYTES_PER_ELEMENT), done };
  }
}
def(ReadableStreamDefaultReader.prototype, readers); def(ReadableStreamBYOBReader.prototype, readers);
class ReadableStream {
  constructor(src, o) {
    src = src || {}; const raw = src.type === 'bytes', s = { q: [], w: [], size: 0, end: false, done: false, err: null, lock: null, used: false, busy: true, again: false, src, raw, ...queueing(o, raw ? 0 : 1) }; if (raw) s.sz = v => v.byteLength;
    hide(this, '_str', s); const c = s.c = Object.create(ReadableStreamDefaultController.prototype); hide(c, '_s', this);
    const r = src.start && src.start(c); Promise.resolve(r).then(() => { s.busy = false; this._pull(); }, e => this._fail(e));
  }
  // Asks for more if somebody waits for it or there is room.
  _pull() {
    const s = this._str; if (s.end || s.err || !(s.w.length || s.hwm > s.size) || !s.src.pull) return; if (s.busy) { s.again = true; return; }
    s.busy = true; s.again = false; attempt(() => s.src.pull(s.c)).then(() => { s.busy = false; if (s.again) this._pull(); }, e => this._fail(e));
  }
  _fin() { const s = this._str; s.end = s.done = true; for (const w of s.w.splice(0)) w.ok({ value: undefined, done: true }); if (s.lock) s.lock._d.ok(); }
  _fail(e) { const s = this._str; if (s.done || s.err) return; s.err = { e }; s.q = []; s.size = 0; for (const w of s.w.splice(0)) w.no(e); if (s.lock) s.lock._d.no(e); }
  _read() {
    const s = this._str; s.used = true;
    if (s.q.length) { const [v, n] = s.q.shift(); s.size -= n; if (s.end && !s.q.length) this._fin(); else this._pull(); return Promise.resolve({ value: v, done: false }); }
    if (s.err) return Promise.reject(s.err.e); if (s.done) return Promise.resolve({ value: undefined, done: true }); const p = new Promise((ok, no) => s.w.push({ ok, no })); this._pull(); return p;
  }
  _cancel(r) { const s = this._str; s.used = true; if (s.err) return Promise.reject(s.err.e); if (s.done) return Promise.resolve(); s.q = []; s.size = 0; this._fin(); return attempt(() => s.src.cancel && s.src.cancel(r)).then(() => { }); }
  get locked() { return !!this._str.lock; } cancel(r = undefined) { return this.locked ? Promise.reject(new TypeError('ReadableStream is locked')) : this._cancel(r); }
  getReader(o) { if (!o || o.mode === undefined) return new ReadableStreamDefaultReader(this); if (o.mode !== 'byob' || !this._str.raw) throw new TypeError('This stream has no such reader'); return new ReadableStreamBYOBReader(this); }
  tee() {
    const r = this.getReader(), c = [], gone = [], why = [], all = pledge(); let now = null;
    const pull = () => now ||= r.read().then(({ value, done }) => { now = null; c.forEach((c, i) => { if (!gone[i]) done ? c.close() : c.enqueue(value); }); if (done) all.ok(); }, e => { c.forEach(c => c.error(e)); all.ok(); });
    return [0, 1].map(i => new ReadableStream({ start(x) { c.push(x); }, pull, cancel(e) { gone[i] = true; why[i] = e; if (gone[0] && gone[1]) all.ok(r.cancel(why)); return all.p; } }));
  }
  pipeThrough(t, o) { if (this.locked || t.writable.locked) throw new TypeError('The stream is locked'); this.pipeTo(t.writable, o).catch(() => { }); return t.readable; }
  pipeTo(d, o) {
    o = o || {}; if (!(d instanceof WritableStream) || this.locked || d.locked) return Promise.reject(new TypeError('The stream is locked or no stream'));
    const r = this.getReader(), w = d.getWriter(), sig = o.signal; let over = false, last = null;
    return new Promise((ok, no) => {
      const end = async (act, bad) => { if (over) return; over = true; if (sig) sig.removeEventListener('abort', stop); try { await last; } catch { } try { await act(); } catch (e) { bad = bad || { e }; } w.releaseLock(); r.releaseLock(); if (bad) no(bad.e); else ok(); };
      const stop = () => end(() => Promise.all([o.preventAbort || w.abort(sig.reason), o.preventCancel || r.cancel(sig.reason)]), { e: sig.reason });
      if (sig && sig.aborted) return stop(); if (sig) sig.addEventListener('abort', stop);
      r.closed.catch(e => end(() => o.preventAbort || w.abort(e), { e }));
      w.closed.then(() => { const e = new TypeError('The destination is closed'); end(() => o.preventCancel || r.cancel(e), { e }); }, e => end(() => o.preventCancel || r.cancel(e), { e }));
      (async () => { for (;;) { await w.ready; if (over) return; const { value, done } = await r.read(); if (over) return; if (done) return end(() => o.preventClose || w.close()); last = w.write(value); last.catch(() => { }); } })().catch(() => { });
    });
  }
  values(o) {
    const r = this.getReader(), keep = o && o.preventCancel;
    return { next: () => r.read().then(x => { if (x.done) r.releaseLock(); return x; }, e => { r.releaseLock(); throw e; }), async return(value) { const p = keep || r.cancel(value); r.releaseLock(); await p; return { value, done: true }; }, [Symbol.asyncIterator]() { return this; } };
  }
  static from(l) { const f = l[Symbol.asyncIterator] || l[Symbol.iterator], i = f.call(l); return new ReadableStream({ async pull(c) { const { value, done } = await i.next(); if (done) c.close(); else c.enqueue(await value); }, async cancel(r) { if (i.return) await i.return(r); } }, { highWaterMark: 0 }); }
}
class WritableStreamDefaultController { get signal() { return this._s._str.stop.signal; } error(e) { this._s._fail(e); } }
class WritableStreamDefaultWriter {
  constructor(s) { if (s.locked) throw new TypeError('WritableStream is locked'); hide(this, '_s', s); hide(this, '_no', null); s._str.lock = this; }
  _w(f) { return this._no || f(this._s); } get closed() { return this._w(s => s._str.closed.p); } get ready() { return this._w(s => s._str.ready.p); } get desiredSize() { if (this._no) throw new TypeError('The writer has been released'); const s = this._s._str; return s.err ? null : s.shut ? 0 : s.hwm - s.size; }
  write(v = undefined) { return this._w(s => s._write(v)); } close() { return this._w(s => s._str.err ? Promise.reject(new TypeError('The stream is closed or errored')) : s._close()); } abort(r = undefined) { return this._w(s => s._abort(r)); }
  releaseLock() { if (this._no) return; this._s._str.lock = null; this._no = Promise.reject(new TypeError('The writer has been released')); this._no.catch(() => { }); }
}
class WritableStream {
  constructor(sink, o) {
    sink = sink || {}; const s = { q: [], size: 0, err: null, shut: null, over: false, lock: null, busy: null, closed: pledge(), ready: pledge(), stop: new AbortController(), sink, ...queueing(o, 1) };
    hide(this, '_str', s); const c = s.c = Object.create(WritableStreamDefaultController.prototype); hide(c, '_s', this); if (s.hwm > 0) s.ready.ok(); else s.full = true;
    const r = sink.start && sink.start(c); s.busy = Promise.resolve(r).then(() => { s.busy = null; this._next(); }, e => { s.busy = null; this._fail(e); });
  }
  get locked() { return !!this._str.lock; } getWriter() { return new WritableStreamDefaultWriter(this); }
  close() { return this.locked ? Promise.reject(new TypeError('WritableStream is locked')) : this._str.err ? Promise.reject(new TypeError('The stream is closed or errored')) : this._close(); } abort(r = undefined) { return this.locked ? Promise.reject(new TypeError('WritableStream is locked')) : this._abort(r); }
  _room() { const s = this._str, full = !s.shut && s.size >= s.hwm; if (full && !s.full) s.ready = pledge(); else if (!full && s.full) s.ready.ok(); s.full = full; }
  _write(v) {
    const s = this._str; if (s.err) return Promise.reject(s.err.e); if (s.shut) return Promise.reject(new TypeError('The stream is closed or closing')); let n; try { n = +(0, s.sz)(v); } catch (e) { this._fail(e); return Promise.reject(e); }
    return new Promise((ok, no) => { s.q.push({ v, n, ok, no }); s.size += n; this._room(); this._next(); });
  }
  _close() { const s = this._str; if (s.shut) return Promise.reject(new TypeError('The stream is closed or closing')); if (s.err) return Promise.reject(s.err.e); s.shut = pledge(); this._room(); this._next(); return s.shut.p; }
  // One thing after the other: the sink gets a chunk when it is done with the one before.
  _next() {
    const s = this._str, i = s.q[0]; if (s.busy || s.err || s.over || !i && !s.shut) return; const end = f => { s.busy = null; f(); };
    if (i) i.on = true, s.busy = attempt(() => s.sink.write && s.sink.write(i.v, s.c)).then(() => end(() => { i.ok(); if (s.err) return; s.q.shift(); s.size -= i.n; this._room(); this._next(); }), e => end(() => { i.no(e); this._fail(e); }));
    else s.busy = attempt(() => s.sink.close && s.sink.close()).then(() => end(() => { s.over = true; s.shut.ok(); s.closed.ok(); }), e => end(() => { s.shut.no(e); this._fail(e); }));
  }
  _fail(e) { const s = this._str; if (s.err || s.over) return; s.err = { e }; const l = s.q; s.q = []; for (const i of l) if (!i.on) i.no(e); if (s.shut) s.shut.no(e); s.closed.no(e); if (!s.full) s.ready = pledge(); s.ready.no(e); }
  _abort(r) { const s = this._str; if (s.err || s.over) return Promise.resolve(); s.stop.abort(r); this._fail(r); const f = () => s.sink.abort && s.sink.abort(r); return (s.busy ? s.busy.then(f) : attempt(f)).then(() => { }); }
}
class TransformStreamDefaultController { get desiredSize() { return this._r.desiredSize; } enqueue(v) { this._r.enqueue(v); } error(e) { this._r.error(e); this._w._fail(e); this._go(); } terminate() { if (!this._r._s._str.end) this._r.close(); this._w._fail(new TypeError('The stream has been ended')); this._go(); } }
class TransformStream {
  constructor(t, wo, ro) {
    t = t || {}; const c = Object.create(TransformStreamDefaultController.prototype); let wake = pledge(), w = null; hide(c, '_go', () => { wake.ok(); wake = pledge(); });
    this.readable = new ReadableStream({ start(x) { hide(c, '_r', x); }, pull() { c._go(); }, cancel(r) { w._fail(r); c._go(); if (t.cancel) return t.cancel(r); } }, ro || { highWaterMark: 0 });
    const s = this.readable._str, begun = pledge(), fail = e => { c._r.error(e); throw e; };
    // A chunk waits until somebody wants what becomes of it.
    this.writable = w = new WritableStream({ start: () => begun.p, async write(v) { while (!s.w.length && s.hwm <= s.size && !s.end && !s.err) await wake.p; if (w._str.err) return; try { await (t.transform ? t.transform(v, c) : c.enqueue(v)); } catch (e) { fail(e); } }, async close() { try { if (t.flush) await t.flush(c); } catch (e) { fail(e); } if (s.err) throw s.err.e; if (!s.end) c._r.close(); }, abort(r) { c._r.error(r); if (t.cancel) return t.cancel(r); } }, wo);
    hide(c, '_w', w); const r = t.start && t.start(c); Promise.resolve(r).then(begun.ok, e => { c._r.error(e); begun.no(e); });
  }
}
hide(ReadableStream.prototype, Symbol.asyncIterator, ReadableStream.prototype.values);
class CountQueuingStrategy { constructor(o) { this._highWaterMark = +o.highWaterMark; } get size() { return sizes[0]; } }
class ByteLengthQueuingStrategy { constructor(o) { this._highWaterMark = +o.highWaterMark; } get size() { return sizes[1]; } }
const sizes = [{ size() { return 1; } }.size, { size(c) { return c.byteLength; } }.size];
const bothEnds = (o, t) => { o.readable = t.readable; o.writable = t.writable; };
// Half a character at the end of a chunk waits for the other half.
class TextEncoderStream { constructor() { let half = ''; bothEnds(this, new TransformStream({ transform(v, c) { v = half + v; half = ''; if (/[\ud800-\udbff]$/.test(v)) { half = v.slice(-1); v = v.slice(0, -1); } if (v) c.enqueue(enc(v)); }, flush(c) { if (half) c.enqueue(enc(half)); } })); } get encoding() { return 'utf-8'; } }
class TextDecoderStream {
  constructor(l, o) { const d = new TextDecoder(l, o); hide(this, '_t', d); bothEnds(this, new TransformStream({ transform(v, c) { const s = d.decode(v, { stream: true }); if (s) c.enqueue(s); }, flush(c) { const s = d.decode(); if (s) c.enqueue(s); } })); }
  get encoding() { return this._t.encoding; } get fatal() { return this._t.fatal; } get ignoreBOM() { return this._t.ignoreBOM; }
}
const streamOf = u => u instanceof Blob ? u.stream() : new ReadableStream({ type: 'bytes', start(c) { if (u.length) c.enqueue(u.slice()); c.close(); } });
__OPFS__
__NOTICE__
__SPEECH__
__RTC__
__STREAM__
__PASSKEY__
// Both work on the whole when all of it is there.
const zipped = (n, f, pack) => {
  if (!/^(gzip|deflate|deflate-raw)$/.test(f = String(f))) throw new TypeError(`Failed to construct '${n}': Unsupported compression format: '${f}'`);
  const l = [];
  return new TransformStream({ transform(v) { if (!(v instanceof ArrayBuffer) && !ArrayBuffer.isView(v)) throw new TypeError('The chunk is not a buffer.'); l.push(copyBuf(v)); }, flush(c) { const r = N.zip(f, pack, copyBuf(new Blob(l)._b)); if (!r) { const e = new TypeError('The compressed data was not valid.'); c.error(e); throw e; } if (r.byteLength) c.enqueue(new Uint8Array(r)); } });
};
class CompressionStream { constructor(f) { bothEnds(this, zipped('CompressionStream', f, true)); } } class DecompressionStream { constructor(f) { bothEnds(this, zipped('DecompressionStream', f, false)); } }
// The bytes of a buffer that another window has, and a body for what is only there later. `b`: a promise for such a buffer.
const nearBytes = v => { const f = foreign(v); if (!f) return new Uint8Array(v); const n = v.byteLength, u = new Uint8Array(n), C = windowOf(f.win).Uint8Array, STEP = 131072; for (let i = 0; i < n; i += STEP) u.set(new C(v, i, Math.min(STEP, n - i)), i); return u; };
// A Blob or File of another window as one of this.
const tagTo = Object.prototype.toString, nearBlob = v => { const f = foreign(v); if (!f || !/^\[object (Blob|File)]$/.test(brApply(tagTo, v, []))) return v; const r = brAsk(f.win, { op: 'blob', i: f.inst, t: f.t }); return r && r.ok ? build[r.v[0]](...r.v.slice(1)) : v; };
const lateBody = b => new ReadableStream({ async pull(c) { const u = nearBytes(await b); b = null; if (u.length) c.enqueue(u); c.close(); } }, { highWaterMark: 0 });
function bodyOf(b, h) {
  if (b == null) return null;
  const ct = t => { if (h && !h.has('content-type')) h.set('content-type', t); };
  if (typeof b === 'string') { ct('text/plain;charset=UTF-8'); return enc(b); }
  if (b instanceof URLSearchParams) { ct('application/x-www-form-urlencoded;charset=UTF-8'); return enc(b.toString()); }
  if (b instanceof FormData) { const [t, u] = multipart(b); ct(t); return u._b || u; }
  if (b instanceof Blob) { if (b.type) ct(b.type); return b._b || b; }
  if (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) return bytes(b);
  if (b instanceof ReadableStream) return b;
  // Whatever it is, its own window knows how to send it.
  const f = foreign(b); if (f && b[Symbol.toStringTag]) { const r = new (windowOf(f.win).Response)(b), t = r.headers.get('content-type'); if (t) ct(t); return lateBody(r.arrayBuffer()); }
  ct('text/plain;charset=UTF-8'); return enc(String(b));
}
const headsOf = l => { const h = new Headers(); for (let i = 0; i < l.length; i += 2) h._m.set(l[i], h._m.has(l[i]) ? h._m.get(l[i]) + ', ' + l[i + 1] : l[i + 1]); return h; };
const shut = b => b.bodyUsed || b._bd instanceof ReadableStream && b._bd.locked;
const bodyMixin = {
  async _take() {
    const b = this._bd; if (shut(this)) throw new TypeError('body stream already read'); if (b == null) return new Uint8Array(0); hide(this, '_used', true); if (b instanceof Blob) return blobAll(b); if (!(b instanceof ReadableStream)) return b;
    const p = []; for await (const c of b) { if (!(c instanceof Uint8Array)) throw new TypeError('The stream of a body consists of Uint8Arrays'); p.push(c); } return p.length === 1 ? p[0] : new Blob(p)._b;
  },
  get bodyUsed() { return !!this._used || this._bd instanceof ReadableStream && this._bd._str.used; }, get body() {
    const b = this._bd; if (b == null || b instanceof ReadableStream) return b ?? null;
    // What has been read keeps whoever read it.
    const s = this._bd = streamOf(this._used ? new Uint8Array(0) : b); if (this._used) s.getReader(); return s;
  },
  // A second body for a copy.
  _twin() { if (shut(this)) throw new TypeError('body is already used'); if (!(this._bd instanceof ReadableStream)) return this._bd; const [a, b] = this._bd.tee(); this._bd = a; return b; },
  async text() { return N.decode(copyBuf(await this._take()), 'utf-8', false); }, async json() { return JSON.parse(N.decode(copyBuf(await this._take()), 'utf-8', false)); }, async arrayBuffer() { return copyBuf(await this._take()); }, async bytes() { return (await this._take()).slice(); }, async blob() { const b = this._bd, type = this.headers.get('content-type') || ''; if (b instanceof Blob && !shut(this)) { hide(this, '_used', true); return new Blob([b], { type }); } return new Blob([await this._take()], { type }); },
  async formData() {
    const t = this.headers.get('content-type') || '', u = await this._take(), f = new FormData(), text = u => N.decode(copyBuf(u), 'utf-8', false), bad = () => new TypeError('Failed to fetch'), m = /^multipart\/form-data\s*;.*?boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(t);
    if (/^application\/x-www-form-urlencoded/i.test(t)) { for (const [k, v] of new URLSearchParams(text(u))) f.append(k, v); return f; } if (!m) throw bad();
    // One character for each byte, so that places in one are places in the other.
    const s = N.decode(copyBuf(u), 'windows-1252', false), cut = '--' + (m[1] || m[2]), plain = s => s.replace(/%(22|0D|0A)/gi, x => unescape(x)); let i = s.indexOf(cut); if (i < 0) throw bad();
    while (!s.startsWith('--', i += cut.length)) {
      const h = s.indexOf('\r\n\r\n', i), e = s.indexOf('\r\n' + cut, h + 2); if (h < 0 || e < 0) throw bad(); const head = text(u.subarray(i, h)), n = /;\s*name="([^"]*)"/i.exec(head), file = /;\s*filename="([^"]*)"/i.exec(head), type = /^content-type:\s*(.*)$/im.exec(head), b = u.subarray(Math.min(h + 4, e), e); if (!n) throw bad();
      f.append(plain(n[1]), file ? new File([b], plain(file[1]), { type: type ? type[1].trim() : 'application/octet-stream' }) : text(b)); i = e + 2;
    }
    return f;
  },
};
const reqDefaults = { mode: 'cors', credentials: 'same-origin', cache: 'default', redirect: 'follow', referrer: 'about:client', integrity: '', keepalive: false, referrerPolicy: '', destination: '', priority: 'auto' };
const reqKinds = { mode: ['Mode', ['same-origin', 'no-cors', 'cors']], credentials: ['Credentials', ['omit', 'same-origin', 'include']], cache: ['Cache', ['default', 'no-store', 'reload', 'no-cache', 'force-cache', 'only-if-cached']], redirect: ['Redirect', ['follow', 'error', 'manual']], priority: ['Priority', ['high', 'low', 'auto']], referrerPolicy: ['', ['', 'no-referrer', 'no-referrer-when-downgrade', 'origin', 'origin-when-cross-origin', 'unsafe-url', 'same-origin', 'strict-origin', 'strict-origin-when-cross-origin']] };
const reqKind = (k, v) => { const [n, l] = reqKinds[k]; if (!l.includes(v)) throw new TypeError(`Failed to construct 'Request': Failed to read the '${k}' property from 'RequestInit': The provided value '${v}' is not a valid enum value of type ${n ? 'Request' + n : 'ReferrerPolicy'}.`); return v; };
// What is sent is kept in `_r`: properties that a page puts on the object do not change the request.
// Whether something is of this class in another window, and a request of one as this window has them.
const ofFar = (v, c) => { const f = foreign(v); return f !== undefined && v[Symbol.toStringTag] === c ? f : undefined; };
const nearRequest = i => {
  const o = { method: i.method, headers: new Headers() }; i.headers.forEach((v, k) => { o.headers.append(k, v); }); for (const k of ['credentials', 'cache', 'redirect', 'integrity', 'keepalive', 'referrerPolicy']) o[k] = i[k];
  const m = i.mode; o.mode = m === 'navigate' ? 'same-origin' : m; const s = i.signal, a = new AbortController(), stop = () => { a.abort(s.reason); }; if (s.aborted) stop(); else s.addEventListener('abort', stop); o.signal = a.signal;
  if (i.bodyUsed) throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used.");
  if (i.body !== null) { o.body = lateBody(i.arrayBuffer()); o.duplex = 'half'; }
  return new Request(i.url, o);
};
class Request {
  constructor(i, o) {
    if (ofFar(i, 'Request')) i = nearRequest(i); o = o || {}; const r = i instanceof Request ? i._r : null, s = {};
    s.url = r ? r.url : new URL(String(i), document.baseURI).href;
    if (r && i.bodyUsed && o.body == null) throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used."); if (!r && /^https?:/.test(s.url) && /^[a-z]+:\/\/[^/?#]*@/.test(s.url)) throw new TypeError(`Request cannot be constructed from a URL that includes credentials: ${s.url}`);
    s.method = methodOf(o.method === undefined ? r ? r.method : 'GET' : o.method, m => new TypeError(m));
    s.headers = new Headers(o.headers || (r ? r.headers : undefined));
    for (const k in reqDefaults) s[k] = o[k] !== undefined ? o[k] : r ? r[k] : reqDefaults[k];
    if (o.mode === 'navigate') throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a RequestInit whose mode member is set as 'navigate'."); if (r && r.mode === 'navigate' && Object.keys(o).length) { if (o.mode === undefined) s.mode = 'same-origin'; s.referrer = o.referrer === undefined ? 'about:client' : s.referrer; }
    for (const k in reqKinds) s[k] = o[k] === undefined ? s[k] : reqKind(k, String(s[k]));
    if (s.mode === 'no-cors' && !/^(GET|HEAD|POST)$/.test(s.method)) throw new TypeError(`'${s.method}' is unsupported in no-cors mode.`);
    s.signal = o.signal || (r && r.signal) || new AbortSignal();
    if ((s.method === 'GET' || s.method === 'HEAD') && o.body != null) throw new TypeError("Request with GET/HEAD method cannot have body.");
    hide(this, '_r', s); hide(this, '_bd', o.body != null ? bodyOf(o.body, s.headers) : r ? i._bd : null); if (r && o.body == null && i._bd != null) { hide(i, '_used', true); if (i._bd instanceof ReadableStream) i._bd = new Uint8Array(0); }
  }
  clone() { const b = this._twin(), was = this._bd; this._bd = null; const r = new Request(this); this._bd = was; r._bd = b; return r; }
}
for (const k of ['url', 'method', 'headers', 'signal', ...Object.keys(reqDefaults).filter(k => k !== 'priority')]) Object.defineProperty(Request.prototype, k, { get() { return this._r[k]; }, enumerable: true, configurable: true });
def(Request.prototype, bodyMixin);
class Response {
  constructor(b, o) {
    o = o || {}; const st = o.status === undefined ? 200 : o.status & 65535; if (st < 200 || st > 599) throw new RangeError(`Failed to construct 'Response': The status provided (${st}) is outside the range [200, 599].`); if (b != null && [204, 205, 304].includes(st)) throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
    this._status = st; this._statusText = o.statusText === undefined ? '' : String(o.statusText); this._headers = new Headers(o.headers || undefined); this._url = ''; this._redirected = false; this._type = 'default'; hide(this, '_bd', bodyOf(b, this._headers));
  }
  get ok() { return this._status >= 200 && this._status < 300; }
  clone() { const b = this._twin(), r = made(this._status, this._statusText, this._headers); r._bd = b; r._url = this._url; r._redirected = this._redirected; r._type = this._type; if (this._sec) hide(r, '_sec', this._sec); return r; }
  static json(d, o) { const s = JSON.stringify(d); if (s === undefined) throw new TypeError('The data is not JSON serializable'); const r = new Response(s, o); if (!(o && o.headers && new Headers(o.headers).has('content-type'))) r.headers.set('content-type', 'application/json'); return r; } static error() { const r = made(0, ''); r.type = 'error'; return r; } static redirect(u, s = 302) { if (![301, 302, 303, 307, 308].includes(s)) throw new RangeError("Failed to execute 'redirect' on 'Response': Invalid status code"); return new Response(null, { status: s, headers: { location: new URL(String(u), document.baseURI).href } }); }
}
// An answer with any status.
const made = (st, text, headers) => { const r = new Response(null, { headers }); r._status = st; r._statusText = text; return r; };
def(Response.prototype, bodyMixin);
__CACHE__
const inflight = new Map(); let fid = BASE;
const send = (o, cb) => { const id = fid = after(fid); inflight.set(id, cb); N.fetch(id, o.method, o.url, o.headers.flat(), o.body, o.credentials, o.redirect, o.cache, o.mode, !!cb.flow, !!cb.sent, o.by || 0, o.sums || ''); return id; };
const BEACON = {}, FACE = {};
async function fetch(i, o) {
  const q = new Request(i, o), r = q._r;
  r.signal.throwIfAborted();
  let body = q._bd;
  if (body instanceof ReadableStream) body = await q._take();
  return new Promise((ok, no) => {
    const answer = (st, text, url, heads, body, redirected, sec, sort) => {
      const q = made(st, text, headsOf(heads)); q._bd = sec || [204, 304].includes(st) || r.method === 'HEAD' ? null : body; if (sec) hide(q, '_sec', chSecret(sec)); q.url = url.replace(/#.*/s, ''); q.redirected = redirected; q.type = sort ? sort === 1 ? 'basic' : srvSorts[sort] : !url ? 'opaque' : !st ? 'opaqueredirect' : /^(blob|data):/.test(url) || url.startsWith(location.origin + '/') ? 'basic' : 'cors'; ok(q);
    };
    // Large answers can be read while they arrive: then this is what their stream is fed with.
    let c = null;
    const done = (err, st, text, url, heads, buf, redirected, sec, sort) => {
      r.signal.removeEventListener('abort', stop); if (err !== null) { N.log('error', `Fetching ${q.url} failed: ${err}`); const e = new TypeError('Failed to fetch'); return c ? c.error(e) : no(e); }
      if (c) c.close(); else answer(st, text, url, heads, new Uint8Array(buf), redirected, sec, sort);
    };
    // What is compared with its sum first comes as a whole.
    if (!r.integrity) done.flow = (head, ...a) => {
      if (!head) return c.enqueue(new Uint8Array(a[0]));
      const s = new ReadableStream({ type: 'bytes', start(x) { c = x; }, cancel() { if (inflight.delete(id)) N.abort(id); } }); answer(a[1], a[2], a[3], a[4], s, a[6], 0, a[8]);
    };
    const id = send({ method: r.method, url: r.url, headers: [...r.headers], body: body ? blobWire(body) : null, credentials: r.credentials, redirect: r.redirect, cache: r.cache, mode: r.mode, by: arguments[2] === BEACON ? 2 : arguments[2] === FACE ? 4 : 0, sums: r.integrity }, done);
    const stop = () => { if (inflight.delete(id)) { N.abort(id); if (c) c.error(r.signal.reason); else no(r.signal.reason); } }; r.signal.addEventListener('abort', stop);
  });
}
class XMLHttpRequestEventTarget extends EventTarget {}
addHandlers(XMLHttpRequestEventTarget.prototype, ['load', 'loadend', 'loadstart', 'progress', 'error', 'abort', 'timeout']);
class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
const isXml = t => /^(text|application)\/xml$|\+xml$/.test(t);
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() { super(); this._readyState = 0; this._status = 0; this._statusText = ''; hide(this, '_rt', ''); this._timeout = 0; hide(this, '_wc', false); this._responseURL = ''; this._upload = new XMLHttpRequestUpload(); hide(this, '_id', 0); this._clear(); }
  get withCredentials() { return this._wc; }
  set withCredentials(v) { if (this._readyState > 1 || this._sent) throw new DOMException("Failed to set the 'withCredentials' property on 'XMLHttpRequest': The value may only be set if the object's state is UNSENT or OPENED.", 'InvalidStateError'); hide(this, '_wc', !!v); }
  // `_p` are the pieces of the answer that nobody has read as text yet, `_tx` is the text so far and `_got` how much has come.
  _clear() { for (const [k, v] of [['_h', new Headers()], ['_rh', new Headers()], ['_p', []], ['_tx', ''], ['_td', null], ['_got', 0], ['_v', undefined], ['_sent', false]]) hide(this, k, v); this._status = 0; this._statusText = this._responseURL = ''; }
  _s(n) { this._readyState = n; deliver(this, new Event('readystatechange')); }
  _e(t, to = this, loaded = to === this ? this._got : this._up, total = to === this ? this._all || 0 : this._up) { deliver(to, new ProgressEvent(t, { lengthComputable: total > 0, loaded, total })); }
  get responseType() { return this._rt; } set responseType(v) { if (this._readyState > 2) throw new DOMException('The response type cannot be set if the state is LOADING or DONE.', 'InvalidStateError'); if (['', 'arraybuffer', 'blob', 'document', 'json', 'text'].includes(v = String(v))) this._rt = v; }
  open(m, u, a = true, user, pass) {
    m = methodOf(m, (t, n) => new DOMException(t, n)); let l; try { l = new URL(String(u), document.baseURI); } catch { throw new DOMException('Invalid URL', 'SyntaxError'); }
    if (user != null) l.username = user; if (pass != null) l.password = pass; if (inflight.delete(this._id)) N.abort(this._id); clearTimeout(this._tm); this._clear(); hide(this, '_o', [m, l.href, !!a]); this._s(1);
  }
  setRequestHeader(k, v) { if (this._readyState !== 1 || this._sent) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError'); try { this._h.append(k, v); } catch (e) { throw new DOMException(e.message, 'SyntaxError'); } } overrideMimeType(m) { hide(this, '_mt', String(m)); }
  send(b) {
    if (this._readyState !== 1 || this._sent) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError');
    const [method, url, later] = this._o, h = new Headers(this._h); if (/^(GET|HEAD)$/.test(method)) b = null;
    const html = b instanceof Document; if (html && !h.has('content-type')) h.set('content-type', (b.contentType === 'text/html' ? 'text/html' : 'application/xml') + ';charset=UTF-8'); if (html) b = new XMLSerializer().serializeToString(b);
    if (typeof b === 'string' && /charset=/i.test(h.get('content-type'))) h.set('content-type', h.get('content-type').replace(/charset=("[^"]*"|[^;]*)/i, 'charset=UTF-8'));
    const body = bodyOf(b, h); hide(this, '_sent', true); hide(this, '_up', body ? body instanceof Blob ? body.size : body.length : 0); hide(this, '_upd', false); hide(this, '_all', 0);
    const over = what => { hide(this, '_id', 0); clearTimeout(this._tm); this._clear(); hide(this, '_sent', false); this._s(4); if (this._up && !this._upd) for (const t of [what, 'loadend']) this._e(t, this._upload, 0, 0); this._e(what); this._e('loadend'); }; hide(this, '_over', over);
    // How much of the body has gone out. Small ones are reported when the answer is there.
    const sent = n => { if (!this._up || this._upd) return; if (n < this._up) return this._e('progress', this._upload, n); hide(this, '_upd', true); for (const t of ['progress', 'load', 'loadend']) this._e(t, this._upload); };
    const head = (st, text, url, heads) => {
      sent(this._up);
      hide(this, '_rh', headsOf(heads)); hide(this, '_all', +this._rh.get('content-length') || 0);
      this._status = st; this._statusText = text; this._responseURL = url.replace(/#.*/, ''); this._s(2);
    };
    const more = b => { if (!b.byteLength) return; this._p.push(b); hide(this, '_got', this._got + b.byteLength); if (this._readyState < 3 || this.responseType === '' || this.responseType === 'text') this._s(3); this._e('progress'); };
    const done = (err, st, text, url, heads, buf) => {
      const id = this._id, same = () => this._id === id; if (err !== null) return over('error'); clearTimeout(this._tm);
      if (this._readyState < 2) { head(st, text, url, heads); if (!same()) return; more(buf); if (!same()) return; } hide(this, '_id', 0); hide(this, '_sent', false); this._s(4); if (this._readyState !== 4) return; this._e('load'); this._e('loadend');
    };
    done.flow = (first, ...a) => first ? head(a[1], a[2], a[3], a[4]) : more(a[0]); done.sent = sent;
    const o = { method, url, headers: [...h], body: body ? blobWire(body) : null, credentials: this.withCredentials ? 'include' : 'same-origin', redirect: 'follow', cache: 'default', mode: 'cors', by: 1 };
    if (!later) {
      const r = N.fetchSync(o.method, o.url, o.headers.flat(), o.body, o.credentials); hide(this, '_up', 0); if (r[0] !== null) { this._clear(); this._readyState = 4; throw new DOMException(`Failed to load '${url}'.`, 'NetworkError'); } return done(...r);
    }
    this._e('loadstart'); if (this._up) this._e('loadstart', this._upload, 0); if (this._readyState !== 1 || !this._sent) return; hide(this, '_id', send(o, done));
    if (this._timeout > 0) hide(this, '_tm', setTimeout(() => { if (inflight.delete(this._id)) { N.abort(this._id); over('timeout'); } }, this._timeout));
  }
  abort() { const on = inflight.delete(this._id); if (on) { N.abort(this._id); this._over('abort'); } if (this._readyState === 4) { this._clear(); this._readyState = 0; } }
  getResponseHeader(k) { return this._rh.get(k); } getAllResponseHeaders() { return [...this._rh].map(([k, v]) => `${k}: ${v}\r\n`).join(''); }
  _mime() { return this._mt || this._rh.get('content-type') || ''; }
  _text() {
    if (!this._td) { const c = /charset=["']?([^"';\s]+)/i, l = this.responseType === 'json' ? null : c.exec(this._mt) || c.exec(this._rh.get('content-type')); try { hide(this, '_td', new TextDecoder(l ? l[1] : 'utf-8')); } catch { hide(this, '_td', new TextDecoder()); } }
    const p = this._p; hide(this, '_p', []); for (const b of p) this._tx += this._td.decode(b, { stream: true }); if (this._readyState === 4) this._tx += this._td.decode(); return this._tx;
  }
  get responseText() { if (this.responseType !== '' && this.responseType !== 'text') throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'text'.", 'InvalidStateError'); return this._text(); }
  _doc() { const t = this._mime().split(';')[0].trim().toLowerCase(); if (this._readyState !== 4 || !this._got || !(isXml(t) || !t || t === 'text/html' && this.responseType)) return null; const d = docOf(this._text(), t === 'text/html' ? t : 'text/xml', this._responseURL || document.URL); return t !== 'text/html' && d.getElementsByTagName('parsererror').length ? null : d; }
  get responseXML() { if (this.responseType !== '' && this.responseType !== 'document') throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'document'.", 'InvalidStateError'); if (this._v === undefined && this._readyState === 4) hide(this, '_v', this._doc()); return this._v || null; }
  get response() {
    const t = this.responseType; if (t === '' || t === 'text') return this._text(); if (this._readyState !== 4 || !this._status) return null; if (this._v !== undefined) return this._v;
    const all = () => new Blob(this._p)._b; let v; if (t === 'json') { try { v = JSON.parse(this._text()); } catch { v = null; } } else v = t === 'arraybuffer' ? all().buffer : t === 'blob' ? new Blob(this._p, { type: this._mime().split(';')[0].trim() }) : this._doc(); hide(this, '_p', []); hide(this, '_v', v); return v;
  }
}
addHandlers(XMLHttpRequest.prototype, ['readystatechange']);
['UNSENT', 'OPENED', 'HEADERS_RECEIVED', 'LOADING', 'DONE'].forEach((k, i) => { XMLHttpRequest[k] = i; hide(XMLHttpRequest.prototype, k, i); });

// ---------------------------------------------------------------- messaging
// With a list `x`, objects that cannot leave the thread are replaced by empty ones, and the list tells
// how to build them again. `seen` holds what stands for objects that are already known.
// `x` collects what the other side has to build again; `l` are ports that go along.
function copyOf(v, x, seen = new Map(), l = []) {
  const swap = (v, ...how) => { const p = {}; seen.set(v, p); x.push([p, ...how]); return p; };
  const go = v => {
    if (typeof v === 'function' || typeof v === 'symbol') throw new DOMException(`${String(v).slice(0, 40)} could not be cloned.`, 'DataCloneError');
    if (typeof v !== 'object' || v === null) return v;
    if (seen.has(v)) return seen.get(v);
    if (farWin(v)) throw new DOMException('Window object could not be cloned.', 'DataCloneError');
    if (foreign(v)) { const near = nearBlob(v); if (near !== v) return x ? go(near) : (seen.set(v, near), near); }
    // The lists and records of another window as well.
    const plain = P => P === null || P === Object.prototype || P === Array.prototype || brRefs.get(P)?.id < 0; let o; const keep = x => (seen.set(v, x), x);
    if (plain(Object.getPrototypeOf(v))) { o = keep(Array.isArray(v) ? new Array(v.length) : {}); for (const k of Object.keys(v)) o[k] = go(v[k]); return o; }
    if (v[I] !== undefined) throw new DOMException('Node object could not be cloned.', 'DataCloneError');
    if (fixed.some(C => v instanceof C) || v instanceof EventTarget && !(v instanceof MessagePort)) throw new DOMException(`${v[Symbol.toStringTag] || v.constructor.name} object could not be cloned.`, 'DataCloneError');
    if (v instanceof ImageData) return x ? swap(v, 'image', v.data, v.width, v.height) : keep(new ImageData(new Uint8ClampedArray(v.data), v.width, v.height));
    if (v instanceof ImageBitmap) { const no = m => { throw new DOMException('An ImageBitmap ' + m + ' could not be cloned.', 'DataCloneError'); }, d = v.width ? cvPixels(v._c) : no('that is detached'); if (!d) no('with cross-origin data'); return x ? swap(v, 'bitmap', d, v.width, v.height) : keep(bitmapOf(d, v.width, v.height)); }
    const key = cryptoKeyOf(v); if (key) { const { shown, list, ...k } = key; return x ? swap(v, 'key', k) : keep(newCryptoKey(k)); }
    if (v instanceof WasmModule) return x ? swap(v, 'module', N.wasmCode(numOf(v, WasmModule))) : v;
    if (farPorts.has(v)) v = farPorts.get(v); if (v instanceof MessagePort) { if (!x) return v; if (!l.includes(v)) throw new DOMException('A MessagePort could not be cloned because it was not transferred.', 'DataCloneError'); return swap(v, 'port', l.indexOf(v)); }
    if (x) {
      if (v instanceof FileSystemHandle) return swap(v, 'handle', v._dir, [...v._way], N.origin());
      if (v instanceof File) return swap(v, 'file', blobTo(v), v.type, v.name, v.lastModified); if (v instanceof Blob) return swap(v, 'blob', blobTo(v), v.type);
      if (v instanceof DOMException) return swap(v, 'dom', v.message, v.name); if (v instanceof Error) return swap(v, 'error', String(v.name), String(v.message), String(v.stack));
      if (v instanceof DataView) return swap(v, 'view', go(v.buffer), v.byteOffset, v.byteLength); if (v instanceof RegExp) return swap(v, 'regexp', v.source, v.flags);
      if (v instanceof ArrayBuffer) return keep(v);
    }
    if (v instanceof FileSystemHandle) return keep(ownHandle(v._dir, [...v._way])); if (v instanceof Date) return keep(new Date(+v)); if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags)); if (v instanceof ArrayBuffer) return keep(v.slice(0)); if (v instanceof Blob) return keep(v instanceof File ? new File([v], v.name, v) : new Blob([v], v));
    if (ArrayBuffer.isView(v)) { const b = go(v.buffer); return keep(v instanceof DataView ? new DataView(b, v.byteOffset, v.byteLength) : new v.constructor(b, v.byteOffset, v.length)); }
    if (v instanceof Map) { o = keep(new Map()); for (const [k, x] of v) o.set(go(k), go(x)); return o; } if (v instanceof Set) { o = keep(new Set()); for (const x of v) o.add(go(x)); return o; }
    if (v instanceof Error) { o = keep(Object.create(Object.getPrototypeOf(v))); for (const k of ['name', 'message', 'stack', 'cause']) if (k in v) hide(o, k, v[k]); return o; }
    if (v instanceof Boolean || v instanceof Number || v instanceof String) return keep(Object(v.valueOf()));
    o = keep(Array.isArray(v) ? new Array(v.length) : {}); for (const k of Object.keys(v)) o[k] = go(v[k]); return o;
  };
  return go(v);
}
// What cannot be copied. Objects of other classes become plain ones.
const fixed = [Promise, WeakMap, WeakSet, WeakRef, Event, URL, URLSearchParams, Headers, Request, Response, FormData, ReadableStream, RTCCertificate, RTCSessionDescription, RTCIceCandidate, RTCIceCandidatePair, RTCStatsReport, RTCRtpSender, RTCRtpReceiver, RTCRtpTransceiver];
// A port of another window of this origin has to come here before it can go on from here: what stands for it, and what it is here.
const farPorts = new WeakMap(), nearPort = p => {
  const f = ofFar(p, 'MessagePort'); if (!f) return p; const had = farPorts.get(p); if (had && !had._gone) return had;
  const r = brAsk(f.win, { op: 'port', i: f.inst, t: f.t }); if (r && r.name) throw brFail(r); if (!r || !r.ok) throw new DOMException('This port cannot be sent.', 'DataCloneError'); const q = portHere(r.v); farPorts.set(p, q); return q;
};
const transfers = o => { const l = [...(o && (typeof o[Symbol.iterator] === 'function' ? o : o.transfer) || [])].map(nearPort); if (new Set(l).size < l.length || l.some(b => b instanceof ArrayBuffer && b.detached || b instanceof ImageBitmap && !b.width)) throw new DOMException('Something to transfer is there twice, or has been transferred before.', 'DataCloneError'); return l; }, detach = l => { for (const b of l) if (b instanceof ArrayBuffer) b.transfer(); else if (b instanceof ImageBitmap) emptied(b); };
function structuredClone(v, o) { const l = transfers(o), c = copyOf(v); detach(l); return c; }

// ---- workers. Number 0 is whoever started this one.
const build = {
  // Nothing but these: the name of one may come from another process, and `valueOf` would give this list away.
  __proto__: null,
  regexp: (s, f) => new RegExp(s, f),
  view: (b, at, n) => new DataView(b, at, n),
  image: (d, w, h) => new ImageData(d, w, h), bitmap: (d, w, h) => bitmapOf(d, w, h), blob: (b, type) => blobFrom(new Blob([], { type }), b), file: (b, type, n, lastModified) => blobFrom(new File([], n, { type, lastModified }), b), dom: (m, n) => new DOMException(m, n), module: b => new WasmModule(b), handle: (dir, path, o) => { if (o !== N.origin() || !N.ownOpen() || !Array.isArray(path)) throw new DOMException('A file of another origin.', 'DataCloneError'); return ownHandle(!!dir, path.map(String)); }, key: k => newCryptoKey(k),
  error(n, m, stack) { const e = new ({ EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[n] || Error)(m); if (e.name !== n) hide(e, 'name', n); hide(e, 'stack', stack); return e; },
};
// A value for another thread, and back again with the ports that came along.
const packed = (v, o) => { const x = [], l = transfers(o), p = l.filter(p => p instanceof MessagePort), c = copyOf(v, x, undefined, p), r = [c, x, p.map(p => p._leave())]; return [r, () => detach(l)]; };
const sendTo = (id, v, o) => { const [p, done] = packed(v, o); N.post(id, p); done(); };
const received = ([v, x, ids]) => { const ports = ids.map(portHere); return { data: x.length ? copyOf(v, null, new Map(x.map(([p, how, ...a]) => [p, how === 'port' ? ports[a[0]] : build[how](...a)]))) : v, ports }; };
// The event for something that has come from somewhere else.
const arrival = (v, o) => { let r; try { r = received(v); } catch { return new MessageEvent('messageerror', o); } const e = new MessageEvent('message', { ...r, ...o }); if (r.data === undefined) e[S].$data = undefined; return e; };
const workers = new Map(); let workId = BASE;
class Worker extends EventTarget {
  constructor(u, o) {
    super(); if (arguments.length) u = ttText(2, u, 'Worker constructor'); o = o || {};
    let h; try { h = new URL(String(u), N.baseUrl()).href; } catch { throw new DOMException(`Failed to construct 'Worker': '${u}' is not a valid URL.`, 'SyntaxError'); }
    const id = workId = after(workId); hide(this, '_id', id); workers.set(id, this);
    const bad = N.worker(id, h, o.name === undefined ? '' : String(o.name), o.type === 'module');
    if (bad !== null) { workers.delete(id); throw new DOMException(`Failed to construct 'Worker': ${bad}`, 'SecurityError'); }
  }
  postMessage(d, o) { if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Worker': 1 argument required, but only 0 present."); if (workers.has(this._id)) sendTo(this._id, d, o); }
  terminate() { workers.delete(this._id); N.endWorker(this._id); }
}
addHandlers(Worker.prototype, ['message', 'messageerror', 'error']);
function workerNews(id, what, a, file, line, all) {
  if (id === 0) return deliver(G, arrival(a));
  const w = workers.get(id); if (!w) return;
  if (what === 'message') deliver(w, arrival(a));
  else if (what === 'missing') { N.log('error', 'A worker could not be loaded: ' + a); deliver(w, new Event('error')); }
  else if (what === 'closed') workers.delete(id);
  else if (deliver(w, new ErrorEvent('error', { message: a, filename: file, lineno: line, cancelable: true }))) { if (N.inWorker === null) N.log('error', 'Uncaught in a worker: ' + all); else N.workerError(a, file, line, all); }
}
// What remains of all this in a worker, which has no page.
function workerScope() {
  class WorkerGlobalScope extends EventTarget { constructor() { throw new TypeError('Illegal constructor'); } } class DedicatedWorkerGlobalScope extends WorkerGlobalScope { }
  class WorkerNavigator { constructor() { throw new TypeError('Illegal constructor'); } } class WorkerLocation { constructor() { throw new TypeError('Illegal constructor'); } }
  const keep = new Set(`Event CustomEvent MessageEvent ErrorEvent PromiseRejectionEvent ProgressEvent CloseEvent EventTarget DOMException AbortController AbortSignal TextEncoder TextDecoder TextEncoderStream TextDecoderStream btoa atob
    URL URLSearchParams Blob File FileReader FormData Headers Request Response fetch XMLHttpRequest XMLHttpRequestUpload XMLHttpRequestEventTarget ReadableStream ReadableStreamDefaultReader ReadableStreamBYOBReader ReadableStreamDefaultController WritableStream WritableStreamDefaultWriter WritableStreamDefaultController TransformStream TransformStreamDefaultController CountQueuingStrategy
    IDBCursor IDBCursorWithValue IDBDatabase IDBFactory IDBIndex IDBKeyRange IDBObjectStore IDBOpenDBRequest IDBRecord IDBRequest IDBTransaction IDBVersionChangeEvent indexedDB
    WebAssembly Cache CacheStorage caches ByteLengthQueuingStrategy structuredClone queueMicrotask MessagePort MessageChannel BroadcastChannel WebSocket EventSource Worker setTimeout setInterval clearTimeout clearInterval requestAnimationFrame cancelAnimationFrame Crypto SubtleCrypto
    crypto CryptoKey console performance Performance PerformanceObserver PerformanceEntry PerformanceMark PerformanceMeasure PerformanceObserverEntryList PerformanceResourceTiming PerformanceServerTiming navigator location self origin isSecureContext crossOriginIsolated scheduler reportError
    Notification StorageManager LockManager Permissions PermissionStatus MediaCapabilities FileSystemHandle FileSystemFileHandle FileSystemDirectoryHandle FileSystemWritableFileStream FileSystemSyncAccessHandle
    trustedTypes TrustedHTML TrustedScript TrustedScriptURL TrustedTypePolicy TrustedTypePolicyFactory createImageBitmap ImageBitmap ImageBitmapRenderingContext ImageData OffscreenCanvas OffscreenCanvasRenderingContext2D CanvasGradient CanvasPattern TextMetrics Path2D FontFace CompressionStream DecompressionStream DOMMatrix DOMMatrixReadOnly DOMPoint DOMPointReadOnly DOMQuad DOMRect DOMRectReadOnly FileList Lock SecurityPolicyViolationEvent ReportingObserver ${Object.keys(srvTypes).join(' ')}`.split(/\s+/));
  for (const k of Object.getOwnPropertyNames(G)) if (!bare.has(k) && !keep.has(k)) delete G[k];
  Object.setPrototypeOf(G, DedicatedWorkerGlobalScope.prototype);
  def(G, {
    WorkerGlobalScope, DedicatedWorkerGlobalScope, FileReaderSync, WorkerNavigator, WorkerLocation,
  });
  // These two have classes of their own, with less in them.
  for (const k of 'userAgent appVersion appName appCodeName product platform language languages onLine hardwareConcurrency deviceMemory locks permissions storage mediaCapabilities serviceWorker'.split(' ')) { const d = Object.getOwnPropertyDescriptor(Navigator.prototype, k); if (d) Object.defineProperty(WorkerNavigator.prototype, k, d); }
  Object.setPrototypeOf(navigator, WorkerNavigator.prototype);
  const place = Object.create(WorkerLocation.prototype); for (const k of ['href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) prop(WorkerLocation.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { if (this !== place) throw new TypeError('Illegal invocation'); return location[k]; } }, k).get);
  def(WorkerLocation.prototype, { toString() { return this.href; } });
  for (const C of [WorkerNavigator, WorkerLocation]) { Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true }); F.shaped(C); }
  F.shaped(FileReaderSync); delete Object.getPrototypeOf(performance).timing; delete Object.getPrototypeOf(performance).navigation; delete XMLHttpRequest.prototype.responseXML; if (navigator.storage) delete Object.getPrototypeOf(navigator.storage).persist;
  let name = N.inWorker; const ours = (P, o) => { for (const [k, v] of Object.entries(Object.getOwnPropertyDescriptors(o))) Object.defineProperty(P, k, { ...v, enumerable: true }); };
  ours(G, {
    importScripts(...l) { if (N.inModule()) throw new TypeError("Failed to execute 'importScripts' on 'WorkerGlobalScope': Module scripts don't support importScripts()."); for (const u of l.map(u => ttText(2, u, 'WorkerGlobalScope importScripts')).map(u => { u = URL.parse(u, N.baseUrl()); if (!u) throw new DOMException('Invalid script URL', 'SyntaxError'); return u.href; })) { const bad = N.runScript(u); if (bad !== null) throw new DOMException(`Failed to execute 'importScripts': ${bad}`, 'NetworkError'); } }
  });
  if (N.srvRun()) srvScope(WorkerGlobalScope, ours);
  else { ours(G, { postMessage(d, o = undefined) { need('DedicatedWorkerGlobalScope', 'postMessage', arguments, 1); sendTo(0, d, o); }, close() { N.closeWindow(); }, get name() { return name; }, set name(v) { Object.defineProperty(G, 'name', { value: v, writable: true, enumerable: true, configurable: true }); } }); addHandlers(G, ['message', 'messageerror']); }
  addHandlers(WorkerGlobalScope.prototype, ['error', 'languagechange', 'offline', 'online', 'rejectionhandled', 'unhandledrejection']);
  for (const C of [WorkerGlobalScope, DedicatedWorkerGlobalScope]) { Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true }); F.shaped(C); }
  // What all workers have is inherited, and only the rest is their own.
  for (const k of 'atob btoa caches clearInterval clearTimeout createImageBitmap crossOriginIsolated crypto fetch importScripts indexedDB isSecureContext location navigator origin performance queueMicrotask reportError scheduler self setInterval setTimeout structuredClone trustedTypes'.split(' ')) {
    const d = Object.getOwnPropertyDescriptor(G, k); if (!d) continue; delete G[k]; if (k === 'self' || k === 'location' || k === 'indexedDB') d.set = undefined; if (k === 'location') d.get = Object.getOwnPropertyDescriptor({ get location() { if (this != null && this !== G) throw new TypeError('Illegal invocation'); return place; } }, k).get; Object.defineProperty(WorkerGlobalScope.prototype, k, { ...d, enumerable: true });
  }
}
// The ends of a channel are objects of the same page at first. One that goes elsewhere gets a
// number, and so does the other; from then on what is sent goes through `ports.rs`.
const ports = new Map();
class MessagePort extends EventTarget {
  postMessage(d, o) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'MessagePort': 1 argument required, but only 0 present.");
    if (this._cl || this._gone) return; if (transfers(o).includes(this)) throw new DOMException('A port cannot be sent through itself.', 'DataCloneError');
    if (this._id) { const [p, done] = packed(d, o); N.portPost(this._id ^ 1, p, false); done(); return; }
    const t = this._o; if (!t || t._cl) return; const l = transfers(o).filter(p => p instanceof MessagePort); t._got({ data: structuredClone(d, o), ports: l }, true);
  }
  // What came waits in `_bk`, and goes along if the port is sent away before its turn.
  _got(m, later) { this._bk.push(m); if (!this._on) return; if (later) soon(() => this._next()); else this._next(); }
  _next() { const m = this._cl ? null : this._bk.shift(); if (m) deliver(this, m.bad ? new MessageEvent('messageerror') : new MessageEvent('message', m)); }
  _leave() {
    if (this._gone) throw new DOMException('A port that has been sent away cannot be sent again.', 'DataCloneError');
    if (this._id) ports.delete(this._id);
    else { this._id = N.portPair(); const q = this._o; if (q) { q._id = this._id + 1; q._o = this._o = null; if (!q._cl) { ports.set(q._id, q); N.portTake(q._id); } } }
    // What has waited here goes along before the end is given away: then it is not this page's any more. The
    // message gets a ticket for the end and not its number, which anybody could put into one: see `ports.rs`.
    this._gone = true; for (const m of this._bk.splice(0).reverse()) N.portPost(this._id, packed(m.data, m.ports)[0], true); return N.portGive(this._id);
  }
  start() { if (this._on || this._gone) return; this._on = true; for (const _ of this._bk) soon(() => this._next()); }
  close() { this._cl = true; if (this._id && !this._gone) { ports.delete(this._id); N.portClose(this._id); } }
}
const newPort = (id, o) => { const p = new MessagePort(); def(p, { _id: id, _o: o, _on: false, _cl: false, _gone: false, _bk: [] }); return p; };
// `t` is the ticket that came for an end. Without such an end the port is one that nothing is behind.
const portHere = t => { const id = N.portClaim(t), p = newPort(id, null); if (id) ports.set(id, p); return p; };
addHandlers(MessagePort.prototype, ['message', 'messageerror']);
{ const { get, set } = Object.getOwnPropertyDescriptor(MessagePort.prototype, 'onmessage'); Object.defineProperty(MessagePort.prototype, 'onmessage', { get, set(f) { set.call(this, f); this.start(); }, enumerable: true, configurable: true }); }
class MessageChannel { constructor() { this._port1 = newPort(0, null); this._port2 = newPort(0, this._port1); this._port1._o = this._port2; } }
const chans = new Set();
class BroadcastChannel extends EventTarget { constructor(n) { super(); this._name = String(n); chans.add(this); N.tune(this._name, true); } postMessage(d) { if (!chans.has(this)) throw new DOMException('The channel is closed.', 'InvalidStateError'); N.cast(this._name, packed(d)[0]); d = structuredClone(d); for (const c of chans) if (c !== this && c._name === this._name) soon(() => deliver(c, new MessageEvent('message', { data: d, origin: location.origin }))); } close() { chans.delete(this); if (![...chans].some(c => c._name === this._name)) N.tune(this._name, false); } }
addHandlers(BroadcastChannel.prototype, ['message', 'messageerror']);
const sockets = new Map(); let sockId = BASE;
class WebSocket extends EventTarget {
  constructor(u, p = []) {
    super(); let l; const bad = (m, n = 'SyntaxError') => { throw new DOMException(m, n); };
    try { l = new URL(String(u), document.baseURI).href.replace(/^http/, 'ws'); } catch { bad(`The URL '${u}' is invalid.`); }
    if (!/^wss?:/.test(l)) bad(`The URL's scheme must be either 'http', 'https', 'ws', or 'wss'.`); if (l.includes('#')) bad(`The URL contains a fragment identifier.`);
    p = typeof p === 'string' ? [p] : [...p].map(String); if (p.some((x, i) => !/^[!#$%&'*+\-.^\w`|~]+$/.test(x) || p.indexOf(x) < i)) bad(`The subprotocol '${p.join()}' is invalid.`);
    hide(this, '_w', { url: l, st: 0, id: sockId = after(sockId), proto: '', lost: 0, bin: 'blob' }); sockets.set(sockId, this);
    if (!N.wsOpen(sockId, l, p, location.protocol === 'https:' && !/^wss:|^ws:\/\/(localhost|127\.[\d.]+|\[::1\])[:/]/.test(l))) { sockets.delete(sockId); bad('An insecure WebSocket connection may not be initiated from a page loaded over HTTPS.', 'SecurityError'); }
  }
  get binaryType() { return this._w.bin; } set binaryType(v) { v = String(v); if (v === 'blob' || v === 'arraybuffer') this._w.bin = v; }
  get url() { return this._w.url; } get readyState() { return this._w.st; } get protocol() { return this._w.proto; } get extensions() { return ''; } get bufferedAmount() { return this._w.lost + N.wsUnsent(this._w.id); }
  send(d) {
    const w = this._w; if (!w.st) throw new DOMException("Failed to execute 'send' on 'WebSocket': Still in CONNECTING state.", 'InvalidStateError');
    const b = d instanceof Blob ? blobNow(d) : d instanceof ArrayBuffer || ArrayBuffer.isView(d) ? d : null;
    if (w.st !== 1) w.lost += b ? b.byteLength : enc(d).length; else if (b) N.wsData(w.id, copyBuf(b)); else N.wsText(w.id, String(d));
  }
  close(c, r) {
    if (c !== undefined && (c = Math.trunc(+c) || 0) !== 1000 && !(c >= 3000 && c <= 4999)) throw new DOMException(`The close code must be either 1000, or between 3000 and 4999. ${c} is neither.`, 'InvalidAccessError');
    r = r === undefined ? '' : String(r); if (enc(r).length > 123) throw new DOMException('The close reason must not be greater than 123 UTF-8 bytes.', 'SyntaxError');
    const w = this._w; if (w.st < 2) { w.bye = w.st; w.st = 2; N.wsClose(w.id, c === undefined ? r ? 1000 : 0 : c, r); }
  }
}
['CONNECTING', 'OPEN', 'CLOSING', 'CLOSED'].forEach((k, i) => { for (const o of [WebSocket, WebSocket.prototype]) Object.defineProperty(o, k, { value: i, enumerable: true }); }); addHandlers(WebSocket.prototype, ['open', 'message', 'error', 'close']);
// Reads the events with a request that has no end, and asks again when it ends after all.
class EventSource extends EventTarget {
  constructor(u, o) {
    super(); let url; try { url = new URL(String(u), document.baseURI).href; } catch { throw new DOMException(`Cannot open an EventSource to '${u}'. The URL is invalid.`, 'SyntaxError'); }
    hide(this, '_e', { url, cred: !!(o && o.withCredentials), st: 0, id: 0, last: '', wait: 3000 }); this._go();
  }
  get url() { return this._e.url; } get withCredentials() { return this._e.cred; } get readyState() { return this._e.st; }
  close() { const e = this._e; e.st = 2; clearTimeout(e.tm); if (inflight.delete(e.id)) N.abort(e.id); }
  _end(st) { const e = this._e; if (e.st === 2) return; if (inflight.delete(e.id)) N.abort(e.id); e.st = st; if (!st) e.tm = setTimeout(() => this._go(), e.wait); deliver(this, new Event('error')); }
  _go() {
    const e = this._e, d = new TextDecoder(), from = new URL(e.url).origin; let rest = '', cr = false, data = null, type = '', id = e.last;
    const line = l => {
      if (!l) { e.last = id; const m = data, t = type; data = null; type = ''; if (m !== null) deliver(this, new MessageEvent(t || 'message', { data: m, origin: from, lastEventId: id })); return; }
      const i = l.indexOf(':'), k = i < 0 ? l : l.slice(0, i), v = i < 0 ? '' : l.slice(l[i + 1] === ' ' ? i + 2 : i + 1);
      if (k === 'data') data = data === null ? v : data + '\n' + v; else if (k === 'event') type = v; else if (k === 'id') { if (!v.includes('\0')) id = v; } else if (k === 'retry' && /^\d+$/.test(v)) e.wait = +v;
    };
    // An LF after a CR belongs to it, also if it comes later.
    const feed = b => { let t = d.decode(b, { stream: true }); if (!t) return; if (cr && t[0] === '\n') t = t.slice(1); cr = t ? t.endsWith('\r') : false; const l = (rest + t).split(/\r\n?|\n/); rest = l.pop(); for (const x of l) { if (e.st === 2) return; line(x); } };
    const head = (st, heads) => { const i = heads.indexOf('content-type'); if (st !== 200 || i < 0 || !/^text\/event-stream\s*(;|$)/i.test(heads[i + 1])) return this._end(2); e.st = 1; deliver(this, new Event('open')); };
    const done = (err, st, text, url, heads, b) => { if (err !== null) return this._end(/blocked/.test(err) ? 2 : 0); if (!e.st) head(st, heads); if (e.st === 1 && b.byteLength) feed(b); this._end(0); };
    done.flow = (first, ...a) => first ? head(a[1], a[4]) : e.st === 1 && feed(a[0]);
    const headers = [['Accept', 'text/event-stream']]; if (e.last && from === location.origin) headers.push(['Last-Event-ID', e.last]);
    e.id = send({ method: 'GET', url: e.url, headers, body: null, credentials: e.cred ? 'include' : 'same-origin', redirect: 'follow', cache: 'no-store', mode: 'cors', by: 3 }, done);
  }
}
['CONNECTING', 'OPEN', 'CLOSED'].forEach((k, i) => { for (const o of [EventSource, EventSource.prototype]) Object.defineProperty(o, k, { value: i, enumerable: true }); }); addHandlers(EventSource.prototype, ['open', 'message', 'error']);

// ---------------------------------------------------------------- window
const timers = new Map();
// `page`: it is for a page. What the browser has to do itself may send events, and runs as if from outside.
const mkTimer = (rep, page) => (f, ms, ...a) => {
  if (typeof f !== 'function') { f = ttText(1, f, (N.inWorker === null ? 'Window ' : 'WorkerGlobalScope ') + (rep ? 'setInterval' : 'setTimeout')); if (!N.mayEval(f)) return 0; mayText(); const t = f; f = () => N.runText(t); }
  const id = N.timer(Math.max(0, ms | 0), rep); timers.set(id, { f, a, rep, page }); return id;
};
const setTimeout = mkTimer(false, false), pageTimeout = mkTimer(false, true), pageInterval = mkTimer(true, true);
// A task without a time, such as a message: these never have to wait as timers do.
const soon = f => { timers.set(N.timer(-1, false), { f, a: [], rep: false, page: false }); };
const clearTimeout = id => { id = +id; if (timers.delete(id)) N.clearTimer(id); };
let rafs = [], rafId = 0, rafNow = [];
const requestAnimationFrame = f => { if (typeof f !== 'function') throw new TypeError("Failed to execute 'requestAnimationFrame' on 'Window': parameter 1 is not of type 'Function'."); rafs.push([++rafId, f]); N.needFrame(); return rafId; }, cancelAnimationFrame = id => { id = +id; rafs = rafs.filter(r => r[0] !== id); rafNow = rafNow.filter(r => r[0] !== id); };
const requestIdleCallback = (f, o) => setTimeout(() => { const t = performance.now(); callPage(f, undefined, brand('IdleDeadline', hide({}, '_t', t))); }, 1);
class Window extends EventTarget { constructor() { super(); throw new TypeError('Illegal constructor'); } }
let again;
const goal = v => { try { return new URL(String(v), document.baseURI).href; } catch { throw new DOMException(`'${v}' is not a valid URL.`, 'SyntaxError'); } };
const goTo = (v, r) => { const u = goal(v); if (/^javascript:/i.test(u)) runAddress(u); else N.navigate(u, r, 'GET', '', null, ''); };
const runAddress = u => soon(() => N.address(u));
const DOMStringList = listType('DOMStringList'); def(DOMStringList.prototype, { contains(s) { return Array.prototype.includes.call(this, String(s)); } });
const one = k => { throw new TypeError(`Failed to execute '${k}' on 'Location': 1 argument required, but only 0 present.`); };
const locDesc = {
  get href() { return N.href(); }, set href(v) { goTo(v, false); },
  assign(v) { if (!arguments.length) one('assign'); this.href = v; }, replace(v) { if (!arguments.length) one('replace'); goTo(v, true); }, reload() { N.reload(); }, toString() { return this.href; }, get ancestorOrigins() { return this._ao; },
  get origin() { return this.href.startsWith('about:') ? N.origin() : new URL(this.href).origin; },
};
for (const k of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) Object.defineProperty(locDesc, k, Object.getOwnPropertyDescriptor({ get [k]() { return new URL(this.href)[k]; }, set [k](v) { const u = new URL(this.href), o = u.hash; u[k] = v; if (k === 'protocol' && !/^https?:$/.test(u.protocol)) return; if (k !== 'hash') this.href = u.href; else if (u.hash !== o) this.href = u.hash ? u.href : u.href + '#'; } }, k));
class Location {} class History {} class Navigator {} class Screen {} class Storage {}
// Nothing of it can be changed: what a page's other scripts read there is where they are.
const location = Object.create(Location.prototype); for (const [k, d] of Object.entries(Object.getOwnPropertyDescriptors(locDesc))) { d.configurable = false; if (d.value) d.writable = false; Object.defineProperty(location, k, d); }
hide(location, '_ao', listOf(DOMStringList, [...N.ancestors]));
Object.defineProperty(location, 'valueOf', { value: Object.prototype.valueOf }); Object.defineProperty(location, Symbol.toPrimitive, { value: undefined });
const history = Object.create(History.prototype);
def(History.prototype, {
  get length() { return N.histLen(); }, get state() { return this._s === undefined ? null : this._s; }, get scrollRestoration() { return this._sr || 'auto'; }, set scrollRestoration(v) { if (v !== 'auto' && v !== 'manual') return; hide(this, '_sr', v); N.histManual(v === 'manual'); },
  pushState(s, t, u) { this._go(s, u, false); }, replaceState(s, t, u) { this._go(s, u, true); },
  // Whether the address is of this origin is for the native side to say: a page can change what `URL` tells.
  _go(s, u, r) { const h = u == null || u === '' ? N.href() : new URL(String(u), document.baseURI).href, c = s == null ? s : structuredClone(s); let j = 'null'; try { j = JSON.stringify(s) ?? 'null'; } catch { } if (!N.pushState(h, r, j)) throw new DOMException('A history state object with URL cannot be created in a document with a different origin.', 'SecurityError'); hide(this, '_s', c); },
  back() { N.histGo(-1); }, forward() { N.histGo(1); }, go(n = 0) { n ? N.histGo(n) : N.reload(); },
});
// Halves of surrogate pairs that stand alone, as compressed data has them, are kept as characters of the
// last plane, behind a mark.
const stMark = '\u{10f7ff}', stHalf = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]|[\udbfe\udbff][\udc00-\udfff]/g;
const stSafe = v => (v = `${v}`).isWellFormed() && !v.startsWith(stMark) ? v : stMark + v.replace(stHalf, h => { let o = ''; for (let i = 0; i < h.length; i++) o += String.fromCodePoint(0x102000 + h.charCodeAt(i)); return o; });
const stBack = v => v !== null && v.startsWith(stMark) ? v.slice(2).replace(/[\udbfe\udbff][\udc00-\udfff]/g, c => String.fromCharCode(c.codePointAt(0) - 0x102000)) : v;
const SK = Symbol(), stPut = (k, p, v) => { if (!N.stSet(k, stSafe(p), stSafe(v))) throw new DOMException('The quota has been exceeded.', 'QuotaExceededError'); };
const store = local => {
  const k = local ? 1 : 0;
  return new Proxy(hide(Object.create(Storage.prototype), SK, k), {
    get: (t, p) => typeof p !== 'string' || there(t, p) ? seen(t, p) : stBack(N.stGet(k, stSafe(p))) ?? undefined,
    set(t, p, v) { if (typeof p === 'string') stPut(k, p, v); else t[p] = v; return true; }, has: (t, p) => there(t, p) || typeof p === 'string' && N.stGet(k, stSafe(p)) !== null, deleteProperty(t, p) { if (typeof p === 'string') N.stDel(k, stSafe(p)); return delete t[p]; }, ownKeys: () => N.stKeys(k).map(stBack),
    getOwnPropertyDescriptor(t, p) { const v = typeof p === 'string' ? stBack(N.stGet(k, stSafe(p))) : null; return v === null ? Reflect.getOwnPropertyDescriptor(t, p) : { value: v, writable: true, enumerable: true, configurable: true }; },
    defineProperty(t, p, d) { if (typeof p !== 'string' || there(t, p) || !('value' in d)) return Reflect.defineProperty(t, p, d); stPut(k, p, d.value); return true; },
  });
};
const stm = { getItem(p) { return stBack(N.stGet(this[SK], stSafe(p))); }, setItem(p, v) { stPut(this[SK], p, v); }, removeItem(p) { N.stDel(this[SK], stSafe(p)); }, clear() { N.stClear(this[SK]); }, key(i) { return stBack(N.stKeys(this[SK])[i] ?? null); } };
Object.defineProperty(Storage.prototype, 'length', { get() { return N.stKeys(this[SK]).length; }, enumerable: true, configurable: true });
const performance = assignTo(new EventTarget(), { now: () => N.now(), mark(n, o) { return noted(new PerformanceMark(...arguments)); }, measure(n, a, b) {
  if (arguments.length === 0) throw new TypeError("Failed to execute 'measure' on 'Performance': 1 argument required, but only 0 present.");
  const dict = a && typeof a === 'object', o = dict ? a : { start: a, end: b }, no = (t, k) => { t = `Failed to execute 'measure' on 'Performance': ${t}`; throw k ? new DOMException(t, k) : new TypeError(t); };
  if (dict && Object.keys(a).length) { if (b !== undefined) no('If a non-empty PerformanceMeasureOptions object was passed, |end_mark| must not be passed.'); if (a.start === undefined && a.end === undefined) no("If a non-empty PerformanceMeasureOptions object was passed, at least one of its 'start' or 'end' properties must be present."); if (a.start !== undefined && a.end !== undefined && a.duration !== undefined) no("If a non-empty PerformanceMeasureOptions object was passed, it must not have all of its 'start', 'duration', and 'end' properties defined"); }
  const at = x => { if (typeof x === 'number' && dict) { if (!(x >= 0)) no('A time stamp cannot be negative.'); return x; } const m = marks.findLast(m => m.name === String(x) && m.entryType === 'mark'); if (m) return m.startTime; if (!bare && x in performance.timing) { const t = performance.timing[x]; if (!t) no(`'${x}' is empty: either the event hasn't happened yet, or it would provide cross-origin timing information.`, 'InvalidAccessError'); return t - performance.timing.navigationStart; } throw new DOMException(`Failed to execute 'measure' on 'Performance': The mark '${x}' does not exist.`, 'SyntaxError'); };
  const e = o.end != null ? at(o.end) : o.start != null && o.duration != null ? at(o.start) + o.duration : N.now(), s = o.start != null ? at(o.start) : o.duration != null ? e - o.duration : 0, m = Object.create(PerformanceMeasure.prototype); hide(m, '_e', { name: String(n), entryType: 'measure', startTime: s, duration: e - s, detail: structuredClone(o.detail ?? null) }); return noted(m);
}, clearMarks(n) { marks = marks.filter(m => m.entryType !== 'mark' || n !== undefined && m.name !== n); }, clearMeasures(n) { marks = marks.filter(m => m.entryType !== 'measure' || n !== undefined && m.name !== n); }, clearResourceTimings() { look(); files = []; arm(); }, setResourceTimingBufferSize(n) { look(); room = n >>> 0; arm(); }, getEntries: () => allEntries().sort(byStart), getEntriesByName(n, t) { return ofName(allEntries(), n, t).sort(byStart); }, getEntriesByType(t) { return ofType(allEntries(), t).sort(byStart); }, toJSON() { return bare ? { timeOrigin: performance.timeOrigin } : { timeOrigin: performance.timeOrigin, timing: performance.timing, navigation: performance.navigation, interactionCount: acts }; } });
prop(performance, 'timeOrigin', () => N.born());
if (!bare) { performance.eventCounts = eventCounts; prop(performance, 'interactionCount', () => acts); }
// The same as `visit` by the clock on the wall. 0 stays that where it means that something has not happened.
performance.timing = {}; for (const k of 'navigationStart unloadEventStart unloadEventEnd redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd secureConnectionStart requestStart responseStart responseEnd domLoading domInteractive domContentLoadedEventStart domContentLoadedEventEnd domComplete loadEventStart loadEventEnd'.split(' ')) prop(performance.timing, k, () => { const t = k === 'navigationStart' ? 0 : k === 'domLoading' ? N.begun() : pageNow()[k]; return t || !/^(unload|redirect|secure|dom[A-Z]|load|response)/.test(k) ? Math.round(N.born() + t) : 0; });
performance.navigation = { get type() { return N.opened(); }, get redirectCount() { return pageNow().redirectCount; } };
// Locks hold within the document only.
const locks = new Map(), nextLock = n => { const l = locks.get(n); if (!l) return; while (l.q.length) { const r = l.q[0]; if (l.on.size && (r.mode === 'exclusive' || [...l.on][0].mode === 'exclusive')) return; l.q.shift(); l.on.add(r); r.go({ name: n, mode: r.mode }); } if (!l.on.size) locks.delete(n); };
async function takeLock(n, o, f) {
  n = String(n); if (typeof o === 'function') { f = o; o = {}; } if (typeof f !== 'function') throw new TypeError("Failed to execute 'request' on 'LockManager': parameter 2 is not of type 'Function'."); o = o || {}; const mode = o.mode ?? 'exclusive', sig = o.signal;
  if (mode !== 'exclusive' && mode !== 'shared') throw new TypeError(`The provided value '${mode}' is not a valid enum value of type LockMode.`); if (n[0] === '-') throw new DOMException("Names cannot start with '-'.", 'NotSupportedError'); if (sig) sig.throwIfAborted();
  if (!locks.has(n)) locks.set(n, { q: [], on: new Set() }); const l = locks.get(n), r = { mode }, got = new Promise((ok, no) => { r.go = ok; r.no = no; }), lost = new Promise((_, no) => { r.lose = no; }); lost.catch(() => { });
  if (o.steal) { for (const x of l.on) x.lose(new DOMException("Lock broken by another request with the 'steal' option.", 'AbortError')); l.on.clear(); l.q.unshift(r); } else l.q.push(r);
  nextLock(n); if (o.ifAvailable && !l.on.has(r)) { l.q.splice(l.q.indexOf(r), 1); return f(null); }
  const stop = () => { const i = l.q.indexOf(r); if (i >= 0) { l.q.splice(i, 1); r.no(sig.reason); nextLock(n); } }; if (sig) sig.addEventListener('abort', stop);
  try { const k = await got; return await Promise.race([f(k), lost]); } finally { if (sig) sig.removeEventListener('abort', stop); if (l.on.delete(r)) nextLock(n); }
}
// Pages may offer themselves for some kinds of addresses. No page is taken up on it, but what cannot be is told.
const handlerAt = (s, u) => {
  s = low(String(s)); u = String(u); if (!/^web\+[a-z]+$/.test(s) && !/^(bitcoin|ftp|ftps|geo|im|irc|ircs|magnet|mailto|matrix|mms|news|nntp|openpgp4fpr|sftp|sip|sms|smsto|ssh|tel|urn|webcal|wtai|xmpp)$/.test(s)) throw new DOMException(`The scheme '${s}' doesn't belong to the scheme allowlist. Please prefix non-allowlisted schemes with the string 'web+'.`, 'SecurityError');
  if (!u.includes('%s')) throw new DOMException(`The url provided ('${u}') does not contain '%s'.`, 'SyntaxError'); let a; try { a = new URL(u, document.baseURI); } catch { throw new DOMException(`The url provided ('${u}') is not valid.`, 'SyntaxError'); }
  if (!/^https?:$/.test(a.protocol) || a.origin !== N.origin()) throw new DOMException('Can only register custom handler in the document\'s origin.', 'SecurityError');
};
const navigator = Object.create(Navigator.prototype), langs = Object.freeze(N.langs());
def(Navigator.prototype, { userAgent: N.ua, appVersion: N.ua.replace('Mozilla/', ''), appName: 'Netscape', appCodeName: 'Mozilla', product: 'Gecko', productSub: '20100101', oscpu: /\(([^)]*)\)/.exec(N.ua)?.[1] ?? N.system, vendor: '', vendorSub: '', platform: N.system, language: langs[0], languages: langs, cookieEnabled: true, onLine: true, hardwareConcurrency: N.cores, deviceMemory: 4, maxTouchPoints: 0, doNotTrack: null, webdriver: N.headless, pdfViewerEnabled: false, plugins: [], mimeTypes: [], globalPrivacyControl: false, userActivation: { get isActive() { return N.touched(); }, get hasBeenActive() { return N.touched(); } }, mediaCapabilities,
  javaEnabled() { return false; }, unregisterProtocolHandler(s, u) { handlerAt(s, u); }, taintEnabled() { return false; }, sendBeacon(u, d = null) { if (!/^https?:/.test(new URL(String(u), document.baseURI).href)) throw new TypeError("Failed to execute 'sendBeacon' on 'Navigator': Beacons are only supported over HTTP(S)."); try { fetch(u, { method: 'POST', body: d, keepalive: true, mode: d instanceof Blob && !/^(|text\/plain|multipart\/form-data|application\/x-www-form-urlencoded)(;|$)/.test(d.type) ? 'cors' : 'no-cors', credentials: 'include' }, BEACON).catch(() => { }); return true; } catch { return false; } }, vibrate() { return false; }, getGamepads() { return []; }, registerProtocolHandler(s, u) { handlerAt(s, u); },
  clipboard: { writeText: async t => { if (!N.copy(String(t))) throw new DOMException('Write permission denied.', 'NotAllowedError'); }, readText: () => Promise.reject(new DOMException('Read permission denied.', 'NotAllowedError')), write: () => Promise.reject(new DOMException('Not supported', 'NotAllowedError')) }, permissions: { query: permQuery }, ...bare ? null : { credentials: Object.create(CredentialsContainer.prototype) }, storage: { estimate: () => storageUse(), persist: () => Promise.resolve(true), persisted: () => Promise.resolve(true), getDirectory: () => ownRoot() }, locks: { request(n, o, f) { return takeLock(n, o, f); }, query: async () => { const l = k => [...locks].flatMap(([name, l]) => [...l[k]].map(r => ({ name, mode: r.mode, clientId: '' }))); return { held: l('on'), pending: l('q') }; } },
  mediaDevices: assignTo(new EventTarget(), { enumerateDevices: () => Promise.resolve([]), getSupportedConstraints: () => ({}), getUserMedia: async (o = undefined) => { const at = "Failed to execute 'getUserMedia' on 'MediaDevices': "; if (o != null && typeof o !== 'object' && typeof o !== 'function') throw new TypeError(at + "The provided value is not of type 'MediaStreamConstraints'."); if (!o?.audio && !o?.video) throw new TypeError(at + 'At least one of audio and video must be requested'); throw new DOMException('Requested device not found', 'NotFoundError'); } }), geolocation: { getCurrentPosition(ok, no) { if (no) setTimeout(() => no({ code: 1, message: 'User denied Geolocation' }), 0); }, watchPosition() { return 0; }, clearWatch() { } } });
// A worker is no window that could be asked these.
if (bare) for (const k of 'productSub vendor vendorSub oscpu taintEnabled javaEnabled sendBeacon cookieEnabled registerProtocolHandler unregisterProtocolHandler getGamepads vibrate maxTouchPoints pdfViewerEnabled'.split(' ')) delete Navigator.prototype[k];
const screen = Object.create(Screen.prototype);
def(Screen.prototype, { get width() { return N.view(2); }, get height() { return N.view(3); }, get availWidth() { return N.view(2); }, get availHeight() { return N.view(3); }, availLeft: 0, availTop: 0, colorDepth: 24, pixelDepth: 24, orientation: assignTo(new EventTarget(), { type: 'landscape-primary', angle: 0, lock: () => Promise.reject(new DOMException('Not supported', 'NotSupportedError')), unlock() { } }) });
__CRYPTO__
__WASM__
__XPATH__
const mqls = new Set();
class MediaQueryList extends EventTarget { constructor(q) { super(); hide(this, '_q', q = N.mediaList(q).join(', ')); hide(this, '_m', N.media(q)); mqls.add(new WeakRef(this)); } get media() { return this._q; } get matches() { return N.media(this._q); } addListener(f) { this.addEventListener('change', f); } removeListener(f) { this.removeEventListener('change', f); } _listens() { strong.add(this); } }
const strong = new Set();
addHandlers(MediaQueryList.prototype, ['change']);
function stubWindow(el) {
  // An empty frame has no page. Scripts that poke at it get an inert document.
  const d = impl.createHTMLDocument(''), go = u => N.frameGo(el[I], goal(u)), own = () => N.connected(el[I]) && N.frame(el[I]), loc = { get href() { return 'about:blank'; }, set href(u) { go(u); }, replace: go, assign: go, toString: () => 'about:blank' };
  // It may have got a page since script asked for this.
  const w = assignTo(new EventTarget(), { document: d, navigator, parent: G, top: G, console: G.console, setTimeout: pageTimeout, clearTimeout, setInterval: pageInterval, clearInterval: clearTimeout, eval: G.eval, Array, Object, JSON, Date, Math, Function, String, Promise, fetch, name: el.getAttribute('name') || '', closed: false, status: '', length: 0, frameElement: el, postMessage(...a) { const id = own(); if (id) windowOf(id).postMessage(...a); } }); Object.defineProperty(w, 'location', { get: () => loc, set: go });
  // Globals a fresh about:blank frame exposes before any page of its own loads.
  for (const k of Object.getOwnPropertyNames(G)) if (!(k in w)) try { Object.defineProperty(w, k, { value: /^on/.test(k) ? null : G[k], writable: true, configurable: true }); } catch { }
  Object.defineProperty(w, Symbol.toStringTag, { value: 'Window', configurable: true });
  w.window = w.self = w.frames = w; blankDoc(d, w); return w;
}
function blankDoc(d, w) {
  const own = (k, v) => Object.defineProperty(d, k, { value: v, configurable: true, writable: true });
  own('write', () => { }); own('writeln', () => { }); own('close', () => { }); own('open', () => d); own('readyState', 'complete'); own('cookie', ''); own('defaultView', w); hide(d, '_place', w.location);
}
// Same-origin bridge to documents of other windows in this process. Native code checks both
// windows' origins on every call, so what is on this side is only the shape of objects and calls.
// A page may replace the methods of maps with those of a frame, which are looked up in these maps.
const brMethods = C => { const l = []; for (const k of ['get', 'set', 'has', 'delete', 'add', 'keys']) if (C.prototype[k]) l.push(k, C.prototype[k]); return l; };
const brMap = (C, l = brMethods(C)) => { const m = new C(); for (let i = 0; i < l.length; i += 2) hide(m, l[i], l[i + 1]); return m; };
const brRefs = brMap(WeakMap), brWinFns = brMap(Map), brShown = brMap(WeakSet), brDeref = WeakRef.prototype.deref;
const brObjs = brMap(Map), brIds = brMap(WeakMap), brCbs = brMap(Map), brCbIds = brMap(WeakMap), brWraps = brMap(Map), brStates = brMap(Map), brBack = brMap(WeakMap), brMoves = brMap(WeakMap);
// The window whose question is being answered.
let brFrom = 0, brMost = 20000;
// What the language itself brings along is the same in every window, and has to work on the original objects:
// scripts fetch `push` and the like from an empty frame, to have some that no one has changed. So those run here.
// Across go only their names, like `Array.prototype.push`; nothing is looked up before somebody asks for one.
const brRoots = 'Array ArrayBuffer BigInt BigInt64Array BigUint64Array Boolean DataView Date Error EvalError FinalizationRegistry Float32Array Float64Array Function Int16Array Int32Array Int8Array JSON Map Math Number Object Promise Proxy RangeError ReferenceError Reflect RegExp Set String Symbol SyntaxError TypeError URIError Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakRef WeakSet'.split(' ');
const { apply: brApply, construct: brConstruct, getOwnPropertyDescriptor: brDesc } = Reflect, brText = Function.prototype.toString, brTyped = Object.getPrototypeOf(Int8Array);
// The same for what a script of another window asks for: then only what a page may do is done, on what it may be done.
const { apply: brPageApply, construct: brPageNew, get: brSee, has: brThere } = F, brPageGet = (o, k) => brPageApply(brGet, undefined, [o, k]), brPageSet = (o, k, v) => brPageApply(brSet, undefined, [o, k, v]);
// Pages put functions of their own in the place of others, and those ask a frame for the original. They must not run
// while that is on its way, or it never ends: the bridge itself uses only what was there from the start.
const { keys: brKeys, hasOwn: brOwns, defineProperty: brDefine, getPrototypeOf: brProto, getOwnPropertyNames: brNamesOf } = Object, { get: brGet, set: brSet, ownKeys: brAllKeys, defineProperty: brPut, deleteProperty: brDrop, isExtensible: brOpen, setPrototypeOf: brSetProto } = Reflect, brIsArray = Array.isArray;
const brOf = f => (o, ...a) => brApply(f, o, a), brCut = brOf(String.prototype.split), brIncludes = brOf(Array.prototype.includes), brExec = brOf(RegExp.prototype.exec), brIs = (re, x) => brExec(re, x) !== null, brLive = r => r && brApply(brDeref, r, []);
const brEach = (l, f) => { const out = []; for (let i = 0; i < l.length; i++) if (i in l) out[i] = f(l[i]); out.length = l.length; return out; };
const brSyms = brMap(Map); for (const k of Object.getOwnPropertyNames(Symbol)) if (typeof Symbol[k] === 'symbol') brSyms.set(Symbol[k], k);
// These only pass on to a function what they are given, which may well be one of the frame.
const brPass = ['Function.prototype.call', 'Function.prototype.apply', 'Function.prototype.bind', 'Reflect.apply', 'Reflect.construct', 'Proxy', 'Proxy.revocable'];
const brOwnValue = (o, k) => { const d = o !== null && (typeof o === 'object' || typeof o === 'function') ? brDesc(o, k) : undefined; return d && d.value; };
const brFirst = assignTo(Object.create(null), Object.fromEntries(brRoots.map(r => [r, G[r]]))), brEvery = [...brRoots, 'TypedArray'], brRoot = r => r === 'TypedArray' ? brTyped : r in brFirst ? brFirst[r] : brOwnValue(G, r);
const brNative = (f, n) => typeof f === 'function' && brApply(brText, f, []) === `function ${n}() {\n    [native code]\n}`;
// Where a function with this name is: in a property called that, or as the getter of one if it is `get size`. The name of
// a symbol is in brackets. What `instanceof` asks is left to the window that it is about.
const brPart = n => { const m = brExec(/^(?:([gs]et) )?(?:\[Symbol\.(\w+)\]|(.+))$/, n); return m && m[2] !== 'hasInstance' ? { k: m[2] ? brFirst.Symbol[m[2]] : m[3], as: m[1] || 'value' } : null; };
const brUnder = (o, { k, as }) => { const d = o !== null && (typeof o === 'object' || typeof o === 'function') ? brDesc(o, k) : undefined; return d && brOwns(d, as) ? d[as] : undefined; };
// The name of one of these functions, if `f` is what this window has under it.
function brHome(f) {
  const n = brOwnValue(f, 'name');
  // Code made from text belongs to the window whose `Function` makes it.
  if (typeof n !== 'string' || n === 'Function' || !brNative(f, n)) return undefined;
  const p = brPart(n); if (!p) return undefined;
  if (brIncludes(brRoots, n) && brRoot(n) === f) return n;
  for (let i = 0; i < brEvery.length; i++) { const r = brEvery[i], o = brRoot(r); if (brUnder(o, p) === f) return r + '.' + n; if (brUnder(brOwnValue(o, 'prototype'), p) === f) return r + '.prototype.' + n; }
}
// Pages often put something else in the place of these, and then ask a frame for the original.
const brKept = brMap(Map); [['Function.prototype', 'toString call apply bind'], ['Object.prototype', 'hasOwnProperty isPrototypeOf propertyIsEnumerable toString'], ['JSON', 'parse stringify'], ...['Object', 'Reflect'].map(r => [r, Object.getOwnPropertyNames(G[r]).join(' ')]),
  // These change what they are given, which cannot be done to a copy in the frame.
  ...['Array', 'Map', 'Set', 'WeakMap', 'WeakSet'].map(r => [r + '.prototype', Object.getOwnPropertyNames(G[r].prototype).join(' ')])]
  .flatMap(([r, l]) => l.split(' ').map(k => [r + '.' + k, brOwnValue(r.split('.').reduce((o, x) => o[x], G), k)])).filter(e => typeof e[1] === 'function').forEach(e => brKept.set(e[0], e[1]));
for (const r of ['TypedArray', 'ArrayBuffer', 'DataView', 'Map', 'Set', 'RegExp', 'Symbol']) { const o = brRoot(r).prototype; for (const k of brAllKeys(o)) { const g = brDesc(o, k).get; if (g) brKept.set(`${r}.prototype.${g.name}`, g); } }
// The same for a method of the browser that was found in `o`, or for the getter or setter (`as`) of a property: it runs
// here for objects of this window, and only for them.
function brNear(o, k, as = 'value') {
  if (typeof k !== 'string') return undefined;
  for (; o !== null && o !== undefined; o = brProto(o)) if (brOwns(o, k)) {
    const c = brOwnValue(o, 'constructor'), n = c && brOwnValue(c, 'name'), name = as === 'value' ? k : as + ' ' + k;
    return typeof n === 'string' && n && brRoot(n) === c && brOwnValue(c, 'prototype') === o && brNative(brUnder(o, { k, as }), name) ? n + '.prototype.' + name : undefined;
  }
}
// Gives an answer that contains functions of the browser the names of those, if `f` has been asked for a property.
const brOwnDesc = Object.getOwnPropertyDescriptor, { __lookupGetter__: brGetter, __lookupSetter__: brSetter } = Object.prototype;
function brNamed(p, f, self, a) {
  const one = (v, o, k, as) => { if (v && v.__fn !== undefined && !v.home) v.near = brNear(o, k, as); };
  if (!p || typeof p !== 'object') return p;
  if (f === brOwnDesc || f === brDesc) { one(p.value, a[0], a[1], 'value'); one(p.get, a[0], a[1], 'get'); one(p.set, a[0], a[1], 'set'); }
  else if (f === brGetter || f === brSetter) one(p, self, a[0], f === brGetter ? 'get' : 'set');
  return p;
}
const brErrors = { Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }, brHas = Function.prototype[Symbol.hasInstance];
const brKind = home => ({ home, here: brHere(home), method: !!home && brIs(/\.prototype\.|\.[gs]et /, home), pass: brIncludes(brPass, home), changes: brIs(/^(Object|Reflect)\.(define|set|assign|freeze|seal|prevent)/, home), describes: brIs(/^(Object|Reflect)\.getOwnPropertyDescriptors?$/, home) });
// The one of this window for a function of another, unless the page has replaced it before it asked.
function brHere(home) {
  if (!home) return null;
  const m = brExec(/^([^.]+)(\.prototype)?(?:\.(.+))?$/, home), p = m && m[3] ? brPart(m[3]) : null; let f = brKept.get(home);
  if (!f && m) { f = brRoot(m[1]); if (m[2]) f = brOwnValue(f, 'prototype'); if (p) f = brUnder(f, p); }
  return m && (p || !m[2] && !m[3]) && brNative(f, m[3] || m[1]) ? f : null;
}
const brFnKey = (win, inst, id) => win + ':' + (inst || '') + ':' + id;
let brNext = 1, brCbNext = 1;
const brInst = Math.random().toString(36).slice(2) + Date.now().toString(36);
function brStore(v) {
  let id = brIds.get(v);
  if (id === undefined) {
    id = brNext++; brIds.set(v, id); brObjs.set(id, v);
    // The oldest ones go, but nodes that are in the page are known by their numbers over there for as long as they are.
    if (brObjs.size > brMost) { let n = 10000; for (const k of brObjs.keys()) { if (n-- <= 0) break; const o = brObjs.get(k); brObjs.delete(k); if (o[I] !== undefined && N.connected(o[I])) brObjs.set(k, o); else if (brIds.get(o) === k) brIds.delete(o); } brMost = brObjs.size + 10000; }
  }
  return id;
}
// What another window asks for is in use, and so it is one of the last to go.
const brFind = id => { if (id < 0) return id === LISTS ? brLists : id === RECORDS ? brRecords : undefined; const o = brObjs.get(id); if (o !== undefined && brObjs.size > 10000) { brObjs.delete(id); brObjs.set(id, o); } return o; };
const isCtor = f => { try { brConstruct(brFirst.String, [], f); return true; } catch { return false; } };
const isBigTA = v => typeof v.BYTES_PER_ELEMENT === 'number' && (typeof BigInt64Array !== 'undefined' && v instanceof BigInt64Array || typeof BigUint64Array !== 'undefined' && v instanceof BigUint64Array);
// A value sent to another window. Objects carry the window that owns them, so a receiver knows
// whether to look in its own table or wrap a proxy to the other window. Lists and plain objects are in `shared.js`; dates,
// maps and the like are copied. When `res` is true the value is an answer going back, and functions become native function
// handles. Else `res` is the number of the window that the value goes to: only that one may call it if it is a function.
// `c`: the message that it is a part of, `null` if everything has to stay where it is.
const brSeen = (l, v) => { for (; l; l = l.up) if (l.v === v) return true; return false; };
// What the bridge itself writes into what it sends, and reads on the other side.
const brWords = { __proto__: null }; for (const k of ['__p', '__win', '__winRef', '__sym', '__dt', '__re', '__ta', '__map', '__set', '__err', '__fn', '__cb', '__mine', '__o']) brWords[k] = true;
// The arrays of numbers that are copied across: no other class is made of what the other side names.
const brArrays = { __proto__: null }; for (const k of ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'Float16Array', 'Float32Array', 'Float64Array']) if (typeof G[k] === 'function') brArrays[k] = G[k];
// The class that a class extends.
const brAbove = (v, res, c) => { const p = F.shape(v, true) ? null : brProto(v); return typeof p === 'function' && p !== Function.prototype ? brPack(p, res, c) : undefined; };
function brPack(v, res, c, depth = 0) {
  if (v === null || v === undefined || typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean' || typeof v === 'bigint') return v;
  if (typeof v === 'symbol') { const k = brSyms.get(v); return k ? { __sym: k } : Symbol.keyFor(v) !== undefined ? { __sym: Symbol.keyFor(v), reg: 1 } : String(v); }
  const tag = brRefs.get(v);
  if (tag && tag.pid === undefined) return tag.id === undefined ? { __winRef: tag.win } : { __o: tag.id, __w: tag.win, __i: tag.inst, m: tag.m };
  const to = c ? c.to : res === true ? brFrom : res;
  if (typeof v === 'function') {
    // One that is from there anyway.
    const back = brBack.get(v); if (back && back.win === to) return { __mine: back.cb, __i: back.inst };
    // What is in something has to be the same function whenever somebody looks into that.
    if (res === true || c) {
      // Include the constructor's own keys, without evaluating getters or walking cycles
      // such as Function.prototype.constructor. The receiver reads each value on demand.
      const ctor = isCtor(v), keys = ctor || v === Function.prototype ? brNamesOf(v) : [];
      if (keys.length > 128) keys.length = 128;
      return { __fn: brStore(v), __w: N.win, __i: brInst, name: String(v.name || ''), len: typeof v.length === 'number' ? v.length : 0, ctor, keys, home: brHome(v), up: ctor ? brAbove(v, res, c) : undefined };
    }
    let id = brCbIds.get(v);
    if (id === undefined) {
      id = brCbNext++; brCbIds.set(v, id); brCbs.set(id, { f: v, to: { __proto__: null } });
      if (brCbs.size > 8000) { let n = 4000; for (const k of brCbs.keys()) { if (n-- <= 0) break; brCbs.delete(k); } }
    }
    // Who has been given it: a number alone is easy to guess.
    const f = brCbs.get(id); if (f) f.to[res] = true;
    return { __cb: id, __w: N.win, __i: brInst };
  }
  if (tag) {
    const { st } = tag; if (tag.over) brKeep(tag);
    if (!tag.gone) {
      if (to === st.win) return { __p: tag.s.n, __w: st.win, __i: st.inst, j: tag.j };
      // The window that it is of has to know who else has it.
      const v = brThird(tag, to, c === null || c !== undefined && (c.far || c.left <= 0 || depth > 10), c); if (v !== undefined) { if (c) brAlong(c, v); return v; }
    }
  }
  if (v === G) return { __win: N.win };
  if (v === document) return { __o: 0, __w: N.win, __i: brInst };
  const how = brKindOf(v); if (how >= 0) return brGive(v, res, c, depth, how);
  if (v instanceof Date) return { __dt: +v };
  if (v instanceof RegExp) return { __re: [v.source, v.flags] };
  if (typeof v.BYTES_PER_ELEMENT === 'number' && !isBigTA(v) && !(v instanceof DataView)) return v.length <= 262144 ? { __ta: v.constructor.name, d: Array.from(v) } : { __o: brStore(v), __w: N.win, __i: brInst };
  const map = v instanceof Map, ref = () => ({ __o: brStore(v), __w: N.win, __i: brInst, f: 0, a: 0, m: brMoves.get(v) });
  if ((map || v instanceof Set) && v.size <= 4096) {
    if (c === null || depth > 10 || c && brSeen(c.up, v)) return ref();
    const own = c === undefined, l = []; c ??= brShot(res); c.up = { v, up: c.up };
    for (const x of v) l[l.length] = map ? [brPack(x[0], res, c, depth + 1), brPack(x[1], res, c, depth + 1)] : brPack(x, res, c, depth + 1);
    c.up = c.up.up; if (own && c.l.length === 0) brShots.delete(c.n); return map ? { __map: l } : { __set: l };
  }
  if (v instanceof Error) return { __err: [String(v.name || 'Error'), String(v.message || ''), N.win, v instanceof DOMException] };
  return ref();
}
// The other half of brPack, in whichever window received the value.
// `shot` and `held`: what keeps the things of a message, see `brTaken`.
function brUnpack(v, shot, held) {
  if (v === null || v === undefined || typeof v !== 'object') return v;
  if (v.__p !== undefined) return brTaken(v, shot, held);
  if (brIsArray(v)) { held ??= { __proto__: null }; return brEach(v, x => brUnpack(x, shot, held)); }
  if (v.__win !== undefined) return v.__win === N.win ? G : windowOf(v.__win);
  if (v.__winRef !== undefined) return v.__winRef === N.win ? G : windowOf(v.__winRef);
  if (v.__sym !== undefined) return v.reg ? Symbol.for(v.__sym) : Symbol[v.__sym];
  if (v.__dt !== undefined) return new Date(v.__dt);
  if (v.__re !== undefined) return new RegExp(v.__re[0], v.__re[1]);
  if (v.__ta !== undefined) return new (typeof v.__ta === 'string' && brArrays[v.__ta] || brArrays.Uint8Array)(v.d || []);
  if (v.__map !== undefined) { held ??= { __proto__: null }; const o = new Map(); for (const e of v.__map || NIL) o.set(brUnpack(e[0], shot, held), brUnpack(e[1], shot, held)); return o; }
  if (v.__set !== undefined) { held ??= { __proto__: null }; const o = new Set(); for (const e of v.__set || NIL) o.add(brUnpack(e, shot, held)); return o; }
  if (v.__err !== undefined) { const [n, t, w, dom] = v.__err, e = dom ? new DOMException(t, n) : new (brOwns(brErrors, n) ? brErrors[n] : Error)(t); if (e.name !== n) hide(e, 'name', n); return brClassed(e, w); }
  if (v.__fn !== undefined) {
    const key = brFnKey(v.__w, v.__i, v.__fn);
    let f = brLive(brWinFns.get(key));
    if (!f) {
      f = N.frameFn(v.__w, v.__fn, v.name || '', v.len || 0, !!v.ctor, v.__i || '');
      const st = { win: v.__w, owner: windowOf(v.__w), inst: v.__i, id: v.__fn, name: v.name, ...brKind(v.home), near: v.near ? brHere(v.near) : null };
      brRefs.set(f, st);
      if (st.here && v.ctor) brDefine(f, Symbol.hasInstance, { value: function (x) { return brApply(brHas, this === f ? st.here : this, [x]) || this === f && brOfThere(st, x); } });
      for (let i = 0, l = v.keys || []; i < l.length; i++) if (!brOwns(f, l[i]) && l[i] !== 'arguments' && l[i] !== 'caller') brShow(f, l[i]);
      if (v.home !== 'Function.prototype') { const P = v.up !== undefined ? brUnpack(v.up) : brFunctions(v.__w, v.__i); if (typeof P === 'function') brSetProto(f, P); }
      brWinFns.set(key, new WeakRef(f));
      if (brWinFns.size > 8000) brWinFns.delete(brWinFns.keys().next().value);
    }
    return f;
  }
  if (v.__mine !== undefined) { const c = v.__i === brInst ? brCbs.get(v.__mine) : undefined; return c && c.f; }
  if (v.__cb !== undefined) {
    // The document that it is of goes along: the next one in that window counts its functions from one again.
    const key = v.__w + ':' + v.__i + ':' + v.__cb;
    let f = brWraps.get(key);
    if (!f) {
      const owner = v.__w, cid = v.__cb, inst = v.__i;
      f = function (...a) {
        const r = brAsk(owner, { op: 'cb', i: inst, cb: cid, self: brPack(this, owner), args: brEach(a, x => brPack(x, owner)) });
        return brVal(r);
      };
      brWraps.set(key, f); brBack.set(f, { win: owner, inst, cb: cid });
      if (brWraps.size > 8000) brWraps.delete(brWraps.keys().next().value);
    }
    return f;
  }
  if (v.__o !== undefined) {
    if (v.__w === N.win) return v.__i !== brInst ? undefined : v.__o === 0 ? document : brFind(v.__o);
    const st = brState(v.__w, v.__i);
    if (v.__o === 0) return st.doc; if (v.__o < 0) return brBase(st, v.__o === LISTS);
    let p = typeof v.__o === 'string' ? brAgain(st, v.__o, v.m) : st.objs[v.__o];
    if (!p) { p = brMakeProxy(st, { o: v.__o }, !!v.a, !!v.f); st.objs[v.__o] = p; if (v.m !== undefined) brRefs.get(p).m = v.m; }
    return p;
  }
  held ??= { __proto__: null }; const o = {}, l = brKeys(v); for (let i = 0; i < l.length; i++) o[l[i]] = brUnpack(v[l[i]], shot, held); return o;
}
// What is behind the functions of a window: its own `Function.prototype`.
const brFunctions = (win, inst) => {
  const st = brState(win, inst); if (st.fp === undefined) { st.fp = null; const r = brAsk(win, { op: 'functions', i: inst }); if (r && r.ok) {
    const P = brUnpack(r.v); brDefine(P, 'arguments', brDesc(Function.prototype, 'arguments')); brDefine(P, 'caller', brDesc(Function.prototype, 'caller')); brSetProto(P, brBase(st, false)); st.fp = P;
  } }
  return st.fp;
};
// A property of a function of another window, read and written over there.
function brShow(f, k) {
  const st = brRefs.get(f), spec = { o: st.id };
  const get = () => brGetProp(st, spec, k); brShown.add(get);
  brDefine(f, k, { configurable: k !== 'prototype', get, set: x => brSetProp(st, spec, k, x) });
}
const brLines = e => { const out = []; try { const l = brCut(`${e.stack}`, '\n'); for (let i = 0; i < l.length; i++) if (brIs(/^ +at /, l[i])) out[out.length] = l[i]; } catch { } return out; };
// `calls` are those that led to it in the other window, in front of what led there.
function brError(name, msg, calls) {
  const C = brOwns(brErrors, name) && brErrors[name];
  if (!C) return new DOMException(msg || '', name);
  const e = new C(msg);
  if (calls && calls.length) { const l = brLines(e); if (l[0] === calls[calls.length - 1]) calls.length--; let t = `${name}${msg ? ': ' + msg : ''}`; for (let i = 0; i < calls.length; i++) t += '\n' + calls[i]; for (let i = 0; i < l.length; i++) t += '\n' + l[i]; e.stack = t; }
  return e;
}
// `st`: the window whose function has been called.
function brVal(r, st) { if (r && r.ok === true) return brUnpack(r.v); if (r && r.name) throw brFail(r, st); }
const brGetProp = (st, spec, k) => brVal(brAsk(st.win, { op: 'get', i: st.inst, t: spec, k }));
function brSetProp(st, spec, k, v) {
  const r = brAsk(st.win, { op: 'set', i: st.inst, t: spec, k, v: brPack(v, st.win) });
  if (r && r.name) throw brFail(r);
  return true;
}
// What stands for something in another window. Once that has come here (`moves.js`), it is an ordinary object: `on` has what
// its kind does by itself.
// Else what it has, and what is behind it, is what the other window says. Not once a page has closed it, as the engine then
// only takes what is here.
const brAsks = (t, me) => me.on === null && me.id > 0 && !me.fn && !brIsArray(t) && brOpen(t), brQuery = (me, op, k, v) => brAsk(me.win, { op, i: me.inst, t: me.t, k, v });
const brPlain = {}, brTraps = {
  get(t, k, r) {
    const me = t[ME]; if (me.on !== null) return me.on.get ? me.on.get(t, k, r) : brSee(t, k, r);
    if (me.id < 0) return brInherited(me, k, r);
    if (typeof k === 'symbol') {
      if (k === Symbol.toStringTag) return brVal(brAsk(me.win, { op: 'tag', i: me.inst, t: me.t }));
      if (k === Symbol.iterator) return function* () { const n = brGetProp(me.st, me.t, 'length') || 0; for (let i = 0; i < n; i++) yield brGetProp(me.st, me.t, String(i)); };
      return undefined;
    }
    if (me.id === 0 && k === 'defaultView') return N.winAlive(me.win) ? windowOf(me.win) : null;
    return brGetProp(me.st, me.t, k);
  },
  set(t, k, v, r) { const me = t[ME]; return me.on !== null ? brSet(t, k, v, r) : me.id < 0 && r !== me.st.objs[me.id] ? brSet(brNone, k, v, r) : brSetProp(me.st, me.t, k, v); },
  has(t, k) { const me = t[ME]; return me.id < 0 ? typeof k === 'symbol' ? k === brIter && me.id === LISTS : brKnown(me, k) !== 0 : me.on !== null ? me.on.has ? me.on.has(t, k) : brThere(t, k) : typeof k === 'string' && !!brVal(brAsk(me.win, { op: 'has', i: me.inst, t: me.t, k })); },
  ownKeys(t) {
    const me = t[ME], { on } = me, r = brAsks(t, me) ? brQuery(me, 'keys') : null, l = r !== null && r.ok ? r.v : null;
    if (l !== null) { const own = brAllKeys(t); for (let i = 0; i < own.length; i++) if (!brIncludes(l, own[i])) l[l.length] = own[i]; return l; }
    return on !== null && on.ownKeys ? on.ownKeys(t) : brAllKeys(t);
  },
  getOwnPropertyDescriptor(t, k) {
    const me = t[ME], { on } = me;
    // The engine only lets a proxy say that something cannot be deleted if what is behind it has the same.
    if (typeof k === 'string' && !brOwns(t, k) && brAsks(t, me)) { const d = brVal(brQuery(me, 'desc', k)); if (d !== undefined) d.configurable = true; return d; }
    if (me.id < 0 && !brOwns(t, k) && brNames[me.id][k] === 1) return { value: brInherited(me, k), writable: true, enumerable: false, configurable: true }; return on !== null && on.getOwnPropertyDescriptor ? on.getOwnPropertyDescriptor(t, k) : brDesc(t, k);
  },
  getPrototypeOf(t) { const me = t[ME], r = brAsks(t, me) ? brQuery(me, 'proto') : null; return r !== null && r.ok ? brUnpack(r.v) ?? null : brProto(t); },
  deleteProperty(t, k) { const me = t[ME]; return brDrop(t, k) && (typeof k !== 'string' || !brAsks(t, me) || brVal(brQuery(me, 'delete', k)) !== false); },
  defineProperty(t, k, d) {
    const me = t[ME], { on } = me;
    if (typeof k === 'string' && brAsks(t, me)) return brVal(brQuery(me, 'define', k, brPack(d, me.win))) !== false && (d.configurable !== false || brPut(t, k, d));
    return on !== null && on.defineProperty ? on.defineProperty(t, k, d) : Reflect.defineProperty(t, k, d);
  },
  apply(t, self, args) {
    const me = t[ME]; if (!me.fn) throw new TypeError('not a function');
    return brVal(brAsk(me.win, { op: 'callFn', i: me.inst, fn: { __o: me.id, __w: me.win, __i: me.inst }, self: brPack(self, me.win), args: brEach(args, a => brPack(a, me.win)) }));
  },
};
function brMakeProxy(st, spec, isArr, isFn) {
  const base = isFn ? function () { } : isArr ? [] : {}, me = { id: spec === 'doc' ? 0 : spec.o, win: st.win, inst: st.inst, st, t: spec, on: null, fn: isFn };
  base[ME] = base[TO] = me; const p = new Proxy(base, brTraps);
  brRefs.set(p, me);
  return p;
}
function brState(win, inst) {
  let st = brLive(brStates.get(win));
  if (!st || (inst !== undefined && st.inst !== inst)) {
    st = brShare({ win, owner: windowOf(win), inst, doc: null, objs: { __proto__: null } });
    st.doc = brMakeProxy(st, 'doc', false, false);
    brStates.set(win, new WeakRef(st));
  }
  return st;
}
// Whether something can only be dealt with in its own window. A function of the language works here by itself, and
// keeps here what a script gives it.
const brFar = x => { const r = brRefs.get(x); return r !== undefined && !r.here; };
// Runs a function of another window: over there, or here if it is one of the language and so is its object, or it is of this window.
// Up to where `here` runs, this must use nothing that a page can replace: it might be what is running.
function winFnCall(win, id, isNew, thisVal, argsArr, inst) {
  const ref = brWinFns.get(brFnKey(win, inst, id)), st = ref && brRefs.get(brApply(brDeref, ref, [])), here = st && st.here;
  let to = { win, inst };
  if (here) {
    const first = st.method ? thisVal : argsArr[0], of = first ? brRefs.get(first) : undefined, shared = of !== undefined && of.pid !== undefined;
    if (shared && !isNew && st.method) { const r = brGrow(of, st.home, here, argsArr); if (r !== undefined) return brVal(r); }
    // What such a function had from the start is described over there.
    const as = st.describes && of && of.here && (argsArr.length < 2 ? !of.changed : brShown.has(brDesc(first, argsArr[1])?.get));
    if (st.pass || shared || !(of && !of.here) && !as) {
      // It has to stay the same one from now on, as long as its window is known.
      // `this` is what `new` was used on: that function itself, or a class that extends it.
      const own = st.method ? null : brRefs.get(thisVal)?.here, r = isNew ? brPageNew(here, argsArr, own || thisVal) : brPageApply(here, own || thisVal, argsArr);
      // Not if it could not be done, which is an error.
      if (st.changes && of && of.here && !of.changed) { of.changed = true; const w = brRefs.get(of.owner); if (w) w.own = { f: first, next: w.own }; }
      return r;
    }
    // Else in the window that the object is from, which has this function as well.
    if (!isNew) to = of;
  } else if (st && st.near && !isNew && (typeof thisVal === 'object' && thisVal !== null || typeof thisVal === 'function') && !brRefs.has(thisVal)) return brPageApply(st.near, thisVal, argsArr);
  if (st && st.name === 'dispatchEvent' && !isNew && argsArr[0] instanceof Event && foreign(thisVal)) return farSend(thisVal, foreign(thisVal), argsArr[0]);
  // Most functions are called on their window, like `parent.f()`.
  const on = thisVal === undefined ? undefined : brRefs.get(thisVal), there = on !== undefined && on.id === undefined && on.pid === undefined && on.win === to.win;
  const req = { op: 'winFn', i: to.inst || undefined, fn: { o: id }, home: to.win === win ? undefined : st.home, isNew: !!isNew, self: there ? undefined : brPack(thisVal, to.win), args: brEach(argsArr, x => brPack(x, to.win)) }; if (there) req.there = true;
  const r = brVal(brAsk(to.win, req), isNew ? undefined : brState(to.win, to.inst));
  // What a function has got over there can be seen here as well.
  const f = argsArr[0], k = argsArr[1];
  if (st && typeof f === 'function' && brFar(f) && brIncludes(['Object.defineProperty', 'Reflect.defineProperty', 'Reflect.set', 'Object.defineProperties', 'Object.assign'], st.home))
    brEach(typeof k === 'object' && k ? brKeys(k) : [k], n => { if (typeof n === 'string' && n !== 'prototype') brShow(f, n); });
  if (st && typeof f === 'function' && brFar(f) && brIs(/^(Object|Reflect)\.setPrototypeOf$/, st.home)) Object.setPrototypeOf(f, k);
  return r;
}
// What a script on the other side runs. Everything here touches this window's own objects.
const brTarget = t => { if (t === 'doc') return document; if (t === 'win') return G; if (t && t.s !== undefined) { const c = brShots.get(t.s); return c !== undefined && c.to === brFrom ? c.l[t.j] : undefined; } const o = t ? brFind(t.o) : undefined; return o === undefined || t.p === undefined ? o : o[TO] === undefined ? farParts[t.p](o) : t.p === 'words' ? farAsk(o, 'classList', 0) : farAsk(o, 'getContext', 2, '2d'); };
// `from` is the number of the window that asks, as the native side knows it.
function bridgeEntry(req, from) {
  const was = brFrom, asker = brAsker; brFrom = from;
  try {
    if (!req || typeof req !== 'object') return { ok: false };
    brAsker = req.u || 0; if (req.z !== undefined && req.op !== 'left') brLetGo(req.z, from);
    // Other scripts have run since those of this window were last there.
    const how = brOps[req.op]; if (brUsed && how & isLoud) brEnd();
    if (how & ofNodes) return farEntry(req, from);
    if (how & ofShared) return brAnswer(req, from);
    if (req.op === 'info') return { ok: true, v: { i: brInst, url: document.URL, base: document.baseURI, origin: N.origin(), ready: document.readyState } };
    if (req.op === 'winFn') {
      if (req.i !== undefined && req.i !== brInst) return { ok: false };
      const f = req.home ? brHere(req.home) : brFind(req.fn && req.fn.o);
      if (typeof f !== 'function') return { ok: false, name: 'TypeError', message: 'not a function' };
      const a = brEach(req.args || [], x => brUnpack(x)), self = req.there === true ? G : brUnpack(req.self), { home } = req;
      // A list that simply gets longer or shorter runs nothing.
      const q = home !== undefined && brGrowers.get(home) === f && req.home !== 'Array.prototype.sort' && brIsArray(self) && !(F.shape(self) & (TRAPS | UNUSUAL));
      const out = req.isNew ? brPageNew(f, a) : brPageApply(f, self, a);
      const v = brNamed(home !== undefined && brNew.has(f) ? brGift(out, true) : brPack(out, true), f, self, a); return q ? { ok: true, v, q } : { ok: true, v };
    }
    if (req.t !== 'win' && req.t !== 'doc' && req.i !== undefined && req.i !== brInst) return { ok: false };
    if (req.op === 'functions') return { ok: true, v: brPack(Function.prototype, true) };
    if (req.op === 'cb') {
      // Only the window that this document has given the function to may run it.
      const c = req.i === brInst ? brCbs.get(req.cb) : undefined, f = c && c.to[from] === true ? c.f : undefined;
      return { ok: true, v: f ? brPack(brPageApply(f, req.self !== undefined ? brUnpack(req.self) : undefined, brEach(req.args || [], x => brUnpack(x))), true) : undefined };
    }
    const obj = brTarget(req.t);
    if (obj === undefined || obj === null) return noObj(req.t);
    if (req.op === 'port') return obj instanceof MessagePort ? { ok: true, v: obj._leave() } : { ok: false };
    if (req.op === 'blob') return obj instanceof File ? { ok: true, v: ['file', blobTo(obj), obj.type, obj.name, obj.lastModified] } : obj instanceof Blob ? { ok: true, v: ['blob', blobTo(obj), obj.type] } : { ok: false };
    if (req.op === 'keys') { const l = [], all = brAllKeys(obj); for (let i = 0; i < all.length; i++) if (typeof all[i] === 'string') l[l.length] = all[i]; return { ok: true, v: l, s: F.shape(obj, true) }; }
    if (req.op === 'desc') {
      const d = brDesc(obj, req.k); if (!d) return { ok: true };
      // Objects stay here, however deep they are: who only wants to know what there is must not get a copy of it all.
      const v = {}, l = brKeys(d); for (let i = 0; i < l.length; i++) v[l[i]] = brPack(d[l[i]], true, null, 11);
      return { ok: true, v: brNamed(v, brDesc, null, [obj, req.k]), s: F.shape(obj, true) };
    }
    if (req.op === 'proto') return { ok: true, v: brPack(brProto(obj), true), s: F.shape(obj, true) };
    if (req.op === 'define') { const q = !F.shape(obj, true); return { ok: true, v: brPageApply(brPut, undefined, [obj, req.k, brUnpack(req.v)]), q }; }
    if (req.op === 'delete') { const q = !F.shape(obj, true); return { ok: true, v: brPageApply(brDrop, undefined, [obj, req.k]), q }; }
    const far = typeof req.k === 'string' && req.op !== 'has' && foreign(obj) && obj[TO] !== undefined;
    if (far && req.op !== 'get') return { ok: true, v: brPack(farPass(obj, req), true) };
    if (req.op === 'end') return { ok: true, v: brStill(obj), s: F.shape(obj, true) };
    if (req.op === 'get') {
      // Whether a script has run for that, so that the other side knows whether something else can have changed.
      const s = far || !brCalm(obj, req.k); if (s) brEnd();
      const v = far ? farPass(obj, req) : brPageGet(obj, req.k);
      // Even an empty prototype has identity and a link back to its constructor.
      if (req.k === 'prototype' && typeof obj === 'function' && v && typeof v === 'object') return { ok: true, v: { __o: brStore(v), __w: N.win, __i: brInst, a: brIsArray(v) }, s };
      const p = brPack(v, true);
      if (p && p.__fn !== undefined && !p.home) p.near = brNear(obj, req.k);
      if (!s && typeof v === 'function' && (obj === brLists || obj === brRecords)) return { ok: true, v: p, h: brHand(from, obj, req.k, v) };
      return s ? { ok: true, v: p, s } : { ok: true, v: p };
    }
    if (req.op === 'set') { const q = brCalm(obj, req.k, true); return { ok: true, v: brPageSet(obj, req.k, brUnpack(req.v)), q }; }
    if (req.op === 'has') return { ok: true, v: brThere(obj, req.k) };
    if (req.op === 'tag') { const t = obj[Symbol.toStringTag], own = brApply(Object.prototype.toString, obj, []).slice(8, -1); return { ok: true, v: typeof t === 'string' ? t : own === 'Object' || own === 'Array' ? undefined : own }; }
    if (req.op === 'call') return { ok: true, v: brPack(brPageApply(brPageGet(obj, req.k), obj, brEach(req.args || [], x => brUnpack(x))), true) };
    if (req.op === 'callFn') return { ok: true, v: brPack(brPageApply(brUnpack(req.fn), req.self !== undefined ? brUnpack(req.self) : undefined, brEach(req.args || [], x => brUnpack(x))), true) };
    return { ok: false };
  } catch (e) {
    if (e === brBusy) return { ok: false, again: true };
    // These end where it came in.
    const calls = e instanceof Error ? brLines(e).slice(0, 20) : [];
    return brThrown(e, calls, (brOps[req.op] & ofNodes) !== 0);
  } finally { brFrom = was; brAsker = asker; }
}
__SHARED__
__MOVES__
// A frame's contentDocument is reachable only if its own origin is non-opaque and matches ours.
// The script check here avoids waiting on foreign loads; native code decides again on the child.
function mayOpenDoc(el) {
  if (!el || el.tagName !== 'IFRAME') return true;
  if (el.hasAttribute('sandbox') && !(el.getAttribute('sandbox') || '').toLowerCase().split(/\s+/).includes('allow-same-origin')) return false;
  if (el.hasAttribute('srcdoc')) return true;
  const s = el.getAttribute('src');
  if (s === null || !s.trim()) return true;
  let u; try { u = new URL(s, document.baseURI); } catch { return false; }
  if (u.protocol === 'about:') return u.pathname === 'blank';
  return u.origin === N.origin() && u.origin !== 'null';
}
// The number of the window that `v` stands for, or 0 if it is something else.
const farWin = v => { const r = brRefs.get(v); return r !== undefined && r.id === undefined && r.win || 0; };
// Returns the state of a reachable related window's document, `false` when known foreign/opaque,
// `null` on a transient bridge failure. Never throws and never hands out a foreign document.
function winDocState(win) {
  if (!win) return false;
  const kid = N.kidWin(win), close = kid || N.above.indexOf(win) >= 0;
  try {
    if (kid) { const n = N.frameNode(win); if (n && !mayOpenDoc(wrap(n))) return false; }
    const r = brAsk(win, { op: 'info' });
    if (r && r.ok && r.v) return brState(win, r.v.i);
    // One that is not directly in or around this window may just as well be foreign if nobody knows it.
    return r && r.denied || !close ? false : null;
  } catch { return close ? null : false; }
}
// Windows of frames and of pages around this one, which run elsewhere. Each has a number, and one
// object that stands for it here. Cross-origin ones follow cross-origin Window rules; same-origin
// ones also give their document and window properties through the bridge, and take what a script
// sets, defines and deletes, wherever they are in the tree.
const winds = brMap(Map), denied = () => new DOMException(`Blocked a frame with origin "${N.origin()}" from accessing a cross-origin frame.`, 'SecurityError');
// Documents and functions retain their window. The identity caches themselves must not
// keep an unused frame's thread alive, or discard a new proxy in an old finalizer.
const nearWins = brMap(Map), frRetire = new FinalizationRegistry(id => {
  if (brLive(nearWins.get(id))) return;
  nearWins.delete(id); brStates.delete(id); N.holdFrame(id, false);
});
// What windows of other origins show: their frames, these, and symbols that the language looks for, which have nothing.
const XWIN = ['window', 'self', 'location', 'closed', 'frames', 'length', 'top', 'opener', 'parent', 'blur', 'close', 'focus', 'postMessage'], XNONE = ['then', Symbol.toStringTag, Symbol.hasInstance, Symbol.isConcatSpreadable];
const knownSymbols = new Set(Object.getOwnPropertyNames(Symbol).map(k => Symbol[k]).filter(k => typeof k === 'symbol'));
const nothingAt = () => ({ value: undefined, writable: false, enumerable: false, configurable: true });
// They have the same getters and setters each time.
const farGetters = new WeakMap(), farAccess = (w, k) => { if (!farGetters.has(w)) farGetters.set(w, {}); return farGetters.get(w)[k] ??= Object.getOwnPropertyDescriptor({ get [k]() { return w[k]; }, set [k](v) { w[k] = v; } }, k); };
const needNew = k => { throw new TypeError(`Failed to construct '${k}': Please use the 'new' operator, this DOM object constructor cannot be called as a function.`); };
const abs = u => new URL(String(u), document.baseURI).href;
const mailTo = (o, x) => {
  const own = typeof o === 'object' && o !== null, t = own ? o.targetOrigin === undefined ? '/' : String(o.targetOrigin) : o === undefined ? '/' : String(o);
  if (t === '*') return [t, own ? o : x]; if (t === '/') return [N.origin(), own ? o : x];
  let u; try { u = new URL(t).origin; } catch { throw new DOMException(`Failed to execute 'postMessage' on 'Window': Invalid target origin '${t}' in a call to 'postMessage'.`, 'SyntaxError'); } return [u, own ? o : x];
};
function windowOf(id) {
  if (id === N.win) return G; if (winds.has(id)) return winds.get(id); if (N.winAt(id) !== null) { const w = farWindow(id); winds.set(id, w); return w; }
  const cached = brLive(nearWins.get(id)); if (cached) return cached;
  // Pages of other origins may not look into it. That is known of most without asking.
  const far = () => N.winForeign(id), i = N.above.indexOf(id);
  // The frame in it at a place or with a name, which everybody may know.
  const frameIn = k => { const n = typeof k !== 'string' || k === '' ? 0 : placed(k) ? N.winFrame(id, +k) : N.winNamed(id, k); return n ? windowOf(n) : undefined; };
  const go = u => N.winGo(id, goal(u)), goTo = { replace(url) { if (arguments.length === 0) need('Location', 'replace', arguments, 1); go(url); } };
  const loc = new Proxy({}, {
    get(t, k) { if (k === 'replace') return goTo.replace; if (k === 'assign' && !far()) return go; if (XNONE.includes(k) || typeof k === 'symbol' && !knownSymbols.has(k)) return undefined; throw denied(); },
    set(t, k, v) { if (k !== 'href') throw denied(); go(v); return true; },
    has(t, k) { if (k === 'href' || k === 'replace' || XNONE.includes(k)) return true; if (typeof k === 'symbol' && !knownSymbols.has(k)) return false; throw denied(); },
    getOwnPropertyDescriptor(t, k) {
      if (k === 'href') return { get: undefined, set: farAccess(loc, k).set, enumerable: false, configurable: true };
      if (k === 'replace') return { value: goTo.replace, writable: false, enumerable: false, configurable: true };
      if (XNONE.includes(k)) return nothingAt(); if (typeof k === 'symbol' && !knownSymbols.has(k)) return undefined; throw denied();
    },
    ownKeys: () => ['href', 'replace', ...XNONE], getPrototypeOf: () => null, setPrototypeOf: (t, p) => p === null, preventExtensions: () => false, defineProperty() { throw denied(); }, deleteProperty() { throw denied(); },
  });
  const own = { postMessage(d, o = undefined, x = undefined) { if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present."); const [t, l] = mailTo(o, x), [p, done] = packed(d, l); N.mail(id, t, p); done(); }, close() { }, focus() { for (const f of document.getElementsByTagName('iframe')) if (f.contentWindow === w) f.focus(); }, blur() { }, opener: null, get length() { const n = N.frameNode(id), l = n && !mayOpenDoc(wrap(n)) ? null : winGet('length'); return l ? l.v : N.winFrames(id); } };
  // Asks the window itself. It only answers one of its own origin, which native code decides over there. The origins of the
  // pages around this one are known and stay the same, so what is meant for one of another origin does not even leave here.
  const askWin = (op, k, v) => i >= 0 && N.ancestors[i] !== N.origin() ? null : brAsk(id, { op, t: 'win', k, v: op === 'define' ? brDescribed(v, id) : brPack(v, id) });
  // What it says, or null if it does not answer. What was thrown over there is thrown here.
  const told = (op, k, v) => { const r = askWin(op, k, v); if (r && r.name) throw brFail(r); return r && r.ok ? r : null; };
  const winGet = k => { const r = told('get', k); return r && { v: brUnpack(r.v) }; };
  const wSet = (t, k, v) => {
    if (k === 'location') { go(v); return true; }
    if (typeof k !== 'string') { if (far()) throw denied(); return true; }
    // False for what cannot be written, which is an error in strict mode.
    const r = told('set', k, v); if (!r && far()) throw denied(); return r ? r.v : true;
  };
  const w = new Proxy({}, {
    get(t, k) {
      if (typeof k === 'symbol') { if (!knownSymbols.has(k)) return undefined; const x = far(); if (k === Symbol.toStringTag) return x ? undefined : 'Window'; if (x && !XNONE.includes(k)) throw denied(); return undefined; }
      // Promises look for this one in everything.
      if (k === 'then') return frameIn(k); if (brOwns(own, k)) return own[k]; if (k === 'window' || k === 'self' || k === 'frames') return w; if (k === 'closed') return !N.winAlive(id);
      if (k === 'frameElement') { const n = N.frameNode(id); if (n && !mayOpenDoc(wrap(n))) throw denied(); return n ? wrap(n) : null; }
      if (k === 'document') { const st = winDocState(id); if (st) return st.doc; if (st === false) throw denied(); return null; }
      if (k === 'location') { const l = winGet('location'); return l && l.v !== undefined ? l.v : loc; }
      if ((k === 'top' || k === 'parent') && !N.winAlive(id)) return null;
      if (k === 'top') return N.above.length ? windowOf(N.above[N.above.length - 1]) : G;
      if (k === 'parent') { if (i >= 0) return windowOf(N.above[Math.min(i + 1, N.above.length - 1)]); const l = N.kidWin(id) ? null : winGet('parent'), n = l ? 0 : N.winParent(id); return l ? l.v : n ? windowOf(n) : G; }
      const l = winGet(k); if (l) return l.v;
      const f = frameIn(k); if (f !== undefined) return f; if (placed(k) && !far()) return undefined;
      throw denied();
    },
    set(t, k, v) { return wSet(t, k, v); },
    defineProperty(t, k, d) {
      if (far()) throw denied(); if (typeof k !== 'string') return true;
      if (k === 'location' && brOwns(d, 'value')) return wSet(t, k, d.value);
      const r = told('define', k, d); return r ? r.v : true;
    },
    deleteProperty(t, k) { const r = typeof k === 'string' ? told('delete', k) : null; if (!r && far()) throw denied(); return r ? r.v : true; },
    getPrototypeOf: t => far() ? null : brProto(t), setPrototypeOf: (t, p) => far() ? p === null : Reflect.setPrototypeOf(t, p),
    has(t, k) {
      if (typeof k !== 'string') { if (!knownSymbols.has(k) || !far()) return false; if (XNONE.includes(k)) return true; throw denied(); }
      try { const r = askWin('has', k); if (r && r.ok) return !!r.v; } catch { }
      if (XWIN.includes(k) || frameIn(k) !== undefined) return true; if (!far()) return false; if (k === 'then') return true; throw denied();
    },
    ownKeys() { const r = told('keys'); if (r) return r.v; const l = []; for (let j = 0, n = N.winFrames(id); j < n; j++) l.push(String(j)); return far() ? [...l, ...XWIN, ...XNONE] : [...l, ...XWIN]; },
    getOwnPropertyDescriptor(t, k) {
      const r = typeof k === 'string' ? told('desc', k) : null;
      if (!r) {
        if (typeof k === 'symbol' && (!knownSymbols.has(k) || !far())) return undefined;
        if (XWIN.includes(k)) return typeof own[k] === 'function' ? { value: own[k], writable: false, enumerable: false, configurable: true } : { get: farAccess(w, k).get, set: k === 'location' ? farAccess(w, k).set : undefined, enumerable: false, configurable: true };
        const f = frameIn(k); if (f !== undefined) return { value: f, writable: false, enumerable: placed(k), configurable: true };
        if (!far()) return undefined; if (XNONE.includes(k)) return nothingAt(); throw denied();
      }
      const d = brUnpack(r.v); if (d === undefined) return undefined;
      if (brOwns(own, k) && brOwns(d, 'value')) d.value = own[k];
      // The engine only lets a proxy say that something cannot be deleted if what is behind it has the same.
      d.configurable = true; return d;
    },
    // Else nothing new could be seen in it from then on.
    preventExtensions(t) { return !far() && !told('has', 'self') && Reflect.preventExtensions(t); },
  });
  if (winds.size > 40) for (const k of [...winds.keys()]) if (!N.winAlive(k)) winds.delete(k);
  N.holdFrame(id, true); frRetire.register(w, id);
  brRefs.set(w, { win: id });
  nearWins.set(id, new WeakRef(w)); return w;
}
__WINDOWS__
// The window in a frame, and the frames that are in this one.
const inFrame = f => { if (!N.connected(f[I])) return null; const id = N.frame(f[I]); return id ? windowOf(id) : f._cw || (hide(f, '_cw', stubWindow(f)), f._cw); };
const frameList = found(document, 'iframe', 'iframe');
const frameNamed = k => { for (let i = 0; i < frameList.length; i++) if (N.attr(frameList[i][I], 'name') === k) return frameList[i]; };
const frameAt = i => { const f = frameList[i]; return f ? inFrame(f) : undefined; };
const inspect = (v, d = 0) => { if (typeof v === 'string') return d ? JSON.stringify(v) : v; if (typeof v === 'function') return `[Function ${v.name}]`; if (typeof v !== 'object' || v === null) return typeof v === 'bigint' ? v + 'n' : String(v); if (v instanceof Error) return `${v.name}: ${v.message}\n${v.stack || ''}`; if (farWin(v)) return '[object Window]'; if (v[I] !== undefined) { const t = N.type(v[I]); return t === 1 ? `<${N.tag(v[I])}>` : `[${v.nodeName}]`; } if (d > 2) return Array.isArray(v) ? '[…]' : '{…}'; try { if (Array.isArray(v)) return '[' + v.slice(0, 50).map(x => inspect(x, d + 1)).join(', ') + (v.length > 50 ? ', …' : '') + ']'; const k = Object.keys(v).slice(0, 30); return '{' + k.map(x => x + ': ' + inspect(v[x], d + 1)).join(', ') + '}'; } catch { return '[object]'; } };
const console = Object.create({}), prop2 = (k, value) => defineProperty(console, k, { value, writable: true, enumerable: true, configurable: true }); const cnt = {}, tms = {};
for (const l of ['log', 'info', 'warn', 'error', 'debug', 'trace', 'dir', 'dirxml', 'group', 'groupCollapsed', 'table']) prop2(l, (...a) => { if (typeof a[0] === 'string' && a[0].includes('%')) { let i = 1; const f = a[0].replace(/%[sdifoOc%]/g, m => m === '%%' ? '%' : i < a.length ? (m === '%c' ? (i++, '') : inspect(a[i++])) : m); a = [f, ...a.slice(i)]; } N.log(l, a.map(x => inspect(x)).join(' ')); });
def(console, { groupEnd() { }, clear() { }, assert(...[c, ...a]) { if (!c) console.error('Assertion failed:', ...a); }, count(k = 'default') { console.log(`${k}: ${cnt[k] = (cnt[k] || 0) + 1}`); }, countReset(k = 'default') { cnt[k] = 0; }, time(k = 'default') { tms[k] = N.now(); }, timeEnd(k = 'default') { console.log(`${k}: ${(N.now() - (tms[k] || 0)).toFixed(2)} ms`); }, timeLog(k = 'default') { console.log(`${k}: ${(N.now() - (tms[k] || 0)).toFixed(2)} ms`); }, timeStamp() { }, profile() { }, profileEnd() { } });

for (const [C, l, to] of [[Response, 'type url redirected status statusText headers'], [XMLHttpRequest, 'readyState upload responseURL status statusText'], [XMLHttpRequest, 'timeout', v => v >>> 0], [FileReader, 'readyState result error'],
  [MutationRecord, 'type target addedNodes removedNodes previousSibling nextSibling attributeName attributeNamespace oldValue'], [ResizeObserverEntry, 'target contentRect contentBoxSize borderBoxSize devicePixelContentBoxSize'], [IntersectionObserver, 'root rootMargin thresholds'], [IntersectionObserverEntry, 'time rootBounds boundingClientRect intersectionRect isIntersecting target intersectionRatio'],
  ...[TransformStream, TextEncoderStream, TextDecoderStream, CompressionStream, DecompressionStream].map(C => [C, 'readable writable']), [TextDecoder, 'fatal ignoreBOM'], [Animation_, 'id', String], [Animation_, 'effect timeline', v => v], [AbortController, 'signal'], [MessageChannel, 'port1 port2'], [BroadcastChannel, 'name'],
  [CountQueuingStrategy, 'highWaterMark'], [ByteLengthQueuingStrategy, 'highWaterMark'], [DOMException, 'message'], [ValidityState, 'valueMissing typeMismatch patternMismatch tooLong tooShort rangeUnderflow rangeOverflow stepMismatch badInput customError valid'],
  [DOMRectReadOnly, 'x y width height'], [DOMRect, 'x y width height', Number], [FontFace, 'status'], [FontFace, 'family style weight stretch unicodeRange variant featureSettings variationSettings display ascentOverride descentOverride lineGapOverride sizeAdjust', String], [MediaSource, 'sourceBuffers activeSourceBuffers'], [ElementInternals, 'states'],
  [TextTrack, 'kind label language id'], [TextTrackCue, 'startTime endTime', Number], [TextTrackCue, 'id', String], [TextTrackCue, 'pauseOnExit', Boolean], [VTTCue, 'text vertical snapToLines line lineAlign position positionAlign size align region', v => v]]) kept(C, l, to);
// These lists have it themselves, as that is fast.
for (const C of [NodeList, HTMLCollection, HTMLAllCollection, NamedNodeMap]) prop(C.prototype, 'length', Object.getOwnPropertyDescriptor({ get length() { return this.length; } }, 'length').get);
for (const k in stm) hide(Storage.prototype, k, stm[k]);

__SERVE__
__TRUSTED__
const singles = [['Performance', performance, EventTarget], ['PerformanceTiming', performance.timing], ['PerformanceNavigation', performance.navigation], ['ScreenOrientation', screen.orientation, EventTarget], ['Clipboard', navigator.clipboard, EventTarget], ['Permissions', navigator.permissions], ['StorageManager', navigator.storage], ['LockManager', navigator.locks], ['MediaDevices', navigator.mediaDevices, EventTarget], ['Geolocation', navigator.geolocation], ['UserActivation', navigator.userActivation], ['MediaCapabilities', mediaCapabilities]];
for (const [n, o, base] of singles) brand(n, o, base);
addHandlers(named.MediaDevices.prototype, ['devicechange']);
for (const [n, b] of [['ElementInternals'], ['IdleDeadline'], ['SVGLength'], ['SVGAnimatedLength'], ['Plugin'], ['MimeType'], ['BarProp'], ['VisualViewport', EventTarget]]) if (!named[n]) iface(n, b);
def(named.IdleDeadline.prototype, { get didTimeout() { return false; }, timeRemaining() { return Math.max(0, 30 - (performance.now() - this._t)); } });
kept(named.BarProp, 'visible'); kept(named.MimeType, 'type suffixes description enabledPlugin'); kept(named.Plugin, 'name filename description length');
for (const [k, n] of [['plugins', 'PluginArray'], ['mimeTypes', 'MimeTypeArray']]) { const C = listType(n); def(C.prototype, { namedItem() { return null; }, ...(n === 'PluginArray' ? { refresh() { } } : null) }); def(Navigator.prototype, { [k]: listOf(C, []) }); }
def(named.Plugin.prototype, { item(i) { return this[i] || null; }, namedItem(n) { return this[n] || null; } }); hide(named.Plugin.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
// Elements and frames with a name are there as well, but behind all that a window has itself.
const namedThings = Object.defineProperty(Object.create(EventTarget.prototype), Symbol.toStringTag, { value: 'WindowProperties', configurable: true });
Object.setPrototypeOf(Window.prototype, bare ? EventTarget.prototype : namedThings);
const nameThem = l => {
  for (const k of l) if (byName(k) && !(k in document)) Object.defineProperty(document, k, { get: () => byName(k), set(v) { Object.defineProperty(document, k, { value: v, writable: true, enumerable: true, configurable: true }); }, configurable: true });
  for (const k of l) if (!(k in G)) Object.defineProperty(namedThings, k, { get() { const e = document.getElementById(k); if (e && N.tag(e[I]) !== 'iframe') return e; const f = frameNamed(k); return f ? f.contentWindow : e || byName(k); }, set(v) { Object.defineProperty(G, k, { value: v, writable: true, enumerable: true, configurable: true }); }, configurable: true });
};
// New names are noted once somebody looks for something that is not there. Most of those that are no words of the language
// are never looked for like that, so they only count when they are.
let naming = false;
if (!bare) F.placed(namedThings, k => {
  N.newNames(); if (naming || typeof k !== 'string' || k === '' || /^[\w$]{1,39}$/.test(k)) return;
  naming = true; try { if (document.getElementById(k)?.getAttributeNS(null, 'id') === k || frameNamed(k) || byName(k)) nameThem([k]); } finally { naming = false; }
});
Object.setPrototypeOf(G, Window.prototype);
def(G, evs);
// Memory cannot be shared with workers here, which scripts find out by looking for this.
delete G.SharedArrayBuffer;
// An error that only this engine knows, and what it calls its global object.
delete G.InternalError; delete G[Symbol.toStringTag];
const plainText = m => String(m).replace(/\r\n?/g, '\n');
hide(G, 'WebAssembly', WebAssembly);
const own = { Notification, PermissionStatus, ...(bare ? {} : { RTCPeerConnection, RTCSessionDescription, RTCIceCandidate, RTCIceCandidatePair, RTCPeerConnectionIceEvent, RTCPeerConnectionIceErrorEvent, RTCCertificate, RTCIceTransport, RTCDtlsTransport, RTCSctpTransport, RTCDataChannel, RTCDataChannelEvent, RTCError, RTCErrorEvent, RTCStatsReport, RTCRtpSender, RTCRtpReceiver, RTCRtpTransceiver, RTCTrackEvent, RTCDTMFSender, RTCDTMFToneChangeEvent, MediaStream, MediaStreamTrack, MediaStreamTrackEvent, OverconstrainedError, SpeechSynthesis, SpeechSynthesisUtterance, SpeechSynthesisVoice, SpeechSynthesisEvent, SpeechSynthesisErrorEvent, speechSynthesis, Credential, CredentialsContainer, PublicKeyCredential, AuthenticatorResponse, AuthenticatorAttestationResponse, AuthenticatorAssertionResponse }), FileSystemHandle, FileSystemFileHandle, FileSystemDirectoryHandle, FileSystemWritableFileStream, ...bare ? { FileSystemSyncAccessHandle } : null, ...N.srvRun() ? srvTypes : bare ? { ServiceWorkerRegistration, NavigationPreloadManager } : { ServiceWorker, ServiceWorkerContainer, ServiceWorkerRegistration, NavigationPreloadManager }, trustedTypes, TrustedHTML, TrustedScript, TrustedScriptURL, TrustedTypePolicy, TrustedTypePolicyFactory, XPathEvaluator, XPathExpression, XPathResult, EventTarget, SVGTextContentElement, Node, Element, HTMLElement, HTMLUnknownElement, CharacterData, Text, CDATASection, ProcessingInstruction, Comment, DocumentType, DocumentFragment, ShadowRoot, Document, HTMLDocument, XMLDocument, Attr, NamedNodeMap, NodeList, HTMLCollection, HTMLAllCollection, DOMTokenList, CSSStyleDeclaration, CSSStyleProperties, CSSFontFaceDescriptors, CSSPageDescriptors, CSSNestedDeclarations, CSSStyleSheet, StyleSheet, MediaList, CSSRule, CSSStyleRule, CSSGroupingRule, CSSConditionRule, CSSMediaRule, CSSSupportsRule, CSSContainerRule, CSSScopeRule, CSSLayerBlockRule, CSSLayerStatementRule, CSSKeyframeRule, CSSKeyframesRule, CSSFontFaceRule, CSSImportRule, CSSPropertyRule, CSSPageRule, CSSPositionTryRule, CSSPositionTryDescriptors, CSSNamespaceRule, CSSCounterStyleRule, CSS, HTMLOptionsCollection, HTMLFormControlsCollection, RadioNodeList, MathMLElement, FormDataEvent, SVGRect: DOMRect, SVGPoint: DOMPoint, SVGMatrix: DOMMatrix, DOMRect, DOMRectReadOnly, DOMPoint, DOMPointReadOnly, DOMQuad, DOMMatrix, DOMMatrixReadOnly, SVGTextPositioningElement, WebKitCSSMatrix: DOMMatrix, SVGElement, SVGGraphicsElement, SVGGeometryElement, SVGSVGElement, SVGPathElement, SVGUseElement,
  Cache, CacheStorage, caches, MutationObserver, WebKitMutationObserver: MutationObserver, MutationRecord, ResizeObserver, ResizeObserverEntry, ResizeObserverSize, IntersectionObserver, IntersectionObserverEntry, PerformanceObserver, PerformanceObserverEntryList, PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceEventTiming, PerformancePaintTiming, PerformanceResourceTiming, PerformanceNavigationTiming, PerformanceLongTaskTiming, PerformanceServerTiming, VisibilityStateEntry, ReportingObserver, AbstractRange, Highlight, HighlightRegistry, StaticRange, Range, Selection, TreeWalker, NodeIterator, NodeFilter, DOMImplementation, DOMParser, XMLSerializer, DOMException, AbortController, AbortSignal, TextEncoder, TextDecoder, TextDecoderStream, btoa, atob, URL, webkitURL: URL, URLSearchParams, Blob, File, FileReader, FormData, Headers, Request, Response, fetch, XMLHttpRequest, XMLHttpRequestUpload, XMLHttpRequestEventTarget, ReadableStream, ReadableStreamDefaultReader, ReadableStreamBYOBReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController, TransformStream, TransformStreamDefaultController, TextEncoderStream, CompressionStream, DecompressionStream, CountQueuingStrategy, ByteLengthQueuingStrategy, structuredClone, MessagePort, MessageChannel, BroadcastChannel, WebSocket, EventSource, Worker,
  setTimeout: pageTimeout, setInterval: pageInterval, clearTimeout, clearInterval(id) { clearTimeout(id); }, requestAnimationFrame, cancelAnimationFrame, requestIdleCallback, cancelIdleCallback(id) { clearTimeout(id); }, Window, Location, History, Navigator, Screen, Storage, Crypto, SubtleCrypto, CustomElementRegistry, MediaQueryList, FontFace, FontFaceSet, Animation: Animation_, AnimationEffect, CSSAnimation, CSSTransition, KeyframeEffect, AnimationTimeline, DocumentTimeline, console, navigator, clientInformation: navigator, history, screen, performance, crypto, customElements: new CustomElementRegistry(), localStorage: store(true), sessionStorage: store(false), getComputedStyle,
  window: G, self: G, frames: G, parent: N.above.length ? windowOf(N.above[0]) : G, top: N.above.length ? windowOf(N.above[N.above.length - 1]) : G, frameElement: null, closed: false, name: N.frameName, status: '', isSecureContext: N.secure(), origin: N.origin(), crossOriginIsolated: false, external: brand('External', { AddSearchProvider() { }, IsSearchProviderInstalled() { } }), scheduler: brand('Scheduler', { postTask: (f, o) => new Promise((ok, no) => { const g = () => { try { ok(f()); } catch (e) { no(e); } }, t = o && o.delay; t > 0 ? setTimeout(g, t) : soon(g); }), yield: () => new Promise(soon) }),
  ...Object.fromEntries(['locationbar', 'menubar', 'toolbar', 'statusbar', 'personalbar', 'scrollbars'].map(k => [k, brand('BarProp', hide({}, '_visible', true))])),
  matchMedia: q => new MediaQueryList(String(q)), getSelection: () => selection, alert(...m) { N.ask(0, m.length ? plainText(m[0]) : '', ''); }, confirm(m = '') { return N.ask(1, plainText(m), '') !== null; }, prompt(m = '', v = '') { return N.ask(2, plainText(m), String(v)); }, print() { }, stop() { }, focus() { N.wantFocus(); }, blur() { }, close() { N.closeWindow(); }, moveTo() { }, moveBy() { }, resizeTo() { }, resizeBy() { }, find() { return false; }, captureEvents() { }, releaseEvents() { },
  open(u, t, f) {
    let h = ''; if (u != null && u !== '') try { h = abs(u); } catch { throw new DOMException(`Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '${u}'.`, 'SyntaxError'); }
    t = t === undefined ? '' : String(t); const k = t.toLowerCase(), w = k === '_self' || t && t === G.name ? G : k === '_top' ? G.top : k === '_parent' ? G.parent : null, e = t && !w && frameNamed(t);
    if (e) { if (h) N.frameGo(e[I], h); return e.contentWindow; } if (w) { if (h) w.location.href = h; return w; }
    const on = {}; for (const p of String(f ?? '').toLowerCase().split(/[\s,]+/)) { const [n, v = ''] = p.split('='); on[n] = v === '' || v === 'yes' || v === 'true' || !!parseInt(v); }
    const id = N.winOpen(h, k[0] === '_' ? '' : t, !on.noopener && !on.noreferrer, !!on.noreferrer); return id ? windowOf(id) : null;
  },
  postMessage(d, o, x) { if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present."); const [t, l] = mailTo(o, x); if (t !== '*' && t !== N.origin()) return; const p = transfers(l).filter(p => p instanceof MessagePort); d = structuredClone(d, l); soon(() => deliver(G, new MessageEvent('message', { data: d, origin: N.origin(), source: G, ports: p }))); },
  scrollTo(x, y) { document.documentElement && document.documentElement.scrollTo(x, y); }, scrollBy(x, y) { document.documentElement && document.documentElement.scrollBy(x, y); }, scroll(x, y) { document.documentElement && document.documentElement.scrollTo(x, y); }, reportError: report,
  Image: function Image(w, h) { if (!new.target) needNew('Image'); const i = document.createElement('img'); if (w !== undefined) i.width = w; if (h !== undefined) i.height = h; return i; }, Option: function Option(t = '', v, d, s) { if (!new.target) needNew('Option'); const o = document.createElement('option'); if (t) o.textContent = t; if (v !== undefined) o.value = v; if (d) o.defaultSelected = true; if (s) o.selected = true; return o; }, Audio: function Audio(s) { if (!new.target) needNew('Audio'); const a = document.createElement('audio'); if (s) a.src = s; return a; },
};
def(G, own);
if (!bare) { Object.defineProperty(G, 'opener', { get() { const id = N.winOpener(); return id ? windowOf(id) : null; }, set(v) { if (v === null) N.winDisown(); else Object.defineProperty(G, 'opener', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true }); Object.defineProperty(G, 'length', { get: () => frameList.length, set(v) { Object.defineProperty(G, 'length', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true }); hide(G, '_at', i => i < 0 ? frameList.length : frameAt(i)); F.placed(G); }
// Frames without an origin have nowhere to store something.
if (N.origin() === 'null' && (N.above.length || N.href().startsWith('http'))) for (const k of ['localStorage', 'sessionStorage']) Object.defineProperty(G, k, { get() { throw new DOMException(`Failed to read the '${k}' property from 'Window': Access is denied for this document.`, 'SecurityError'); }, enumerable: true, configurable: true });
// Those made in a loop do not know what they are called; pages look at that to see whether they are the real ones.
for (const o of [console, { setTimeout: pageTimeout, setInterval: pageInterval, reportError: report }]) for (const k of Object.getOwnPropertyNames(o)) {
  const d = Object.getOwnPropertyDescriptor(o, k), f = d.value;
  if (typeof f === 'function' && k !== 'constructor' && f.name !== k) Object.defineProperty(f, 'name', { value: k, configurable: true });
}
for (const C of [URLSearchParams, FormData, Headers]) hide(C.prototype, Symbol.iterator, C.prototype.entries);
for (const [C, E] of [[G.Image, HTMLImageElement], [G.Option, HTMLOptionElement], [G.Audio, G.HTMLAudioElement]]) Object.defineProperty(C, 'prototype', { value: E.prototype, writable: false });
Object.defineProperty(G, 'document', { get: Object.getOwnPropertyDescriptor({ get document() { return document; } }, 'document').get, enumerable: true, configurable: !!bare });
Object.defineProperty(G, 'location', { get: () => location, set: v => { location.href = v; }, enumerable: true, configurable: !!bare });
for (const [k, f] of Object.entries({ innerWidth: () => N.view(0), innerHeight: () => N.view(1), outerWidth: () => N.view(5), outerHeight: () => N.view(6), devicePixelRatio: () => N.view(4), scrollX: () => N.scroll(0, 0), scrollY: () => N.scroll(0, 1), pageXOffset: () => N.scroll(0, 0), pageYOffset: () => N.scroll(0, 1), screenX: () => 0, screenY: () => 0, screenLeft: () => 0, screenTop: () => 0, visualViewport: () => vv }))
  Object.defineProperty(G, k, { get: f, set(v) { Object.defineProperty(G, k, { value: v, writable: true, configurable: true }); }, configurable: true, enumerable: true });
const vv = new EventTarget(); for (const [k, f] of Object.entries({ width: () => N.view(0), height: () => N.view(1), scale: () => 1, offsetLeft: () => 0, offsetTop: () => 0, pageLeft: () => G.scrollX, pageTop: () => G.scrollY })) Object.defineProperty(vv, k, { get: f, configurable: true });
brand('VisualViewport', vv, EventTarget); singles.push(['VisualViewport', vv, EventTarget], ['Scheduler', own.scheduler]);
for (const n in named) { hide(G, n, named[n]); Object.defineProperty(named[n].prototype, Symbol.toStringTag, { value: n, configurable: true }); }
addHandlers(G, [...handlers, 'afterprint', 'beforeprint', 'beforeunload', 'hashchange', 'languagechange', 'message', 'messageerror', 'offline', 'online', 'pagehide', 'pageshow', 'popstate', 'rejectionhandled', 'storage', 'unhandledrejection', 'unload']);
// Frameworks tell by these names what is no plain object that they may wrap.
const tagged = l => { for (const C of l) if (typeof C === 'function' && C.prototype && /^[A-Z]/.test(C.name) && !Object.hasOwn(C.prototype, Symbol.toStringTag)) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name.replace(/_$/, ''), configurable: true }); };
tagged([...Object.values(evs), ...Object.values(own), TimeRanges, TextTrack, TextTrackCue, VTTCue, TextTrackList, MediaSource, SourceBuffer, SourceBufferList, HTMLMediaElement, CaretPosition, FileReaderSync]); for (const k of Object.getOwnPropertyNames(console)) prop2(k, console[k]); for (const [o, k] of [[console, 'console'], [CSS, 'CSS']]) Object.defineProperty(o, Symbol.toStringTag, { value: k, configurable: true });
for (const k of Object.getOwnPropertyNames(svgProto)) Object.defineProperty(svgProto[k].prototype, Symbol.toStringTag, { value: svgProto[k].name, configurable: true });
for (const k of Object.getOwnPropertyNames(tagProto)) if (tagProto[k] !== HTMLElement) Object.defineProperty(tagProto[k].prototype, Symbol.toStringTag, { value: tagProto[k].name, configurable: true });
__IDB__
__CANVAS__
__WEBGL__
tagged([HTMLCanvasElement, CanvasRenderingContext2D, CanvasGradient, CanvasPattern, ImageData, TextMetrics, Path2D, OffscreenCanvas]);
__SHAPE__

// ---------------------------------------------------------------- entry points for the native side
const imps = new Map(); let impId = BASE;
const bring = (base, spec) => new Promise((ok, no) => { const id = impId = after(impId); imps.set(id, [ok, no]); const e = N.import(id, base || '', String(spec)); if (e !== null) { imps.delete(id); no(new TypeError(e)); } });
// Bridge between the browser's own interface pages and the Rust side.
const ons = new Map(), calls = new Map(); let callId = 0;
if (N.priv) def(G, { graviton: { invoke: (chan, ...a) => new Promise((ok, no) => { calls.set(++callId, [ok, no]); N.invoke(callId, chan, JSON.stringify(a)); }), on(chan, f) { (ons.get(chan) || ons.set(chan, []).get(chan)).push(f); } } });
const deliver = (t, ev) => { ev[S].trusted = true; return dispatch(t, ev); };
// ---- fullscreen: elements with the prefix of the method that was used, and who waits for the window.
let fsList = [], fsWait = [], fsOut = [];
const fsFire = (el, what, pre) => { const t = N.connected(el[I]) ? el : document; deliver(t, new Event(pre + 'fullscreen' + what, { bubbles: true, composed: true })); };
const fsSet = l => { fsList = l; N.full(l.map(e => e[0][I])); };
function fsEnter(el, pre) {
  return new Promise((ok, no) => {
    const bad = !N.connected(el[I]) || !(el instanceof HTMLElement || el instanceof SVGElement) || el instanceof HTMLDialogElement ? 'The element cannot fill the screen' : N.recent() ? '' : 'Only a click or a key can lead to fullscreen';
    if (bad) { mTask(() => { fsFire(el, 'error', pre); no(new TypeError(bad)); }); return; }
    fsWait.push([el, pre, ok, no]);
    if (fsList.length) mTask(() => fsDone(true)); else N.fullAsk(true);
  });
}
function fsLeave() {
  return new Promise((ok, no) => {
    if (!fsList.length) { no(new TypeError('Nothing fills the screen')); return; }
    if (fsList.length > 1) { mTask(() => { const [el, pre] = fsList[fsList.length - 1]; fsSet(fsList.slice(0, -1)); fsFire(el, 'change', pre); ok(); }); return; }
    fsOut.push(ok); N.fullAsk(false);
  });
}
// The window has changed.
function fsDone(on) {
  const l = fsWait; fsWait = [];
  if (on) {
    for (const [el, pre, ok, no] of l) {
      if (!N.connected(el[I])) { fsFire(el, 'error', pre); no(new TypeError('The element is gone')); continue; }
      fsSet([...fsList.filter(e => e[0] !== el), [el, pre]]); fsFire(el, 'change', pre); ok();
    }
    if (!fsList.length) N.fullAsk(false);
    return;
  }
  for (const [el, pre, , no] of l) { fsFire(el, 'error', pre); no(new TypeError('The window cannot fill the screen now')); }
  const old = fsList, out = fsOut; fsOut = [];
  if (old.length) { fsSet([]); for (const [el, pre] of old.reverse()) fsFire(el, 'change', pre); }
  out.forEach(f => f());
}
// As seen from a document or shadow tree.
const fsSeen = root => { let n = fsList.length ? fsList[fsList.length - 1][0][I] : 0; while (n && N.rootOf(n) !== root[I]) n = N.host(N.rootOf(n)); return n ? wrap(n) : null; };
if (bare) workerScope();
// ---- What only the scripts of the page's own world know: how a video plays, which dialogs and popovers are open,
// and what fills the screen. The others ask for it there, and get what the browser has, not what the page has made of it.
const SHARED = [['media', HTMLMediaElement], ['video', tagProto.video], ['dialog', tagProto.dialog], ['element', HTMLElement, /Popover$/], ['node', Element, /ullscreen/], ['document', Document, /ullscreen/i]];
const PROMISE = 6, ERROR = 7, RANGES = 8, FAULT = 9, first = {}, waits = new Map(); let useNo = 0;
const eachShared = f => { for (const [k, C, only] of SHARED) { const l = Object.getOwnPropertyDescriptors(C.prototype); for (const n of Object.keys(l)) if (n !== 'constructor' && !/^(on|_)/.test(n) && (!only || only.test(n)) && (l[n].get || typeof l[n].value === 'function')) f(k, n, l[n], C); } };
const mended = () => eachShared((k, n, d) => { (first[k] ??= {})[n] = d; });
const wrong = e => [ERROR, String(e && e.name), String(e && e.message)], thrown = ([, n, m]) => n === 'TypeError' ? new TypeError(m) : new DOMException(m, n);
function use([w, id, k, n, how, args]) {
  const d = first[k][n], el = wrap(id);
  try {
    const l = args.map(fromFar), r = how === 0 ? d.get.call(el) : how === 1 ? d.set.call(el, l[0]) : d.value.apply(el, l);
    if (r instanceof Promise) { const no = ++useNo; r.then(v => N.far(w, 'settled', [no, true, toFar(v)]), e => N.far(w, 'settled', [no, false, wrong(e)])); return [PROMISE, no]; }
    return r instanceof TimeRanges ? [RANGES, r._l] : r instanceof MediaError ? [FAULT, r.code, r.message] : toFar(r);
  } catch (e) { return wrong(e); }
}
const settled = ([no, ok, v]) => { const w = waits.get(no); waits.delete(no); if (w) ok ? w[0](fromFar(v)) : w[1](thrown(v)); };
if (away) {
  const ask = (el, k, n, how, args) => {
    const r = N.far(0, 'use', [N.world, ids(el), k, n, how, args.map(toFar)]);
    switch (Array.isArray(r) ? r[0] : 0) {
      case PROMISE: return new Promise((ok, no) => waits.set(r[1], [ok, no]));
      case ERROR: throw thrown(r);
      case RANGES: return new TimeRanges(r[1]);
      case FAULT: return new MediaError(r[1], r[2]);
      default: return fromFar(r);
    }
  };
  eachShared((k, n, d, C) => {
    if (d.get) prop(C.prototype, n, function () { return ask(this, k, n, 0, []); }, d.set && function (v) { ask(this, k, n, 1, [v]); });
    else hide(C.prototype, n, { [n](...a) { return ask(this, k, n, 2, a); } }[n]);
  });
  // Custom elements are a matter of the page.
  for (const k of ['caches', 'Cache', 'CacheStorage', 'CustomElementRegistry', 'ServiceWorker', 'ServiceWorkerContainer', 'ServiceWorkerRegistration', 'NavigationPreloadManager']) delete G[k]; delete Navigator.prototype.serviceWorker;
  hide(G, 'customElements', null);
}
// From here on a page can change all of this, and that is only for the page.
F.first(document, navigator, location, history, performance, crypto, G.screen);
const hooks = {
  event(id, cls, type, bubbles, cancelable, props) {
    if (given !== null && type === 'click') { const ev = given; given = null; return dispatch(wrap(id), ev); }
    const o = props || {}; o.bubbles = bubbles; o.cancelable = cancelable; o.composed = cls === 'Event' ? type === 'input' : !/^((mouse|pointer)(enter|leave)|submit)$/.test(type); o.view = G;
    // A click is not a pointer that moves: of what only pointers have, it says which and of what kind.
    if (cls === 'PointerEvent') { o.pointerId ??= 1; o.pointerType ??= 'mouse'; o.isPrimary ??= true; }
    if (/^(click|auxclick|contextmenu)$/.test(type)) { o.isPrimary = false; o.pressure = 0; }
    if (o.relatedTarget !== undefined) o.relatedTarget = o.relatedTarget ? wrap(o.relatedTarget) : null;
    if (o.carried) o.dataTransfer = carry(type, wrap(id));
    if (o.submitter) o.submitter = wrap(o.submitter);
    const sent = o.no && styles.get(o.no); if (o.no) { if (type.endsWith('end')) styleNews(o.no, false); else if (type.endsWith('cancel')) styleNews(o.no, true); }
    const ev = cls === 'BeforeUnloadEvent' ? new BeforeUnloadEvent(S, type, o) : new evs[cls](type, o); if (o.places) ev[S].places = o.places; if (o.no) { ev[S].ofNo = [o.no, id]; if (sent) { ev[S].ofNo = null; ev[S].anim = sent; } }
    // These are about the document, although only the window hears them.
    if (id === -1 && /^(load|pageshow|pagehide|beforeunload)$/.test(type)) ev[S].about = document;
    const to = id === -1 ? G : wrap(id); if (type === 'visibilitychange') { if (!states.length) states.push(stateOf(document.hidden ? 'visible' : 'hidden', 0)); states.push(inform(stateOf(document.visibilityState, N.now()))); } else if (type === 'pageshow' && id === -1) soon(() => inform(visit()));
    return counted(ev, to, () => outside(() => deliver(to, ev))) && !(cls === 'BeforeUnloadEvent' && ev.returnValue);
  },
  timer(id) { const t = timers.get(id); if (!t) return; if (!t.rep) timers.delete(id); outside(() => { if (t.page) callPage(t.f, G, ...t.a); else try { t.f(...t.a); } catch (e) { reportOf(t.f, e); } }); },
  glShow, framed(id) { deliver(wrap(id), new Event('load')); }, fonts(on) { outside(() => fontSet._news(on)); },
  raf(ts) { rafNow = rafs; rafs = []; lineAt = ts; framing = true; outside(() => { while (rafNow.length) callPage(rafNow.shift()[1], undefined, ts); }); framing = false; return rafs.length > 0; },
  observe: () => outside(observe),
  socket(id, what, a, b, c) {
    const s = sockets.get(id); if (!s) return; const w = s._w;
    if (what === 'close') { sockets.delete(id); w.st = 3; if (!c && !w.bye) deliver(s, new Event('error')); return deliver(s, new CloseEvent('close', { code: a, reason: b, wasClean: c })); }
    if (w.st > 1) return;
    if (what === 'open') { w.st = 1; w.proto = a; return deliver(s, new Event('open')); }
    deliver(s, new MessageEvent('message', { data: typeof a === 'string' || s.binaryType === 'arraybuffer' ? a : new Blob([a]), origin: new URL(w.url).origin }));
  },
  crypted: cryptoAnswer, rtc: rtcNow,
  fetched(id, ...a) { const f = inflight.get(id); if (f) { inflight.delete(id); try { f(...a); } catch (e) { report(e); } } },
  flow(id, ...a) { const f = inflight.get(id); if (f) try { f.flow(...a); } catch (e) { report(e); } },
  wished(id, what) { const f = noteAsks.get(id); if (f) f(what); }, sent(id, n) { const f = inflight.get(id); if (f) f.sent(n); }, ownCame(id, r) { const p = ownAsks.get(id); if (!p) return; ownAsks.delete(id); if (r[0] !== null) p[1](new DOMException(r[1], r[0])); else p[0](r); }, blobRead(id, b) { const r = blobReads.get(id); blobReads.delete(id); if (b) r[0](new Uint8Array(b)); else r[1](unreadable()); }, chosen: fileChosen, choose(id) { filePick(wrap(id)); },
  popstate(json) { let s = null; try { s = JSON.parse(json); } catch { } hide(history, '_s', s); deliver(G, new PopStateEvent('popstate', { state: s })); },
  // A negative time means that the user has stopped it.
  refresh(ms, u) { clearTimeout(again); if (ms >= 0) again = setTimeout(() => u ? N.navigate(u, ms <= 1000, 'GET', '', null, '') : N.reload(), ms); },
  hashchange(o, n) { soon(() => deliver(G, new HashChangeEvent('hashchange', { oldURL: o, newURL: n }))); },
  media() { for (const r of mqls) { const m = r.deref(); if (!m) { mqls.delete(r); continue; } const v = N.media(m._q); if (v !== m._m) { m._m = v; deliver(m, new MediaQueryListEvent('change', { matches: v, media: m._q })); } } },
  anim(id) { const a = anims.get(id); if (a) a.finish(true); },
  takes, guest, guestFiles, dropInto, idb: l => idb().came(l), idbRest: () => idb().rest(),
  carried(done) { if (!done && carried) carried._e = 'none'; },
  mediaLoad(l) { for (const id of new Set(l)) { const el = wrap(id); if (el instanceof HTMLMediaElement) mSync(el); } },
  mediaEvent(id, what, v, text) { const el = wrap(id), m = el && med(el); if (!m) return; mRun(); if (m.open || what === 'gone') mNews[what](el, m, v, text); },
  mediaDo(id, what, v) { const el = wrap(id); mActs[what](el, med(el), v); },
  report, reportFar,
  // For extensions, which may look into what a page has closed.
  noTexts() { texts = false; }, shadowed() { shadows = true; }, shade(e) { return e instanceof Element ? wrap(N.shadow(e[I])) : null; },
  // ---- between worlds
  apart() { apart = true; mended(); }, farAsks(bits) { farAsks = bits; },
  hears: l => fromEvents.hears(l), open: l => fromEvents.open(l), step: l => fromEvents.step(l), shut: l => fromEvents.shut(l),
  changed([what, id, added, removed, prev, next, name, old]) { const l = askers(what, id, name); if (l) record(l, what, id, added, removed, wrap(prev), wrap(next), name, old); },
  change([what, id, a, b, c, d], by) {
    switch (what) {
      case 'insert': insert(wrap(id), wrap(a), wrap(b), by); break;
      case 'remove': removeNode(id, by); break;
      case 'clear': clear(wrap(id), null, by); break;
      case 'data': putData(id, a, b, c, d, by); break;
      case 'attr': setAttr(wrap(id), a, b, false, by); break;
      case 'bare': dropAttr(wrap(id), a, by); break;
      case 'style': putStyle(id, a, b, c); break;
      case 'shadows': shadows = true; break;
    }
  },
  use, settled,
  worker: workerNews, served: srvNews, servedEnd: srvEnd, workerRan: srvUp,
  workerModule(u) { bring('', u).then(srvUp, report).then(() => N.workerReady()); },
  imported(id, p, err) { const i = imps.get(id); imps.delete(id); if (i) err === null ? i[0](p) : i[1](new TypeError(err)); },
  moduleDone(p, id) { p.then(() => { if (id) deliver(wrap(id), new Event('load')); }, e => { report(e); if (id) deliver(wrap(id), new Event('load')); }); },
  farMail,
  mail(from, origin, v) { deliver(G, arrival(v, { origin, source: windowOf(from) })); },
  stored(session, key, oldValue, newValue, url) { deliver(G, new StorageEvent('storage', { key: stBack(key), oldValue: stBack(oldValue), newValue: stBack(newValue), url, storageArea: session ? G.sessionStorage : G.localStorage })); },
  // A channel never brings ports, and what is said in it may come from another process, which may have been taken
  // over: nothing is taken for the numbers that it names.
  cast(name, v) { for (const c of [...chans]) if (c.name === name) deliver(c, arrival([v[0], v[1], []], { origin: location.origin })); },
  port(id, v) { const p = ports.get(id); if (!p) return; let m; try { m = received(v); } catch { m = { bad: true }; } p._got(m); },
  frameFull(n, on) { const e = wrap(n); if (on) fsEnter(e, '').catch(() => { }); else if (fsList.some(x => x[0] === e)) fsLeave().catch(() => { }); },
  wasmFn, wasmFnId: f => { const i = wasmFnIds.get(f); return i === undefined ? -1 : i; }, wasmError, wasmList: r => [...r],
  typed(id, type, text) { begun = writing(wrap(id), type, text); return !outside(() => begun.next()).done; }, typedOn() { const w = begun; begun = null; if (w) outside(() => w.next()); },
  // Clipboard events return the page's own data if it handled the event.
  clip(id, type, text, files) {
    const dt = new DataTransfer(); if (type === 'paste') { if (text) dt.setData('text/plain', text); for (const file of filesGiven(files)) dt._d.push({ type: file.type, file }); }
    return deliver(wrap(id), new ClipboardEvent(type, { bubbles: true, cancelable: true, composed: true, clipboardData: dt })) ? null : dt.getData('text/plain');
  },
  emit(chan, json) { const a = JSON.parse(json); for (const f of ons.get(chan) || []) try { f(...a); } catch (e) { report(e); } },
  reply(id, ok, json) { const r = calls.get(id); calls.delete(id); if (r) ok ? r[0](JSON.parse(json)) : r[1](new Error(json)); },
  reject(p, r) { const ev = new PromiseRejectionEvent('unhandledrejection', { promise: p, reason: r, cancelable: true }); ev[S].near = true; if (deliver(G, ev)) N.log('error', 'Uncaught (in promise) ' + fmt(r)); },
  // Elements with an id are reachable as globals unless the name is taken.
  named: nameThem,
  handlers: handlersOf, handlersIn,
  // What the parser has done to the page, in five numbers each, see `News`. Returns whether anybody observes that.
  news(l) { let any = false; for (let i = 0; i < l.length; i += 5) { const p = l[i], a = askers(KIDS, p); if (a) { any = true; const n = [l[i + 1]], came = l[i + 2] !== 0; record(a, KIDS, p, came ? n : NIL, came ? NIL : n, wrap(l[i + 3]), wrap(l[i + 4]), null, null); } } return any; },
  upgrade(l) { whole(() => { for (const id of l) { const D = defined.get(N.tag(id)), w = wrap(id); if (D && w[S] !== 'custom') react(w, D); } }); },
  submit(f, b, x, y) { const w = wrap(f), s = b ? wrap(b) : null; if (s && s.type === 'image') hide(s, '_xy', [x, y]); w.requestSubmit(s); }, reset(f) { wrap(f).reset(); }, closeDialog(d) { wrap(d).requestClose(); }, unfold(d) { outside(() => wrap(d).toggleAttribute('open')); },
  popBy(b) { const e = wrap(b), p = popTarget(e); if (!p || !popKind(p)) return; const on = pops.includes(p), a = e.popoverTargetAction; outside(() => { if (on && a !== 'show') popHide(p); else if (!on && a !== 'hide') popShow(p, e); }); },
  // A click elsewhere, or Escape.
  popOut(a, b) { const p = popOf(wrap(a)); if (p === popOf(wrap(b))) outside(() => popClear(p, false)); }, popEsc() { popGone(); const p = pops.findLast(p => popKind(p) !== 'manual'); if (p) outside(() => popHide(p)); return !!p; },
  fullDone: fsDone, rest: mRest, back(json) { mPlace = JSON.parse(json); }, state(json) { hide(history, '_s', JSON.parse(json)); },
  // Elements that left the document no longer fill the screen.
  fullLost() { const l = fsList.filter(e => N.connected(e[0][I])); if (l.length) fsSet(l); else { fsSet([]); mTask(() => fsFire(document, 'change', '')); N.fullAsk(false); } },
  // What `import()` does: the page fetches all files of the module before it runs.
  import: bring,
  mayEval,
  // What a script that is put into the page may run, or null, and the same for an address that is code.
  scriptText(id, s) { const e = wrap(id); if ((e._ttx ?? '') === s) return s; try { return ttText(1, s, N.ns(id) === 1 ? 'SVGScriptElement text' : 'HTMLScriptElement text'); } catch (e) { report(e); return null; } },
  addressText(s) { try { const t = ttText(1, s, 'Location href'); if (URL.canParse('javascript:' + t)) return t; N.ttSink('Location href', s, ttPlace()); return null; } catch (e) { report(e); return null; } },
  // Something has gone against the policy of the page, at an element or none.
  breach(id, [documentURI, blockedURI, effectiveDirective, originalPolicy, sample, sourceFile], quiet, statusCode, lineNumber, columnNumber) {
    const about = N.inWorker !== null ? G : id ? wrap(id) : document;
    deliver(about, new SecurityPolicyViolationEvent('securitypolicyviolation', { bubbles: true, composed: true, documentURI, referrer: about === G ? '' : document.referrer, blockedURI, violatedDirective: effectiveDirective, effectiveDirective, originalPolicy, sample, disposition: quiet ? 'report' : 'enforce', statusCode, sourceFile, lineNumber, columnNumber }));
  },
  // Detached trees nobody references any more are handed back to be freed.
  sweep(roots, gc) { attrsOf = attrList = null; holdRanges(); const cand = loosen(roots); gc(); return fasten(cand); },
  // There is news for `performance`: files, or something new can be seen.
  timed() { look(); arm(); if (unseen.length) seenAt(N.lastPaint()); },
  // There is news from `media/webaudio.rs`.
  sound: waTurn, silence: waEnd,
  bridge: bridgeEntry, bequeath,
  // Another document comes into this window, and what scripts have put on the one before is not on it.
  turn() {
    [visited, states, files, waiting, from, painted, marks] = [null, [], [], [], 0, 0, []];
    for (const l of Object.values(document[L] || {})) for (const x of l) x.gone = true;
    const k = Object.keys(document), l = regs.get(N.doc) || []; for (let i = 0; i < l.length; i += 2) { count(l[i + 1], -1); l[i]._t.delete(document); }
    regsAt(N.doc, []); delete document[L]; delete document[H]; for (let i = 0; i < k.length; i++) Reflect.deleteProperty(document, k[i]); if (adopted(document).length) setAdopted(document, []);
  },
  unlocked() { document._plSync(0); },
  winFnCall,
  wrap,
};
// These send events.
for (const k of 'socket fetched flow wished sent ownCame crypted rtc popstate media anim mediaLoad mediaEvent mediaDo worker served servedEnd workerRan mail farMail stored cast port sound silence fullDone fullLost frameFull breach clip submit reset closeDialog turn idb idbRest emit reply'.split(' ')) { const f = hooks[k]; hooks[k] = (...a) => outside(() => f.apply(hooks, a)); }
return hooks;
})
