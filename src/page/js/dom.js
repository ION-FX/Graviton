// DOM and web platform classes on top of the native primitives in `N`.
// Every node is a NodeId on the native side; wrappers are created on demand.
(function (N, G) {
'use strict';
// No script can see these keys, or it could make an object that stands for any node or an event that seems to be real. So
// never hand one of them, or `wrap`, to a function that a page can replace.
const { secret } = N, { hasOwn } = Object;
const I = secret('id'), L = secret('listeners'), S = secret('state'), CH = secret('children'), CL = secret('classes'), CN = secret('nodes'), OBS = secret('observed'), ST = secret('style');
// The wrappers by the numbers of their nodes, without holes.
const W = [];
const F = N.F;
// Everything a worker finds before anything of the web is added.
const bare = N.inWorker === null ? null : new Set(Object.getOwnPropertyNames(G));
// `hide(o, k, v)` gives `o` a property that nobody lists, `def(o, props)` several. `prop(o, k, get, set)`
// is listed.
const { hide, def, prop } = F;
const tagProto = Object.create(null);
const defined = new Map(), tagOf = new Map(), upgrading = [];
const str = v => v === null ? 'null' : String(v);

const wrap = id => id ? W[id] ?? make(id) : null;
const keep = (id, w) => { for (let i = W.length; i < id; i++) W[i] = undefined; W[id] = w; };
function make(id) {
  let p;
  switch (N.type(id)) {
    case 1: {
      const ns = N.ns(id);
      p = ns === 0 ? htmlProto(N.tag(id)) : ns === 1 ? (svgProto[N.tag(id)] || SVGElement).prototype : (ns === 2 ? MathMLElement : Element).prototype;
      break;
    }
    case 3: p = Text.prototype; break;
    case 8: p = Comment.prototype; break;
    case 9: p = HTMLDocument.prototype; break;
    case 10: p = DocumentType.prototype; break;
    default: p = N.host(id) ? ShadowRoot.prototype : DocumentFragment.prototype;
  }
  return born(id, p);
}
const htmlProto = t => (tagProto[t] || (t.includes('-') ? HTMLElement : HTMLUnknownElement)).prototype;
function born(id, p) {
  let w = Object.create(p);
  w[I] = id;
  if (p === FormProto) w = new Proxy(w, formNames);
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
const byName = k => { const l = [...document.getElementsByName(k)].filter(e => /^(form|img|embed|object)$/.test(e.localName)); return l.length > 1 ? mkList(l) : l[0]; };

// ---------------------------------------------------------------- events
class Event {
  constructor(type, o) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Event': 1 argument required");
    o = o || {};
    this[S] = { type: String(type), bubbles: !!o.bubbles, cancelable: !!o.cancelable, composed: !!o.composed, target: null, cur: null, phase: 0, stop: false, now: false, prevented: false, time: N.now(), path: null, win: false, trusted: false, passive: false };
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
  get isTrusted() { return this[S].trusted; }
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
  initEvent(t, b, c) { Object.assign(this[S], { type: String(t), bubbles: !!b, cancelable: !!c }); }
}
for (const [k, v] of [['NONE', 0], ['CAPTURING_PHASE', 1], ['AT_TARGET', 2], ['BUBBLING_PHASE', 3]]) { Event[k] = v; hide(Event.prototype, k, v); }
// The fields of an event are in its state too, with a dollar in front.
const fieldGets = {}, fieldOf = f => fieldGets[f] || (fieldGets[f] = function () { return this[S][f]; });
const evClass = (name, base, fields, extra) => {
  const ks = Object.keys(fields), at = ks.map(k => '$' + k);
  const C = { [name]: class extends base {
    constructor(t, o) { super(t, o); o = o || {}; const s = this[S]; for (let i = 0; i < ks.length; i++) { const k = ks[i], v = o[k]; s[at[i]] = v === undefined ? fields[k] : v; } }
  } }[name];
  ks.forEach((k, i) => prop(C.prototype, k, fieldOf(at[i])));
  if (extra) def(C.prototype, extra);
  return C;
};
const FormDataEvent = evClass('FormDataEvent', Event, { formData: null });
const CustomEvent = evClass('CustomEvent', Event, { detail: null }, { initCustomEvent(t, b, c, d) { this.initEvent(t, b, c); this[S].$detail = d; } });
const UIEvent = evClass('UIEvent', Event, { detail: 0, view: null }, { get which() { return this._which || 0; }, initUIEvent(t, b, c, view = null, detail = 0) { this.initEvent(t, b, c); Object.assign(this[S], { $view: view, $detail: detail }); } });
const mods = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
const modState = { getModifierState(k) { return { Control: this.ctrlKey, Shift: this.shiftKey, Alt: this.altKey, Meta: this.metaKey }[k] || false; } };
const MouseEvent = evClass('MouseEvent', UIEvent, { clientX: 0, clientY: 0, screenX: 0, screenY: 0, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0, ...mods }, {
  get x() { return this.clientX; }, get y() { return this.clientY; },
  get pageX() { return this.clientX + G.scrollX; }, get pageY() { return this.clientY + G.scrollY; },
  get offsetX() { const t = this.target; return t && t.getBoundingClientRect ? this.clientX - t.getBoundingClientRect().left - (t.clientLeft || 0) : this.clientX; },
  get offsetY() { const t = this.target; return t && t.getBoundingClientRect ? this.clientY - t.getBoundingClientRect().top - (t.clientTop || 0) : this.clientY; },
  get layerX() { return this.offsetX; }, get layerY() { return this.offsetY; }, get which() { return !this.buttons && /^mouse(move|over|out|enter|leave)$/.test(this.type) ? 0 : this.button + 1; }, ...modState,
  initMouseEvent(t, b, c, view, detail, sx = 0, sy = 0, x = 0, y = 0, ctrl, alt, shift, meta, button = 0, rel = null) { this.initUIEvent(t, b, c, view, detail); Object.assign(this[S], { $screenX: sx, $screenY: sy, $clientX: x, $clientY: y, $ctrlKey: !!ctrl, $altKey: !!alt, $shiftKey: !!shift, $metaKey: !!meta, $button: button, $relatedTarget: rel }); },
});
const PointerEvent = evClass('PointerEvent', MouseEvent, { pointerId: 1, width: 1, height: 1, pressure: 0, tangentialPressure: 0, tiltX: 0, tiltY: 0, twist: 0, pointerType: 'mouse', isPrimary: true }, { getCoalescedEvents() { return this.isTrusted && this.type === 'pointermove' ? [this] : []; }, getPredictedEvents() { return []; } });
const WheelEvent = evClass('WheelEvent', MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }, { get wheelDelta() { return -this.deltaY * 1.2; }, get wheelDeltaY() { return -this.deltaY * 1.2; }, get wheelDeltaX() { return -this.deltaX * 1.2; } });
class DataTransferItem {
  constructor(l, i) { hide(this, '_l', l); hide(this, '_i', i); }
  get kind() { return this._i.file ? 'file' : 'string'; } get type() { return this._i.type; }
  getAsString(f) { if (!this._i.file && f) { const v = this._i.data; queueMicrotask(() => f(v)); } } getAsFile() { return this._i.file instanceof File ? this._i.file : null; } webkitGetAsEntry() { const f = this.getAsFile(); return f && fileEntry(f); }
}
class DataTransferItemList {
  constructor(t) { hide(this, '_t', t); } get length() { return this._t._d.length; } [Symbol.iterator]() { return this._t._d.map(i => new DataTransferItem(this, i))[Symbol.iterator](); }
  add(d, t) { if (typeof d === 'string') this._t.setData(t, d); else this._t._d.push({ type: d.type, file: d }); return new DataTransferItem(this, this._t._d.at(-1)); }
  remove(i) { this._t._fl = null; this._t._d.splice(i, 1); } clear() { this._t._fl = null; this._t._d.length = 0; }
}
for (let i = 0; i < 16; i++) Object.defineProperty(DataTransferItemList.prototype, i, { get() { const d = this._t._d[i]; return d && new DataTransferItem(this, d); }, configurable: true });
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
const KeyboardEvent = evClass('KeyboardEvent', UIEvent, { key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, ...mods }, { get which() { return this.keyCode; }, ...modState, initKeyboardEvent(t, b, c, view, key = '', loc = 0, ctrl, alt, shift, meta) { this.initUIEvent(t, b, c, view); Object.assign(this[S], { $key: String(key), $location: loc, $ctrlKey: !!ctrl, $altKey: !!alt, $shiftKey: !!shift, $metaKey: !!meta }); } });
const InputEvent = evClass('InputEvent', UIEvent, { data: null, inputType: '', isComposing: false, dataTransfer: null }, { getTargetRanges() { return this._r || []; } });
const FocusEvent = evClass('FocusEvent', UIEvent, { relatedTarget: null });
const TouchEvent = evClass('TouchEvent', UIEvent, { touches: [], targetTouches: [], changedTouches: [], ...mods });
const CompositionEvent = evClass('CompositionEvent', UIEvent, { data: '' });
const ClipboardEvent = evClass('ClipboardEvent', Event, { clipboardData: null });
const MessageEvent = evClass('MessageEvent', Event, { data: null, origin: '', lastEventId: '', source: null, ports: [] });
const ErrorEvent = evClass('ErrorEvent', Event, { message: '', filename: '', lineno: 0, colno: 0, error: null });
const PromiseRejectionEvent = evClass('PromiseRejectionEvent', Event, { promise: null, reason: undefined });
const PopStateEvent = evClass('PopStateEvent', Event, { state: null, hasUAVisualTransition: false });
const HashChangeEvent = evClass('HashChangeEvent', Event, { oldURL: '', newURL: '' });
const PageTransitionEvent = evClass('PageTransitionEvent', Event, { persisted: false });
const BeforeUnloadEvent = evClass('BeforeUnloadEvent', Event, {}, { get returnValue() { return this[S].text || ''; }, set returnValue(v) { this[S].text = String(v); } });
const ProgressEvent = evClass('ProgressEvent', Event, { lengthComputable: false, loaded: 0, total: 0 });
const StorageEvent = evClass('StorageEvent', Event, { key: null, oldValue: null, newValue: null, url: '', storageArea: null });
const SubmitEvent = evClass('SubmitEvent', Event, { submitter: null });
const CloseEvent = evClass('CloseEvent', Event, { wasClean: false, code: 0, reason: '' });
const TransitionEvent = evClass('TransitionEvent', Event, { propertyName: '', elapsedTime: 0, pseudoElement: '' });
const AnimationEvent = evClass('AnimationEvent', Event, { animationName: '', elapsedTime: 0, pseudoElement: '' });
const MediaQueryListEvent = evClass('MediaQueryListEvent', Event, { matches: false, media: '' });
const ToggleEvent = evClass('ToggleEvent', Event, { oldState: '', newState: '' });
for (const [C, p, l] of [[WheelEvent, 'DOM_DELTA_', ['PIXEL', 'LINE', 'PAGE']], [KeyboardEvent, 'DOM_KEY_LOCATION_', ['STANDARD', 'LEFT', 'RIGHT', 'NUMPAD']]]) l.forEach((k, i) => { C[p + k] = i; hide(C.prototype, p + k, i); });
const evs = { DataTransfer, DataTransferItem, DataTransferItemList, Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, WheelEvent, DragEvent, KeyboardEvent, InputEvent, FocusEvent, TouchEvent, CompositionEvent, ClipboardEvent, MessageEvent, ErrorEvent, PromiseRejectionEvent, PopStateEvent, HashChangeEvent, PageTransitionEvent, BeforeUnloadEvent, ProgressEvent, StorageEvent, SubmitEvent, CloseEvent, TransitionEvent, AnimationEvent, MediaQueryListEvent, ToggleEvent };

// Where an error was thrown, going by its trace.
const placeOf = e => { const m = e && typeof e.stack === 'string' && /^ +at (?:.*\()?((?:https?|blob|data|file|graviton):[^\s()]*?):(\d+)(?::(\d+))?\)?$/m.exec(e.stack); return m ? [m[1], +m[2], +(m[3] || 0)] : null; };
// `file` is the script that could not be run, for errors without a trace.
function report(e, file) {
  if (reporting) return N.log('error', fmt(e));
  reporting = true;
  try {
    const at = placeOf(e), [filename, lineno, colno] = at || [file || '', 0, 0], message = e && e.message ? (e.name || 'Error') + ': ' + e.message : String(e), all = fmt(e) + (at || !file ? '' : ' in ' + file);
    const ev = new ErrorEvent('error', { message, error: e, filename, lineno, colno, cancelable: true }); ev[S].near = true;
    if (!G.dispatchEvent(ev)) N.log('caught', 'Uncaught, but the page knows: ' + all);
    else if (N.inWorker === null) N.log('error', 'Uncaught ' + all);
    else N.workerError(message, filename, lineno, all);
  } finally { reporting = false; }
}
let reporting = false;
// The same for a script of another origin, as the native side knows: the page was given that file to run it, not to
// read it, and what goes wrong in it tells what it says. So the user gets to know, and the page only that there was
// something. Only what the error has of its own is read: nothing that a page can replace must get hold of it.
const { getOwnPropertyDescriptor: ownDesc, hasOwn: ownHas } = Object, farApply = Reflect.apply;
function reportFar(e, file) {
  const d = e !== null && typeof e === 'object' ? ownDesc(e, 'message') : undefined;
  N.log('error', 'Uncaught ' + (d && ownHas(d, 'value') && typeof d.value === 'string' ? d.value : 'error') + ' in ' + file + ', a script of another origin');
  if (reporting) return; reporting = true;
  try { if (G.dispatchEvent(new ErrorEvent('error', { message: 'Script error.', cancelable: true })) && N.inWorker !== null) N.workerError('Script error.', '', 0, 'Script error.'); } finally { reporting = false; }
}
// While such a script runs, the page's `Error.prepareStackTrace` is not asked either: the engine would hand it every
// error there as it is made. What sets it in that time is not kept.
const farPrep = ownDesc(Error, 'prepareStackTrace'), farError = Error; let farDepth = 0, farKept;
function farTrace(on) {
  if (!farPrep || (on ? farDepth++ : --farDepth)) return;
  if (on) farKept = farApply(farPrep.get, farError, []);
  farApply(farPrep.set, farError, [on ? undefined : farKept]); if (!on) farKept = undefined;
}
const fmt = e => e && e.stack !== undefined && e.message !== undefined ? e.stack && String(e.stack).includes(e.message) ? String(e.stack) : `${e.name}: ${e.message}\n${e.stack}` : inspect(e);

// Listeners are lists by type. Most types that pages send have none anywhere; `added` counts
// the listeners there have been, to notice new ones.
const heard = new Set();
let added = 0, shadows = false;
const none = l => l === undefined || l.length === 0;
class EventTarget {
  addEventListener(type, fn, o) {
    if (fn == null) return;
    const t = this == null ? G : this;
    const cap = typeof o === 'boolean' ? o : !!(o && o.capture);
    const m = t[L] || hide(t, L, Object.create(null))[L];
    type = String(type);
    const l = m[type] || (m[type] = []);
    for (let i = 0; i < l.length; i++) if (l[i].fn === fn && l[i].cap === cap) return;
    const sig = o && o.signal;
    if (sig && sig.aborted) return;
    l.push({ fn, cap, once: !!(o && o.once), passive: o && o.passive, gone: false });
    added++;
    if (!heard.has(type)) { heard.add(type); N.listens(type); }
    if (type === 'slotchange') queueMicrotask(() => slotLook(t));
    if (sig) sig.addEventListener('abort', () => t.removeEventListener(type, fn, cap));
  }
  removeEventListener(type, fn, o) {
    const t = this == null ? G : this, m = t[L];
    if (!m) return;
    const cap = typeof o === 'boolean' ? o : !!(o && o.capture), l = m[type = String(type)];
    if (!l) return;
    for (let i = 0; i < l.length; i++) if (l[i].fn === fn && l[i].cap === cap) { l[i].gone = true; m[type] = l.filter((_, k) => k !== i); return; }
  }
  dispatchEvent(ev) {
    if (!(ev instanceof Event)) throw new TypeError("parameter 1 is not of type 'Event'");
    const t = this == null ? G : this;
    if (ev instanceof MouseEvent && ev.type === 'click' && t instanceof Element && (ev.bubbles || /^(a|area|button|input|label|summary)$/.test(t.localName))) {
      given = ev; N.click(t[I]);
      if (given === null) return !ev[S].prevented;
      given = null;
    }
    return dispatch(t, ev);
  }
}
// The click that a script sends: it does what a click does, with this event.
let given = null;
// Whether an event comes from outside, not from a script that is still running. Then promises get
// their turn after each listener, while the event is still `window.event`.
let outer = false;
const outside = f => { const was = outer; outer = true; try { return f(); } finally { outer = was; } };
// Counts what listeners have thrown.
let threw = 0;
function fire(t, ev, cap, both) {
  const s = ev[S], l = t[L] && t[L][s.type];
  if (!l) return;
  s.cur = t;
  for (let i = 0, n = l.length; i < n; i++) {
    const e = l[i];
    if (e.gone || (!both && e.cap !== cap)) continue;
    if (e.once) t.removeEventListener(s.type, e.fn, e.cap);
    s.passive = !!e.passive;
    const old = G.event, out = outer;
    outer = false;
    try {
      hide(G, 'event', ev);
      if (typeof e.fn === 'function') e.fn.call(t, ev);
      else if (e.fn) { const f = e.fn.handleEvent; if (typeof f !== 'function') throw new TypeError("EventListener's 'handleEvent' is not a function"); f.call(e.fn, ev); }
    } catch (x) { threw++; report(x); }
    if (out) N.settle();
    outer = out;
    G.event = old;
    s.passive = false;
    if (s.now) return;
  }
}
function dispatch(t, ev) {
  const s = ev[S], type = s.type, id = t[I];
  if (s.phase) throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
  if (apart && !s.near && (id !== undefined || t === G)) { const l = N.hearers(type); if (l !== null) return dispatchAll(t, ev, l); }
  if (id === undefined) { s.target = s.about || t; s.phase = 2; if (!s.stop) fire(t, ev, false, true); s.cur = null; s.phase = 0; s.stop = s.now = false; return !s.prevented; }
  if (!shadows && !heard.has(type)) { s.target = t; return !s.prevented; }
  // Pairs of a node and the target as seen from there, and the window at the end.
  const way = N.path(id, s.composed), n = way.length / 2, win = way[2 * n - 2] === N.doc && type !== 'load', end = win ? n + 1 : n;
  const node = i => i === 0 ? t : i < n ? W[way[2 * i]] : G, seen = i => wrap(way[2 * (i < n ? i : n - 1) + 1]);
  const hears = i => { const w = node(i), m = w && w[L]; return !!m && !none(m[type]); };
  let at = added, has = [];
  for (let i = 0; i < end; i++) has.push(hears(i));
  const now = i => at === added ? has[i] : hears(i);
  s.path = way; s.win = win;
  for (let i = end - 1; i > 0 && !s.stop; i--) if (now(i)) { s.phase = i < n && way[2 * i] === way[2 * i + 1] ? 2 : 1; s.target = seen(i); fire(node(i), ev, true); }
  for (let i = 0; i < end && !s.stop; i++) {
    if (!now(i)) continue;
    const self = i < n && way[2 * i] === way[2 * i + 1];
    if (!self && !s.bubbles) continue;
    s.phase = self ? 2 : 3; s.target = seen(i);
    fire(node(i), ev, false, i === 0);
  }
  s.target = seen(end - 1);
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
  const way = alone ? NIL : N.path(id, s.composed), n = way.length / 2, win = alone || way[2 * n - 2] === N.doc && type !== 'load', end = win ? n + 1 : n;
  const no = farNo = after(farNo), far = []; let fields = null;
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
    s.phase = own(i) ? 2 : cap ? 1 : 3; s.target = alone ? s.about || t : wrap(way[2 * (i < n ? i : n - 1) + 1]);
    const here = () => fire(i === 0 ? t : i < n ? wrap(way[2 * i]) : G, ev, cap, both);
    // Extensions come before the page, which could keep the event from them.
    if (away) here();
    for (let k = 0; k < far.length && !s.now; k += 2) if (far[k + 1].has(i)) {
      const r = N.far(far[k], 'step', [no, i, cap, both, s.phase, (s.prevented ? 4 : 0) | (outer ? 8 : 0)]);
      if (r & 1) s.stop = true; if (r & 2) s.now = true; if (r & 4) s.prevented = true;
    }
    if (!away && !s.now) here();
  };
  for (let i = end - 1; i > 0 && !s.stop; i--) step(i, true, false);
  for (let i = 0; i < end && !s.stop; i++) if (s.bubbles || own(i)) step(i, false, i === 0);
  for (let k = 0; k < far.length; k += 2) N.far(far[k], 'shut', [no]);
  s.target = alone ? s.about || t : wrap(way[2 * n - 1]);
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
    Object.assign(s, { trusted, time, path: way, win });
    opened.set(no, { ev, way, about });
  },
  step([no, i, cap, both, phase, bits]) {
    const { ev, way, about } = opened.get(no), s = ev[S], n = way.length / 2, was = outer;
    s.phase = phase; s.target = n ? wrap(way[2 * (i < n ? i : n - 1) + 1]) : about ? document : G; s.prevented = !!(bits & 4); s.stop = s.now = false;
    outer = !!(bits & 8);
    try { fire(i < n ? wrap(way[2 * i]) : G, ev, cap, both); } finally { outer = was; }
    return (s.stop ? 1 : 0) | (s.now ? 2 : 0) | (s.prevented ? 4 : 0);
  },
  shut([no]) { const o = opened.get(no); if (!o) return; opened.delete(no); const s = o.ev[S]; s.cur = null; s.phase = 0; s.path = null; s.stop = s.now = false; },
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
    const o = l[i + 1], r = Object.create(MutationRecord.prototype);
    r.type = type; r.target = t;
    r.addedNodes = a; r.removedNodes = d;
    r.previousSibling = prev; r.nextSibling = next;
    r.attributeName = name; r.attributeNamespace = null;
    r.oldValue = (what === ATTRS ? o.attributeOldValue : o.characterDataOldValue) ? old : null;
    l[i]._q.push(r);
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
  for (const mo of [...MOs]) if (mo._q.length) { const q = mo.takeRecords(); try { mo._cb.call(mo, q, mo); } catch (e) { report(e); } }
}
class MutationRecord {}
class MutationObserver {
  constructor(cb) { hide(this, '_cb', cb); hide(this, '_t', new Set()); hide(this, '_q', []); }
  observe(n, o) {
    const id = ids(n), l = regs.get(id) || [], i = l.indexOf(this); o = { ...o };
    if (o.attributes === undefined && (o.attributeFilter || o.attributeOldValue)) o.attributes = true;
    if (o.characterData === undefined && o.characterDataOldValue) o.characterData = true;
    if (!o.childList && !o.attributes && !o.characterData) throw new TypeError("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
    if (i < 0) l.push(this, o); else { count(l[i + 1], -1); l[i + 1] = o; }
    count(o, 1); regsAt(id, l); this._t.add(n); MOs.add(this);
  }
  disconnect() { for (const n of this._t) { const l = regs.get(n[I]); count(l.splice(l.indexOf(this), 2)[1], -1); regsAt(n[I], l); } this._t.clear(); this._q.length = 0; MOs.delete(this); }
  takeRecords() { return this._q.splice(0); }
}

// ---------------------------------------------------------------- collections
class NodeList {
  item(i) { return this[i] || null; }
  forEach(f, t) { for (let i = 0; i < this.length; i++) f.call(t, this[i], i, this); }
}
class HTMLCollection {
  item(i) { return this[i] || null; }
  namedItem(n) { n = String(n); for (const e of this) if (e.id === n || e.getAttribute('name') === n) return e; return null; }
}
class HTMLOptionsCollection extends HTMLCollection {}
class RadioNodeList extends NodeList { get value() { const r = [...this].find(e => e.type === 'radio' && e.checked); return r ? r.value : ''; } set value(v) { const r = [...this].find(e => e.type === 'radio' && e.value === String(v)); if (r) r.checked = true; } }
const radioList = l => Object.setPrototypeOf(mkList(l), RadioNodeList.prototype);
class HTMLFormControlsCollection extends HTMLCollection { namedItem(n) { const l = n === '' ? [] : [...this].filter(e => e.id === n || e.getAttribute('name') === n); return l.length > 1 ? radioList(l) : l[0] || null; } }
class HTMLAllCollection { item(i) { return isNaN(i) ? this.namedItem(i) : this[i] || null; } }
HTMLAllCollection.prototype.namedItem = HTMLCollection.prototype.namedItem;
for (const C of [NodeList, HTMLCollection, HTMLAllCollection]) hide(C.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
for (const k of ['keys', 'values', 'entries']) hide(NodeList.prototype, k, Array.prototype[k]);
// Interfaces of objects that scripts get but can't make. They exist for `instanceof` and for
// tests of what the browser has.
const named = {};
function iface(name, base) {
  const C = { [name]: function () { throw new TypeError('Illegal constructor'); } }[name];
  if (base) { Object.setPrototypeOf(C, base); Object.setPrototypeOf(C.prototype, base.prototype); }
  return named[name] = C;
}
function brand(name, o, base) { Object.setPrototypeOf(o, (named[name] || iface(name, base)).prototype); return o; }
function listType(name) { const C = iface(name); def(C.prototype, { item(i) { return this[i] || null; } }); hide(C.prototype, 'length', 0); hide(C.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]); return C; }
function listOf(C, a) { const l = Object.create(C.prototype); for (let i = 0; i < a.length; i++) l[i] = a[i]; hide(l, 'length', a.length); return l; }
const StyleSheetList = listType('StyleSheetList'), CSSRuleList = listType('CSSRuleList'), FileList = listType('FileList'), DOMRectList = listType('DOMRectList'), DOMStringMap = iface('DOMStringMap'), ValidityState = iface('ValidityState');
const mkList = N.list;
/** One of a document's collections, always the same object: `document.forms.login`. */
function collected(d, sel) {
  const all = d._lists || (hide(d, '_lists', {}), d._lists);
  return all[sel] || (all[sel] = found(d, sel));
}
// `get` finds what is in the collection at the moment: a list with the prototype `proto`.
function live(proto, get) {
  // `own`: whether a script gave it properties.
  let at = -1, own = false, l;
  const cur = () => { if (N.epoch() !== at) { l = get(); at = N.epoch(); } return l; }, names = proto.namedItem;
  return new Proxy(Object.create(proto), {
    get(t, k) {
      const v = cur()[k];
      if (own && Object.hasOwn(t, k) && !Object.hasOwn(l, k)) return t[k];
      return v !== undefined ? v : k in t ? t[k] : names && typeof k === 'string' ? names.call(l, k) || undefined : undefined;
    },
    defineProperty(t, k, d) { own = true; return Reflect.defineProperty(t, k, d); },
    has(t, k) { return k in cur() || k in t; },
    ownKeys() { return Object.keys(cur()); },
    getOwnPropertyDescriptor(t, k) { return k !== 'length' && Object.hasOwn(cur(), k) ? { value: l[k], configurable: true, enumerable: true, writable: false } : undefined; },
  });
}
const found = (n, sel) => live(HTMLCollection.prototype, () => N.found(n[I], sel, HTMLCollection.prototype));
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
      else if (typeof r !== 'string') attrCall(w, ...r);
      else if (typeof w[r] === 'function') try { w[r](); } catch (e) { report(e); }
    }
    if (queues.get(w) === q) queues.delete(w);
  }
}
// One operation made of several.
function whole(f) { if (!defined.size) return f(); const was = begin(); try { return f(); } finally { end(was); } }
function removeNode(id) { if (away) return change('remove', id); const o = begin(); removeNodeIn(id); end(o); }
function removeNodeIn(id) {
  const p = N.parent(id);
  if (!p) return;
  const l = askers(KIDS, p), a = l && N.prev(id), b = l && N.next(id);
  const was = defined.size && N.connected(id);
  N.remove(id);
  if (l) record(l, KIDS, p, NIL, [id], wrap(a), wrap(b), null, null);
  if (was) for (const c of N.customs(id)) { const w = wrap(c); if (w[S] === 'custom') react(w, 'disconnectedCallback'); }
}
const parseDoc = (h, ...x) => { N.others(); return N.parseDoc(h, ...x); };
function customIn(id) { return defined.size ? N.customs(id) : []; }
// What came out of text: a fragment whose custom elements will be upgraded in this operation.
function parsed(id, s) { const f = N.parse(id, s), r = defined.size ? N.rootOf(id, true) : 0; if (r && (r === N.doc || N.type(r) !== 9)) for (const c of N.customs(f)) react(wrap(c), defined.get(N.tag(c))); return wrap(f); }
function connect(id) {
  const w = wrap(id);
  if (w[S] === 'custom') react(w, 'connectedCallback'); else { const D = defined.get(N.tag(id)); if (D) react(w, D); }
}
const fits = (p, n, old) => { if (!N.fits(p, n, old)) throw new DOMException('The new child cannot be there.', 'HierarchyRequestError'); };
function insert(parent, node, before) {
  const p = parent[I], n = ids(node), b = before ? ids(before) : 0;
  if (away) {
    fits(p, n, 0);
    if (b && N.parent(b) !== p) throw new DOMException('The node before which the new node is to be inserted is not a child of this node.', 'NotFoundError');
    change('insert', p, n, b);
    return node;
  }
  // How it went: whether scripts are among what came, and the custom elements.
  const r = N.put(p, n, b);
  if (r === 0) return node;
  if (r !== -1) {
    if (typeof r === 'number') N.runInserted();
    else { const o = begin(); for (let i = 1; i < r.length; i++) connect(r[i]); end(o); if (r[0]) N.runInserted(); }
    return node;
  }
  fits(p, n, 0);
  if (b && N.parent(b) !== p) throw new DOMException('The node before which the new node is to be inserted is not a child of this node.', 'NotFoundError');
  if (n === b) return node;
  const frag = N.type(n) === 11;
  const list = frag ? N.kids(n) : [n];
  if (!list.length) return node;
  const o = defined.size ? begin() : 0;
  if (!frag) removeNodeIn(n);
  const from = frag ? askers(KIDS, n) : null, to = askers(KIDS, p), prev = to && wrap(b ? N.prev(b) : N.last(p));
  const flags = N.insert(p, list, b);
  if (from) record(from, KIDS, n, NIL, list, null, null, null, null);
  if (to) record(to, KIDS, p, list, NIL, prev, before || null, null, null);
  if (flags & CUSTOM) for (const id of list) for (const c of N.customs(id)) connect(c);
  if (o !== 0) end(o);
  if (flags & SPECIAL) N.runInserted();
  return node;
}
const toNode = x => x instanceof Node ? x : document.createTextNode(str(x));
function toFrag(a) {
  if (a.length === 1) return toNode(a[0]);
  const f = document.createDocumentFragment();
  for (const x of a) f.appendChild(toNode(x));
  return f;
}
class Node extends EventTarget {
  get nodeName() { const t = N.type(this[I]); return t === 1 ? this.tagName : { 3: '#text', 8: '#comment', 9: '#document', 11: '#document-fragment' }[t] || 'html'; }
  set nodeValue(v) { const t = N.type(this[I]); if (t === 3 || t === 8) this.data = v ?? null; }
  get childNodes() { return this[CN] || (hide(this, CN, live(NodeList.prototype, () => N.childList(this[I], true, NodeList.prototype))), this[CN]); }
  get baseURI() { return N.baseUrl(); }
  set textContent(v) {
    v = v == null ? '' : String(v);
    const t = N.type(this[I]);
    if (t === 3 || t === 8) { this.data = v; return; }
    if (t === 9) return;
    clear(this);
    if (v) insert(this, document.createTextNode(v), null);
  }
  appendChild(n) { return insert(this, n, null); }
  insertBefore(n, b) { return insert(this, n, b || null); }
  removeChild(n) {
    if (N.parent(ids(n)) !== this[I]) throw new DOMException('The node to be removed is not a child of this node.', 'NotFoundError');
    removeNode(n[I]);
    return n;
  }
  replaceChild(n, o) { fits(this[I], ids(n), ids(o)); const next = o.nextSibling === n ? n.nextSibling : o.nextSibling; whole(() => { this.removeChild(o); insert(this, n, next); }); return o; }
  cloneNode(deep) { const c = wrap(N.clone(this[I], !!deep)); if (defined.size) customElements.upgrade(c); return c; }
  compareDocumentPosition(n) {
    if (n === this) return 0;
    const a = this[I], b = ids(n);
    if (N.contains(a, b)) return 20;
    if (N.contains(b, a)) return 10;
    if (N.rootOf(a) !== N.rootOf(b)) return 37;
    return N.order(a, b) < 0 ? 4 : 2;
  }
  isSameNode(n) { return n === this; }
  isEqualNode(n) { return n != null && this.nodeType === n.nodeType && N.html(this[I], true) === N.html(n[I], true); }
  getRootNode(o) { return wrap(N.rootOf(this[I], !!(o && o.composed))); }
  normalize() {
    for (let c = this.firstChild, n; c; c = n) {
      n = c.nextSibling;
      if (c.nodeType !== 3) c.normalize();
      else if (!c.data) c.remove();
      else { let s = c.data; for (; n && n.nodeType === 3; n = c.nextSibling) { s += n.data; n.remove(); } if (s !== c.data) c.data = s; }
    }
  }
  lookupPrefix() { return null; } isDefaultNamespace(n) { return (n || null) === this.lookupNamespaceURI(null); }
  lookupNamespaceURI() { return this.namespaceURI || null; }
}
native(Node.prototype, 'nodeType nodeValue parentNode parentElement firstChild lastChild nextSibling previousSibling ownerDocument isConnected textContent', 'hasChildNodes contains');
[['ELEMENT_NODE', 1], ['ATTRIBUTE_NODE', 2], ['TEXT_NODE', 3], ['CDATA_SECTION_NODE', 4], ['PROCESSING_INSTRUCTION_NODE', 7], ['COMMENT_NODE', 8], ['DOCUMENT_NODE', 9], ['DOCUMENT_TYPE_NODE', 10], ['DOCUMENT_FRAGMENT_NODE', 11],
  ['DOCUMENT_POSITION_DISCONNECTED', 1], ['DOCUMENT_POSITION_PRECEDING', 2], ['DOCUMENT_POSITION_FOLLOWING', 4], ['DOCUMENT_POSITION_CONTAINS', 8], ['DOCUMENT_POSITION_CONTAINED_BY', 16]].forEach(([k, v]) => { Node[k] = v; hide(Node.prototype, k, v); });
function clear(p) {
  if (away) return change('clear', p[I]);
  const id = p[I], l = askers(KIDS, id), gone = l ? N.kids(id) : NIL, c = defined.size && N.connected(id) ? N.customs(id, true) : NIL;
  N.clear(id);
  if (gone.length) record(l, KIDS, id, NIL, gone, null, null, null, null);
  if (c.length) { const o = begin(); for (const x of c) { const w = wrap(x); if (w[S] === 'custom') react(w, 'disconnectedCallback'); } end(o); }
}

const childLike = o => { def(o, childMixin); native(o, 'nextElementSibling previousElementSibling'); };
const childMixin = {
  remove() { removeNode(this[I]); },
  before(...a) { const p = this.parentNode; if (!p) return; let n = this.previousSibling; while (n && a.includes(n)) n = n.previousSibling; const f = toFrag(a); insert(p, f, n ? n.nextSibling : p.firstChild); },
  after(...a) { const p = this.parentNode; if (!p) return; let n = this.nextSibling; while (n && a.includes(n)) n = n.nextSibling; insert(p, toFrag(a), n); },
  replaceWith(...a) { const p = this.parentNode; if (!p) return; let n = this.nextSibling; while (n && a.includes(n)) n = n.nextSibling; const f = toFrag(a); if (f === this) return; fits(p[I], f[I], this[I]); whole(() => { if (this.parentNode === p) this.remove(); insert(p, f, n); }); },
};
const badSel = s => new DOMException(`'${s}' is not a valid selector.`, 'SyntaxError');
const parentLike = o => { def(o, parentMixin); native(o, 'firstElementChild lastElementChild childElementCount', 'querySelector querySelectorAll'); };
const parentMixin = {
  append(...a) { if (a.length) insert(this, toFrag(a), null); },
  prepend(...a) { if (a.length) insert(this, toFrag(a), this.firstChild); },
  replaceChildren(...a) { const f = a.length ? toFrag(a) : null; if (f && this[I] !== N.doc) fits(this[I], f[I], 0); whole(() => { clear(this); if (f) insert(this, f, null); }); },
  get children() { return this[CH] || (hide(this, CH, live(HTMLCollection.prototype, () => N.childList(this[I], false, HTMLCollection.prototype))), this[CH]); },
};
const byMixin = {
  getElementsByTagName(t) { t = tagSel(String(t)); return this === document ? collected(this, t) : found(this, t); },
  getElementsByTagNameNS(ns, t) { return this.getElementsByTagName(t); },
  getElementsByClassName(c) { const s = String(c).trim().split(/\s+/).map(x => '.' + CSS.escape(x)).join(''); return s === '.' ? live(HTMLCollection.prototype, () => N.list(NIL, HTMLCollection.prototype)) : found(this, s); },
};

const putData = (id, v) => { if (away) return change('data', id, v); const l = askers(TEXT, id), o = l && N.data(id); N.setData(id, v); if (l) record(l, TEXT, id, NIL, NIL, null, null, null, o); };
class CharacterData extends Node {
  set data(v) { putData(this[I], v === null ? '' : String(v)); }
  get length() { return this.data.length; }
  appendData(s) { this.data += s; }
  _at(o) { o = o >>> 0; if (o > this.length) throw new DOMException(`The offset ${o} is greater than the node's length (${this.length}).`, 'IndexSizeError'); return o; }
  insertData(o, s) { this.replaceData(o, 0, s); }
  deleteData(o, c) { this.replaceData(o, c, ''); }
  replaceData(o, c, s) { const d = this.data; o = this._at(o); this.data = d.slice(0, o) + s + d.slice(o + (c >>> 0)); }
  substringData(o, c) { return this.data.substr(this._at(o), c >>> 0); }
}
native(CharacterData.prototype, 'data');
childLike(CharacterData.prototype);
class Text extends CharacterData {
  constructor(s) { super(); return adopt(N.createText(s === undefined ? '' : String(s)), new.target); }
  get wholeText() { let n = this, p, s = ''; while ((p = n.previousSibling) && p.nodeType === 3) n = p; for (; n && n.nodeType === 3; n = n.nextSibling) s += n.data; return s; }
  get assignedSlot() { return wrap(N.slotOf(this[I])); }
  splitText(o) { o = this._at(o); const t = document.createTextNode(this.data.slice(o)); this.data = this.data.slice(0, o); if (this.parentNode) insert(this.parentNode, t, this.nextSibling); return t; }
}
class CDATASection extends Text {}
class Comment extends CharacterData { constructor(s) { super(); return adopt(N.createComment(s === undefined ? '' : String(s)), new.target); } }
class ProcessingInstruction extends CharacterData { get nodeType() { return 7; } get nodeName() { return this.target; } get sheet() { return null; } }
class DocumentType extends Node { get name() { return 'html'; } get publicId() { return ''; } get systemId() { return ''; } }
childLike(DocumentType.prototype);
class DocumentFragment extends Node {
  constructor() { super(); return adopt(N.createFragment(), new.target); }
}
native(DocumentFragment.prototype, '', 'getElementById');
parentLike(DocumentFragment.prototype);
function adopt(id, C) { const w = Object.create(C.prototype); w[I] = id; keep(id, w); return w; }

const AN = secret('name'), AV = secret('value'), AE = secret('element');
const spaces = { xlink: 'http://www.w3.org/1999/xlink', xml: 'http://www.w3.org/XML/1998/namespace', xmlns: 'http://www.w3.org/2000/xmlns/' };
// The prefix that an attribute of SVG or MathML has, or null.
const prefixOf = a => { const m = /^(xlink|xml|xmlns):/.exec(a[AN]); return m && (!a[AE] || N.ns(a[AE][I])) ? m[1] : null; };
// The attributes of the element that was asked last, as loops ask again and again.
let attrsOf = null, attrList = null;
class Attr {
  constructor(n, v, e) { this[AN] = n; this[AV] = v; this[AE] = e; }
  get name() { return this[AN]; } get localName() { const p = prefixOf(this); return p ? this[AN].slice(p.length + 1) : this[AN]; } get nodeName() { return this[AN]; } get nodeType() { return 2; } get specified() { return true; }
  get value() { const e = this.ownerElement; return e ? N.attr(e[I], this[AN]) : this[AV]; }
  set value(v) { this[AV] = String(v); const e = this.ownerElement; if (e) setAttr(e, this[AN], this[AV]); }
  get nodeValue() { return this.value; } set nodeValue(v) { this.value = v; } get textContent() { return this.value; } set textContent(v) { this.value = v; } get ownerElement() { const e = this[AE]; return e && N.attr(e[I], this[AN]) !== null ? e : null; } get namespaceURI() { return this[AN] === 'xmlns' && this[AE] && N.ns(this[AE][I]) ? spaces.xmlns : spaces[prefixOf(this)] || null; } get prefix() { return prefixOf(this); }
}
class NamedNodeMap {
  item(i) { return this[i] || null; }
  getNamedItem(n) { return this._e.getAttributeNode(n); }
  setNamedItem(a) { return this._e.setAttributeNode(a); }
  removeNamedItem(n) { const a = this.getNamedItem(n); if (!a) throw new DOMException(`No item with name '${n}' was found.`, 'NotFoundError'); return this._e.removeAttributeNode(a); }
}
hide(NamedNodeMap.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);

class DOMTokenList {
  constructor(e, a) { hide(this, '_e', e); hide(this, '_a', a); }
  _g() { return N.wordList(this._e[I], this._a); }
  // Adds or removes words.
  _w(t, on) { t = t.length === 1 ? this._c(t[0]) : t.map(this._c).join(' '); const v = t === '' ? null : N.words(this._e[I], this._a, t, on); if (v !== null) setAttr(this._e, this._a, v); }
  _s(l) { const v = l.join(' '); if (v !== N.attr(this._e[I], this._a) && (v || N.attr(this._e[I], this._a) !== null)) this._e.setAttribute(this._a, v); }
  _c(t) { t = String(t); const b = N.badWord(t); if (b === 1) throw new DOMException('The token provided must not be empty.', 'SyntaxError'); if (b) throw new DOMException('The token provided contains whitespace.', 'InvalidCharacterError'); return t; }
  get length() { return N.wordAt(this._e[I], this._a, -1); }
  get value() { return N.attr(this._e[I], this._a) || ''; }
  set value(v) { this._e.setAttribute(this._a, v); }
  item(i) { return this._g()[i] || null; }
  contains(t) { return N.hasWord(this._e[I], this._a, String(t)); }
  add(...t) { this._w(t, true); }
  remove(...t) { this._w(t, false); }
  toggle(t, f) { t = this._c(t); const h = N.hasWord(this._e[I], this._a, t), on = f === undefined ? !h : !!f; if (on !== h) this._w([t], on); return on; }
  replace(a, b) { const l = this._g(), i = l.indexOf(this._c(a)); if (i < 0) return false; l[i] = this._c(b); this._s([...new Set(l)]); return true; }
  supports() { return true; }
  toString() { return this.value; }
}
// The functions of arrays, as the standard has it; core-js puts them in if they are not.
for (const k of ['keys', 'entries', 'values', 'forEach', Symbol.iterator]) hide(DOMTokenList.prototype, k, Array.prototype[k]);
for (let i = 0; i < 64; i++) Object.defineProperty(DOMTokenList.prototype, i, { get() { return N.wordAt(this._e[I], this._a, i); }, configurable: true });

const kebab = k => k === 'cssFloat' ? 'float' : k.startsWith('--') ? k : k.replace(/[A-Z]/g, c => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
// The names of CSS properties by those that scripts use, or null.
const cssNames = new Map();
const cssName = k => { let p = cssNames.get(k); if (p === undefined) { p = kebab(k); if (!N.cssKnown(p)) p = null; if (cssNames.size < 1000) cssNames.set(k, p); } return p; };
// Who has the style: an element, functions to get, set and list properties, whether it is
// only for reading, what to do after changes, and the rule.
class CSSStyleDeclaration {}
def(CSSStyleDeclaration.prototype, {
  getPropertyValue(p) { return this[S].get(String(p)); },
  getPropertyPriority(p) { const s = this[S]; return s.ro ? '' : N.stylePrio(s.e[I], String(p)); },
  setProperty(p, v, pr) { const s = this[S], i = String(pr ?? '').toLowerCase(); if (!s.ro && (!i || i === 'important')) s.set(String(p), v === null ? '' : String(v), !!i); },
  removeProperty(p) { const s = this[S], o = s.get(p = String(p)); if (!s.ro) s.set(p, '', false); return o; },
  item(i) { return this[S].names()[i] || ''; },
  get length() { return this[S].names().length; },
  get cssText() { const s = this[S]; return s.ro ? '' : N.attr(s.e[I], 'style') || ''; },
  set cssText(v) { const s = this[S]; if (s.ro) return; s.e.setAttribute('style', v); if (s.save) s.save(); },
  get parentRule() { return this[S].rule; },
  [Symbol.iterator]() { return this[S].names()[Symbol.iterator](); },
});
const styleHandler = {
  get(t, k) {
    if (typeof k !== 'string') return t[k];
    const c = k.charCodeAt(0); if (c >= 48 && c <= 57) return t[S].names()[k];
    const p = cssName(k);
    return p !== null ? t[S].get(p) : k in t ? t[k] : undefined;
  },
  set(t, k, v) {
    const p = typeof k === 'string' ? cssName(k) : null, s = t[S];
    if (p === null) t[k] = v; else if (!s.ro) s.set(p, v === null ? '' : String(v), false);
    return true;
  },
  has(t, k) { return k in t || (typeof k === 'string' && cssName(k) !== null); },
};
function mkStyle(e, get, set, names, ro, save = null, rule = null) {
  const t = Object.create(CSSStyleDeclaration.prototype);
  t[S] = { e, get, set, names, ro, save, rule };
  return new Proxy(t, styleHandler);
}
const mkRect = r => new DOMRect(r[0], r[1], r[2], r[3]);
class DOMRectReadOnly {
  constructor(x = 0, y = 0, w = 0, h = 0) { this.x = x; this.y = y; this.width = w; this.height = h; }
  get left() { return Math.min(this.x, this.x + this.width); } get right() { return Math.max(this.x, this.x + this.width); }
  get top() { return Math.min(this.y, this.y + this.height); } get bottom() { return Math.max(this.y, this.y + this.height); }
  toJSON() { const { x, y, width, height, top, right, bottom, left } = this; return { x, y, width, height, top, right, bottom, left }; }
  static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
}
class DOMRect extends DOMRectReadOnly {}

const setAttr = (e, n, v) => {
  if (away) return change('attr', e[I], n, v);
  const id = e[I], custom = e[S] === 'custom', l = askers(ATTRS, id, n), old = l || custom ? N.attr(id, n) : null;
  const opens = n === 'open' && N.tag(id) === 'details' && N.attr(id, n) === null, flags = N.setAttr(id, n, v);
  if (opens) unfold(e, true);
  if (n.charCodeAt(0) === 111 && n.charCodeAt(1) === 110) attrHandler(e, n, v);
  if (l) attrNews(l, id, n, old);
  if (custom) attrCb(e, n, old, v);
  if (flags) N.runInserted();
  // A canvas starts anew, whoever sets its size.
  if ((n === 'width' || n === 'height') && e._cx) e._sz();
};
const dropAttr = (e, n) => {
  const id = e[I], old = N.attr(id, n);
  if (old === null) return;
  if (away) return change('bare', id, n);
  const l = askers(ATTRS, id, n);
  N.removeAttr(id, n);
  if (n === 'open' && N.tag(id) === 'details') unfold(e, false);
  if (n.startsWith('on')) attrHandler(e, n, null);
  if (l) attrNews(l, id, n, old);
  if (e[S] === 'custom') attrCb(e, n, old, null);
};
const attrCall = (e, n, o, v) => { if (observes(e, n)) try { e.attributeChangedCallback(n, o, v, null); } catch (x) { report(x); } };
const observes = (e, n) => { const D = e.constructor[OBS]; return D && D.includes(n) && e.attributeChangedCallback; };
// An attribute that the element doesn't observe leaves its waiting callbacks alone.
const attrCb = (e, n, o, v) => { if (!queues.has(e)) return attrCall(e, n, o, v); if (!observes(e, n)) return; const was = begin(); react(e, [n, o, v]); end(was); };
// Properties that stand for attributes: text, text or null, whether it is there, number, address, word.
const getsAttr = {
  s: a => function () { return N.attr(this[I], a) || ''; }, n: a => function () { return N.attr(this[I], a); }, b: a => function () { return N.attr(this[I], a) !== null; },
  f: (a, d) => function () { const v = parseFloat(N.attr(this[I], a)); return isNaN(v) ? d : v; },
  i: (a, d) => function () { const v = parseInt(N.attr(this[I], a)); return isNaN(v) ? d || 0 : v; },
  u: a => function () { const v = N.attr(this[I], a); return v === null ? '' : N.resolve(v) || v; },
  e: (a, d, ok) => function () { const v = (N.attr(this[I], a) || '').toLowerCase(); return v && (!ok || ok.split(' ').includes(v)) ? v : d || ''; },
};
const setsAttr = {
  b: a => function (v) { v ? setAttr(this, a, '') : this.removeAttribute(a); }, n: a => function (v) { v == null ? this.removeAttribute(a) : setAttr(this, a, String(v)); }, s: a => function (v) { setAttr(this, a, str(v)); },
};
// Many elements have the same ones.
const reflected = {};
function reflect1(C, name, attr, type, dflt, ok) {
  const k = type + attr + ' ' + dflt + ' ' + ok, w = '=' + (type === 'b' || type === 'n' ? type : 's') + attr;
  prop(C.prototype, name, reflected[k] || (reflected[k] = getsAttr[type](attr, dflt, ok)), reflected[w] || (reflected[w] = setsAttr[w[1]](attr)));
}
const reflect = (C, spec) => { for (const p in spec) { const v = spec[p]; if (typeof v === 'string') reflect1(C, p, p.toLowerCase(), v); else reflect1(C, p, v[1] || p.toLowerCase(), v[0], v[2], v[3]); } };
class Element extends Node {
  get prefix() { return null; }
  get namespaceURI() { return ['http://www.w3.org/1999/xhtml', 'http://www.w3.org/2000/svg', 'http://www.w3.org/1998/Math/MathML', null][N.ns(this[I])]; }
  _n(n) { n = String(n); return N.ns(this[I]) === 0 ? n.toLowerCase() : n; }
  // Attributes are kept by their full names: `xlink:href` if it was written like that.
  _ns(ns, n) { n = String(n); const p = ns === spaces.xlink ? 'xlink:' : ns === spaces.xml ? 'xml:' : null, k = p && p + n.slice(n.indexOf(':') + 1); return p && N.attr(this[I], k) !== null ? k : n; }
  getAttributeNS(ns, n) { return N.attr(this[I], this._ns(ns, n)); }
  setAttributeNS(ns, n, v) { setAttr(this, this._ns(ns, n), str(v)); }
  removeAttribute(n) { dropAttr(this, this._n(n)); }
  removeAttributeNS(ns, n) { this.removeAttribute(this._ns(ns, n)); }
  hasAttributeNS(ns, n) { return N.attr(this[I], this._ns(ns, n)) !== null; }
  getAttributeNodeNS(ns, n) { return this.getAttributeNode(this._ns(ns, n)); } setAttributeNodeNS(a) { return this.setAttributeNode(a); }
  hasAttributes() { return N.attrs(this[I]).length > 0; }
  toggleAttribute(n, f) { const h = this.hasAttribute(n); if (f === undefined ? h : !f) { this.removeAttribute(n); return false; } if (!h) this.setAttribute(n, ''); return true; }
  getAttributeNames() { return N.attrs(this[I]).filter((_, i) => !(i & 1)); }
  getAttributeNode(n) { n = this._n(n); const v = N.attr(this[I], n); return v === null ? null : new Attr(n, v, this); }
  setAttributeNode(a) {
    const e = a.ownerElement; if (e === this) return a; if (e) throw new DOMException('The attribute is in use by another element.', 'InUseAttributeError');
    const old = this.getAttributeNode(a.name); if (old) old[AE] = null;
    a[AE] = this; setAttr(this, a.name, a[AV]); return old;
  }
  removeAttributeNode(a) { if (a.ownerElement !== this) throw new DOMException('The attribute is not one of this element.', 'NotFoundError'); a[AV] = a.value; this.removeAttribute(a.name); return a; }
  get attributes() {
    if (attrsOf === this) return attrList;
    attrList = live(NamedNodeMap.prototype, () => {
      const a = N.attrs(this[I]), m = Object.create(NamedNodeMap.prototype); hide(m, 'length', a.length / 2);
      for (let i = 0; i < a.length; i += 2) { m[i / 2] = new Attr(a[i], a[i + 1], this); if (!(a[i] in m)) hide(m, a[i], m[i / 2]); }
      return m;
    });
    hide(attrList, '_e', this); attrsOf = this; return attrList;
  }
  get slot() { return N.attr(this[I], 'slot') || ''; } set slot(v) { setAttr(this, 'slot', str(v)); }
  get classList() { return this[CL] || (hide(this, CL, new DOMTokenList(this, 'class')), this[CL]); } set classList(v) { this.className = v; }
  get part() { return new DOMTokenList(this, 'part'); } set part(v) { this.setAttribute('part', v); }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) {
    v = v === null ? '' : String(v);
    if (this instanceof HTMLTemplateElement) { const f = wrap(N.parse(this[I], v)), t = this.content; clear(t); insert(t, f, null); return; }
    whole(() => { const f = parsed(this[I], v); clear(this); insert(this, f, null); });
  }
  setHTMLUnsafe(v) { this.innerHTML = v; }
  getHTML() { return this.innerHTML; }
  get outerHTML() { return N.html(this[I], true); }
  set outerHTML(v) { const p = this.parentNode; if (!p) return; whole(() => { insert(p, parsed(p[I], v === null ? '' : String(v)), this); removeNodeIn(this[I]); }); }
  insertAdjacentHTML(w, h) {
    w = String(w).toLowerCase();
    const out = w === 'beforebegin' || w === 'afterend', c = out ? this.parentNode : this;
    if (!c || c.nodeType === 9) throw new DOMException('The element has no parent.', 'NoModificationAllowedError');
    whole(() => this.insertAdjacent(w, parsed(c[I], String(h))));
  }
  insertAdjacent(w, n) {
    switch (w) {
      case 'beforebegin': if (!this.parentNode) return null; insert(this.parentNode, n, this); break;
      case 'afterbegin': insert(this, n, this.firstChild); break;
      case 'beforeend': insert(this, n, null); break;
      case 'afterend': if (!this.parentNode) return null; insert(this.parentNode, n, this.nextSibling); break;
      default: throw new DOMException(`The value provided ('${w}') is not one of 'beforebegin', 'afterbegin', 'beforeend', or 'afterend'.`, 'SyntaxError');
    }
  }
  insertAdjacentElement(w, e) { if (N.type(ids(e)) !== 1) throw new TypeError('parameter 2 is not of type \'Element\''); return this.insertAdjacent(String(w).toLowerCase(), e) === null ? null : e; }
  insertAdjacentText(w, t) { this.insertAdjacent(String(w).toLowerCase(), document.createTextNode(t)); }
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
  get scrollTop() { return N.scroll(this[I], 1); } set scrollTop(v) { N.scrollTo(this[I], NaN, +v || 0, false); }
  get scrollLeft() { return N.scroll(this[I], 0); } set scrollLeft(v) { N.scrollTo(this[I], +v || 0, NaN, false); }
  scrollTo(x, y) { const o = typeof x === 'object' && x ? x : { left: x, top: y }; N.scrollTo(this[I], o.left === undefined ? NaN : +o.left, o.top === undefined ? NaN : +o.top, o.behavior === 'smooth'); }
  scroll(x, y) { this.scrollTo(x, y); }
  scrollBy(x, y) { const o = typeof x === 'object' && x ? x : { left: x, top: y }, n = this[I]; N.scrollTo(n, N.scroll(n, 0) + (+o.left || 0), N.scroll(n, 1) + (+o.top || 0), o.behavior === 'smooth'); }
  scrollIntoView(o) { const c = typeof o === 'object' && o ? o : { block: o === false ? 'end' : 'start' }; N.scrollIntoView(this[I], c.block || 'start', c.inline || 'nearest', c.behavior === 'smooth'); }
  scrollIntoViewIfNeeded() { N.scrollIntoView(this[I], 'nearest', 'nearest', false); }
  attachShadow(o) {
    if (N.shadow(this[I])) throw new DOMException('Shadow root cannot be created on a host which already hosts a shadow tree.', 'NotSupportedError');
    shadows = true;
    if (away) change('shadows');
    const r = wrap(N.attachShadow(this[I], !!o && o.mode === 'closed'));
    hide(r, '_mode', (o && o.mode) || 'open'); hide(r, '_df', !!(o && o.delegatesFocus));
    hide(this, '_sr', r);
    return r;
  }
  get shadowRoot() { const r = wrap(N.shadow(this[I])); return r && r._mode !== 'closed' && !(apart && N.closed(r[I])) ? r : null; }
  get assignedSlot() { return wrap(N.slotOf(this[I])); }
  animate(kf, o) { return new Animation_(this, kf, o); }
  getAnimations() { return this._an ? this._an.filter(a => a.playState !== 'finished') : []; }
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
  webkitRequestPointerLock(options) { return this.requestPointerLock(options); }
  computedStyleMap() { const c = getComputedStyle(this); return { get: p => ({ toString: () => c.getPropertyValue(p), value: parseFloat(c.getPropertyValue(p)) }) }; }
}
native(Element.prototype, 'tagName localName id className', 'getAttribute hasAttribute setAttribute matches closest');
N.link(I, W, make, s => { throw badSel(s); }, (e, n, v) => {
  if (n === '' || /[\s>=\/]/.test(n)) throw new DOMException(`'${n}' is not a valid attribute name.`, 'InvalidCharacterError');
  setAttr(e, n, v);
}, NodeList.prototype);
childLike(Element.prototype); parentLike(Element.prototype); def(Element.prototype, byMixin);
for (const a of ['role', 'ariaLabel', 'ariaHidden', 'ariaExpanded', 'ariaSelected', 'ariaChecked', 'ariaDisabled', 'ariaCurrent', 'ariaPressed', 'ariaModal', 'ariaLive', 'ariaValueNow', 'ariaValueText',
  ...'Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy ColCount ColIndex ColIndexText ColSpan Description HasPopup Invalid KeyShortcuts Level MultiLine MultiSelectable Orientation Placeholder PosInSet ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan SetSize Sort ValueMax ValueMin'.split(' ').map(n => 'aria' + n)])
  reflect1(Element, a, a === 'role' ? a : 'aria-' + a.slice(4).toLowerCase(), 'n');

const offView = (x, y) => x < 0 || y < 0 || x > N.view(0) || y > N.view(1);
// An element in a shadow tree that `t` is not in counts as its host.
const seenFrom = (t, e) => { for (let r; e && (r = e.getRootNode()) instanceof ShadowRoot; e = r.host) for (let s = t; s instanceof ShadowRoot; s = s.host.getRootNode()) if (s === r) return e; return e; };
class ShadowRoot extends DocumentFragment {
  getAnimations() { return []; }
  get host() { return wrap(N.host(this[I])); }
  get mode() { return this._mode || (N.closed(this[I]) ? 'closed' : 'open'); } get delegatesFocus() { return !!this._df; }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) { whole(() => { const f = parsed(N.host(this[I]), v === null ? '' : String(v)); clear(this); insert(this, f, null); }); }
  get activeElement() { let a = N.focus(); while (a && N.rootOf(a) !== this[I]) a = N.host(N.rootOf(a)); return a ? wrap(a) : null; }
  get fullscreenElement() { return fsSeen(this); }
  get adoptedStyleSheets() { return adopted(this); }
  set adoptedStyleSheets(l) { setAdopted(this, l); }
  elementFromPoint(x, y) { return document.elementFromPoint.call(this, x, y); } elementsFromPoint(x, y) { return document.elementsFromPoint.call(this, x, y); }
  get styleSheets() { return listOf(StyleSheetList, [...this.querySelectorAll('style,link[rel~=stylesheet]')].map(e => e.sheet).filter(Boolean)); }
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
function setHandler(t, type, fn) {
  const m = t[H] || (hide(t, H, {}), t[H]);
  const ok = typeof fn === 'function' || fn && typeof fn === 'object';
  // A new one takes the turn of the old one.
  if (ok && m[type]) { m[type].fn = fn; return; }
  if (m[type]) t.removeEventListener(type, m[type].wrap);
  delete m[type];
  if (!ok) return;
  const w = function (ev) {
    const fn = own.fn;
    const r = type === 'error' && t === G && ev instanceof ErrorEvent ? fn.call(t, ev.message, ev.filename, ev.lineno, ev.colno, ev.error) : typeof fn === 'function' ? fn.call(this, ev) : fn.handleEvent(ev);
    if (type === 'beforeunload' && ev instanceof BeforeUnloadEvent) { if (r != null) { ev.preventDefault(); ev.returnValue ||= r; } } else if (r === false || (type === 'error' && t === G && r === true)) ev.preventDefault();
  };
  const own = m[type] = { fn, wrap: w };
  EventTarget.prototype.addEventListener.call(t, type, w);
}
// Handlers that the body has for the window.
const ofWindow = 'load scroll resize error blur focus hashchange popstate beforeunload unload message messageerror pagehide pageshow storage online offline languagechange beforeprint afterprint unhandledrejection rejectionhandled'.split(' ');
function attrHandler(e, n, code) {
  const t = (e instanceof HTMLBodyElement && ofWindow.includes(n.slice(2))) ? G : e;
  if (code === null) return setHandler(t, n.slice(2), null);
  let f;
  setHandler(t, n.slice(2), function (event) {
    if (!f) try { f = new Function('event', 'with(document){with(this){' + code + '\n}}'); } catch (x) { return report(x); }
    return f.call(this, event);
  });
}
const handlers = 'abort animationcancel animationend animationiteration animationstart auxclick beforeinput beforetoggle blur cancel canplay canplaythrough change click close contextmenu copy cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus formdata gotpointercapture input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart lostpointercapture mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress ratechange reset resize scroll scrollend securitypolicyviolation seeked seeking select selectionchange selectstart slotchange stalled submit suspend timeupdate toggle transitioncancel transitionend transitionrun transitionstart volumechange waiting wheel'.split(' ');
const onProps = Object.create(null);
const onProp = h => onProps[h] || (onProps[h] = [function () { const m = (this == null ? G : this)[H]; return m && m[h] ? m[h].fn : null; }, function (v) { setHandler(this == null ? G : this, h, v); }]);
const addHandlers = (proto, list) => { for (const h of list) { const [g, s] = onProp(h); prop(proto, 'on' + h, g, s); } };

const putStyle = (id, p, v, i) => { if (away) return change('style', id, p, v, i); const l = askers(ATTRS, id, 'style'), o = l && N.attr(id, 'style'); if (N.styleSet(id, p, v, i) && l) attrNews(l, id, 'style', o); };
const elemMixin = {
  get style() { return this[ST] || (hide(this, ST, mkStyle(this, p => N.styleGet(this[I], p), (p, v, i) => putStyle(this[I], p, v, i), () => N.styleNames(this[I]), false)), this[ST]); },
  set style(v) { this.setAttribute('style', v); },
  get dataset() {
    const e = this, k = p => 'data-' + p.replace(/[A-Z]/g, c => '-' + c.toLowerCase());
    return this._ds || (hide(this, '_ds', new Proxy(Object.create(DOMStringMap.prototype), {
      get: (t, p) => (typeof p === 'string' && (!p.includes('-') || !/-[a-z]/.test(p)) ? N.attr(e[I], k(p)) : null) ?? t[p],
      set: (t, p, v) => { if (p.includes('-') && /-[a-z]/.test(p)) throw new DOMException(`'${p}' is not a valid property name.`, 'SyntaxError'); setAttr(e, k(p), str(v)); return true; },
      has: (t, p) => p in t || typeof p === 'string' && N.attr(e[I], k(p)) !== null,
      deleteProperty: (t, p) => (e.removeAttribute(k(p)), true),
      ownKeys: () => e.getAttributeNames().filter(a => a.startsWith('data-')).map(a => a.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())),
      getOwnPropertyDescriptor: (t, p) => { const v = typeof p === 'string' ? N.attr(e[I], k(p)) : null; return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true }; },
    })), this._ds);
  },
  get tabIndex() { const v = parseInt(this.getAttribute('tabindex')); return isNaN(v) ? (/^(a|button|input|select|textarea|iframe|summary)$/.test(N.tag(this[I])) ? 0 : -1) : v; },
  set tabIndex(v) { this.setAttribute('tabindex', v); },
  focus(o) {
    const r = this._sr; if (!r || !r._df) return N.setFocus(this[I], !(o && o.preventScroll));
    if (!r.activeElement) for (const e of r.querySelectorAll('*')) if (e.focus) { e.focus(o); if (r.activeElement) return; }
  },
  blur() { if (N.focus() === this[I]) N.setFocus(0, false); },
  get nonce() { return this.getAttribute('nonce') || ''; }, set nonce(v) { },
  get autofocus() { return this.hasAttribute('autofocus'); }, set autofocus(v) { this.toggleAttribute('autofocus', !!v); },
};
class ElementInternals {
  constructor(e) { hide(this, '_e', e); hide(this, '_v', null); hide(this, '_f', {}); hide(this, '_m', ''); hide(this, 'states', new Set()); }
  get shadowRoot() { return this._e._sr || null; }
  get form() { return Reflect.get(formOwner, 'form', this._e); } get labels() { return Reflect.get(formOwner, 'labels', this._e); }
  setFormValue(v) { this._v = v === undefined ? null : v; }
  // What the element has to say in a form.
  _put(d) { const v = this._v, n = this._e.getAttribute('name'); if (v instanceof FormData) for (const [k, x] of v) d.append(k, x); else if (n && v !== null) d.append(n, v); }
  setValidity(f = {}, m = '') { this._f = { ...f }; this._m = String(m); }
  get validity() { const v = Object.create(ValidityState.prototype); let bad = false; for (const k of ['valueMissing', 'typeMismatch', 'patternMismatch', 'tooLong', 'tooShort', 'rangeUnderflow', 'rangeOverflow', 'stepMismatch', 'badInput', 'customError']) bad = (v[k] = !!this._f[k]) || bad; v.valid = !bad; return v; }
  get validationMessage() { return this.validity.valid ? '' : this._m; } get willValidate() { return !this._e.hasAttribute('disabled'); }
  checkValidity() { return !this.willValidate || this.validity.valid || (this._e.dispatchEvent(new Event('invalid', { cancelable: true })), false); }
  reportValidity() { const r = this.checkValidity(); if (!r) N.notify(this._m); return r; }
}
named.ElementInternals = ElementInternals;
class HTMLElement extends Element {
  constructor() {
    super();
    const top = upgrading[upgrading.length - 1];
    if (top && top.D === new.target) { upgrading[upgrading.length - 1] = null; Object.setPrototypeOf(top.el, new.target.prototype); return top.el; }
    const n = tagOf.get(new.target); if (n !== undefined) { const w = adopt(N.create(n, 0), new.target); hide(w, S, 'custom'); return w; }
    throw new TypeError('Illegal constructor');
  }
  get innerText() { return N.innerText(this[I]); }
  set innerText(v) {
    clear(this);
    String(v).split('\n').forEach((t, i) => { if (i) this.appendChild(document.createElement('br')); if (t) this.appendChild(document.createTextNode(t)); });
  }
  get outerText() { return this.innerText; } set outerText(v) { this.replaceWith(String(v)); }
  get offsetLeft() { return N.metrics(this[I], 0); } get offsetTop() { return N.metrics(this[I], 1); }
  get offsetWidth() { return N.metrics(this[I], 2); } get offsetHeight() { return N.metrics(this[I], 3); }
  get offsetParent() { return wrap(N.metrics(this[I], 10)); }
  click() { given = new PointerEvent('click', { bubbles: true, cancelable: true, composed: true, view: G, pointerId: -1, pointerType: '', isPrimary: false }); N.click(this[I]); given = null; }
  get hidden() { return this.hasAttribute('hidden'); } set hidden(v) { this.toggleAttribute('hidden', !!v); }
  get contentEditable() { const v = this.getAttribute('contenteditable'); return v === null ? 'inherit' : v === '' ? 'true' : v.toLowerCase(); } set contentEditable(v) { if (v === 'inherit') this.removeAttribute('contenteditable'); else this.setAttribute('contenteditable', v); }
  get isContentEditable() { return N.hostOf(this[I]) !== 0; }
  get draggable() { const v = (this.getAttribute('draggable') || '').toLowerCase(); return v === 'true' || v !== 'false' && (this.localName === 'img' || this.localName === 'a' && this.hasAttribute('href')); } set draggable(v) { this.setAttribute('draggable', !!v); }
  attachInternals() { if (this._ei) throw new DOMException('ElementInternals for the specified element was already attached.', 'NotSupportedError'); return hide(this, '_ei', new ElementInternals(this))._ei; }
  showPopover(o) { popShow(this, o && o.source); } hidePopover() { popHide(this); }
  togglePopover(o) { const on = pops.includes(this), to = typeof o === 'boolean' ? o : o && o.force; if (on && to !== true) popHide(this); else if (!on && to !== false) popShow(this, o && o.source); return pops.includes(this); }
  get popover() { return popKind(this); } set popover(v) { if (v == null) { popHide(this); this.removeAttribute('popover'); } else this.setAttribute('popover', v); }
}
def(HTMLElement.prototype, elemMixin);
def(HTMLElement.prototype, { get translate() { return !this.closest('[translate=no]'); }, set translate(v) { this.setAttribute('translate', v ? 'yes' : 'no'); }, get spellcheck() { return this.getAttribute('spellcheck') !== 'false'; }, set spellcheck(v) { this.setAttribute('spellcheck', !!v); } });
reflect(HTMLElement, { autocapitalize: 's', title: 's', lang: 's', dir: ['e', 'dir', '', 'ltr rtl auto'], accessKey: 's', inert: 'b', enterKeyHint: 's', inputMode: 's' });
addHandlers(HTMLElement.prototype, handlers);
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
  const d = { get() { try { return new URL(this.href)[k]; } catch { return ''; } } };
  if (k !== 'origin') d.set = function (v) { try { const u = new URL(this.href); u[k] = v; this.href = u.href; } catch { } };
  Object.defineProperty(urlProps, k, { ...d, configurable: true, enumerable: true });
}
const HTMLAnchorElement = html('HTMLAnchorElement', 'a', { href: 'u', target: 's', rel: 's', download: 's', hreflang: 's', type: 's', ping: 's', referrerPolicy: 's' }, { toString() { return this.href; }, get text() { return this.textContent; }, set text(v) { this.textContent = v; }, get relList() { return new DOMTokenList(this, 'rel'); }, set relList(v) { this.rel = v; } });
def(HTMLAnchorElement.prototype, urlProps);
def(html('HTMLAreaElement', 'area', { href: 'u', target: 's', alt: 's' }).prototype, urlProps);
const HTMLBodyElement = html('HTMLBodyElement', 'body');
for (const h of ofWindow) prop(HTMLBodyElement.prototype, 'on' + h, () => G['on' + h], v => { G['on' + h] = v; });
html('HTMLHtmlElement', 'html'); html('HTMLHeadElement', 'head'); html('HTMLDivElement', 'div'); html('HTMLSpanElement', 'span'); html('HTMLParagraphElement', 'p'); html('HTMLHeadingElement', 'h1 h2 h3 h4 h5 h6'); html('HTMLBRElement', 'br'); html('HTMLHRElement', 'hr'); html('HTMLPreElement', 'pre');
html('HTMLUListElement', 'ul'); html('HTMLOListElement', 'ol', { start: ['i', 'start', 1], reversed: 'b', type: 's' }); html('HTMLLIElement', 'li', { value: 'i' }); html('HTMLDListElement', 'dl'); html('HTMLQuoteElement', 'blockquote q', { cite: 'u' }); html('HTMLPictureElement', 'picture'); html('HTMLModElement', 'ins del'); html('HTMLTimeElement', 'time', { dateTime: 's' }); html('HTMLDataElement', 'data', { value: 's' });
for (const t of 'section article aside nav main header footer address b strong i em u s small sub sup code kbd samp var mark abbr cite dfn bdi bdo wbr dd dt figure figcaption hgroup summary noscript center ruby rt rp search big tt'.split(' ')) tagProto[t] = HTMLElement;
html('HTMLTitleElement', 'title', null, { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
html('HTMLBaseElement', 'base', { href: 'u', target: 's' });
html('HTMLMetaElement', 'meta', { name: 's', content: 's', httpEquiv: ['s', 'http-equiv'], media: 's' });
const sheetOf = { get sheet() { return N.connected(this[I]) ? this._sh || (hide(this, '_sh', new CSSStyleSheet(KEY, this)), this._sh) : null; } };
def(html('HTMLStyleElement', 'style', { media: 's', type: 's' }, { get disabled() { return !!this.sheet?.disabled; }, set disabled(v) { if (this.sheet) this.sheet.disabled = v; } }).prototype, sheetOf);
def(html('HTMLLinkElement', 'link', { href: 'u', rel: 's', media: 's', type: 's', as: 's', integrity: 's', crossOrigin: ['n', 'crossorigin'], disabled: 'b', fetchPriority: 's', hreflang: 's', referrerPolicy: 's', imageSrcset: 's', imageSizes: 's' }, { set relList(v) { this.rel = v; }, get relList() { const l = new DOMTokenList(this, 'rel'); hide(l, 'supports', t => ['stylesheet', 'preload', 'modulepreload', 'icon', 'prefetch', 'preconnect'].includes(String(t).toLowerCase())); return l; } }).prototype, sheetOf);
const HTMLScriptElement = html('HTMLScriptElement', 'script', { src: 'u', type: 's', defer: 'b', noModule: 'b', crossOrigin: ['n', 'crossorigin'], integrity: 's', charset: 's', referrerPolicy: 's', fetchPriority: 's' }, { get text() { return this.textContent; }, set text(v) { this.textContent = v; }, get async() { return this.hasAttribute('async') || N.dynScript(this[I]); }, set async(v) { this.toggleAttribute('async', !!v); N.setAsync(this[I], !!v); } });
HTMLScriptElement.supports = t => t === 'classic' || t === 'module' || t === 'importmap';
const HTMLTemplateElement = html('HTMLTemplateElement', 'template', { shadowRootMode: 's' }, { get content() { return wrap(N.content(this[I])); } });
html('HTMLSlotElement', 'slot', { name: 's' }, {
  assignedNodes(o) { const l = wraps(N.assigned(this[I])); return o && o.flatten ? (l.length ? l : [...this.childNodes]).flatMap(n => n.localName === 'slot' && n.getRootNode() instanceof ShadowRoot ? n.assignedNodes(o) : [n]) : l; },
  assignedElements(o) { return this.assignedNodes(o).filter(n => n.nodeType === 1); }, assign() { },
});
const HTMLImageElement = html('HTMLImageElement', 'img', { alt: 's', src: 'u', srcset: 's', sizes: 's', crossOrigin: ['n', 'crossorigin'], loading: ['e', 'loading', 'eager', 'lazy'], decoding: ['e', 'decoding', 'auto', 'sync async'], fetchPriority: ['e', 'fetchpriority', 'auto', 'high low'], useMap: 's', isMap: 'b', name: 's', referrerPolicy: 's' }, {
  get x() { return this.getBoundingClientRect().x; }, get y() { return this.getBoundingClientRect().y; },
  get naturalWidth() { return N.image(this[I])[1]; }, get naturalHeight() { return N.image(this[I])[2]; }, get complete() { return N.image(this[I])[0] !== 1; }, get currentSrc() { return N.image(this[I])[3]; },
  get width() { return N.metrics(this[I], 2) || this.naturalWidth || parseInt(this.getAttribute('width')) || 0; }, set width(v) { this.setAttribute('width', v); },
  get height() { return N.metrics(this[I], 3) || this.naturalHeight || parseInt(this.getAttribute('height')) || 0; }, set height(v) { this.setAttribute('height', v); },
  decode() { return new Promise((ok, no) => { const s = N.image(this[I])[0]; if (s === 2) ok(); else if (s === 1) { this.addEventListener('load', () => ok(), { once: true }); this.addEventListener('error', () => no(new DOMException('The source image cannot be decoded.', 'EncodingError')), { once: true }); } else no(new DOMException('The source image cannot be decoded.', 'EncodingError')); }); },
});
html('HTMLSourceElement', 'source', { src: 'u', srcset: 's', sizes: 's', media: 's', type: 's' });
html('HTMLIFrameElement', 'iframe', { src: 'u', name: 's', allow: 's', srcdoc: 's', width: 's', height: 's', allowFullscreen: 'b', referrerPolicy: 's', loading: ['e', 'loading', 'eager', 'lazy'], align: 's', frameBorder: 's', scrolling: 's', marginWidth: 's', marginHeight: 's' }, {
  get contentWindow() { if (!N.connected(this[I])) return null; const id = N.frame(this[I]); return id ? windowOf(id) : this._cw || (hide(this, '_cw', stubWindow(this)), this._cw); },
  // Same-origin frames expose their real document through the frame bridge; foreign and opaque ones give null.
  get contentDocument() { if (!N.connected(this[I])) return null; const st = winDocState(N.frame(this[I])); return st ? st.doc : null; }, get sandbox() { return new DOMTokenList(this, 'sandbox'); }, set sandbox(v) { this.setAttribute('sandbox', v); } });
html('HTMLEmbedElement', 'embed', { src: 'u', type: 's' }); html('HTMLObjectElement', 'object', { data: 'u', type: 's' });
__MEDIA__
html('HTMLDetailsElement', 'details', { open: 'b', name: 's' });
// `toggle` comes a little later, and once for all changes until then.
function toggled(e, on) {
  const t = { was: e._tg ? e._tg.was : on ? 'closed' : 'open' }; hide(e, '_tg', t);
  mTask(() => { if (e._tg !== t) return; hide(e, '_tg', null); deliver(e, new ToggleEvent('toggle', { oldState: t.was, newState: on ? 'open' : 'closed' })); });
}
const beforeToggle = (e, on) => deliver(e, new ToggleEvent('beforetoggle', { cancelable: on, oldState: on ? 'closed' : 'open', newState: on ? 'open' : 'closed' }));
// Of several with the same name only one is open.
function unfold(e, on) {
  toggled(e, on); const n = on && e.getAttribute('name');
  if (n) for (const d of e.getRootNode().querySelectorAll('details[open][name]')) if (d !== e && d.getAttribute('name') === n) d.removeAttribute('open');
}
const idIn = (e, id) => { const r = e.getRootNode(); return id && r.getElementById ? r.getElementById(id) : null; };
// ---- popovers: those that are open, the last one on top
const pops = [];
const popKind = e => { const v = e.getAttribute('popover'); return v === null ? null : /^(auto)?$/i.test(v) ? 'auto' : /^hint$/i.test(v) ? 'hint' : 'manual'; };
const popGone = () => { for (const e of pops.filter(e => !e.isConnected)) { pops.splice(pops.indexOf(e), 1); N.pop(e[I], false); } };
// The open one that a node is in, or that a button in there belongs to.
const popOf = n => { let p = n ? pops.findLast(p => p.contains(n)) : undefined; const b = n && n.closest && n.closest('[popovertarget]'), t = b && popTarget(b); if (t && pops.indexOf(t) > pops.indexOf(p)) p = t; return p; };
const popTarget = b => b._pt || idIn(b, b.getAttribute('popovertarget')) || null;
// Closes all that a click elsewhere closes, except for `p` and those it was opened from.
function popClear(p, focus) { const keep = new Set(); for (; p && !keep.has(p); p = p._up) keep.add(p); for (const e of pops.filter(e => !keep.has(e) && popKind(e) !== 'manual').reverse()) popHide(e, focus); }
function popShow(e, by) {
  const k = popKind(e); popGone();
  if (!k) throw new DOMException("Not supported on elements that do not have a valid value for the 'popover' attribute.", 'NotSupportedError');
  if (pops.includes(e)) return;
  if (!e.isConnected || e instanceof HTMLDialogElement && e.open) throw new DOMException('Invalid on popover elements which are disconnected or open dialogs.', 'InvalidStateError');
  if (!beforeToggle(e, true) || !popKind(e) || !e.isConnected || pops.includes(e)) return;
  const up = popOf(e.parentNode) || popOf(by); if (k !== 'manual') popClear(up, false);
  hide(e, '_up', up); hide(e, '_pf', document.activeElement); pops.push(e); N.pop(e[I], true);
  const f = e.autofocus ? e : e.querySelector('[autofocus]'); if (f) f.focus(); toggled(e, true);
}
function popHide(e, focus = true) {
  popGone(); if (!pops.includes(e)) return;
  for (const q of pops.filter(q => q._up === e).reverse()) popHide(q, focus);
  beforeToggle(e, false); if (!pops.includes(e)) return;
  pops.splice(pops.indexOf(e), 1); N.pop(e[I], false);
  const f = e._pf; if (focus && f && f !== document.body && f.isConnected && e.contains(document.activeElement)) f.focus({ preventScroll: true });
  toggled(e, false);
}
html('HTMLDialogElement', 'dialog', { open: 'b' }, {
  get returnValue() { return this._rv || ''; }, set returnValue(v) { hide(this, '_rv', String(v)); },
  _open(modal) {
    if (this.open) { if (N.isModal(this[I]) === modal) return; throw new DOMException('The dialog is already open.', 'InvalidStateError'); }
    if (modal && !this.isConnected) throw new DOMException('The element is not in a Document.', 'InvalidStateError');
    if (!beforeToggle(this, true) || this.open || modal && !this.isConnected) return;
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
    if (f && f !== document.body && f.isConnected && (modal || this.contains(a))) f.focus({ preventScroll: true });
    mTask(() => deliver(this, new Event('close'))); toggled(this, false);
  }, requestClose(v) { if (this.open && deliver(this, new Event('cancel', { cancelable: true }))) this.close(v); },
});
html('HTMLProgressElement', 'progress', null, { get value() { return parseFloat(this.getAttribute('value')) || 0; }, set value(v) { this.setAttribute('value', v); }, get max() { return parseFloat(this.getAttribute('max')) || 1; }, set max(v) { this.setAttribute('max', v); }, get position() { return this.value / this.max; } });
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
    return Object.setPrototypeOf(r, ValidityState.prototype);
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
const ofSubmit = { formNoValidate: ['b', 'formnovalidate'], formMethod: ['e', 'formmethod'], formEnctype: ['e', 'formenctype'], formTarget: ['s', 'formtarget'] };
const HTMLInputElement = html('HTMLInputElement', 'input', { name: 's', placeholder: 's', defaultValue: ['s', 'value'], defaultChecked: ['b', 'checked'], disabled: 'b', readOnly: 'b', required: 'b', multiple: 'b', min: 's', max: 's', step: 's', pattern: 's', autocomplete: 's', accept: 's', alt: 's', src: 'u', maxLength: ['i', 'maxlength', -1], minLength: ['i', 'minlength', -1], size: ['i', 'size', 20], formAction: ['u', 'formaction'], ...ofSubmit }, {
  get type() { const t = (this.getAttribute('type') || 'text').toLowerCase(); return ['text', 'search', 'tel', 'url', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number', 'range', 'color', 'checkbox', 'radio', 'file', 'submit', 'image', 'reset', 'button', 'hidden'].includes(t) ? t : 'text'; }, set type(v) { this.setAttribute('type', v); },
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
const HTMLTextAreaElement = html('HTMLTextAreaElement', 'textarea', { name: 's', placeholder: 's', disabled: 'b', readOnly: 'b', required: 'b', rows: ['i', 'rows', 2], cols: ['i', 'cols', 20], maxLength: ['i', 'maxlength', -1], minLength: ['i', 'minlength', -1], autocomplete: 's', wrap: 's' }, { get type() { return 'textarea'; }, get value() { return N.value(this[I]); }, set value(v) { N.setValue(this[I], v == null ? '' : String(v)); }, get defaultValue() { return this.textContent; }, set defaultValue(v) { this.textContent = v; }, get textLength() { return this.value.length; } });
const HTMLSelectElement = html('HTMLSelectElement', 'select', { name: 's', disabled: 'b', required: 'b', multiple: 'b', size: 'i', autocomplete: 's' }, {
  get type() { return this.multiple ? 'select-multiple' : 'select-one'; },
  get options() { const s = this, l = live(HTMLOptionsCollection.prototype, () => N.nodes(N.options(this[I]), HTMLOptionsCollection.prototype)); return new Proxy(l, { get(t, k) { return k === 'selectedIndex' ? s.selectedIndex : k === 'add' ? (o, b) => s.add(o, b) : k === 'remove' ? i => s.remove(i) : t[k]; }, set(t, k, v) { if (k === 'length') { while (s.options.length > v) s.options[s.options.length - 1].remove(); while (s.options.length < v) s.append(document.createElement('option')); } else if (k === 'selectedIndex') s.selectedIndex = v; return true; } }); },
  get length() { return N.options(this[I]).length; }, set length(n) { this.options.length = n; }, namedItem(n) { return this.options.namedItem(n); }, get selectedOptions() { return mkList([...this.options].filter(o => o.selected)); },
  get selectedIndex() { return N.options(this[I]).indexOf(N.selected(this[I])); }, set selectedIndex(i) { N.select(this[I], N.options(this[I])[i] || 0); },
  get value() { const o = wrap(N.selected(this[I])); return o ? o.value : ''; }, set value(v) { v = String(v); const o = [...this.options].find(o => o.value === v); N.select(this[I], o ? o[I] : 0); },
  add(o, b) { insert(this, o, typeof b === 'number' ? this.options[b] || null : b || null); }, item(i) { return this.options[i] || null; }, remove(i) { if (i === undefined) childMixin.remove.call(this); else if (this.options[i]) this.options[i].remove(); }, showPicker() { },
  [Symbol.iterator]() { return [...this.options][Symbol.iterator](); },
});
const HTMLOptionElement = html('HTMLOptionElement', 'option', { disabled: 'b', defaultSelected: ['b', 'selected'] }, {
  get value() { return this.getAttribute('value') ?? this.text; }, set value(v) { this.setAttribute('value', v); }, get text() { return this.textContent.trim().replace(/\s+/g, ' '); }, set text(v) { this.textContent = v; }, get label() { return this.getAttribute('label') || this.text; }, set label(v) { this.setAttribute('label', v); },
  get index() { const s = this.closest('select'); return s ? N.options(s[I]).indexOf(this[I]) : 0; }, get selected() { const s = this.closest('select'); return s && !s.multiple ? N.selected(s[I]) === this[I] : N.checked(this[I]); }, set selected(v) { const s = this.closest('select'); if (s && !s.multiple && v) N.select(s[I], this[I]); else N.setChecked(this[I], !!v); }, get form() { const s = this.closest('select'); return s && s.form; },
});
html('HTMLOptGroupElement', 'optgroup', { label: 's', disabled: 'b' }); html('HTMLDataListElement', 'datalist', null, { get options() { return this.querySelectorAll('option'); } }); html('HTMLLegendElement', 'legend');
const HTMLButtonElement = html('HTMLButtonElement', 'button', { name: 's', value: 's', disabled: 'b', type: ['e', 'type', 'submit', 'reset button'], formAction: ['u', 'formaction'], ...ofSubmit });
const HTMLLabelElement = html('HTMLLabelElement', 'label', { htmlFor: ['s', 'for'] }, { get control() { const f = this.getAttribute('for'), l = 'button,input:not([type=hidden]),meter,output,progress,select,textarea', c = f === null ? this.querySelector(l) : idIn(this, f); return c && (c.matches(l) || c.constructor.formAssociated) ? c : null; }, get form() { const c = this.control; return c && c.form; } });
html('HTMLFieldSetElement', 'fieldset', { name: 's', disabled: 'b' }, { get elements() { return this.querySelectorAll('button,fieldset,input,object,output,select,textarea'); }, checkValidity() { return true; } });
html('HTMLOutputElement', 'output', { name: 's' }, { get value() { return this.textContent; }, set value(v) { this.textContent = v; } });
for (const C of [HTMLInputElement, HTMLTextAreaElement, HTMLSelectElement, HTMLButtonElement]) { def(C.prototype, formOwner); def(C.prototype, validity); }
const popBy = { get popoverTargetElement() { return popTarget(this); }, set popoverTargetElement(e) { hide(this, '_pt', e || undefined); this.toggleAttribute('popovertarget', !!e); }, get popoverTargetAction() { const v = (this.getAttribute('popovertargetaction') || '').toLowerCase(); return v === 'show' || v === 'hide' ? v : 'toggle'; }, set popoverTargetAction(v) { this.setAttribute('popovertargetaction', v); } };
def(HTMLInputElement.prototype, popBy); def(HTMLButtonElement.prototype, popBy);
def(HTMLInputElement.prototype, textSel); def(HTMLTextAreaElement.prototype, textSel);
const HTMLFormElement = html('HTMLFormElement', 'form', { name: 's', target: 's', method: ['e', 'method', 'get', 'post dialog'], enctype: ['e', 'enctype', 'application/x-www-form-urlencoded', 'multipart/form-data text/plain'], noValidate: ['b', 'novalidate'], autocomplete: 's', acceptCharset: ['s', 'accept-charset'] }, {
  get action() { return this.getAttribute('action') ? N.resolve(this.getAttribute('action')) : location.href; }, set action(v) { this.setAttribute('action', v); },
  get elements() {
    const f = this, l = live(HTMLFormControlsCollection.prototype, () => N.list([...f.getRootNode().querySelectorAll('button,fieldset,input,object,output,select,textarea')].filter(e => (e.type !== 'image' || e.localName !== 'input') && (e.form === undefined ? e.closest('form') : e.form) === f), HTMLFormControlsCollection.prototype));
    return l;
  },
  get length() { return this.elements.length; },
  submit() { submitForm(this, null); },
  requestSubmit(b) {
    if (b && !/^(submit|image)$/.test(b.type)) throw new TypeError('The specified element is not a submit button.'); if (b && b.form !== this) throw new DOMException('The specified element is not owned by this form element.', 'NotFoundError');
    N.tried([...this.elements].map(e => e[I])); if (!this.noValidate && !(b && b.formNoValidate) && !this.reportValidity()) return; if (deliver(this, new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: b || null }))) submitForm(this, b);
  },
  reset() { if (!this.dispatchEvent(new Event('reset', { bubbles: true, cancelable: true }))) return; for (const e of this.elements) if (e.type === 'file') fileSet(e, []); else N.resetControl(e[I]); },
  checkValidity() { return [...this.elements].map(e => !e.checkValidity || e.checkValidity()).every(Boolean); },
  reportValidity() { return report1([...this.elements].filter(e => e.willValidate !== undefined)); },
});
// Controls are reachable as properties of their form: `form.email`.
const FormProto = HTMLFormElement.prototype;
const formNames = { get(t, k, r) {
  if (k === Symbol.iterator) return () => r.elements[k]();
  if (typeof k !== 'string' || k in t) return Reflect.get(t, k, r);
  if (/^\d+$/.test(k)) return t.elements[k];
  const l = [...r.elements].filter(e => e.id === k || e.getAttribute('name') === k);
  return l.length > 1 ? radioList(l) : l[0];
} };
function submitForm(f, b) {
  const fd = new FormData(f, b), action = (b && b.getAttribute('formaction')) ? N.resolve(b.getAttribute('formaction')) : f.action;
  // The button can say otherwise than the form.
  const own = (k, a) => (b && b.getAttribute('form' + a) || f.getAttribute(a) || k).toLowerCase(), method = own('get', 'method'), type = own('', 'enctype');
  const base = document.querySelector('base[target]'), target = b && b.getAttribute('formtarget') || f.getAttribute('target') || base && base.getAttribute('target') || '';
  if (/^javascript:/i.test(action)) return runAddress(action);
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
const rowsOf = e => mkList([...e.children].filter(c => c.localName === 'tr'));
const part = (t, n) => [...t.children].find(c => c.localName === n) || null;
html('HTMLTableElement', 'table', null, { get rows() { return mkList([...this.querySelectorAll('tr')].filter(r => r.closest('table') === this)); }, get tBodies() { return mkList([...this.children].filter(c => c.localName === 'tbody')); }, get tHead() { return part(this, 'thead'); }, set tHead(e) { this.deleteTHead(); if (e) this.insertBefore(e, [...this.children].find(c => !/^(caption|colgroup)$/.test(c.localName)) || null); }, get tFoot() { return part(this, 'tfoot'); }, set tFoot(e) { this.deleteTFoot(); if (e) this.append(e); }, get caption() { return part(this, 'caption'); }, set caption(e) { this.deleteCaption(); if (e) this.prepend(e); },
  createCaption() { return this.caption || (this.caption = document.createElement('caption'), this.caption); }, deleteCaption() { const e = this.caption; if (e) e.remove(); }, deleteTHead() { const e = this.tHead; if (e) e.remove(); }, createTFoot() { return this.tFoot || this.appendChild(document.createElement('tfoot')); }, deleteTFoot() { const e = this.tFoot; if (e) e.remove(); }, createTBody() { return this.appendChild(document.createElement('tbody')); }, createTHead() { return this.tHead || (this.tHead = document.createElement('thead'), this.tHead); }, insertRow(i = -1) { const l = this.rows, r = rowAt(l, i, 1), b = r || l[l.length - 1]; return (b ? b.parentNode : [...this.tBodies].pop() || this.createTBody()).insertBefore(document.createElement('tr'), r); }, deleteRow(i) { const r = rowAt(this.rows, i, 0); if (r) r.remove(); } });
html('HTMLTableSectionElement', 'tbody thead tfoot', null, { get rows() { return rowsOf(this); }, insertRow(i = -1) { return this.insertBefore(document.createElement('tr'), rowAt(this.rows, i, 1)); }, deleteRow(i) { const r = rowAt(this.rows, i, 0); if (r) r.remove(); } });
html('HTMLTableRowElement', 'tr', null, { get cells() { return mkList([...this.children].filter(c => /^t[dh]$/.test(c.localName))); }, get rowIndex() { const t = this.closest('table'); return t ? [...t.rows].indexOf(this) : -1; }, get sectionRowIndex() { const p = this.parentNode; return p && p.rows ? [...p.rows].indexOf(this) : -1; }, insertCell(i = -1) { return this.insertBefore(document.createElement('td'), rowAt(this.cells, i, 1)); }, deleteCell(i) { const c = rowAt(this.cells, i, 0); if (c) c.remove(); } });
html('HTMLTableCellElement', 'td th', { colSpan: ['i', 'colspan', 1], rowSpan: ['i', 'rowspan', 1] }, { get cellIndex() { const p = this.parentNode; return p && p.cells ? [...p.cells].indexOf(this) : -1; } });
html('HTMLTableColElement', 'col colgroup', { span: ['i', 'span', 1] }); html('HTMLTableCaptionElement', 'caption');
html('HTMLMapElement', 'map', { name: 's' }); html('HTMLMenuElement', 'menu'); html('HTMLFontElement', 'font', { color: 's' });

// ---- SVG
const svgText = (e, ...l) => brand('SVGAnimatedString', { get baseVal() { return l.map(k => N.attr(e[I], k)).find(v => v) || ''; }, set baseVal(v) { setAttr(e, l[0], v); }, get animVal() { return this.baseVal; } });
const svgHref = C => def(C.prototype, { get href() { return svgText(this, 'href', 'xlink:href'); } });
class SVGElement extends Element {
  get className() { return hide(svgText(this, 'class'), 'toString', function () { return this.baseVal; }); }
  get ownerSVGElement() { return this.parentElement && this.parentElement.closest('svg'); }
  get viewportElement() { return this.ownerSVGElement; }
}
def(SVGElement.prototype, elemMixin); addHandlers(SVGElement.prototype, handlers);
class SVGGraphicsElement extends SVGElement {
  getBBox() { const b = N.svgBox(this[I]); if (b.length) return new DOMRect(b[0], b[1], b[2], b[3]); const r = this.getBoundingClientRect(); return new DOMRect(0, 0, r.width, r.height); }
  getScreenCTM() { const b = N.svgBox(this[I]); if (b.length) return new DOMMatrix(b.slice(4)); const r = this.getBoundingClientRect(); return new DOMMatrix([1, 0, 0, 1, r.x, r.y]); }
  getCTM() { const s = this.ownerSVGElement, m = this.getScreenCTM(); if (!s) return new DOMMatrix(); const r = s.getBoundingClientRect(); return new DOMMatrix([m.a, m.b, m.c, m.d, m.e - r.x, m.f - r.y]); }
}
class SVGGeometryElement extends SVGGraphicsElement { getTotalLength() { return N.pathLen(this.getAttribute('d') || '', -1)[0]; } getPointAtLength(l) { const p = N.pathLen(this.getAttribute('d') || '', +l); return new DOMPoint(p[1], p[2]); } }
class SVGTextContentElement extends SVGGraphicsElement { getComputedTextLength() { return this.getBBox().width; } getNumberOfChars() { return this.textContent.length; } }
const svgLen = (e, k) => brand('SVGAnimatedLength', svgLen_(e, k)), svgLen_ = (e, k) => { const v = { get value() { return e.getBoundingClientRect()[k]; }, set value(x) { e.setAttribute(k, x); }, get valueAsString() { return e.getAttribute(k) || '100%'; }, unitType: 1 }; brand('SVGLength', v); return { baseVal: v, animVal: v }; };
class SVGSVGElement extends SVGGraphicsElement { createSVGPoint() { return new DOMPoint(); } createSVGMatrix() { return new DOMMatrix(); } get width() { return svgLen(this, 'width'); } get height() { return svgLen(this, 'height'); } createSVGRect() { return new DOMRect(); } getElementById(id) { return this.querySelector('#' + CSS.escape(id)); } get viewBox() { const v = (this.getAttribute('viewBox') || '0 0 0 0').split(/[ ,]+/).map(Number); return { baseVal: new DOMRect(...v) }; } }
class SVGPathElement extends SVGGeometryElement {}
class SVGUseElement extends SVGGraphicsElement {}
class MathMLElement extends Element {}
const svgProto = Object.assign(Object.create(null), { svg: SVGSVGElement, path: SVGPathElement, use: SVGUseElement });
for (const [base, names] of [[SVGGraphicsElement, 'G A Image Defs Switch ForeignObject'], [SVGTextContentElement, 'Text TSpan'], [SVGGeometryElement, 'Circle Rect Line Ellipse Polyline Polygon'], [SVGElement, 'Symbol ClipPath Mask Pattern Marker LinearGradient RadialGradient Stop Filter Title Desc Style Script Animate AnimateTransform AnimateMotion Set']])
  for (const n of names.split(' ')) { const N = `SVG${n}Element`; hide(G, N, svgProto[n === 'TSpan' ? 'tspan' : n === 'G' || n === 'A' ? n.toLowerCase() : n[0].toLowerCase() + n.slice(1)] = { [N]: class extends base {} }[N]); }
for (const [n, base, l] of [['SVGGradientElement', SVGElement, 'linearGradient radialGradient'], ['SVGAnimationElement', SVGElement, 'animate animateTransform animateMotion set']]) { iface(n, base); for (const t of l.split(' ')) { Object.setPrototypeOf(svgProto[t], named[n]); Object.setPrototypeOf(svgProto[t].prototype, named[n].prototype); } }
for (const t of ['a', 'use', 'image', 'pattern', 'linearGradient', 'radialGradient', 'script']) svgHref(svgProto[t]);
class DOMPoint { constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); } matrixTransform(m) { return new DOMPoint(m.a * this.x + m.c * this.y + m.e, m.b * this.x + m.d * this.y + m.f); } }
class DOMMatrix {
  constructor(v) {
    if (typeof v === 'string') { const m = /matrix\(([^)]+)\)/.exec(v); v = m ? m[1].split(',').map(Number) : null; }
    v = v || [1, 0, 0, 1, 0, 0];
    if (v.length === 16) v = [v[0], v[1], v[4], v[5], v[12], v[13]];
    [this.a, this.b, this.c, this.d, this.e, this.f] = v;
  }
  get m11() { return this.a; } get m12() { return this.b; } get m21() { return this.c; } get m22() { return this.d; } get m41() { return this.e; } get m42() { return this.f; } get is2D() { return true; } get isIdentity() { return this.a === 1 && !this.b && !this.c && this.d === 1 && !this.e && !this.f; }
  multiply(o) { return new DOMMatrix([this.a * o.a + this.c * o.b, this.b * o.a + this.d * o.b, this.a * o.c + this.c * o.d, this.b * o.c + this.d * o.d, this.a * o.e + this.c * o.f + this.e, this.b * o.e + this.d * o.f + this.f]); }
  translate(x = 0, y = 0) { return this.multiply(new DOMMatrix([1, 0, 0, 1, x, y])); } scale(x = 1, y = x) { return this.multiply(new DOMMatrix([x, 0, 0, y, 0, 0])); } rotate(d) { const r = d * Math.PI / 180, c = Math.cos(r), s = Math.sin(r); return this.multiply(new DOMMatrix([c, s, -s, c, 0, 0])); }
  inverse() { const { a, b, c, d, e, f } = this, k = a * d - b * c; return new DOMMatrix([d / k, -b / k, -c / k, a / k, (c * f - d * e) / k, (b * e - a * f) / k]); } transformPoint(p) { return new DOMPoint(p.x, p.y).matrixTransform(this); }
  toString() { return `matrix(${this.a}, ${this.b}, ${this.c}, ${this.d}, ${this.e}, ${this.f})`; }
}

// ---------------------------------------------------------------- document
// What `createEvent` can make. That it can't make a `TouchEvent` tells pages that there is no touchscreen.
const oldEvents = { event: Event, events: Event, beforeunloadevent: BeforeUnloadEvent, htmlevents: Event, svgevents: Event, customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, uievent: UIEvent, uievents: UIEvent, keyboardevent: KeyboardEvent, messageevent: MessageEvent, compositionevent: CompositionEvent, textevent: CompositionEvent, dragevent: DragEvent, focusevent: FocusEvent, hashchangeevent: HashChangeEvent, storageevent: StorageEvent };
class Document extends Node {
  set body(b) { const o = this.body; if (o) o.replaceWith(b); else this.documentElement.appendChild(b); }
  get doctype() { let n = N.first(this[I]); while (n && N.type(n) !== 10) n = N.next(n); return wrap(n); }
  get title() { const t = this.querySelector('title'); return t ? t.textContent.trim().replace(/\s+/g, ' ') : ''; }
  set title(v) { let t = this.querySelector('title'); if (!t) { if (!this.head) return; t = this.head.appendChild(this.createElement('title')); } t.textContent = v; }
  createElement(t, o) {
    t = String(t).toLowerCase();
    if (!tagProto[t] && !/^[a-z_:][^\s\/>]*$/i.test(t)) throw new DOMException(`The tag name provided ('${t}') is not a valid name.`, 'InvalidCharacterError');
    const D = defined.get(t);
    if (D) { try { return new D(); } catch (e) { report(e); } }
    return born(N.create(t, 0), htmlProto(t));
  }
  createElementNS(ns, t) { t = String(t); const k = ns === 'http://www.w3.org/2000/svg' ? 1 : ns === 'http://www.w3.org/1998/Math/MathML' ? 2 : ns === 'http://www.w3.org/1999/xhtml' ? 0 : 3; return k === 0 ? this.createElement(t) : wrap(N.create(t.replace(/^svg:/, ''), k)); }
  createTextNode(s) { return born(N.createText(str(s)), Text.prototype); }
  createComment(s) { return wrap(N.createComment(str(s))); }
  createProcessingInstruction(t, d) { const n = adopt(N.createComment(String(d)), ProcessingInstruction); hide(n, 'target', String(t)); return n; }
  createCDATASection(s) { return this.createTextNode(s); }
  createDocumentFragment() { return wrap(N.createFragment()); }
  createAttributeNS(ns, n) { return new Attr(String(n), '', null); }
  createAttribute(n) { return new Attr(String(n).toLowerCase(), '', null); }
  createEvent(t) { const C = oldEvents[String(t).toLowerCase()]; if (!C) throw new DOMException(`The provided event type ('${t}') is invalid.`, 'NotSupportedError'); return new C(''); }
  createRange() { return new Range(); }
  createTreeWalker(r, w, f) { return new TreeWalker(r, w, f); }
  createNodeIterator(r, w, f) { return new NodeIterator(r, w, f); }
  importNode(n, d) { return n.cloneNode(d); }
  adoptNode(n) { if (n.parentNode) removeNode(n[I]); return n; }
  getElementsByName(n) { const s = `[name="${CSS.escape(n)}"]`; return live(NodeList.prototype, () => N.found(this[I], s, NodeList.prototype)); }
  elementFromPoint(x, y) { return offView(x, y) ? null : seenFrom(this, wrap(N.hit(+x, +y))); }
  elementsFromPoint(x, y) { return offView(x, y) ? [] : [...new Set(wraps(N.hits(+x, +y)).map(e => seenFrom(this, e)))]; }
  get activeElement() { let f = N.focus(); while (f) { const r = N.rootOf(f), h = N.host(r); if (!h) break; f = h; } return f ? wrap(f) : this.body; }
  hasFocus() { return N.hasFocus(); }
  get cookie() { return N.cookie(); } set cookie(v) { N.setCookie(String(v)); }
  get URL() { return location.href; } get documentURI() { return location.href; } get domain() { return location.hostname; } set domain(v) { } get referrer() { return N.referrer(); }
  get readyState() { return this === document ? N.ready() : 'complete'; } get compatMode() { return N.quirks() ? 'BackCompat' : 'CSS1Compat'; } get characterSet() { return 'UTF-8'; } get charset() { return 'UTF-8'; } get inputEncoding() { return 'UTF-8'; } get contentType() { return 'text/html'; } get lastModified() { return new Date().toLocaleString('en-US'); }
  get visibilityState() { return N.visible() ? 'visible' : 'hidden'; } get hidden() { return !N.visible(); } get prerendering() { return false; } get wasDiscarded() { return false; }
  get currentScript() { return wrap(N.curScript()); } get defaultView() { return this === document ? G : null; } get location() { return location; } set location(v) { location.href = v; } get scrollingElement() { return this.documentElement; }
  get styleSheets() { return listOf(StyleSheetList, [...this.querySelectorAll('style,link[rel~=stylesheet]')].map(e => e.sheet).filter(Boolean)); }
  get adoptedStyleSheets() { return adopted(this); } set adoptedStyleSheets(l) { setAdopted(this, l); }
  // Counts as false and undefined, as the standard has it: scripts compare values with it.
  get all() { if (!('_all' in this)) hide(this, '_all', N.undetectable(live(HTMLAllCollection.prototype, () => N.found(this[I], '*', HTMLAllCollection.prototype)))); return this._all; }
  get forms() { return collected(this, 'form'); } get images() { return collected(this, 'img'); } get links() { return collected(this, 'a[href],area[href]'); } get scripts() { return collected(this, 'script'); } get embeds() { return collected(this, 'embed'); } get anchors() { return collected(this, 'a[name]'); }
  get fonts() { return fontSet; } get implementation() { return impl; } get designMode() { return 'off'; } set designMode(v) { } get dir() { return this.documentElement.dir; } set dir(v) { this.documentElement.dir = v; } get fullscreenElement() { return fsSeen(this); } get webkitFullscreenElement() { return fsSeen(this); } get webkitCurrentFullScreenElement() { return fsSeen(this); } get webkitIsFullScreen() { return !!fsSeen(this); } get fullscreen() { return !!fsSeen(this); } get fullscreenEnabled() { return this === document; } get webkitFullscreenEnabled() { return this === document; } get pictureInPictureEnabled() { return false; } get pointerLockElement() { const id = this._plId || 0; return id && N.connected(id) ? wrap(id) : null; } get webkitPointerLockElement() { return this.pointerLockElement; } get timeline() { return { currentTime: performance.now() }; } get featurePolicy() { return { allowsFeature: f => f === 'fullscreen', features: () => ['fullscreen'] }; }
  write(...a) { if (this !== document) return; const t = a.map(String).join(''); if (!N.write(t)) { this.open(); N.write(t); } } writeln(...a) { this.write(...a, '\n'); }
  open(...a) { if (a.length > 2) return G.open(...a); if (this === document && N.openDoc()) for (const t of [G, this]) { for (const l of Object.values(t[L] || {})) for (const x of l) x.gone = true; delete t[L]; delete t[H]; } return this; } close() { if (this === document) N.closeDoc(); }
  execCommand(c, ui, v) { return command(c, v); }
  queryCommandSupported(c) { c = String(c).toLowerCase(); return c in commands || c === 'copy' || c === 'cut' || c === 'selectall'; } queryCommandEnabled(c) { return this.queryCommandSupported(c); } queryCommandState() { return false; }
  getSelection() { return selection; } caretRangeFromPoint(x, y) { const p = N.placeAt(x, y); if (!p.length) return null; const r = new Range(); r.setStart(wrap(p[0]), p[1]); r.collapse(true); return r; } caretPositionFromPoint(x, y) { const r = this.caretRangeFromPoint(x, y); return r && { offsetNode: r.startContainer, offset: r.startOffset, getClientRect: () => r.getBoundingClientRect() }; } exitPointerLock() { this._plExit(); } webkitExitPointerLock() { this.exitPointerLock(); } _plExit() { const id = document._plId || 0; if (!id) return; const mo = document._plMo; if (mo) { mo.disconnect(); hide(document, '_plMo', null); } hide(document, '_plId', 0); N.observed(0, 129); deliver(document, new Event('pointerlockchange')); } _plSync(id) { const had = document._plId || 0, mo = document._plMo; if (mo) { mo.disconnect(); hide(document, '_plMo', null); } hide(document, '_plId', id || 0); if (had !== (id || 0)) deliver(document, new Event('pointerlockchange')); } exitFullscreen() { return fsLeave(); } webkitExitFullscreen() { fsLeave().catch(() => { }); } webkitCancelFullScreen() { this.webkitExitFullscreen(); } evaluate() { throw new DOMException('XPath is not supported', 'NotSupportedError'); } getAnimations() { return []; } hasStorageAccess() { return Promise.resolve(true); } requestStorageAccess() { return Promise.resolve(); } startViewTransition(f) { const p = Promise.resolve().then(() => typeof f === 'function' ? f() : f && f.update && f.update()); return { updateCallbackDone: p, ready: p, finished: p, skipTransition() { } }; }
}
native(Document.prototype, 'documentElement head body', 'getElementById'); parentLike(Document.prototype); def(Document.prototype, byMixin);
addHandlers(Document.prototype, [...handlers, 'readystatechange', 'visibilitychange', 'DOMContentLoaded', 'fullscreenchange', 'fullscreenerror', 'webkitfullscreenchange', 'webkitfullscreenerror', 'pointerlockchange', 'pointerlockerror']);
class HTMLDocument extends Document {}
class XMLDocument extends Document {}
const document = wrap(N.doc);
const impl = { createHTMLDocument(t) { const d = wrap(parseDoc(`<!doctype html><html><head>${t === undefined ? '' : '<title></title>'}</head><body></body></html>`)); if (t !== undefined) d.title = t; return d; }, createDocument(ns, t, dt) { const d = wrap(parseDoc('', false)); if (dt) d.appendChild(dt.cloneNode()); if (t) d.appendChild(d.createElementNS(ns, t)); return d; }, createDocumentType() { return document.doctype; }, hasFeature() { return true; } };
class DOMParser { parseFromString(s, t) { return wrap(/xml/.test(t) ? parseDoc(String(s), true) : parseDoc(String(s))); } }
class XMLSerializer { serializeToString(n) { return N.xml(n[I]); } }

const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
class TreeWalker {
  constructor(r, w = 0xffffffff, f = null) { this.root = r; this.whatToShow = w === null ? 0xffffffff : w; this.filter = f; this.currentNode = r; }
  _t(id) { if (!((1 << (N.type(id) - 1)) & this.whatToShow)) return 3; const f = this.filter; return f ? +(typeof f === 'function' ? f(wrap(id)) : f.acceptNode(wrap(id))) : 1; }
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
  constructor(r, w, f) { hide(this, '_w', new TreeWalker(r, w, f)); hide(this, '_k', ++walks); hide(this, '_n', r); hide(this, '_b', true); }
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
    hide(C, OBS, o ? [...o].map(String) : []);
    defined.set(n, C); if (!tagOf.has(C)) tagOf.set(C, n); const l = N.define(n, shadows) || N.customs(N.doc).filter(e => N.tag(e) === n);
    if (l.length) whole(() => { for (const e of l) { const w = wrap(e); if (w[S] !== 'custom') react(w, C); } });
    const p = whenDef.get(n); if (p) { p.ok(C); whenDef.delete(n); }
  }
  get(n) { return defined.get(String(n)); } getName(C) { return tagOf.get(C) ?? null; }
  whenDefined(n) { if (!goodName(n)) return Promise.reject(new DOMException(`"${n}" is not a valid custom element name`, 'SyntaxError')); if (defined.has(n)) return Promise.resolve(defined.get(n)); let p = whenDef.get(n); if (!p) { p = {}; p.p = new Promise(ok => p.ok = ok); whenDef.set(n, p); } return p.p; }
  upgrade(r) { whole(() => { for (const c of customIn(r[I])) { const w = wrap(c), D = defined.get(N.tag(c)); if (D && w[S] !== 'custom') react(w, D); } }); }
}

// ---------------------------------------------------------------- stylesheets
const KEY = Symbol('internal');
const splitRules = css => N.splitRules(css);
// A rule is its text; changing one writes the text back into the sheet.
class CSSRule {
  get cssText() { return this._t; } set cssText(v) { } get parentStyleSheet() { return this._s; } get parentRule() { return this._p; } get type() { return 0; }
  _edit(t) { const p = this._p, old = this._t; this._t = t; if (p) { p._kids()[this._i] = t; p._save(); } else this._s._swap(this, old, t); }
  get _pre() { const t = this._t, b = t.indexOf('{'); return (b < 0 ? t.replace(/;$/, '') : t.slice(0, b)).trim(); }
  get _body() { const t = this._t, b = t.indexOf('{'); return b < 0 ? '' : t.slice(b + 1, t.lastIndexOf('}')).trim(); }
  get _arg() { return this._pre.replace(/^@[\w-]+\s*/, ''); }
}
['STYLE', 'CHARSET', 'IMPORT', 'MEDIA', 'FONT_FACE', 'PAGE', 'KEYFRAMES', 'KEYFRAME', '', 'NAMESPACE', 'COUNTER_STYLE', 'SUPPORTS'].forEach((k, i) => { if (k) { CSSRule[k + '_RULE'] = i + 1; hide(CSSRule.prototype, k + '_RULE', i + 1); } });
const ruleStyle = { get style() {
  if (this._st) return this._st;
  // The names hold until something changes: loops ask for all of them each time.
  let names = null; const e = document.createElement('i'), save = () => { names = null; this._edit(`${this._pre} { ${N.attr(e[I], 'style') || ''} }`); }; N.setAttr(e[I], 'style', this._body);
  const st = mkStyle(e, p => N.styleGet(e[I], p), (p, v, i) => { if (N.styleSet(e[I], p, v, i)) save(); }, () => names || (names = N.styleNames(e[I])), false, save, this);
  hide(this, '_st', st); return st;
}, set style(v) { this.style.cssText = v; } };
class CSSStyleRule extends CSSRule { get type() { return 1; } get selectorText() { return this._pre; } set selectorText(v) { this._edit(`${v} { ${this._body} }`); } }
def(CSSStyleRule.prototype, ruleStyle);
class CSSGroupingRule extends CSSRule {
  _kids() { return this._l || (hide(this, '_l', splitRules(this._body)), this._l); }
  _save() { this._edit(`${this._pre} {\n${this._l.join('\n')}\n}`); }
  get cssRules() { return this._c || (hide(this, '_c', listOf(CSSRuleList, this._kids().map((t, i) => this._mk(t, i)))), this._c); }
  _mk(t, i) { return mkRule(t, this._s, this, i); }
  insertRule(t, i = 0) { const l = this._kids(); if (i > l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); l.splice(i, 0, String(t)); hide(this, '_c', null); this._save(); return i; }
  deleteRule(i) { const l = this._kids(); if (i >= l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); l.splice(i, 1); hide(this, '_c', null); this._save(); }
}
class CSSConditionRule extends CSSGroupingRule { get conditionText() { return this._arg; } }
class CSSMediaRule extends CSSConditionRule { get type() { return 4; } get media() { return mkMedia(() => this._arg, v => this._edit(`@media ${v} { ${this._body} }`)); } }
class CSSSupportsRule extends CSSConditionRule { get type() { return 12; } }
class CSSContainerRule extends CSSConditionRule { get containerName() { return /^(?!not\b)[\w-]*/.exec(this._arg)[0]; } get containerQuery() { return this._arg.slice(this.containerName.length).trim(); } }
class CSSLayerBlockRule extends CSSGroupingRule { get name() { return this._arg; } }
class CSSLayerStatementRule extends CSSRule { get nameList() { return this._arg.split(',').map(n => n.trim()); } }
class CSSKeyframeRule extends CSSRule { get type() { return 8; } get keyText() { return this._pre; } set keyText(v) { this._edit(`${v} { ${this._body} }`); } }
def(CSSKeyframeRule.prototype, ruleStyle);
class CSSKeyframesRule extends CSSGroupingRule {
  get type() { return 7; } get name() { return this._arg; } set name(v) { this._edit(`@keyframes ${v} { ${this._body} }`); } get length() { return this._kids().length; }
  _mk(t, i) { return newRule(CSSKeyframeRule, t, this._s, this, i); }
  _at(k) { k = k.replace(/\s/g, ''); return [...this.cssRules].findLastIndex(r => r.keyText.replace(/\s/g, '') === k); }
  findRule(k) { return this.cssRules[this._at(k)] || null; } appendRule(t) { this.insertRule(t, this.length); } deleteRule(k) { const i = this._at(String(k)); if (i >= 0) super.deleteRule(i); }
}
class CSSFontFaceRule extends CSSRule { get type() { return 5; } }
def(CSSFontFaceRule.prototype, ruleStyle);
class CSSImportRule extends CSSRule { get type() { return 3; } get href() { const m = /^(?:url\(\s*)?["']?([^"')\s]*)/.exec(this._arg); return m ? m[1] : ''; } get media() { return mkMedia(() => this._arg.replace(/^(?:url\([^)]*\)|"[^"]*"|'[^']*')\s*/, ''), () => { }); } get styleSheet() { return null; } }
class CSSPropertyRule extends CSSRule { get name() { return this._arg; } _d(k) { const m = new RegExp(k + '\\s*:\\s*([^;]*)').exec(this._body); return m ? m[1].trim() : null; } get syntax() { return (this._d('syntax') || '').replace(/^["']|["']$/g, ''); } get inherits() { return this._d('inherits') === 'true'; } get initialValue() { return this._d('initial-value'); } }
const atRules = { media: CSSMediaRule, supports: CSSSupportsRule, container: CSSContainerRule, keyframes: CSSKeyframesRule, '-webkit-keyframes': CSSKeyframesRule, 'font-face': CSSFontFaceRule, import: CSSImportRule, property: CSSPropertyRule };
function newRule(C, t, s, p, i) { const r = Object.create(C.prototype); hide(r, '_t', t); hide(r, '_s', s); hide(r, '_p', p); hide(r, '_i', i); return r; }
function mkRule(t, s, p, i) {
  let C = CSSStyleRule;
  if (t[0] === '@') { const n = /^@([\w-]*)/.exec(t)[1].toLowerCase(); C = n === 'layer' ? t.includes('{') ? CSSLayerBlockRule : CSSLayerStatementRule : atRules[n] || CSSRule; }
  return newRule(C, t, s, p, i);
}
class MediaList {
  get mediaText() { return this._get(); } set mediaText(v) { this._set(String(v)); } toString() { return this.mediaText; }
  _all() { return this.mediaText.split(',').map(m => m.trim()).filter(Boolean); } get length() { return this._all().length; } item(i) { return this._all()[i] || null; }
  appendMedium(m) { const l = this._all(); if (!l.includes(m)) this.mediaText = [...l, m].join(', '); } deleteMedium(m) { this.mediaText = this._all().filter(x => x !== m).join(', '); }
}
function mkMedia(get, set) { const m = new MediaList(); hide(m, '_get', get); hide(m, '_set', set); return m; }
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
    i >>>= 0; const r = this._known(), c = this._c; if (!r) { this._r = this._c = null; return; }
    r.splice(i, n, ...l.map(t => mkRule(t, this, null, i)));
    // Whoever has the list sees what becomes of it.
    if (c) { for (let k = c.length; k > r.length; k--) delete c[k - 1]; for (let k = i; k < r.length; k++) c[k] = r[k]; c.length = r.length; }
  }
  get cssRules() {
    this._open("read the 'cssRules' property from");
    if (!this._known()) { this._g = N.styleTexts(); this._r = this._list().map((t, i) => mkRule(t, this, null, i)); this._c = null; Promise.resolve().then(() => { this._r = this._c = null; }); }
    return this._c || (this._c = listOf(CSSRuleList, this._r));
  }
  _push() { for (const r of this._roots) if (r._raw.includes(this)) r._told(); }
  _text() { return this._m ? `@media ${this._m}{${this._list().join('\n')}}` : this._list().join('\n'); }
  get ownerNode() { return this._o; } get rules() { return this.cssRules; } get href() { return this._o ? this._o.href || null : null; } get type() { return 'text/css'; } get disabled() { return this._o ? N.sheetOff(this._o[I]) : !!this._off; } set disabled(v) { if (this._o) N.sheetOff(this._o[I], !!v); else { hide(this, '_off', !!v); this._push(); } } get media() { return mkMedia(() => this._o ? this._o.media || '' : this._m, v => { if (this._o) this._o.media = v; else { this._m = v; this._push(); } }); } get title() { return this._o && this._o.title || null; } get ownerRule() { return null; } get parentStyleSheet() { return null; }
  insertRule(r, i = 0) {
    this._open("execute 'insertRule' on");
    if (this._l) { if (i > this._l.length) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError'); this._l.splice(i, 0, String(r)); this._push(); }
    else if (!N.sheetIns(this._o[I], i, String(r))) throw new DOMException('The index is larger than the maximum index.', 'IndexSizeError');
    this._put(i, 0, String(r)); return i;
  }
  deleteRule(i) { this._open("execute 'deleteRule' on"); this._put(i, 1); if (this._l) { this._l.splice(i, 1); this._push(); } else N.sheetDel(this._o[I], i); } removeRule(i = 0) { this.deleteRule(i); } addRule(s, b, i) { this.insertRule(`${s}{${b}}`, i === undefined ? this._list().length : i); return -1; }
  replaceSync(t) { this._r = this._c = null; this._l = splitRules(String(t)); this._push(); } replace(t) { this.replaceSync(t); return Promise.resolve(this); }
}
const CSS = { escape(s) { s = String(s); let o = ''; for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c === 0) o += '\ufffd'; else if (c < 32 || c === 127 || (i === 0 && c >= 48 && c <= 57) || (i === 1 && c >= 48 && c <= 57 && s[0] === '-')) o += '\\' + c.toString(16) + ' '; else if (c >= 128 || c === 45 && s.length > 1 || c === 95 || (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)) o += s[i]; else o += '\\' + s[i]; } return o; }, supports(a, b) { return b === undefined ? N.cssSupports(String(a)) || N.cssSupports(`(${a})`) : N.cssSupports(`(${a}:${b})`); }, px: v => ({ value: v, unit: 'px', toString: () => v + 'px' }), registerProperty() { }, highlights };
const nothing = () => { }, allNames = () => N.cssNames();
function getComputedStyle(e, ps) {
  const id = ids(e); ps = ps ? String(ps) : '';
  return mkStyle(e, p => N.computed(id, ps, p), nothing, allNames, true);
}
class FontFace {
  constructor(f, s, d) {
    Object.assign(this, { family: String(f), style: 'normal', weight: 'normal', stretch: 'normal', unicodeRange: 'U+0-10FFFF', variant: 'normal', featureSettings: 'normal', display: 'auto', ...d });
    hide(this, '_s', s); this.status = 'unloaded'; hide(this, 'loaded', new Promise((ok, no) => hide(this, '_d', [ok, no]))); this.loaded.catch(() => { });
    if (typeof s !== 'string') this._have(copyBuf(s)) || this._end('error', new DOMException('Invalid font data in ArrayBuffer.', 'SyntaxError'));
  }
  load() { if (this.status === 'unloaded') { this.status = 'loading'; this._get(); } return this.loaded; }
  _end(s, r) { this.status = s; this._d[+(s === 'error')](r); return true; }
  _have(b) { if (!N.isFont(b)) return false; hide(this, '_b', b); if (this._e) this._put(); return this._end('loaded', this); }
  // Whoever adds a font that is there draws with it right away, so it does not come by its address.
  _put() {
    const e = this._e || (hide(this, '_e', document.createElement('style')), this._e), u = this._b ? 'font:' + ++fontNo : '';
    e.textContent = `@font-face{font-family:"${this.family}";src:${u ? `url(${u})` : this._s};font-weight:${this.weight};font-style:${this.style};unicode-range:${this.unicodeRange}}`; if (!e.parentNode) document.head.appendChild(e); if (u) N.giveFont(u, this._b);
  }
  async _get() {
    if (/\blocal\(/.test(this._s) && !/\burl\(/.test(this._s)) return this._end('loaded', this);
    for (const m of this._s.matchAll(/url\(\s*(["']?)(.*?)\1\s*\)/g)) try { const r = await fetch(m[2]); if (r.ok && this._have(await r.arrayBuffer())) return; } catch { }
    this._end('error', new DOMException('A network error occurred.', 'NetworkError'));
  }
}
let fontNo = 0;
class FontFaceSet extends EventTarget {
  constructor() { super(); hide(this, '_f', new Set()); hide(this, '_c', new Map()); }
  get ready() { return new Promise(ok => { const t = () => N.fontsBusy() ? setTimeout(t, 40) : ok(this); t(); }); } get status() { return N.fontsBusy() ? 'loading' : 'loaded'; } get size() { return this._all().length; }
  // Faces of style sheets, and those that were added.
  _faces(f, t, ask) {
    const l = N.fontFaces(f, t, ask), o = [];
    for (let i = 0; i < l.length; i += 4) {
      const [family, weight, style, status] = l.slice(i), k = [family, weight, style, i].join();
      let c = [...this._f].find(a => a.family === family && String(a.weight).replace('normal', 400).replace('bold', 700) === weight && a.style === style) || this._c.get(k);
      if (!c) { c = Object.create(FontFace.prototype); Object.assign(c, { family, style, weight: weight === '400' ? 'normal' : weight === '700' ? 'bold' : weight }); hide(c, '_s', ''); c.load = () => this.load(`${style} ${weight.split(' ')[0]} 16px "${family}"`).then(() => c); hide(c, 'loaded', this.ready.then(() => c)); this._c.set(k, c); }
      if (!this._f.has(c)) c.status = status;
      if (!o.includes(c)) o.push(c);
    }
    return o;
  }
  _all() { const l = this._faces('', '', false); for (const f of this._f) if (!l.includes(f)) l.push(f); return l; }
  async load(f, t = ' ') { let l; for (let i = 0; i < 20 && (l = this._faces(String(f), String(t), true)).some(f => f.status === 'loading'); i++) await this.ready; if (l.some(f => f.status === 'error')) throw new DOMException('A network error occurred.', 'NetworkError'); return l; }
  check(f, t = ' ') { return this._faces(String(f), String(t), false).every(f => f.status === 'loaded'); }
  add(f) { if (!this._f.has(f)) { this._f.add(f); f._put(); } return this; }
  delete(f) { if (this._f.has(f)) { f._e.remove(); hide(f, '_e', null); } return this._f.delete(f); } clear() { for (const f of [...this._f]) this.delete(f); } has(f) { return this._all().includes(f); } forEach(c, t) { this._all().forEach(f => c.call(t, f, f, this)); } values() { return this._all().values(); } keys() { return this.values(); } entries() { return this._all().map(f => [f, f]).values(); } [Symbol.iterator]() { return this.values(); }
}
const fontSet = new FontFaceSet();

class Animation_ extends EventTarget {
  constructor(el, kf, o) {
    super();
    o = typeof o === 'number' ? { duration: o } : { ...o };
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
    const css = kf.map((f, i) => { const b = Object.entries(f).filter(([k]) => !['offset', 'easing', 'composite'].includes(k)).map(([k, v]) => `${kebab(k === 'cssOffset' ? 'offset' : k)}:${v}`); if (f.easing) b.push(`animation-timing-function:${f.easing}`); return `${at[i] * 100}%{${b.join(';')}}`; }).join('');
    hide(this, '_el', el); hide(this, '_d', { css, o }); this.id = o.id || ''; this.effect = { target: el, getTiming: () => o, getComputedTiming: () => this._timing(), getKeyframes: () => kf, updateTiming: n => { Object.assign(o, n); if (this._st === 'running' || this._st === 'paused') this._run(this.currentTime); } };
    hide(this, '_mk', () => { hide(this, 'finished', new Promise((a, b) => { this._ok = a; this._no = b; })); this.finished.catch(() => { }); });
    hide(this, '_ok', null); hide(this, '_no', null); this._mk(); this.ready = Promise.resolve(this); this.onfinish = null; this.oncancel = null; hide(this, '_st', 'idle'); hide(this, '_rate', 1); hide(this, '_t0', null); hide(this, '_hold', null); hide(this, '_n', 0); hide(this, '_tm', 0);
    (el._an || (hide(el, '_an', []), el._an)).push(this);
    this.play();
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
    if (o.pseudoElement) return;
    this._n = N.animate(this._el[I], css, this._dur / r / 1000, ((+o.delay || 0) - at) / r / 1000, o.easing || 'linear', o.iterations ?? 1, (o.direction || 'normal') + (this._rate < 0 ? ' reverse' : '') + (this._hold !== null ? ' paused' : ''), o.fill || 'none', old); anims.set(this._n, this);
  }
  _from(at) {
    const l = this._el._an; if (!l.includes(this)) l.push(this);
    if (this._st === 'finished') this._mk();
    this._st = 'running'; this._hold = this._rate ? null : at; this._t0 = performance.now() - at / (this._rate || 1);
    if (this._rate > 0 && at >= this._end) return this.finish();
    this._run(at);
  }
  play() {
    let at = this._st === 'idle' ? null : this.currentTime; const end = this._end;
    if (at === null || (this._rate < 0 ? at <= 0 || at > end : at < 0 || at >= end)) at = this._rate < 0 ? end : 0;
    if (this._dur) return this._from(at);
    if (this._st === 'finished') this._mk();
    this._st = 'running'; this._hold = null; this._t0 = performance.now(); this._run(0); queueMicrotask(() => this.finish());
  }
  pause() { if (this._st === 'finished') return; const at = this.currentTime ?? 0; this._st = 'paused'; this._hold = at; this._t0 = null; this._run(at); }
  reverse() { this._speed(-this._rate); this.play(); }
  _speed(v) { const at = this.currentTime; this._rate = v; if (this._st === 'running') { this._hold = null; this._from(at); } }
  get playState() { return this._st; } get pending() { return false; } persist() { }
  get playbackRate() { return this._rate; } set playbackRate(v) { this._speed(+v); } updatePlaybackRate(v) { this._speed(+v); }
  get currentTime() { return this._st === 'idle' ? null : this._hold ?? (performance.now() - this._t0) * this._rate; }
  set currentTime(v) { if (v === null) return; v = +v; if (this._st === 'idle' || this._st === 'paused') { this._st = 'paused'; this._hold = v; this._run(v); } else this._from(v); }
  get startTime() { return this._t0; }
  set startTime(v) { if (v === null) return this.pause(); this._hold = null; this._from((performance.now() - v) * this._rate); this._t0 = +v; }
  commitStyles() { const c = getComputedStyle(this._el); for (const f of this.effect.getKeyframes()) for (const k in f) if (!['offset', 'easing', 'composite'].includes(k)) { const p = kebab(k === 'cssOffset' ? 'offset' : k); this._el.style.setProperty(p, c.getPropertyValue(p)); } }
  _drop(e) { anims.delete(this._n); clearTimeout(this._tm); const l = this._el._an, i = l.indexOf(this); if (i >= 0 && !/forwards|both/.test(this._d.o.fill || '')) { l.splice(i, 1); } if (!/forwards|both/.test(this._d.o.fill || '') || e === 'cancel') N.cancelAnim(this._el[I], this._n); }
  // `done` if the engine has got to the end by itself.
  finish(done) { if (this._st === 'finished' || this._st === 'idle') return; this._hold = null; if (!done && /forwards|both/.test(this._d.o.fill || '')) this._run(this._rate < 0 ? 0 : this._end); this._st = 'finished'; this._hold = this._rate < 0 ? 0 : this._end; this._drop('finish'); this._ok(this); queueMicrotask(() => queueMicrotask(() => { const e = new Event('finish'); if (this.onfinish) try { this.onfinish(e); } catch (x) { report(x); } this.dispatchEvent(e); })); }
  cancel() { if (this._st === 'idle') return; const was = this._st; this._st = 'idle'; this._hold = this._t0 = null; this._drop('cancel'); if (was !== 'finished') this._no(new DOMException('The user aborted a request.', 'AbortError')); if (this.oncancel) this.oncancel(new Event('cancel')); }
}
const anims = new Map();

// ---------------------------------------------------------------- observers
const ROs = new Set(), IOs = new Set();
class ResizeObserverEntry {}
class ResizeObserver {
  constructor(cb) { hide(this, '_cb', cb); hide(this, '_t', new Map()); }
  observe(e) { ids(e); hide(this, '_f', null); this._t.set(e, NIL); ROs.add(this); N.watch(); } unobserve(e) { hide(this, '_f', null); this._t.delete(e); if (!this._t.size) ROs.delete(this); } disconnect() { hide(this, '_f', null); this._t.clear(); ROs.delete(this); }
}
class IntersectionObserverEntry {}
class IntersectionObserver {
  constructor(cb, o = {}) { hide(this, '_cb', cb); hide(this, '_t', new Map()); this.root = o.root || null; this.rootMargin = o.rootMargin || '0px 0px 0px 0px'; this.thresholds = [].concat(o.threshold ?? 0).map(Number).sort((a, b) => a - b); if (!this.thresholds.length) this.thresholds.push(0); const m = this.rootMargin.trim().split(/\s+/); hide(this, '_m', [m[0], m[1] ?? m[0], m[2] ?? m[0], m[3] ?? m[1] ?? m[0]].map(s => [parseFloat(s) || 0, s.endsWith('%')])); hide(this, '_q', []); }
  observe(e) { ids(e); if (!this._t.has(e)) { this._t.set(e, -1); hide(this, '_f', null); } IOs.add(this); N.watch(); } unobserve(e) { hide(this, '_f', null); this._t.delete(e); if (!this._t.size) IOs.delete(this); } disconnect() { hide(this, '_f', null); this._t.clear(); IOs.delete(this); } takeRecords() { return this._q.splice(0); }
}
const POs = new Set(), byStart = (a, b) => a.startTime - b.startTime;
class PerformanceObserver {
  constructor(cb) { if (typeof cb !== 'function') throw new TypeError("Failed to construct 'PerformanceObserver': parameter 1 is not of type 'Function'."); hide(this, '_f', cb); hide(this, '_k', new Set()); hide(this, '_l', []); }
  observe(o) { if (!o || !o.entryTypes && !o.type) throw new TypeError("Failed to execute 'observe' on 'PerformanceObserver': An observe() call must not include both or neither of entryTypes and type arguments."); if (o.entryTypes) this._k = new Set(o.entryTypes); else this._k.add(o.type); POs.add(this); if (o.type && o.buffered) for (const e of marks) if (e.entryType === o.type) this._add(e); }
  _add(e) { if (this._l.push(e) === 1) soon(() => { const l = this.takeRecords().sort(byStart); if (l.length) this._f({ getEntries: () => l.slice(), getEntriesByName: (n, t) => l.filter(e => e.name === n && (t === undefined || e.entryType === t)), getEntriesByType: t => l.filter(e => e.entryType === t) }, this); }); }
  disconnect() { POs.delete(this); this._l = []; } takeRecords() { const l = this._l; this._l = []; return l; }
}
PerformanceObserver.supportedEntryTypes = Object.freeze(['mark', 'measure']);
// Only marks and measures are ever made; of the others scripts ask whether the classes exist.
class PerformanceEntry { toJSON() { return { ...this._e }; } }
for (const k of ['name', 'entryType', 'startTime', 'duration']) Object.defineProperty(PerformanceEntry.prototype, k, { get() { return this._e[k]; }, enumerable: true, configurable: true });
class PerformanceMark extends PerformanceEntry { constructor(n, o) { super(); hide(this, '_e', { name: String(n), entryType: 'mark', startTime: (o && o.startTime) ?? N.now(), duration: 0, detail: structuredClone((o && o.detail) ?? null) }); } get detail() { return this._e.detail; } }
class PerformanceMeasure extends PerformanceEntry { get detail() { return this._e.detail; } } class PerformanceEventTiming extends PerformanceEntry { } class PerformancePaintTiming extends PerformanceEntry { }
class PerformanceResourceTiming extends PerformanceEntry { } class PerformanceNavigationTiming extends PerformanceResourceTiming { } class PerformanceLongTaskTiming extends PerformanceEntry { }
class ReportingObserver { observe() { } disconnect() { } takeRecords() { return []; } }
// What an observer looks at, for the native side: elements, their numbers and what they were
// like at the last look. Kept until the observer gets other targets.
const looking = o => { if (!o._f) { const e = [...o._t.keys()]; hide(o, '_f', { e, n: e.map(e => e[I]), was: [...o._t.values()] }); } return o._f; };
function observe() {
  let any = false;
  for (const ro of [...ROs]) {
    const f = looking(ro), r = N.sizes(f.n, f.was.map(w => w.length ? w[0] : -1), f.was.map(w => w.length ? w[1] : -1)), out = [];
    for (let i = 0; i < r.length; i += 7) {
      const e = f.e[r[i]], w = r[i + 1], h = r[i + 2], bw = r[i + 3], bh = r[i + 4];
      ro._t.set(e, f.was[r[i]] = [w, h]);
      const en = Object.create(ResizeObserverEntry.prototype), dpr = G.devicePixelRatio;
      Object.assign(en, { target: e, contentRect: new DOMRectReadOnly(r[i + 5], r[i + 6], w, h), contentBoxSize: [{ inlineSize: w, blockSize: h }], borderBoxSize: [{ inlineSize: bw, blockSize: bh }], devicePixelContentBoxSize: [{ inlineSize: w * dpr, blockSize: h * dpr }] });
      out.push(en);
    }
    if (out.length) { any = true; try { ro._cb.call(ro, out, ro); } catch (x) { report(x); } }
  }
  const all = IOs.size ? [0, 0, N.view(0), N.view(1)] : null, px = (m, b) => m[1] ? m[0] / 100 * b : m[0];
  for (const io of [...IOs]) {
    const [x, y, w, h] = io.root && io.root[I] !== undefined && io.root !== document ? N.rect(io.root[I]) : all, m = io._m;
    const R = [x - px(m[3], w), y - px(m[0], h), x + w + px(m[1], w), y + h + px(m[2], h)];
    const out = [], f = looking(io), th = io.thresholds, r = N.inter(f.n, f.was, th, io.root ? io.root[I] || 0 : 0, R);
    for (let i = 0; i < r.length; i += 11) {
      const e = f.e[r[i]], st = r[i + 1], shown = st > 0, ratio = r[i + 2], [x, y, w, h, l, t, rr, b] = r.slice(i + 3, i + 11);
      io._t.set(e, f.was[r[i]] = st);
      const en = Object.create(IntersectionObserverEntry.prototype); Object.assign(en, { target: e, isIntersecting: shown && (ratio >= io.thresholds[0]), intersectionRatio: ratio, boundingClientRect: new DOMRectReadOnly(x, y, w, h), intersectionRect: shown ? new DOMRectReadOnly(l, t, rr - l, b - t) : new DOMRectReadOnly(), rootBounds: new DOMRectReadOnly(R[0], R[1], R[2] - R[0], R[3] - R[1]), time: performance.now() }); out.push(en);
    }
    if (out.length) { any = true; try { io._cb.call(io, out, io); } catch (x) { report(x); } }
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
class DOMException extends Error { constructor(m = '', n = 'Error') { super(m); hide(this, '_n', typeof n === 'string' ? n : 'Error'); } get name() { return this._n; } get code() { return codes[this._n] || 0; } }
// `DOMException.ABORT_ERR` and so on.
for (const n in codes) { const k = n.replace(/Error$/, '').replace(/([a-z])([A-Z])/g, '$1_$2').toUpperCase() + '_ERR'; DOMException[k] = codes[n]; hide(DOMException.prototype, k, codes[n]); }
class AbortSignal extends EventTarget {
  get aborted() { return !!this._a; } get reason() { return this._r; } throwIfAborted() { if (this._a) throw this._r; }
  static abort(r) { const s = new AbortSignal(); abortSig(s, r); return s; } static timeout(ms) { const s = new AbortSignal(); setTimeout(() => abortSig(s, new DOMException('signal timed out', 'TimeoutError')), ms); return s; }
  static any(l) { const s = new AbortSignal(); for (const x of l) { if (x.aborted) { abortSig(s, x.reason); break; } x.addEventListener('abort', () => abortSig(s, x.reason)); } return s; }
}
addHandlers(AbortSignal.prototype, ['abort']);
function abortSig(s, r) { if (s._a) return; hide(s, '_a', true); hide(s, '_r', r === undefined ? new DOMException('signal is aborted without reason', 'AbortError') : r); s.dispatchEvent(new Event('abort')); }
class AbortController { constructor() { hide(this, 'signal', new AbortSignal()); } abort(r) { abortSig(this.signal, r); } }
const enc = s => new Uint8Array(N.utf8(String(s).toWellFormed()));
const bytes = b => b instanceof ArrayBuffer ? new Uint8Array(b) : ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : new Uint8Array(b);
const copyBuf = b => { const u = bytes(b); return u.buffer.slice(u.byteOffset, u.byteOffset + u.byteLength); };
class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return enc(s); } encodeInto(s, d) { const e = enc(s); let n = Math.min(e.length, d.length); while (n && (e[n] & 0xc0) === 0x80) n--; d.set(e.subarray(0, n)); return { read: n < e.length ? N.decode(copyBuf(e.subarray(0, n)), 'utf-8+', false).length : String(s).length, written: n }; } }
// The names of an encoding. The others are known by name only.
const charsets = { 'utf-8': /^(unicode-1-1-utf-8|unicode[12][10]utf8|x-unicode20utf8|utf-?8)$/, 'windows-1252': /^(windows-1252|(x-)?cp1252|(us-)?ascii|ansi_x3.4-1968|latin1|l1|iso[-_]?8859-?1(:1987)?|iso-ir-100|(ibm|cp)819|csisolatin1)$/, 'utf-16le': /^(utf-16(le)?|unicode(feff)?|csunicode|ucs-2|iso-10646-ucs-2)$/, 'utf-16be': /^(utf-16be|unicodefffe)$/, 'x-user-defined': /^x-user-defined$/ };
const charset = l => { l = String(l).replace(/^[\t\n\f\r ]+|[\t\n\f\r ]+$/g, '').toLowerCase(); for (const k in charsets) if (charsets[k].test(l)) return k; if (/^(iso-?8859-?\d+(-[ei])?|windows-(874|125\d)|(x-)?cp125\d|ibm866|cp866|koi8-?[ru]?|macintosh|x-mac-(roman|cyrillic)|gbk|gb18030|gb2312|x-gbk|big5(-hkscs)?|euc-(jp|kr)|iso-2022-jp|shift[-_]jis|sjis|x-sjis|ks_c_5601-1987|tis-620)$/.test(l)) return l; throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${l}') is invalid.`); };
class TextDecoder {
  constructor(l = 'utf-8', o) { hide(this, '_l', charset(l)); this.fatal = !!(o && o.fatal); this.ignoreBOM = !!(o && o.ignoreBOM); hide(this, '_p', null); hide(this, '_on', false); }
  get encoding() { return this._l; }
  decode(b, o) {
    if (b !== undefined && !(b instanceof ArrayBuffer || ArrayBuffer.isView(b) || typeof SharedArrayBuffer === 'function' && b instanceof SharedArrayBuffer)) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': parameter 1 is not of type 'ArrayBuffer'.");
    const l = this._l, more = !!(o && o.stream), p = this._p; let u = b === undefined ? new Uint8Array(0) : bytes(b);
    if (p) { const j = new Uint8Array(p.length + u.length); j.set(p); j.set(u, p.length); u = j; this._p = null; }
    if (more) { let n = l === 'utf-8' ? N.half(copyBuf(u.subarray(-3))) : 0; if (/^utf-16/.test(l)) { n = u.length % 2; const h = u[u.length - n - (l === 'utf-16le' ? 1 : 2)]; if (h >= 0xd8 && h < 0xdc) n += 2; } if (n) { this._p = u.slice(u.length - n); u = u.subarray(0, u.length - n); } }
    let r = N.decode(copyBuf(u), l === 'utf-8' ? 'utf-8+' : l, this.fatal);
    if (r === null) { this._p = null; this._on = false; throw new TypeError('The encoded data was not valid.'); }
    // Only the very start can have a mark.
    if (r) { if (!this._on && !this.ignoreBOM && r.charCodeAt(0) === 0xfeff) r = r.slice(1); this._on = true; } if (!more) this._on = false; return r;
  }
}
const btoa = s => { s = String(s); const u = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c > 255) throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError'); u[i] = c; } return N.b64(u.buffer); };
const atob = s => { s = String(s).replace(/[\t\n\f\r ]/g, ''); if (s.length % 4 === 0) s = s.replace(/={1,2}$/, ''); if (/[^A-Za-z0-9+/]/.test(s) || s.length % 4 === 1) throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError'); const u = new Uint8Array(N.unb64(s)); let o = ''; for (let i = 0; i < u.length; i += 8192) o += String.fromCharCode.apply(null, u.subarray(i, i + 8192)); return o; };

// ---------------------------------------------------------------- URL
class URLSearchParams {
  constructor(i) {
    hide(this, '_l', []); hide(this, '_u', null);
    if (i == null) return;
    if (typeof i === 'object' && typeof i[Symbol.iterator] === 'function') for (const e of i) { const [k, v, ...x] = e; if (x.length || e.length < 2) throw new TypeError("Failed to construct 'URLSearchParams': Sequence initializer must only contain pair elements"); this._l.push([String(k), String(v)]); }
    else if (typeof i === 'object') for (const k of Object.keys(i)) this._l.push([k, String(i[k])]);
    else this._p(String(i));
  }
  _p(s) { this._l.length = 0; for (const p of s.replace(/^\?/, '').split('&')) if (p) { const e = p.indexOf('='); const d = x => N.unpct(x.replace(/\+/g, ' ')); this._l.push(e < 0 ? [d(p), ''] : [d(p.slice(0, e)), d(p.slice(e + 1))]); } }
  _c() { if (this._u) this._u._sq(this.toString()); }
  append(k, v) { this._l.push([String(k), String(v)]); this._c(); } delete(k, v) { k = String(k); const f = this._l.filter(e => e[0] !== k || (v !== undefined && e[1] !== String(v))); this._l.length = 0; this._l.push(...f); this._c(); }
  get(k) { const e = this._l.find(e => e[0] === String(k)); return e ? e[1] : null; } getAll(k) { return this._l.filter(e => e[0] === String(k)).map(e => e[1]); } has(k, v) { return this._l.some(e => e[0] === String(k) && (v === undefined || e[1] === String(v))); }
  set(k, v) { k = String(k); const i = this._l.findIndex(e => e[0] === k); if (i < 0) this._l.push([k, String(v)]); else { this._l[i][1] = String(v); for (let j = this._l.length - 1; j > i; j--) if (this._l[j][0] === k) this._l.splice(j, 1); } this._c(); }
  sort() { this._l.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this._c(); } get size() { return this._l.length; }
  forEach(f, t) { for (const [k, v] of this._l) f.call(t, v, k, this); } *keys() { for (const e of this._l) yield e[0]; } *values() { for (const e of this._l) yield e[1]; } *entries() { for (const e of this._l) yield [e[0], e[1]]; } [Symbol.iterator]() { return this.entries(); }
  toString() { const e = s => encodeURIComponent(s.toWellFormed()).replace(/%20/g, '+').replace(/[!'()~]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase()); return this._l.map(([k, v]) => e(k) + '=' + e(v)).join('&'); }
}
class URL {
  constructor(u, b) { const p = N.url(String(u), b === undefined ? '' : String(b)); if (!p) throw new TypeError(`Failed to construct 'URL': Invalid URL`); hide(this, '_p', p); }
  // Parts: href, protocol, username, password, hostname, port, pathname, search, hash, origin.
  _set(i, v) { const p = N.urlSet(this._p[0], i, String(v)); if (p) { hide(this, '_p', p); if (this._sp && i !== 8) this._sp._p(p[7]); } }
  _sq(q) { const p = N.urlSet(this._p[0], 7, q); if (p) hide(this, '_p', p); }
  get href() { return this._p[0]; } set href(v) { const p = N.url(String(v), ''); if (!p) throw new TypeError('Invalid URL'); hide(this, '_p', p); if (this._sp) this._sp._p(p[7]); }
  get host() { return this._p[4] + (this._p[5] ? ':' + this._p[5] : ''); } set host(v) { this._set(10, v); }
  get origin() { return this._p[9]; }
  get searchParams() { if (!this._sp) { hide(this, '_sp', new URLSearchParams(this._p[7])); hide(this._sp, '_u', this); } return this._sp; }
  toString() { return this._p[0]; } toJSON() { return this._p[0]; }
  static canParse(u, b) { return !!N.url(String(u), b === undefined ? '' : String(b)); } static parse(u, b) { try { return new URL(u, b); } catch { return null; } }
  static createObjectURL(b) { const u = 'blob:' + N.origin() + '/' + crypto.randomUUID(); if (b instanceof MediaSource) { msUrls.set(u, b); return u; } N.blobPut(u, blobWire(b), b.type); return u; } static revokeObjectURL(u) { u = String(u); msUrls.delete(u); if ([...document.getElementsByTagName('iframe')].some(f => f.src === u)) setTimeout(() => N.blobDel(u), 2000); else N.blobDel(u); }
}
['protocol', 'username', 'password', 'hostname', 'port', 'pathname', 'search', 'hash'].forEach((k, i) => Object.defineProperty(URL.prototype, k, { get() { return this._p[i + 1]; }, set(v) { this._set(i + 1, v); }, configurable: true, enumerable: true }));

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
    f.dispatchEvent(new FormDataEvent('formdata', { bubbles: true, formData: this }));
  }
  append(k, v, n) { if (arguments.length < 2 || n !== undefined && !(v instanceof Blob)) throw new TypeError("Failed to execute 'append' on 'FormData': parameter 2 is not of type 'Blob'."); this._l.push([String(k), v instanceof Blob ? (v instanceof File && n === undefined ? v : new File([v], n || 'blob', { type: v.type })) : String(v)]); }
  set(k, v, n) { const i = this._l.findIndex(e => e[0] === String(k)); this.delete(k); this.append(k, v, n); if (i >= 0) this._l.splice(i, 0, this._l.pop()); } delete(k) { const f = this._l.filter(e => e[0] !== String(k)); this._l.length = 0; this._l.push(...f); }
  get(k) { const e = this._l.find(e => e[0] === String(k)); return e ? e[1] : null; } getAll(k) { return this._l.filter(e => e[0] === String(k)).map(e => e[1]); } has(k) { return this._l.some(e => e[0] === String(k)); } forEach(f, t) { for (const [k, v] of this._l) f.call(t, v, k, this); }
  *entries() { yield* this._l.map(e => [e[0], e[1]]); } *keys() { for (const e of this._l) yield e[0]; } *values() { for (const e of this._l) yield e[1]; } [Symbol.iterator]() { return this.entries(); }
}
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
  forEach(f, t) { for (const [k, v] of this) f.call(t, v, k, this); } *entries() { yield* [...this._m].sort((a, b) => a[0] < b[0] ? -1 : 1); } *keys() { for (const e of this.entries()) yield e[0]; } *values() { for (const e of this.entries()) yield e[1]; } [Symbol.iterator]() { return this.entries(); }
}
// Streams. What a stream consists of is in its `_`: chunks with their sizes in `q`, reads that wait in `w`.
// `end`: nothing will be added any more, `done`: and everything has been read.
const pledge = () => { const d = {}; d.p = new Promise((ok, no) => { d.ok = ok; d.no = no; }); d.p.catch(() => { }); return d; };
const attempt = f => { try { return Promise.resolve(f()); } catch (e) { return Promise.reject(e); } };
const queueing = (o, n) => { const h = o && o.highWaterMark !== undefined ? +o.highWaterMark : n; if (!(h >= 0)) throw new RangeError('Invalid highWaterMark'); return { hwm: h, sz: (o && o.size) || (() => 1) }; };
class ReadableStreamDefaultController {
  get desiredSize() { const s = this._s._; return s.err ? null : s.done ? 0 : s.hwm - s.size; } get byobRequest() { return null; }
  enqueue(v) {
    const t = this._s, s = t._; if (s.end || s.err) throw new TypeError('Nothing can be added to a stream that is closed'); const w = s.w.shift(); if (w) w.ok({ value: v, done: false });
    else { let n = 0; try { n = +(0, s.sz)(v); } catch (e) { t._fail(e); throw e; } s.q.push([v, n]); s.size += n; } t._pull();
  }
  close() { const s = this._s._; if (s.end || s.err) throw new TypeError('The stream is closed already'); s.end = true; if (!s.q.length) this._s._fin(); } error(e) { this._s._fail(e); }
}
class ReadableStreamDefaultReader {
  constructor(s) { if (s.locked) throw new TypeError('ReadableStream is locked'); hide(this, '_s', s); hide(this, '_d', pledge()); s._.lock = this; if (s._.err) this._d.no(s._.err.e); else if (s._.done) this._d.ok(); }
  get closed() { return this._d.p; } read() { return this._s ? this._s._read() : Promise.reject(new TypeError('The reader has been released')); } cancel(r) { return this._s ? this._s._cancel(r) : Promise.reject(new TypeError('The reader has been released')); }
  releaseLock() { const t = this._s; if (!t) return; const e = new TypeError('The reader has been released'); this._s = null; t._.lock = null; this._d.no(e); this._d = pledge(); this._d.no(e); for (const w of t._.w.splice(0)) w.no(e); }
}
class ReadableStreamBYOBReader extends ReadableStreamDefaultReader {
  async read(v) {
    const t = this._s, { value, done } = await super.read(), u = bytes(v), n = done ? 0 : Math.min(value.length, u.length); if (n) u.set(value.subarray(0, n)); if (n && n < value.length) { t._.q.unshift([value.subarray(n), value.length - n]); t._.size += value.length - n; }
    return { value: v instanceof DataView ? new DataView(v.buffer, v.byteOffset, n) : new v.constructor(v.buffer, v.byteOffset, n / v.BYTES_PER_ELEMENT), done };
  }
}
class ReadableStream {
  constructor(src, o) {
    src = src || {}; const raw = src.type === 'bytes', s = { q: [], w: [], size: 0, end: false, done: false, err: null, lock: null, used: false, busy: true, again: false, src, raw, ...queueing(o, raw ? 0 : 1) }; if (raw) s.sz = v => v.byteLength;
    hide(this, '_', s); const c = s.c = Object.create(ReadableStreamDefaultController.prototype); hide(c, '_s', this);
    const r = src.start && src.start(c); Promise.resolve(r).then(() => { s.busy = false; this._pull(); }, e => this._fail(e));
  }
  // Asks for more if somebody waits for it or there is room.
  _pull() {
    const s = this._; if (s.end || s.err || !(s.w.length || s.hwm > s.size) || !s.src.pull) return; if (s.busy) { s.again = true; return; }
    s.busy = true; s.again = false; attempt(() => s.src.pull(s.c)).then(() => { s.busy = false; if (s.again) this._pull(); }, e => this._fail(e));
  }
  _fin() { const s = this._; s.end = s.done = true; for (const w of s.w.splice(0)) w.ok({ value: undefined, done: true }); if (s.lock) s.lock._d.ok(); }
  _fail(e) { const s = this._; if (s.done || s.err) return; s.err = { e }; s.q = []; s.size = 0; for (const w of s.w.splice(0)) w.no(e); if (s.lock) s.lock._d.no(e); }
  _read() {
    const s = this._; s.used = true;
    if (s.q.length) { const [v, n] = s.q.shift(); s.size -= n; if (s.end && !s.q.length) this._fin(); else this._pull(); return Promise.resolve({ value: v, done: false }); }
    if (s.err) return Promise.reject(s.err.e); if (s.done) return Promise.resolve({ value: undefined, done: true }); const p = new Promise((ok, no) => s.w.push({ ok, no })); this._pull(); return p;
  }
  _cancel(r) { const s = this._; s.used = true; if (s.err) return Promise.reject(s.err.e); if (s.done) return Promise.resolve(); s.q = []; s.size = 0; this._fin(); return attempt(() => s.src.cancel && s.src.cancel(r)).then(() => { }); }
  get locked() { return !!this._.lock; } cancel(r) { return this.locked ? Promise.reject(new TypeError('ReadableStream is locked')) : this._cancel(r); }
  getReader(o) { if (!o || o.mode === undefined) return new ReadableStreamDefaultReader(this); if (o.mode !== 'byob' || !this._.raw) throw new TypeError('This stream has no such reader'); return new ReadableStreamBYOBReader(this); }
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
  [Symbol.asyncIterator](o) { return this.values(o); }
  static from(l) { const f = l[Symbol.asyncIterator] || l[Symbol.iterator], i = f.call(l); return new ReadableStream({ async pull(c) { const { value, done } = await i.next(); if (done) c.close(); else c.enqueue(await value); }, async cancel(r) { if (i.return) await i.return(r); } }, { highWaterMark: 0 }); }
}
class WritableStreamDefaultController { get signal() { return this._s._.stop.signal; } error(e) { this._s._fail(e); } }
class WritableStreamDefaultWriter {
  constructor(s) { if (s.locked) throw new TypeError('WritableStream is locked'); hide(this, '_s', s); hide(this, '_no', null); s._.lock = this; }
  _w(f) { return this._no || f(this._s); } get closed() { return this._w(s => s._.closed.p); } get ready() { return this._w(s => s._.ready.p); } get desiredSize() { if (this._no) throw new TypeError('The writer has been released'); const s = this._s._; return s.err ? null : s.shut ? 0 : s.hwm - s.size; }
  write(v) { return this._w(s => s._write(v)); } close() { return this._w(s => s._close()); } abort(r) { return this._w(s => s._abort(r)); }
  releaseLock() { if (this._no) return; this._s._.lock = null; this._no = Promise.reject(new TypeError('The writer has been released')); this._no.catch(() => { }); }
}
class WritableStream {
  constructor(sink, o) {
    sink = sink || {}; const s = { q: [], size: 0, err: null, shut: null, over: false, lock: null, busy: null, closed: pledge(), ready: pledge(), stop: new AbortController(), sink, ...queueing(o, 1) };
    hide(this, '_', s); const c = s.c = Object.create(WritableStreamDefaultController.prototype); hide(c, '_s', this); if (s.hwm > 0) s.ready.ok(); else s.full = true;
    const r = sink.start && sink.start(c); s.busy = Promise.resolve(r).then(() => { s.busy = null; this._next(); }, e => { s.busy = null; this._fail(e); });
  }
  get locked() { return !!this._.lock; } getWriter() { return new WritableStreamDefaultWriter(this); }
  close() { return this.locked ? Promise.reject(new TypeError('WritableStream is locked')) : this._close(); } abort(r) { return this.locked ? Promise.reject(new TypeError('WritableStream is locked')) : this._abort(r); }
  _room() { const s = this._, full = !s.shut && s.size >= s.hwm; if (full && !s.full) s.ready = pledge(); else if (!full && s.full) s.ready.ok(); s.full = full; }
  _write(v) {
    const s = this._; if (s.err) return Promise.reject(s.err.e); if (s.shut) return Promise.reject(new TypeError('The stream is closed or closing')); let n; try { n = +(0, s.sz)(v); } catch (e) { this._fail(e); return Promise.reject(e); }
    return new Promise((ok, no) => { s.q.push({ v, n, ok, no }); s.size += n; this._room(); this._next(); });
  }
  _close() { const s = this._; if (s.shut) return Promise.reject(new TypeError('The stream is closed or closing')); if (s.err) return Promise.reject(s.err.e); s.shut = pledge(); this._room(); this._next(); return s.shut.p; }
  // One thing after the other: the sink gets a chunk when it is done with the one before.
  _next() {
    const s = this._, i = s.q[0]; if (s.busy || s.err || s.over || !i && !s.shut) return; const end = f => { s.busy = null; f(); };
    if (i) i.on = true, s.busy = attempt(() => s.sink.write && s.sink.write(i.v, s.c)).then(() => end(() => { i.ok(); if (s.err) return; s.q.shift(); s.size -= i.n; this._room(); this._next(); }), e => end(() => { i.no(e); this._fail(e); }));
    else s.busy = attempt(() => s.sink.close && s.sink.close()).then(() => end(() => { s.over = true; s.shut.ok(); s.closed.ok(); }), e => end(() => { s.shut.no(e); this._fail(e); }));
  }
  _fail(e) { const s = this._; if (s.err || s.over) return; s.err = { e }; const l = s.q; s.q = []; for (const i of l) if (!i.on) i.no(e); if (s.shut) s.shut.no(e); s.closed.no(e); if (!s.full) s.ready = pledge(); s.ready.no(e); }
  _abort(r) { const s = this._; if (s.err || s.over) return Promise.resolve(); s.stop.abort(r); this._fail(r); const f = () => s.sink.abort && s.sink.abort(r); return (s.busy ? s.busy.then(f) : attempt(f)).then(() => { }); }
}
class TransformStreamDefaultController { get desiredSize() { return this._r.desiredSize; } enqueue(v) { this._r.enqueue(v); } error(e) { this._r.error(e); this._w._fail(e); this._go(); } terminate() { if (!this._r._s._.end) this._r.close(); this._w._fail(new TypeError('The stream has been ended')); this._go(); } }
class TransformStream {
  constructor(t, wo, ro) {
    t = t || {}; const c = Object.create(TransformStreamDefaultController.prototype); let wake = pledge(), w = null; hide(c, '_go', () => { wake.ok(); wake = pledge(); });
    this.readable = new ReadableStream({ start(x) { hide(c, '_r', x); }, pull() { c._go(); }, cancel(r) { w._fail(r); c._go(); if (t.cancel) return t.cancel(r); } }, ro || { highWaterMark: 0 });
    const s = this.readable._, begun = pledge(), fail = e => { c._r.error(e); throw e; };
    // A chunk waits until somebody wants what becomes of it.
    this.writable = w = new WritableStream({ start: () => begun.p, async write(v) { while (!s.w.length && s.hwm <= s.size && !s.end && !s.err) await wake.p; if (w._.err) return; try { await (t.transform ? t.transform(v, c) : c.enqueue(v)); } catch (e) { fail(e); } }, async close() { try { if (t.flush) await t.flush(c); } catch (e) { fail(e); } if (s.err) throw s.err.e; if (!s.end) c._r.close(); }, abort(r) { c._r.error(r); if (t.cancel) return t.cancel(r); } }, wo);
    hide(c, '_w', w); const r = t.start && t.start(c); Promise.resolve(r).then(begun.ok, e => { c._r.error(e); begun.no(e); });
  }
}
class CountQueuingStrategy { constructor(o) { this.highWaterMark = +o.highWaterMark; } size() { return 1; } }
class ByteLengthQueuingStrategy { constructor(o) { this.highWaterMark = +o.highWaterMark; } size(c) { return c.byteLength; } }
// Half a character at the end of a chunk waits for the other half.
class TextEncoderStream { constructor() { let half = ''; Object.assign(this, new TransformStream({ transform(v, c) { v = half + v; half = ''; if (/[\ud800-\udbff]$/.test(v)) { half = v.slice(-1); v = v.slice(0, -1); } if (v) c.enqueue(enc(v)); }, flush(c) { if (half) c.enqueue(enc(half)); } })); } get encoding() { return 'utf-8'; } }
class TextDecoderStream {
  constructor(l, o) { const d = new TextDecoder(l, o); hide(this, '_t', d); Object.assign(this, new TransformStream({ transform(v, c) { const s = d.decode(v, { stream: true }); if (s) c.enqueue(s); }, flush(c) { const s = d.decode(); if (s) c.enqueue(s); } })); }
  get encoding() { return this._t.encoding; } get fatal() { return this._t.fatal; } get ignoreBOM() { return this._t.ignoreBOM; }
}
const streamOf = u => u instanceof Blob ? u.stream() : new ReadableStream({ type: 'bytes', start(c) { if (u.length) c.enqueue(u.slice()); c.close(); } });
// Both work on the whole when all of it is there.
const zipped = (n, f, pack) => {
  if (!/^(gzip|deflate|deflate-raw)$/.test(f = String(f))) throw new TypeError(`Failed to construct '${n}': Unsupported compression format: '${f}'`);
  const l = [];
  return new TransformStream({ transform(v) { if (!(v instanceof ArrayBuffer) && !ArrayBuffer.isView(v)) throw new TypeError('The chunk is not a buffer.'); l.push(copyBuf(v)); }, flush(c) { const r = N.zip(f, pack, copyBuf(new Blob(l)._b)); if (!r) { const e = new TypeError('The compressed data was not valid.'); c.error(e); throw e; } if (r.byteLength) c.enqueue(new Uint8Array(r)); } });
};
class CompressionStream { constructor(f) { return zipped('CompressionStream', f, true); } } class DecompressionStream { constructor(f) { return zipped('DecompressionStream', f, false); } }
function bodyOf(b, h) {
  if (b == null) return null;
  const ct = t => { if (h && !h.has('content-type')) h.set('content-type', t); };
  if (typeof b === 'string') { ct('text/plain;charset=UTF-8'); return enc(b); }
  if (b instanceof URLSearchParams) { ct('application/x-www-form-urlencoded;charset=UTF-8'); return enc(b.toString()); }
  if (b instanceof FormData) { const [t, u] = multipart(b); ct(t); return u._b || u; }
  if (b instanceof Blob) { if (b.type) ct(b.type); return b._b || b; }
  if (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) return bytes(b);
  if (b instanceof ReadableStream) return b;
  ct('text/plain;charset=UTF-8'); return enc(String(b));
}
const headsOf = l => { const h = new Headers(); for (let i = 0; i < l.length; i += 2) h._m.set(l[i], h._m.has(l[i]) ? h._m.get(l[i]) + ', ' + l[i + 1] : l[i + 1]); return h; };
const shut = b => b.bodyUsed || b._bd instanceof ReadableStream && b._bd.locked;
const bodyMixin = {
  async _take() {
    const b = this._bd; if (shut(this)) throw new TypeError('body stream already read'); if (b == null) return new Uint8Array(0); hide(this, '_used', true); if (b instanceof Blob) return blobAll(b); if (!(b instanceof ReadableStream)) return b;
    const p = []; for await (const c of b) { if (!(c instanceof Uint8Array)) throw new TypeError('The stream of a body consists of Uint8Arrays'); p.push(c); } return p.length === 1 ? p[0] : new Blob(p)._b;
  },
  get bodyUsed() { return !!this._used || this._bd instanceof ReadableStream && this._bd._.used; }, get body() { const b = this._bd; return b == null ? null : b instanceof ReadableStream ? b : this._bd = streamOf(this._used ? new Uint8Array(0) : b); },
  // A second body for a copy.
  _twin() { if (shut(this)) throw new TypeError('body is already used'); if (!(this._bd instanceof ReadableStream)) return this._bd; const [a, b] = this._bd.tee(); this._bd = a; return b; },
  async text() { return N.decode(copyBuf(await this._take()), 'utf-8', false); }, async json() { return JSON.parse(await this.text()); }, async arrayBuffer() { return copyBuf(await this._take()); }, async bytes() { return (await this._take()).slice(); }, async blob() { const b = this._bd, type = this.headers.get('content-type') || ''; if (b instanceof Blob && !shut(this)) { hide(this, '_used', true); return new Blob([b], { type }); } return new Blob([await this._take()], { type }); },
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
// What is sent is kept in `_r`: properties that a page puts on the object do not change the request.
class Request {
  constructor(i, o) {
    o = o || {}; const r = i instanceof Request ? i._r : null, s = {};
    s.url = r ? r.url : new URL(String(i), document.baseURI).href;
    if (r && i.bodyUsed && o.body == null) throw new TypeError("Failed to construct 'Request': Cannot construct a Request with a Request object that has already been used."); if (!r && /^https?:/.test(s.url) && /^[a-z]+:\/\/[^/?#]*@/.test(s.url)) throw new TypeError(`Request cannot be constructed from a URL that includes credentials: ${s.url}`);
    s.method = methodOf(o.method === undefined ? r ? r.method : 'GET' : o.method, m => new TypeError(m));
    s.headers = new Headers(o.headers || (r ? r.headers : undefined));
    for (const k in reqDefaults) s[k] = o[k] !== undefined ? o[k] : r ? r[k] : reqDefaults[k];
    if (s.mode === 'no-cors' && !/^(GET|HEAD|POST)$/.test(s.method)) throw new TypeError(`'${s.method}' is unsupported in no-cors mode.`);
    s.signal = o.signal || (r && r.signal) || new AbortSignal();
    if ((s.method === 'GET' || s.method === 'HEAD') && o.body != null) throw new TypeError("Request with GET/HEAD method cannot have body.");
    hide(this, '_r', s); hide(this, '_bd', o.body != null ? bodyOf(o.body, s.headers) : r ? i._bd : null); if (r && o.body == null && i._bd != null) { hide(i, '_used', true); if (i._bd instanceof ReadableStream) i._bd = new Uint8Array(0); }
  }
  clone() { const b = this._twin(), was = this._bd; this._bd = null; const r = new Request(this); this._bd = was; r._bd = b; return r; }
}
for (const k of ['url', 'method', 'headers', 'signal', ...Object.keys(reqDefaults)]) Object.defineProperty(Request.prototype, k, { get() { return this._r[k]; }, enumerable: true, configurable: true });
def(Request.prototype, bodyMixin);
class Response {
  constructor(b, o) {
    o = o || {}; const st = o.status === undefined ? 200 : o.status & 65535; if (st < 200 || st > 599) throw new RangeError(`Failed to construct 'Response': The status provided (${st}) is outside the range [200, 599].`); if (b != null && [204, 205, 304].includes(st)) throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
    for (const [k, v] of [['status', st], ['statusText', o.statusText === undefined ? '' : String(o.statusText)], ['headers', new Headers(o.headers || undefined)], ['url', ''], ['redirected', false], ['type', 'default']]) hide(this, k, v); hide(this, '_bd', bodyOf(b, this.headers));
  }
  get ok() { return this.status >= 200 && this.status < 300; }
  clone() { const b = this._twin(), r = made(this.status, this.statusText, this.headers); r._bd = b; r.url = this.url; r.redirected = this.redirected; r.type = this.type; return r; }
  static json(d, o) { const s = JSON.stringify(d); if (s === undefined) throw new TypeError('The data is not JSON serializable'); const r = new Response(s, o); if (!(o && o.headers && new Headers(o.headers).has('content-type'))) r.headers.set('content-type', 'application/json'); return r; } static error() { const r = made(0, ''); r.type = 'error'; return r; } static redirect(u, s = 302) { if (![301, 302, 303, 307, 308].includes(s)) throw new RangeError("Failed to execute 'redirect' on 'Response': Invalid status code"); return new Response(null, { status: s, headers: { location: new URL(String(u), document.baseURI).href } }); }
}
// An answer with any status.
const made = (st, text, headers) => { const r = new Response(null, { headers }); r.status = st; r.statusText = text; return r; };
def(Response.prototype, bodyMixin);
// Answers that a page puts aside. They are kept until the page is left; browsers may drop them at any time.
let cachedBytes = 0;
const cacheKey = (q, short) => { const u = new URL(q.url); u.hash = ''; if (short) u.search = ''; return u.href; };
const varies = (q, e) => (e.r.headers.get('vary') || '').split(',').map(h => h.trim()).filter(Boolean).every(h => h !== '*' && q.headers.get(h) === e.q.headers.get(h));
class Cache {
  constructor() { throw new TypeError('Illegal constructor'); }
  _find(q, o = {}) { q = new Request(q); if (q.method !== 'GET' && !o.ignoreMethod) return []; const s = o.ignoreSearch, k = cacheKey(q, s); return this._l.filter(e => (s ? cacheKey(e.q, true) : e.k) === k && (o.ignoreVary || varies(q, e))); }
  async match(q, o) { const e = this._find(q, o)[0]; return e && e.r.clone(); }
  async matchAll(q, o) { return (q === undefined ? this._l : this._find(q, o)).map(e => e.r.clone()); }
  async keys(q, o) { return (q === undefined ? this._l : this._find(q, o)).map(e => e.q.clone()); }
  async put(q, r) {
    q = new Request(q); if (q.method !== 'GET' || !/^https?:/.test(q.url)) throw new TypeError("Failed to execute 'put' on 'Cache': only GET requests over HTTP can be stored");
    if (r.status === 206 || (r.headers.get('vary') || '').includes('*')) throw new TypeError("Failed to execute 'put' on 'Cache': this response cannot be stored"); if (r.bodyUsed) throw new TypeError("Failed to execute 'put' on 'Cache': Response body is already used");
    const b = r._bd === null ? null : new Uint8Array(await r.arrayBuffer()), c = made(r.status, r.statusText, r.headers), n = b ? b.length : 0;
    if (cachedBytes + n > 5e7) throw new DOMException('The quota has been exceeded.', 'QuotaExceededError'); c._bd = b; c.url = r.url; c.redirected = r.redirected; c.type = r.type;
    this._drop(this._find(q)); cachedBytes += n; this._l.push({ q, r: c, n, k: cacheKey(q) });
  }
  async add(q) { return this.addAll([q]); }
  async addAll(l) { const r = await Promise.all([...l].map(async q => { q = new Request(q); const r = await fetch(q.clone()); if (!r.ok) throw new TypeError("Failed to execute 'addAll' on 'Cache': Request failed"); return [q, r]; })); for (const [q, x] of r) await this.put(q, x); }
  async delete(q, o) { const l = this._find(q, o); this._drop(l); return l.length > 0; }
  _drop(l) { for (const e of l) cachedBytes -= e.n; hide(this, '_l', this._l.filter(e => !l.includes(e))); }
}
const cacheMap = new Map();
class CacheStorage {
  constructor() { throw new TypeError('Illegal constructor'); }
  async open(n) { n = String(n); if (!cacheMap.has(n)) { const c = Object.create(Cache.prototype); hide(c, '_l', []); cacheMap.set(n, c); } return cacheMap.get(n); }
  async has(n) { return cacheMap.has(String(n)); } async keys() { return [...cacheMap.keys()]; }
  async delete(n) { n = String(n); const c = cacheMap.get(n); if (c) c._drop(c._l); return cacheMap.delete(n); }
  async match(q, o = {}) { for (const [n, c] of cacheMap) if (o.cacheName === undefined || o.cacheName === n) { const r = await c.match(q, o); if (r) return r; } }
}
const caches = Object.create(CacheStorage.prototype);
const inflight = new Map(); let fid = BASE;
const send = (o, cb) => { const id = fid = after(fid); inflight.set(id, cb); N.fetch(id, o.method, o.url, o.headers.flat(), o.body, o.credentials, o.redirect, o.cache, o.mode, !!cb.flow, !!cb.sent); return id; };
async function fetch(i, o) {
  const q = new Request(i, o), r = q._r;
  r.signal.throwIfAborted();
  let body = q._bd;
  if (body instanceof ReadableStream) body = await q._take();
  return new Promise((ok, no) => {
    const answer = (st, text, url, heads, body, redirected) => {
      const q = made(st, text, headsOf(heads)); q._bd = [204, 304].includes(st) || r.method === 'HEAD' ? null : body; q.url = url.replace(/#.*/s, ''); q.redirected = redirected; q.type = !url ? 'opaque' : !st ? 'opaqueredirect' : /^(blob|data):/.test(url) || url.startsWith(location.origin + '/') ? 'basic' : 'cors'; ok(q);
    };
    // Large answers can be read while they arrive: then this is what their stream is fed with.
    let c = null;
    const done = (err, st, text, url, heads, buf, redirected) => {
      r.signal.removeEventListener('abort', stop); if (err !== null) { const e = new TypeError('Failed to fetch: ' + err); return c ? c.error(e) : no(e); }
      if (c) c.close(); else answer(st, text, url, heads, new Uint8Array(buf), redirected);
    };
    done.flow = (head, ...a) => {
      if (!head) return c.enqueue(new Uint8Array(a[0]));
      const s = new ReadableStream({ type: 'bytes', start(x) { c = x; }, cancel() { if (inflight.delete(id)) N.abort(id); } }); answer(a[1], a[2], a[3], a[4], s, a[6]);
    };
    const id = send({ method: r.method, url: r.url, headers: [...r.headers], body: body ? blobWire(body) : null, credentials: r.credentials, redirect: r.redirect, cache: r.cache, mode: r.mode }, done);
    const stop = () => { if (inflight.delete(id)) { N.abort(id); if (c) c.error(r.signal.reason); else no(r.signal.reason); } }; r.signal.addEventListener('abort', stop);
  });
}
class XMLHttpRequestEventTarget extends EventTarget {}
addHandlers(XMLHttpRequestEventTarget.prototype, ['load', 'loadend', 'loadstart', 'progress', 'error', 'abort', 'timeout']);
class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
const isXml = t => /^(text|application)\/xml$|\+xml$/.test(t);
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; hide(this, '_rt', ''); this.timeout = 0; this.withCredentials = false; this.responseURL = ''; this.upload = new XMLHttpRequestUpload(); hide(this, '_id', 0); this._clear(); }
  // `_p` are the pieces of the answer that nobody has read as text yet, `_tx` is the text so far and `_got` how much has come.
  _clear() { for (const [k, v] of [['_h', new Headers()], ['_rh', new Headers()], ['_p', []], ['_tx', ''], ['_td', null], ['_got', 0], ['_v', undefined], ['_sent', false]]) hide(this, k, v); this.status = 0; this.statusText = this.responseURL = ''; }
  _s(n) { this.readyState = n; this.dispatchEvent(new Event('readystatechange')); }
  _e(t, to = this, loaded = to === this ? this._got : this._up, total = to === this ? this._all || 0 : this._up) { to.dispatchEvent(new ProgressEvent(t, { lengthComputable: total > 0, loaded, total })); }
  get responseType() { return this._rt; } set responseType(v) { if (this.readyState > 2) throw new DOMException('The response type cannot be set if the state is LOADING or DONE.', 'InvalidStateError'); if (['', 'arraybuffer', 'blob', 'document', 'json', 'text'].includes(v = String(v))) this._rt = v; }
  open(m, u, a = true, user, pass) {
    m = methodOf(m, (t, n) => new DOMException(t, n)); let l; try { l = new URL(String(u), document.baseURI); } catch { throw new DOMException('Invalid URL', 'SyntaxError'); }
    if (user != null) l.username = user; if (pass != null) l.password = pass; if (inflight.delete(this._id)) N.abort(this._id); clearTimeout(this._tm); this._clear(); hide(this, '_o', [m, l.href, !!a]); this._s(1);
  }
  setRequestHeader(k, v) { if (this.readyState !== 1 || this._sent) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError'); try { this._h.append(k, v); } catch (e) { throw new DOMException(e.message, 'SyntaxError'); } } overrideMimeType(m) { hide(this, '_mt', String(m)); }
  send(b) {
    if (this.readyState !== 1 || this._sent) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError');
    const [method, url, later] = this._o, h = new Headers(this._h); if (/^(GET|HEAD)$/.test(method)) b = null;
    const html = b instanceof Document; if (html && !h.has('content-type')) h.set('content-type', (b.contentType === 'text/html' ? 'text/html' : 'application/xml') + ';charset=UTF-8'); if (html) b = new XMLSerializer().serializeToString(b);
    if (typeof b === 'string' && /charset=/i.test(h.get('content-type'))) h.set('content-type', h.get('content-type').replace(/charset=("[^"]*"|[^;]*)/i, 'charset=UTF-8'));
    const body = bodyOf(b, h); hide(this, '_sent', true); hide(this, '_up', body ? body instanceof Blob ? body.size : body.length : 0); hide(this, '_upd', false); hide(this, '_all', 0);
    const over = what => { hide(this, '_id', 0); clearTimeout(this._tm); this._clear(); hide(this, '_sent', false); this._s(4); if (this._up && !this._upd) for (const t of [what, 'loadend']) this._e(t, this.upload, 0, 0); this._e(what); this._e('loadend'); }; hide(this, '_over', over);
    // How much of the body has gone out. Small ones are reported when the answer is there.
    const sent = n => { if (!this._up || this._upd) return; if (n < this._up) return this._e('progress', this.upload, n); hide(this, '_upd', true); for (const t of ['progress', 'load', 'loadend']) this._e(t, this.upload); };
    const head = (st, text, url, heads) => {
      sent(this._up);
      hide(this, '_rh', headsOf(heads)); hide(this, '_all', +this._rh.get('content-length') || 0);
      this.status = st; this.statusText = text; this.responseURL = url.replace(/#.*/, ''); this._s(2);
    };
    const more = b => { if (!b.byteLength) return; this._p.push(b); hide(this, '_got', this._got + b.byteLength); if (this.readyState < 3 || this.responseType === '' || this.responseType === 'text') this._s(3); this._e('progress'); };
    const done = (err, st, text, url, heads, buf) => {
      const id = this._id, same = () => this._id === id; if (err !== null) return over('error'); clearTimeout(this._tm);
      if (this.readyState < 2) { head(st, text, url, heads); if (!same()) return; more(buf); if (!same()) return; } hide(this, '_id', 0); hide(this, '_sent', false); this._s(4); if (this.readyState !== 4) return; this._e('load'); this._e('loadend');
    };
    done.flow = (first, ...a) => first ? head(a[1], a[2], a[3], a[4]) : more(a[0]); done.sent = sent;
    const o = { method, url, headers: [...h], body: body ? blobWire(body) : null, credentials: this.withCredentials ? 'include' : 'same-origin', redirect: 'follow', cache: 'default', mode: 'cors' };
    if (!later) {
      const r = N.fetchSync(o.method, o.url, o.headers.flat(), o.body, o.credentials); hide(this, '_up', 0); if (r[0] !== null) { this._clear(); this.readyState = 4; throw new DOMException(`Failed to load '${url}'.`, 'NetworkError'); } return done(...r);
    }
    this._e('loadstart'); if (this._up) this._e('loadstart', this.upload, 0); if (this.readyState !== 1 || !this._sent) return; hide(this, '_id', send(o, done));
    if (this.timeout > 0) hide(this, '_tm', setTimeout(() => { if (inflight.delete(this._id)) { N.abort(this._id); over('timeout'); } }, this.timeout));
  }
  abort() { const on = inflight.delete(this._id); if (on) { N.abort(this._id); this._over('abort'); } if (this.readyState === 4) { this._clear(); this.readyState = 0; } }
  getResponseHeader(k) { return this._rh.get(k); } getAllResponseHeaders() { return [...this._rh].map(([k, v]) => `${k}: ${v}\r\n`).join(''); }
  _mime() { return this._mt || this._rh.get('content-type') || ''; }
  _text() {
    if (!this._td) { const c = /charset=["']?([^"';\s]+)/i, l = this.responseType === 'json' ? null : c.exec(this._mt) || c.exec(this._rh.get('content-type')); try { hide(this, '_td', new TextDecoder(l ? l[1] : 'utf-8')); } catch { hide(this, '_td', new TextDecoder()); } }
    const p = this._p; hide(this, '_p', []); for (const b of p) this._tx += this._td.decode(b, { stream: true }); if (this.readyState === 4) this._tx += this._td.decode(); return this._tx;
  }
  get responseText() { if (this.responseType !== '' && this.responseType !== 'text') throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'text'.", 'InvalidStateError'); return this._text(); }
  _doc() { const t = this._mime().split(';')[0].trim().toLowerCase(); if (this.readyState !== 4 || !this._got || !(isXml(t) || !t || t === 'text/html' && this.responseType)) return null; const d = new DOMParser().parseFromString(this._text(), t === 'text/html' ? t : 'text/xml'); return t !== 'text/html' && d.getElementsByTagName('parsererror').length ? null : d; }
  get responseXML() { if (this.responseType !== '' && this.responseType !== 'document') throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'document'.", 'InvalidStateError'); if (this._v === undefined && this.readyState === 4) hide(this, '_v', this._doc()); return this._v || null; }
  get response() {
    const t = this.responseType; if (t === '' || t === 'text') return this._text(); if (this.readyState !== 4 || !this.status) return null; if (this._v !== undefined) return this._v;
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
    const plain = P => P === null || P === Object.prototype || P === Array.prototype; let o; const keep = x => (seen.set(v, x), x);
    if (plain(Object.getPrototypeOf(v))) { o = keep(Array.isArray(v) ? new Array(v.length) : {}); for (const k of Object.keys(v)) o[k] = go(v[k]); return o; }
    if (v[I] !== undefined) throw new DOMException('Node object could not be cloned.', 'DataCloneError');
    if (fixed.some(C => v instanceof C) || v instanceof EventTarget && !(v instanceof MessagePort)) throw new DOMException(`${v[Symbol.toStringTag] || v.constructor.name} object could not be cloned.`, 'DataCloneError');
    if (v instanceof ImageData) return x ? swap(v, 'image', v.data, v.width, v.height) : keep(new ImageData(new Uint8ClampedArray(v.data), v.width, v.height));
    const key = cryptoKeyOf(v); if (key) { const { shown, list, ...k } = key; return x ? swap(v, 'key', k) : keep(newCryptoKey(k)); }
    if (v instanceof WasmModule) return x ? swap(v, 'module', N.wasmCode(numOf(v, WasmModule))) : v;
    if (v instanceof MessagePort) { if (!x) return v; if (!l.includes(v)) throw new DOMException('A MessagePort could not be cloned because it was not transferred.', 'DataCloneError'); return swap(v, 'port', l.indexOf(v)); }
    if (x) {
      if (v instanceof File) return swap(v, 'file', blobTo(v), v.type, v.name, v.lastModified); if (v instanceof Blob) return swap(v, 'blob', blobTo(v), v.type);
      if (v instanceof DOMException) return swap(v, 'dom', v.message, v.name); if (v instanceof Error) return swap(v, 'error', String(v.name), String(v.message), String(v.stack));
      if (v instanceof DataView) return swap(v, 'view', go(v.buffer), v.byteOffset, v.byteLength); if (v instanceof RegExp) return swap(v, 'regexp', v.source, v.flags);
      if (v instanceof ArrayBuffer) return keep(v);
    }
    if (v instanceof Date) return keep(new Date(+v)); if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags)); if (v instanceof ArrayBuffer) return keep(v.slice(0)); if (v instanceof Blob) return keep(v instanceof File ? new File([v], v.name, v) : new Blob([v], v));
    if (ArrayBuffer.isView(v)) { const b = go(v.buffer); return keep(v instanceof DataView ? new DataView(b, v.byteOffset, v.byteLength) : new v.constructor(b, v.byteOffset, v.length)); }
    if (v instanceof Map) { o = keep(new Map()); for (const [k, x] of v) o.set(go(k), go(x)); return o; } if (v instanceof Set) { o = keep(new Set()); for (const x of v) o.add(go(x)); return o; }
    if (v instanceof Error) { o = keep(Object.create(Object.getPrototypeOf(v))); for (const k of ['name', 'message', 'stack', 'cause']) if (k in v) hide(o, k, v[k]); return o; }
    if (v instanceof Boolean || v instanceof Number || v instanceof String) return keep(Object(v.valueOf()));
    o = keep(Array.isArray(v) ? new Array(v.length) : {}); for (const k of Object.keys(v)) o[k] = go(v[k]); return o;
  };
  return go(v);
}
// What cannot be copied. Objects of other classes become plain ones.
const fixed = [Promise, WeakMap, WeakSet, WeakRef, Event, URL, URLSearchParams, Headers, Request, Response, FormData, ReadableStream];
const transfers = o => { const l = [...(o && (typeof o[Symbol.iterator] === 'function' ? o : o.transfer) || [])]; if (new Set(l).size < l.length || l.some(b => b instanceof ArrayBuffer && b.detached)) throw new DOMException('Something to transfer is there twice, or has been transferred before.', 'DataCloneError'); return l; }, detach = l => { for (const b of l) if (b instanceof ArrayBuffer) b.transfer(); };
function structuredClone(v, o) { const l = transfers(o), c = copyOf(v); detach(l); return c; }

// ---- workers. Number 0 is whoever started this one.
const build = {
  // Nothing but these: the name of one may come from another process, and `valueOf` would give this list away.
  __proto__: null,
  regexp: (s, f) => new RegExp(s, f),
  view: (b, at, n) => new DataView(b, at, n),
  image: (d, w, h) => new ImageData(d, w, h), blob: (b, type) => blobFrom(new Blob([], { type }), b), file: (b, type, n, lastModified) => blobFrom(new File([], n, { type, lastModified }), b), dom: (m, n) => new DOMException(m, n), module: b => new WasmModule(b), key: k => newCryptoKey(k),
  error(n, m, stack) { const e = new ({ EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[n] || Error)(m); if (e.name !== n) hide(e, 'name', n); hide(e, 'stack', stack); return e; },
};
// A value for another thread, and back again with the ports that came along.
const packed = (v, o) => { const x = [], l = transfers(o), p = l.filter(p => p instanceof MessagePort), c = copyOf(v, x, undefined, p), r = [c, x, p.map(p => p._leave())]; return [r, () => detach(l)]; };
const sendTo = (id, v, o) => { const [p, done] = packed(v, o); N.post(id, p); done(); };
const received = ([v, x, ids]) => { const ports = ids.map(portHere); return { data: x.length ? copyOf(v, null, new Map(x.map(([p, how, ...a]) => [p, how === 'port' ? ports[a[0]] : build[how](...a)]))) : v, ports }; };
const workers = new Map(); let workId = BASE;
class Worker extends EventTarget {
  constructor(u, o) {
    super(); o = o || {};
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
  if (id === 0) return deliver(G, new MessageEvent('message', received(a)));
  const w = workers.get(id); if (!w) return;
  if (what === 'message') deliver(w, new MessageEvent('message', received(a)));
  else if (what === 'missing') { N.log('error', 'A worker could not be loaded: ' + a); deliver(w, new Event('error')); }
  else if (what === 'closed') workers.delete(id);
  else if (deliver(w, new ErrorEvent('error', { message: a, filename: file, lineno: line, cancelable: true }))) { if (N.inWorker === null) N.log('error', 'Uncaught in a worker: ' + all); else N.workerError(a, file, line, all); }
}
// What remains of all this in a worker, which has no page.
function workerScope() {
  class WorkerGlobalScope extends EventTarget { constructor() { throw new TypeError('Illegal constructor'); } } class DedicatedWorkerGlobalScope extends WorkerGlobalScope { }
  const keep = new Set(`Event CustomEvent MessageEvent ErrorEvent PromiseRejectionEvent ProgressEvent CloseEvent EventTarget DOMException AbortController AbortSignal TextEncoder TextDecoder TextEncoderStream TextDecoderStream btoa atob
    URL URLSearchParams Blob File FileReader FormData Headers Request Response fetch XMLHttpRequest XMLHttpRequestUpload XMLHttpRequestEventTarget ReadableStream ReadableStreamDefaultReader ReadableStreamBYOBReader ReadableStreamDefaultController WritableStream WritableStreamDefaultWriter WritableStreamDefaultController TransformStream TransformStreamDefaultController CountQueuingStrategy
    IDBCursor IDBCursorWithValue IDBDatabase IDBFactory IDBIndex IDBKeyRange IDBObjectStore IDBOpenDBRequest IDBRecord IDBRequest IDBTransaction IDBVersionChangeEvent indexedDB
    WebAssembly Cache CacheStorage caches ByteLengthQueuingStrategy structuredClone queueMicrotask MessagePort MessageChannel BroadcastChannel WebSocket EventSource Worker setTimeout setInterval clearTimeout clearInterval requestAnimationFrame cancelAnimationFrame Crypto SubtleCrypto
    crypto CryptoKey console performance Performance PerformanceObserver PerformanceEntry PerformanceMark PerformanceMeasure PerformanceResourceTiming navigator location self origin isSecureContext crossOriginIsolated scheduler reportError
    createImageBitmap ImageBitmap ImageData OffscreenCanvas OffscreenCanvasRenderingContext2D CanvasGradient CanvasPattern TextMetrics Path2D FontFace`.split(/\s+/));
  for (const k of Object.getOwnPropertyNames(G)) if (!bare.has(k) && !keep.has(k)) delete G[k];
  Object.setPrototypeOf(G, DedicatedWorkerGlobalScope.prototype);
  hide(G, Symbol.toStringTag, 'DedicatedWorkerGlobalScope');
  def(G, {
    WorkerGlobalScope, DedicatedWorkerGlobalScope, FileReaderSync, WorkerNavigator: Navigator, WorkerLocation: Location, name: N.inWorker, postMessage(d, o) { sendTo(0, d, o); }, close() { N.closeWindow(); },
    importScripts(...l) { for (const u of l.map(u => new URL(String(u), N.baseUrl()).href)) { const bad = N.runScript(u); if (bad !== null) throw new DOMException(`Failed to execute 'importScripts': ${bad}`, 'NetworkError'); } },
  });
  addHandlers(WorkerGlobalScope.prototype, ['error', 'languagechange', 'offline', 'online', 'rejectionhandled', 'unhandledrejection']); addHandlers(DedicatedWorkerGlobalScope.prototype, ['message', 'messageerror']);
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
  _next() { const m = this._cl ? null : this._bk.shift(); if (m) deliver(this, new MessageEvent('message', m)); }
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
const newPort = (id, o) => { const p = new MessagePort(); for (const [k, v] of Object.entries({ _id: id, _o: o, _on: false, _cl: false, _gone: false, _bk: [] })) hide(p, k, v); return p; };
// `t` is the ticket that came for an end. Without such an end the port is one that nothing is behind.
const portHere = t => { const id = N.portClaim(t), p = newPort(id, null); if (id) ports.set(id, p); return p; };
addHandlers(MessagePort.prototype, ['message', 'messageerror']);
{ const { get, set } = Object.getOwnPropertyDescriptor(MessagePort.prototype, 'onmessage'); Object.defineProperty(MessagePort.prototype, 'onmessage', { get, set(f) { set.call(this, f); this.start(); }, enumerable: true, configurable: true }); }
class MessageChannel { constructor() { this.port1 = newPort(0, null); this.port2 = newPort(0, this.port1); this.port1._o = this.port2; } }
const chans = new Set();
class BroadcastChannel extends EventTarget { constructor(n) { super(); this.name = String(n); chans.add(this); N.tune(this.name, true); } postMessage(d) { if (!chans.has(this)) throw new DOMException('The channel is closed.', 'InvalidStateError'); N.cast(this.name, packed(d)[0]); d = structuredClone(d); for (const c of chans) if (c !== this && c.name === this.name) soon(() => c.dispatchEvent(new MessageEvent('message', { data: d, origin: location.origin }))); } close() { chans.delete(this); if (![...chans].some(c => c.name === this.name)) N.tune(this.name, false); } }
addHandlers(BroadcastChannel.prototype, ['message', 'messageerror']);
const sockets = new Map(); let sockId = BASE;
class WebSocket extends EventTarget {
  constructor(u, p = []) {
    super(); let l; const bad = (m, n = 'SyntaxError') => { throw new DOMException(m, n); };
    try { l = new URL(String(u), document.baseURI).href.replace(/^http/, 'ws'); } catch { bad(`The URL '${u}' is invalid.`); }
    if (!/^wss?:/.test(l)) bad(`The URL's scheme must be either 'http', 'https', 'ws', or 'wss'.`); if (l.includes('#')) bad(`The URL contains a fragment identifier.`);
    p = typeof p === 'string' ? [p] : [...p].map(String); if (p.some((x, i) => !/^[!#$%&'*+\-.^\w`|~]+$/.test(x) || p.indexOf(x) < i)) bad(`The subprotocol '${p.join()}' is invalid.`);
    if (location.protocol === 'https:' && !/^wss:|^ws:\/\/(localhost|127\.[\d.]+|\[::1\])[:/]/.test(l)) bad('An insecure WebSocket connection may not be initiated from a page loaded over HTTPS.', 'SecurityError');
    hide(this, '_w', { url: l, st: 0, id: sockId = after(sockId), proto: '', lost: 0 }); this.binaryType = 'blob'; sockets.set(sockId, this); N.wsOpen(sockId, l, p);
  }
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
    e.id = send({ method: 'GET', url: e.url, headers, body: null, credentials: e.cred ? 'include' : 'same-origin', redirect: 'follow', cache: 'no-store', mode: 'cors' }, done);
  }
}
['CONNECTING', 'OPEN', 'CLOSED'].forEach((k, i) => { for (const o of [EventSource, EventSource.prototype]) Object.defineProperty(o, k, { value: i, enumerable: true }); }); addHandlers(EventSource.prototype, ['open', 'message', 'error']);

// ---------------------------------------------------------------- window
const timers = new Map();
const mkTimer = rep => (f, ms, ...a) => { const id = N.timer(Math.max(0, ms | 0), rep); timers.set(id, { f: typeof f === 'function' ? f : new Function(String(f)), a, rep }); return id; };
const setTimeout = mkTimer(false), setInterval = mkTimer(true);
// A task without a time, such as a message: these never have to wait as timers do.
const soon = f => { timers.set(N.timer(-1, false), { f, a: [], rep: false }); };
const clearTimeout = id => { id = +id; if (timers.delete(id)) N.clearTimer(id); };
let rafs = [], rafId = 0, rafNow = [];
const requestAnimationFrame = f => { if (typeof f !== 'function') throw new TypeError("Failed to execute 'requestAnimationFrame' on 'Window': parameter 1 is not of type 'Function'."); rafs.push([++rafId, f]); N.needFrame(); return rafId; }, cancelAnimationFrame = id => { id = +id; rafs = rafs.filter(r => r[0] !== id); rafNow = rafNow.filter(r => r[0] !== id); };
const requestIdleCallback = (f, o) => setTimeout(() => { const t = performance.now(); f(brand('IdleDeadline', { didTimeout: false, timeRemaining: () => Math.max(0, 30 - (performance.now() - t)) })); }, 1);
class Window extends EventTarget { constructor() { super(); throw new TypeError('Illegal constructor'); } }
let again;
const goTo = (v, r) => { let u; try { u = new URL(String(v), document.baseURI).href; } catch { throw new DOMException(`'${v}' is not a valid URL.`, 'SyntaxError'); } if (/^javascript:/i.test(u)) runAddress(u); else N.navigate(u, r, 'GET', '', null, ''); };
const runAddress = u => soon(() => N.address(u));
const locDesc = {
  get href() { return N.href(); }, set href(v) { goTo(v, false); },
  assign(v) { this.href = v; }, replace(v) { goTo(v, true); }, reload() { N.reload(); }, toString() { return this.href; }, get ancestorOrigins() { const l = [...N.ancestors]; l.item = i => l[i] ?? null; l.contains = o => l.includes(o); return l; },
};
for (const k of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) Object.defineProperty(locDesc, k, { get() { return new URL(this.href)[k]; }, set(v) { const u = new URL(this.href), o = u.hash; u[k] = v; if (k !== 'hash') this.href = u.href; else if (u.hash !== o) this.href = u.hash ? u.href : u.href + '#'; }, enumerable: true });
Object.defineProperty(locDesc, 'origin', { get() { return this.href.startsWith('about:') ? N.origin() : new URL(this.href).origin; }, enumerable: true });
class Location {} class History {} class Navigator {} class Screen {} class Storage {}
const location = Object.create(Location.prototype, Object.getOwnPropertyDescriptors(locDesc));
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
    get: (t, p) => typeof p !== 'string' || p in t ? t[p] : stBack(N.stGet(k, stSafe(p))) ?? undefined,
    set(t, p, v) { if (typeof p === 'string') stPut(k, p, v); else t[p] = v; return true; }, has: (t, p) => p in t || typeof p === 'string' && N.stGet(k, stSafe(p)) !== null, deleteProperty(t, p) { if (typeof p === 'string') N.stDel(k, stSafe(p)); return delete t[p]; }, ownKeys: () => N.stKeys(k).map(stBack),
    getOwnPropertyDescriptor(t, p) { const v = typeof p === 'string' ? stBack(N.stGet(k, stSafe(p))) : null; return v === null ? Reflect.getOwnPropertyDescriptor(t, p) : { value: v, writable: true, enumerable: true, configurable: true }; },
    defineProperty(t, p, d) { if (typeof p !== 'string' || p in t || !('value' in d)) return Reflect.defineProperty(t, p, d); stPut(k, p, d.value); return true; },
  });
};
const stm = { getItem(p) { return stBack(N.stGet(this[SK], stSafe(p))); }, setItem(p, v) { stPut(this[SK], p, v); }, removeItem(p) { N.stDel(this[SK], stSafe(p)); }, clear() { N.stClear(this[SK]); }, key(i) { return stBack(N.stKeys(this[SK])[i] ?? null); } };
Object.defineProperty(Storage.prototype, 'length', { get() { return N.stKeys(this[SK]).length; }, enumerable: true, configurable: true });
const performance = Object.assign(new EventTarget(), { now: () => N.now(), timeOrigin: Date.now() - N.now(), mark(n, o) { return noted(new PerformanceMark(n, o)); }, measure(n, a, b) {
  const o = a && typeof a === 'object' ? a : { start: a, end: b }, at = x => { if (typeof x === 'number') return x; const m = marks.findLast(m => m.name === String(x) && m.entryType === 'mark'); if (m) return m.startTime; if (x in performance.timing) return performance.timing[x] - performance.timing.navigationStart; throw new DOMException(`Failed to execute 'measure' on 'Performance': The mark '${x}' does not exist.`, 'SyntaxError'); };
  const e = o.end != null ? at(o.end) : o.start != null && o.duration != null ? at(o.start) + o.duration : N.now(), s = o.start != null ? at(o.start) : o.duration != null ? e - o.duration : 0, m = Object.create(PerformanceMeasure.prototype); hide(m, '_e', { name: String(n), entryType: 'measure', startTime: s, duration: e - s, detail: structuredClone(o.detail ?? null) }); return noted(m);
}, clearMarks(n) { marks = marks.filter(m => m.entryType !== 'mark' || n !== undefined && m.name !== n); }, clearMeasures(n) { marks = marks.filter(m => m.entryType !== 'measure' || n !== undefined && m.name !== n); }, clearResourceTimings() { }, setResourceTimingBufferSize() { }, getEntries: () => marks.slice().sort(byStart), getEntriesByName: (n, t) => marks.filter(m => m.name === n && (t === undefined || m.entryType === t)).sort(byStart), getEntriesByType: t => t === 'mark' || t === 'measure' ? marks.filter(m => m.entryType === t).sort(byStart) : t === 'navigation' ? [{ entryType: 'navigation', name: location.href, startTime: 0, type: ['navigate', 'reload', 'back_forward'][N.opened()], duration: N.now(), domInteractive: 0, domContentLoadedEventEnd: 0, loadEventEnd: 0, responseStart: 0, requestStart: 0, toJSON() { return this; } }] : [], toJSON() { return {}; } });
let marks = [];
const noted = e => { marks.push(e); if (marks.length > 1000) marks.shift(); for (const o of POs) if (o._k.has(e.entryType)) o._add(e); return e; };
performance.timing = { navigationStart: performance.timeOrigin, fetchStart: performance.timeOrigin, domainLookupStart: 0, domainLookupEnd: 0, connectStart: 0, connectEnd: 0, requestStart: 0, responseStart: performance.timeOrigin, responseEnd: performance.timeOrigin, domLoading: performance.timeOrigin, domInteractive: 0, domContentLoadedEventStart: 0, domContentLoadedEventEnd: 0, domComplete: 0, loadEventStart: 0, loadEventEnd: 0 };
performance.navigation = { get type() { return N.opened(); }, redirectCount: 0 };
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
const navigator = Object.create(Navigator.prototype), langs = Object.freeze(N.langs());
def(Navigator.prototype, { userAgent: N.ua, appVersion: N.ua.replace('Mozilla/', ''), appName: 'Netscape', appCodeName: 'Mozilla', product: 'Gecko', productSub: '20030107', vendor: '', vendorSub: '', platform: N.system, language: langs[0], languages: langs, cookieEnabled: true, onLine: true, hardwareConcurrency: N.cores, deviceMemory: 4, maxTouchPoints: 0, doNotTrack: null, webdriver: N.headless, pdfViewerEnabled: false, plugins: [], mimeTypes: [], globalPrivacyControl: false, userActivation: { get isActive() { return N.touched(); }, get hasBeenActive() { return N.touched(); } }, mediaCapabilities,
  javaEnabled() { return false; }, sendBeacon(u, d) { try { fetch(u, { method: 'POST', body: d, keepalive: true, mode: d instanceof Blob && !/^(|text\/plain|multipart\/form-data|application\/x-www-form-urlencoded)(;|$)/.test(d.type) ? 'cors' : 'no-cors', credentials: 'include' }).catch(() => { }); return true; } catch { return false; } }, vibrate() { return false; }, getGamepads() { return []; }, registerProtocolHandler() { },
  clipboard: { writeText: async t => { if (!N.copy(String(t))) throw new DOMException('Write permission denied.', 'NotAllowedError'); }, readText: () => Promise.reject(new DOMException('Read permission denied.', 'NotAllowedError')), write: () => Promise.reject(new DOMException('Not supported', 'NotAllowedError')) }, permissions: { query: d => Promise.resolve(brand('PermissionStatus', Object.assign(new EventTarget(), { state: 'denied', name: d.name, onchange: null }), EventTarget)) }, storage: { estimate: () => idbUsage(), persist: () => Promise.resolve(true), persisted: () => Promise.resolve(true) }, locks: { request: takeLock, query: async () => { const l = k => [...locks].flatMap(([name, l]) => [...l[k]].map(r => ({ name, mode: r.mode, clientId: '' }))); return { held: l('on'), pending: l('q') }; } },
  mediaDevices: Object.assign(new EventTarget(), { enumerateDevices: () => Promise.resolve([]), getUserMedia: () => Promise.reject(new DOMException('Requested device not found', 'NotFoundError')) }), geolocation: { getCurrentPosition(ok, no) { if (no) setTimeout(() => no({ code: 1, message: 'User denied Geolocation' }), 0); }, watchPosition() { return 0; }, clearWatch() { } } });
const screen = Object.create(Screen.prototype);
def(Screen.prototype, { get width() { return N.view(2); }, get height() { return N.view(3); }, get availWidth() { return N.view(2); }, get availHeight() { return N.view(3); }, availLeft: 0, availTop: 0, colorDepth: 24, pixelDepth: 24, orientation: Object.assign(new EventTarget(), { type: 'landscape-primary', angle: 0, lock: () => Promise.reject(new DOMException('Not supported', 'NotSupportedError')), unlock() { } }) });
__CRYPTO__
__WASM__
__XPATH__
const mqls = new Set();
class MediaQueryList extends EventTarget { constructor(q) { super(); hide(this, '_q', q); hide(this, '_m', N.media(q)); mqls.add(new WeakRef(this)); } get media() { return this._q; } get matches() { return N.media(this._q); } addListener(f) { this.addEventListener('change', f); } removeListener(f) { this.removeEventListener('change', f); } addEventListener(...a) { hide(this, '_keep', true); strong.add(this); super.addEventListener(...a); } }
const strong = new Set();
addHandlers(MediaQueryList.prototype, ['change']);
function stubWindow(el) {
  // An empty frame has no page. Scripts that poke at it get an inert document.
  const d = impl.createHTMLDocument(''), go = u => N.frameGo(el[I], abs(u)), own = () => N.connected(el[I]) && N.frame(el[I]), loc = { get href() { return 'about:blank'; }, set href(u) { go(u); }, replace: go, assign: go, toString: () => 'about:blank' };
  // It may have got a page since script asked for this.
  const w = Object.assign(new EventTarget(), { document: d, navigator, parent: G, top: G, console: G.console, setTimeout, clearTimeout, setInterval, clearInterval: clearTimeout, eval: G.eval, Array, Object, JSON, Date, Math, Function, String, Promise, fetch, name: el.getAttribute('name') || '', closed: false, status: '', length: 0, frameElement: el, postMessage(...a) { const id = own(); if (id) windowOf(id).postMessage(...a); } }); Object.defineProperty(w, 'location', { get: () => loc, set: go });
  // Globals a fresh about:blank frame exposes before any page of its own loads.
  for (const k of Object.getOwnPropertyNames(G)) if (!(k in w)) try { Object.defineProperty(w, k, { value: G[k], writable: true, configurable: true }); } catch { }
  Object.defineProperty(w, Symbol.toStringTag, { value: 'Window', configurable: true });
  w.window = w.self = w.frames = w; blankDoc(d, w); return w;
}
function blankDoc(d, w) {
  const own = (k, v) => Object.defineProperty(d, k, { value: v, configurable: true, writable: true });
  own('write', () => { }); own('writeln', () => { }); own('close', () => { }); own('open', () => d); own('readyState', 'complete'); own('cookie', ''); own('defaultView', w); own('location', w.location);
}
// Same-origin bridge to documents of other windows in this process. Native code checks both
// windows' origins on every call, so what is on this side is only the shape of objects and calls.
// A page may replace the methods of maps with those of a frame, which are looked up in these maps.
const brMap = C => { const m = new C(); for (const k of ['get', 'set', 'has', 'delete', 'add', 'keys']) if (C.prototype[k]) hide(m, k, C.prototype[k]); return m; };
const brRefs = brMap(WeakMap), brWinFns = brMap(Map), brShown = brMap(WeakSet), brDeref = WeakRef.prototype.deref;
const brObjs = brMap(Map), brIds = brMap(WeakMap), brCbs = brMap(Map), brCbIds = brMap(WeakMap), brWraps = brMap(Map), brStates = brMap(Map);
// What the language itself brings along is the same in every window, and has to work on the original objects:
// scripts fetch `push` and the like from an empty frame, to have some that no one has changed. So those run here.
// Across go only their names, like `Array.prototype.push`; nothing is looked up before somebody asks for one.
const brRoots = 'Array ArrayBuffer BigInt BigInt64Array BigUint64Array Boolean DataView Date Error EvalError FinalizationRegistry Float32Array Float64Array Function Int16Array Int32Array Int8Array JSON Map Math Number Object Promise Proxy RangeError ReferenceError Reflect RegExp Set String Symbol SyntaxError TypeError URIError Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakRef WeakSet'.split(' ');
const { apply: brApply, construct: brConstruct, getOwnPropertyDescriptor: brDesc } = Reflect, brText = Function.prototype.toString, brTyped = Object.getPrototypeOf(Int8Array);
// Pages put functions of their own in the place of others, and those ask a frame for the original. They must not run
// while that is on its way, or it never ends: the bridge itself uses only what was there from the start.
const { keys: brKeys, hasOwn: brOwns, defineProperty: brDefine, getPrototypeOf: brProto, getOwnPropertyNames: brNamesOf } = Object, { get: brGet, set: brSet, ownKeys: brAllKeys } = Reflect, brIsArray = Array.isArray;
const brOf = f => (o, ...a) => brApply(f, o, a), brCut = brOf(String.prototype.split), brIncludes = brOf(Array.prototype.includes), brExec = brOf(RegExp.prototype.exec), brIs = (re, x) => brExec(re, x) !== null, brLive = r => r && brApply(brDeref, r, []);
const brEach = (l, f) => { const out = []; for (let i = 0; i < l.length; i++) if (i in l) out[i] = f(l[i]); out.length = l.length; return out; };
const brSyms = brMap(Map); for (const k of Object.getOwnPropertyNames(Symbol)) if (typeof Symbol[k] === 'symbol') brSyms.set(Symbol[k], k);
// These only pass on to a function what they are given, which may well be one of the frame.
const brPass = ['Function.prototype.call', 'Function.prototype.apply', 'Function.prototype.bind', 'Reflect.apply', 'Reflect.construct', 'Proxy', 'Proxy.revocable'];
const brOwnValue = (o, k) => { const d = o !== null && (typeof o === 'object' || typeof o === 'function') ? brDesc(o, k) : undefined; return d && d.value; };
const brFirst = Object.assign(Object.create(null), Object.fromEntries(brRoots.map(r => [r, G[r]]))), brEvery = [...brRoots, 'TypedArray'], brRoot = r => r === 'TypedArray' ? brTyped : r in brFirst ? brFirst[r] : brOwnValue(G, r);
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
    if (brObjs.size > 20000) { let n = 10000; for (const k of brObjs.keys()) { if (n-- <= 0) break; const o = brObjs.get(k); if (o !== undefined) brIds.delete(o); brObjs.delete(k); } }
  }
  return id;
}
const isCtor = f => { try { brConstruct(brFirst.String, [], f); return true; } catch { return false; } };
const isBigTA = v => typeof v.BYTES_PER_ELEMENT === 'number' && (typeof BigInt64Array !== 'undefined' && v instanceof BigInt64Array || typeof BigUint64Array !== 'undefined' && v instanceof BigUint64Array);
// Records and namespaces are told apart so Math/JSON/Reflect keep their methods through the bridge: a record has nothing hidden.
const plainRecord = v => {
  const p = brProto(v);
  if (p !== Object.prototype && p !== null) return false;
  return brKeys(v).length === brAllKeys(v).length;
};
// A value sent to another window. Objects carry the window that owns them, so a receiver knows
// whether to look in its own table or wrap a proxy to the other window. When `res` is true the
// value is an answer going back: functions become native function handles and data is copied.
// Else `res` is the number of the window that the value goes to: only that one may call the functions in it.
const brSeen = (l, v) => { for (; l; l = l.up) if (l.v === v) return true; return false; };
// What the bridge itself writes into what it sends, and reads on the other side.
const brWords = { __proto__: null }; for (const k of ['__win', '__winRef', '__sym', '__dt', '__re', '__ta', '__map', '__set', '__err', '__fn', '__cb', '__o']) brWords[k] = true;
// The arrays of numbers that are copied across: no other class is made of what the other side names.
const brArrays = { __proto__: null }; for (const k of ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'Float16Array', 'Float32Array', 'Float64Array']) if (typeof G[k] === 'function') brArrays[k] = G[k];
function brPack(v, res, seen, depth = 0) {
  if (v === null || v === undefined || typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean' || typeof v === 'bigint') return v;
  if (typeof v === 'symbol') { const k = brSyms.get(v); return k ? { __sym: k } : Symbol.keyFor(v) !== undefined ? { __sym: Symbol.keyFor(v), reg: 1 } : String(v); }
  const tag = brRefs.get(v);
  if (tag) return tag.id === undefined ? { __winRef: tag.win } : { __o: tag.id, __w: tag.win, __i: tag.inst };
  if (typeof v === 'function') {
    if (res === true) {
      // Include the constructor's own keys, without evaluating getters or walking cycles
      // such as Function.prototype.constructor. The receiver reads each value on demand.
      const ctor = isCtor(v), keys = ctor || v === Function.prototype ? brNamesOf(v) : [];
      if (keys.length > 128) keys.length = 128;
      return { __fn: brStore(v), __w: N.win, __i: brInst, name: String(v.name || ''), len: typeof v.length === 'number' ? v.length : 0, ctor, keys, home: brHome(v) };
    }
    let id = brCbIds.get(v);
    if (id === undefined) {
      id = brCbNext++; brCbIds.set(v, id); brCbs.set(id, { f: v, to: { __proto__: null } });
      if (brCbs.size > 8000) { let n = 4000; for (const k of brCbs.keys()) { if (n-- <= 0) break; brCbs.delete(k); } }
    }
    // Who has been given it: a number alone is easy to guess.
    const c = brCbs.get(id); if (c) c.to[res] = true;
    return { __cb: id, __w: N.win, __i: brInst };
  }
  if (v === G) return { __win: N.win };
  if (v === document) return { __o: 0, __w: N.win, __i: brInst };
  if (v instanceof Date) return { __dt: +v };
  if (v instanceof RegExp) return { __re: [v.source, v.flags] };
  if (typeof v.BYTES_PER_ELEMENT === 'number' && !isBigTA(v) && !(v instanceof DataView)) return v.length <= 262144 ? { __ta: v.constructor.name, d: Array.from(v) } : { __o: brStore(v), __w: N.win, __i: brInst };
  if (brSeen(seen, v) || depth > 10) return { __o: brStore(v), __w: N.win, __i: brInst, a: brIsArray(v) ? 1 : 0 };
  const s2 = { v, up: seen };
  if (brIsArray(v)) return brEach(v, x => brPack(x, res, s2, depth + 1));
  if (v instanceof Map && v.size <= 4096) return { __map: [...v].map(([k, x]) => [brPack(k, res, s2, depth + 1), brPack(x, res, s2, depth + 1)]) };
  if (v instanceof Set && v.size <= 4096) return { __set: [...v].map(x => brPack(x, res, s2, depth + 1)) };
  if (v instanceof Error) return { __err: [String(v.name || 'Error'), String(v.message || '')] };
  // A record that calls something as the bridge does is not copied, or the other side would take it for what it is not.
  if (plainRecord(v)) { const o = {}, l = brKeys(v); let own = false; for (let i = 0; i < l.length; i++) if (brWords[l[i]] === true) own = true; if (!own) try { for (let i = 0; i < l.length; i++) o[l[i]] = brPack(v[l[i]], res, s2, depth + 1); return o; } catch { return {}; } }
  return { __o: brStore(v), __w: N.win, __i: brInst, f: 0, a: 0 };
}
// The other half of brPack, in whichever window received the value.
function brUnpack(v) {
  if (v === null || v === undefined || typeof v !== 'object') return v;
  if (brIsArray(v)) return brEach(v, brUnpack);
  if (v.__win !== undefined) return v.__win === N.win ? G : windowOf(v.__win);
  if (v.__winRef !== undefined) return v.__winRef === N.win ? G : windowOf(v.__winRef);
  if (v.__sym !== undefined) return v.reg ? Symbol.for(v.__sym) : Symbol[v.__sym];
  if (v.__dt !== undefined) return new Date(v.__dt);
  if (v.__re !== undefined) return new RegExp(v.__re[0], v.__re[1]);
  if (v.__ta !== undefined) return new (typeof v.__ta === 'string' && brArrays[v.__ta] || brArrays.Uint8Array)(v.d || []);
  if (v.__map !== undefined) return new Map((v.__map || []).map(e => [brUnpack(e[0]), brUnpack(e[1])]));
  if (v.__set !== undefined) return new Set((v.__set || []).map(brUnpack));
  if (v.__err !== undefined) { const C = G[v.__err[0]]; const e = new (typeof C === 'function' && C.prototype instanceof Error ? C : Error)(v.__err[1]); if (e.name !== v.__err[0]) try { e.name = v.__err[0]; } catch { } return e; }
  if (v.__fn !== undefined) {
    const key = brFnKey(v.__w, v.__i, v.__fn);
    let f = brLive(brWinFns.get(key));
    if (!f) {
      f = N.frameFn(v.__w, v.__fn, v.name || '', v.len || 0, !!v.ctor, v.__i || '');
      const st = { win: v.__w, owner: windowOf(v.__w), inst: v.__i, id: v.__fn, ...brKind(v.home), near: v.near ? brHere(v.near) : null };
      brRefs.set(f, st);
      if (st.here && v.ctor) brDefine(f, Symbol.hasInstance, { value: function (x) { return brApply(brHas, this === f ? st.here : this, [x]); } });
      for (let i = 0, l = v.keys || []; i < l.length; i++) if (!brOwns(f, l[i]) && l[i] !== 'arguments' && l[i] !== 'caller') brShow(f, l[i]);
      brWinFns.set(key, new WeakRef(f));
      if (brWinFns.size > 8000) brWinFns.delete(brWinFns.keys().next().value);
    }
    return f;
  }
  if (v.__cb !== undefined) {
    // The document that it is of goes along: the next one in that window counts its functions from one again.
    const key = v.__w + ':' + v.__i + ':' + v.__cb;
    let f = brWraps.get(key);
    if (!f) {
      const owner = v.__w, cid = v.__cb, inst = v.__i;
      f = function (...a) {
        const r = N.frameBridge(owner, { op: 'cb', i: inst, cb: cid, self: brPack(this, owner), args: brEach(a, x => brPack(x, owner)) });
        return r && r.ok ? brUnpack(r.v) : undefined;
      };
      brWraps.set(key, f);
      if (brWraps.size > 8000) brWraps.delete(brWraps.keys().next().value);
    }
    return f;
  }
  if (v.__o !== undefined) {
    if (v.__w === N.win) return v.__i !== brInst ? undefined : v.__o === 0 ? document : brObjs.get(v.__o);
    const st = brState(v.__w, v.__i);
    if (v.__o === 0) return st.doc;
    let p = st.objs[v.__o];
    if (!p) { p = brMakeProxy(st, { o: v.__o }, !!v.a, !!v.f); st.objs[v.__o] = p; }
    return p;
  }
  const o = {}, l = brKeys(v); for (let i = 0; i < l.length; i++) o[l[i]] = brUnpack(v[l[i]]); return o;
}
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
function brVal(r) {
  if (!r || r.ok !== true) { if (r && r.name) throw brError(r.name, r.message, r.calls); return undefined; }
  return brUnpack(r.v);
}
const brGetProp = (st, spec, k) => brVal(N.frameBridge(st.win, { op: 'get', i: st.inst, t: spec, k }));
function brSetProp(st, spec, k, v) {
  const r = N.frameBridge(st.win, { op: 'set', i: st.inst, t: spec, k, v: brPack(v, st.win) });
  if (r && r.name) throw brError(r.name, r.message);
  return true;
}
function brMakeProxy(st, spec, isArr, isFn) {
  const base = isFn ? function () { } : isArr ? [] : {};
  const p = new Proxy(base, {
    get(target, k) {
      if (typeof k === 'symbol') {
        if (k === Symbol.toStringTag) return brVal(N.frameBridge(st.win, { op: 'tag', i: st.inst, t: spec }));
        if (k === Symbol.iterator) return function* () { const n = brGetProp(st, spec, 'length') || 0; for (let i = 0; i < n; i++) yield brGetProp(st, spec, String(i)); };
        return undefined;
      }
      if (spec === 'doc' && k === 'defaultView') return windowOf(st.win);
      return brGetProp(st, spec, k);
    },
    set(target, k, v) { return brSetProp(st, spec, k, v); },
    apply(target, thisArg, args) {
      if (!isFn) throw new TypeError('not a function');
      return brVal(N.frameBridge(st.win, { op: 'callFn', i: st.inst, fn: { __o: spec.o, __w: st.win, __i: st.inst }, self: brPack(thisArg, st.win), args: brEach(args, a => brPack(a, st.win)) }));
    },
  });
  brRefs.set(p, { id: spec === 'doc' ? 0 : spec.o, win: st.win, inst: st.inst });
  return p;
}
function brState(win, inst) {
  let st = brLive(brStates.get(win));
  if (!st || (inst !== undefined && st.inst !== inst)) {
    st = { win, owner: windowOf(win), inst, doc: null, objs: { __proto__: null } };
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
    const first = st.method ? thisVal : argsArr[0], of = first && brRefs.get(first);
    // What such a function had from the start is described over there.
    const as = st.describes && of && of.here && (argsArr.length < 2 ? !of.changed : brShown.has(brDesc(first, argsArr[1])?.get));
    if (st.pass || !(of && !of.here) && !as) {
      // It has to stay the same one from now on, as long as its window is known.
      if (st.changes && of && of.here && !of.changed) { of.changed = true; const w = brRefs.get(of.owner); if (w) w.own = { f: first, next: w.own }; }
      // `this` is what `new` was used on: that function itself, or a class that extends it.
      const own = st.method ? null : brRefs.get(thisVal)?.here;
      return isNew ? brConstruct(here, argsArr, own || thisVal) : brApply(here, own || thisVal, argsArr);
    }
    // Else in the window that the object is from, which has this function as well.
    if (!isNew) to = of;
  } else if (st && st.near && !isNew && (typeof thisVal === 'object' && thisVal !== null || typeof thisVal === 'function') && !brRefs.has(thisVal)) return brApply(st.near, thisVal, argsArr);
  const r = brVal(N.frameBridge(to.win, { op: 'winFn', i: to.inst || undefined, fn: { o: id }, home: to.win === win ? undefined : st.home, isNew: !!isNew, self: brPack(thisVal, to.win), args: brEach(argsArr, x => brPack(x, to.win)) }));
  // What a function has got over there can be seen here as well.
  const f = argsArr[0], k = argsArr[1];
  if (st && typeof f === 'function' && brFar(f) && brIncludes(['Object.defineProperty', 'Reflect.defineProperty', 'Reflect.set', 'Object.defineProperties', 'Object.assign'], st.home))
    brEach(typeof k === 'object' && k ? brKeys(k) : [k], n => { if (typeof n === 'string' && n !== 'prototype') brShow(f, n); });
  if (st && typeof f === 'function' && brFar(f) && brIs(/^(Object|Reflect)\.setPrototypeOf$/, st.home)) Object.setPrototypeOf(f, k);
  return r;
}
// What a script on the other side runs. Everything here touches this window's own objects.
const brTarget = t => t === 'doc' ? document : t === 'win' ? G : t ? brObjs.get(t.o) : undefined;
// `from` is the number of the window that asks, as the native side knows it.
function bridgeEntry(req, from) {
  try {
    if (!req || typeof req !== 'object') return { ok: false };
    if (req.op === 'info') return { ok: true, v: { i: brInst, url: document.URL, base: document.baseURI, origin: N.origin(), ready: document.readyState } };
    if (req.op === 'winFn') {
      if (req.i !== undefined && req.i !== brInst) return { ok: false };
      const f = req.home ? brHere(req.home) : brObjs.get(req.fn && req.fn.o);
      if (typeof f !== 'function') return { ok: false, name: 'TypeError', message: 'not a function' };
      const a = brEach(req.args || [], brUnpack), self = brUnpack(req.self);
      const out = req.isNew ? brConstruct(f, a) : brApply(f, self, a);
      return { ok: true, v: brNamed(brPack(out, true), f, self, a) };
    }
    if (req.t !== 'win' && req.t !== 'doc' && req.i !== undefined && req.i !== brInst) return { ok: false };
    if (req.op === 'cb') {
      // Only the window that this document has given the function to may run it.
      const c = req.i === brInst ? brCbs.get(req.cb) : undefined, f = c && c.to[from] === true ? c.f : undefined;
      return { ok: true, v: f ? brPack(brApply(f, req.self !== undefined ? brUnpack(req.self) : undefined, brEach(req.args || [], brUnpack)), true) : undefined };
    }
    const obj = brTarget(req.t);
    if (obj === undefined || obj === null) return { ok: false };
    if (req.op === 'get') {
      const v = brGet(obj, req.k);
      // Even an empty prototype has identity and a link back to its constructor.
      if (req.k === 'prototype' && typeof obj === 'function' && v && typeof v === 'object') return { ok: true, v: { __o: brStore(v), __w: N.win, __i: brInst, a: brIsArray(v) } };
      const p = brPack(v, true);
      if (p && p.__fn !== undefined && !p.home) p.near = brNear(obj, req.k);
      return { ok: true, v: p };
    }
    if (req.op === 'set') { brSet(obj, req.k, brUnpack(req.v)); return { ok: true, v: true }; }
    if (req.op === 'has') return { ok: true, v: req.k in obj };
    if (req.op === 'tag') { const t = obj[Symbol.toStringTag], own = brApply(Object.prototype.toString, obj, []).slice(8, -1); return { ok: true, v: typeof t === 'string' ? t : own === 'Object' || own === 'Array' ? undefined : own }; }
    if (req.op === 'call') return { ok: true, v: brPack(brApply(brGet(obj, req.k), obj, brEach(req.args || [], brUnpack)), true) };
    if (req.op === 'callFn') return { ok: true, v: brPack(brApply(brUnpack(req.fn), req.self !== undefined ? brUnpack(req.self) : undefined, brEach(req.args || [], brUnpack)), true) };
    return { ok: false };
  } catch (e) {
    // Up to where it came in, and without the call that was made for the other window.
    const l = e instanceof Error ? brLines(e) : [], n = l.findIndex(x => x.includes('(graviton:dom:')), calls = l.slice(0, n < 0 ? 20 : n);
    if (/ at (apply|construct) \(native\)$/.test(calls[calls.length - 1])) calls.pop();
    return { ok: false, name: e && e.name ? String(e.name) : 'Error', message: String(e && e.message !== undefined ? e.message : e), calls };
  }
}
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
// Returns the state of a reachable related window's document, `false` when known foreign/opaque,
// `null` on a transient bridge failure. Never throws and never hands out a foreign document.
function winDocState(win) {
  if (!win) return false;
  const kid = N.kidWin(win);
  if (!kid && N.above.indexOf(win) < 0) return false;
  try {
    if (kid) { const n = N.frameNode(win); if (n && !mayOpenDoc(wrap(n))) return false; }
    const r = N.frameBridge(win, { op: 'info' });
    if (r && r.ok && r.v) return brState(win, r.v.i);
    return r && r.denied ? false : null;
  } catch { return null; }
}
// Windows of frames and of pages around this one, which run elsewhere. Each has a number, and one
// object that stands for it here. Cross-origin ones follow cross-origin Window rules; same-origin
// child frames also give their document and window properties through the bridge.
const winds = brMap(Map), denied = () => new DOMException(`Blocked a frame with origin "${N.origin()}" from accessing a cross-origin frame.`, 'SecurityError');
// Documents and functions retain their window. The identity caches themselves must not
// keep an unused frame's thread alive, or discard a new proxy in an old finalizer.
const nearWins = brMap(Map), frRetire = new FinalizationRegistry(id => {
  if (brLive(nearWins.get(id))) return;
  nearWins.delete(id); brStates.delete(id); N.holdFrame(id, false);
});
const XWIN = ['window', 'self', 'location', 'close', 'closed', 'focus', 'blur', 'frames', 'length', 'top', 'opener', 'parent', 'postMessage'];
const abs = u => new URL(String(u), document.baseURI).href;
const mailTo = (o, x) => {
  const own = typeof o === 'object' && o !== null, t = own ? o.targetOrigin === undefined ? '/' : String(o.targetOrigin) : o === undefined ? '/' : String(o);
  if (t === '*') return [t, own ? o : x]; if (t === '/') return [N.origin(), own ? o : x];
  let u; try { u = new URL(t).origin; } catch { throw new DOMException(`Failed to execute 'postMessage' on 'Window': Invalid target origin '${t}' in a call to 'postMessage'.`, 'SyntaxError'); } return [u, own ? o : x];
};
function windowOf(id) {
  if (id === N.win) return G; if (winds.has(id)) return winds.get(id); if (N.winAt(id) !== null) { const w = farWindow(id); winds.set(id, w); return w; }
  const cached = brLive(nearWins.get(id)); if (cached) return cached;
  const go = u => N.winGo(id, abs(u)), away = f => new Proxy({}, { get: (t, k) => typeof k === 'symbol' || k === 'then' ? undefined : f(k), getPrototypeOf: () => null, getOwnPropertyDescriptor: () => undefined, ownKeys() { throw denied(); }, defineProperty() { throw denied(); }, deleteProperty() { throw denied(); }, setPrototypeOf: () => false, has: (t, k) => { if (typeof k === 'symbol' || k === 'then') return false; throw denied(); }, set(t, k, v) { if (k !== 'href' && k !== 'location') throw denied(); go(v); return true; } });
  const loc = away(k => { if (k === 'replace' || k === 'assign') return go; throw denied(); }), i = N.above.indexOf(id);
  const own = { postMessage(d, o, x) { if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present."); const [t, l] = mailTo(o, x), [p, done] = packed(d, l); N.mail(id, t, p); done(); }, close() { }, focus() { for (const f of document.getElementsByTagName('iframe')) if (f.contentWindow === w) f.focus(); }, blur() { }, opener: null, get length() { if (!N.kidWin(id)) return 0; const st = winDocState(id); return st && st.doc ? brGetProp(st, 'win', 'length') || 0 : 0; } };
  const kidGet = (k) => {
    const r = N.frameBridge(id, { op: 'get', t: 'win', k });
    if (r && r.ok) return { v: brUnpack(r.v) };
    if (r && r.name) throw brError(r.name, r.message);
    return null;
  };
  const wSet = (t, k, v) => {
    if (k === 'href' || k === 'location') { go(v); return true; }
    // Same-origin windows take property writes; cross-origin WindowProxy ignores expando writes.
    if (N.kidWin(id) && typeof k === 'string') {
      try { const r = N.frameBridge(id, { op: 'set', t: 'win', k, v: brPack(v, id) }); if (r && r.ok) return true; } catch { return true; }
    }
    return true;
  };
  const w = new Proxy({}, {
    get(t, k) {
      if (typeof k === 'symbol' || k === 'then') return k === Symbol.toStringTag ? 'Window' : undefined;
      if (brOwns(own, k)) return own[k]; if (k === 'window' || k === 'self' || k === 'frames') return w; if (k === 'closed') return !N.winAlive(id);
      if (k === 'frameElement') { const n = N.frameNode(id); if (n && !mayOpenDoc(wrap(n))) throw denied(); return n ? wrap(n) : null; }
      if (k === 'document') { const st = winDocState(id); if (st) return st.doc; if (st === false) throw denied(); return null; }
      if (k === 'location') { if (N.kidWin(id) || N.above.indexOf(id) >= 0) { const l = kidGet('location'); if (l && l.v !== undefined) return l.v; } return loc; }
      if (k === 'top') return N.above.length ? windowOf(N.above[N.above.length - 1]) : G; if (k === 'parent') return i < 0 ? G : windowOf(N.above[Math.min(i + 1, N.above.length - 1)]);
      if ((N.kidWin(id) || N.above.indexOf(id) >= 0) && typeof k === 'string') { const l = kidGet(k); if (l) return l.v; }
      if (/^\d+$/.test(k)) return undefined;
      throw denied();
    },
    set(t, k, v) { return wSet(t, k, v); },
    defineProperty(t, k, d) { if (d && 'value' in d && typeof k === 'string') wSet(t, k, d.value); return true; },
    has(t, k) {
      if (typeof k !== 'string') return false;
      if (!N.kidWin(id)) return XWIN.includes(k) || /^\d+$/.test(k);
      try { const r = N.frameBridge(id, { op: 'has', t: 'win', k }); if (r && r.ok) return !!r.v; } catch { }
      return XWIN.includes(k);
    },
    ownKeys() { return XWIN.slice(); },
    getOwnPropertyDescriptor(t, k) { if (XWIN.includes(k)) return { configurable: true, enumerable: false, writable: true, value: undefined }; return undefined; },
  });
  if (winds.size > 40) for (const k of [...winds.keys()]) if (!N.winAlive(k)) winds.delete(k);
  N.holdFrame(id, true); frRetire.register(w, id);
  brRefs.set(w, { win: id });
  nearWins.set(id, new WeakRef(w)); return w;
}
__WINDOWS__
const frameNamed = k => { for (const f of document.getElementsByTagName('iframe')) if (f.getAttribute('name') === k) return f; };
const frameAt = i => { const l = document.getElementsByTagName('iframe')[i]; return l ? l.contentWindow : undefined; };
const inspect = (v, d = 0) => { if (typeof v === 'string') return d ? JSON.stringify(v) : v; if (typeof v === 'function') return `[Function ${v.name}]`; if (typeof v !== 'object' || v === null) return typeof v === 'bigint' ? v + 'n' : String(v); if (v instanceof Error) return `${v.name}: ${v.message}\n${v.stack || ''}`; if (v[I] !== undefined) { const t = N.type(v[I]); return t === 1 ? `<${N.tag(v[I])}>` : `[${v.nodeName}]`; } if (d > 2) return Array.isArray(v) ? '[…]' : '{…}'; try { if (Array.isArray(v)) return '[' + v.slice(0, 50).map(x => inspect(x, d + 1)).join(', ') + (v.length > 50 ? ', …' : '') + ']'; const k = Object.keys(v).slice(0, 30); return '{' + k.map(x => x + ': ' + inspect(v[x], d + 1)).join(', ') + '}'; } catch { return '[object]'; } };
const console = {}; const cnt = {}, tms = {};
for (const l of ['log', 'info', 'warn', 'error', 'debug', 'trace', 'dir', 'dirxml', 'group', 'groupCollapsed', 'table']) hide(console, l, (...a) => { if (typeof a[0] === 'string' && a[0].includes('%')) { let i = 1; const f = a[0].replace(/%[sdifoOc%]/g, m => m === '%%' ? '%' : i < a.length ? (m === '%c' ? (i++, '') : inspect(a[i++])) : m); a = [f, ...a.slice(i)]; } N.log(l, a.map(x => inspect(x)).join(' ')); });
Object.assign(console, { groupEnd() { }, clear() { }, assert(c, ...a) { if (!c) console.error('Assertion failed:', ...a); }, count(k = 'default') { console.log(`${k}: ${cnt[k] = (cnt[k] || 0) + 1}`); }, countReset(k = 'default') { cnt[k] = 0; }, time(k = 'default') { tms[k] = N.now(); }, timeEnd(k = 'default') { console.log(`${k}: ${(N.now() - (tms[k] || 0)).toFixed(2)} ms`); }, timeLog(k = 'default') { console.log(`${k}: ${(N.now() - (tms[k] || 0)).toFixed(2)} ms`); }, timeStamp() { }, profile() { }, profileEnd() { } });

// Properties that instances have themselves; scripts look for them on the prototype to find out
// whether they are supported.
for (const [C, l] of [[Request, 'method url headers destination referrer referrerPolicy mode credentials cache redirect integrity keepalive signal'], [Response, 'type url redirected status statusText headers'], [XMLHttpRequest, 'readyState timeout withCredentials upload responseURL status statusText responseType'], [File, 'name lastModified'], [FileReader, 'readyState result error'],
  [MutationRecord, 'type target addedNodes removedNodes previousSibling nextSibling attributeName attributeNamespace oldValue'], [ResizeObserverEntry, 'target contentRect contentBoxSize borderBoxSize devicePixelContentBoxSize'], [IntersectionObserver, 'root rootMargin thresholds'], [IntersectionObserverEntry, 'time rootBounds boundingClientRect intersectionRect isIntersecting target intersectionRatio'],
  [Range, 'startContainer startOffset endContainer endOffset'], [NodeList, 'length'], [HTMLCollection, 'length'], [NamedNodeMap, 'length'], [TransformStream, 'readable writable'], [TextDecoder, 'fatal ignoreBOM'], [Animation_, 'id effect ready finished onfinish oncancel']])
  for (const k of l.split(' ')) if (!(k in C.prototype)) hide(C.prototype, k, undefined);
for (const k in stm) hide(Storage.prototype, k, stm[k]);

for (const [n, o, base] of [['Performance', performance, EventTarget], ['PerformanceTiming', performance.timing], ['PerformanceNavigation', performance.navigation], ['ScreenOrientation', screen.orientation, EventTarget], ['Clipboard', navigator.clipboard, EventTarget], ['Permissions', navigator.permissions], ['StorageManager', navigator.storage], ['LockManager', navigator.locks], ['MediaDevices', navigator.mediaDevices, EventTarget], ['Geolocation', navigator.geolocation], ['UserActivation', navigator.userActivation], ['DOMImplementation', impl]]) brand(n, o, base);
for (const [n, b] of [['ElementInternals'], ['IdleDeadline'], ['PermissionStatus', EventTarget], ['SVGLength'], ['SVGAnimatedLength'], ['SVGAnimatedString'], ['Plugin'], ['MimeType'], ['BarProp'], ['VisualViewport', EventTarget]]) if (!named[n]) iface(n, b);
for (const [k, n] of [['plugins', 'PluginArray'], ['mimeTypes', 'MimeTypeArray']]) { const C = listType(n); def(C.prototype, { namedItem() { return null; }, refresh() { } }); def(Navigator.prototype, { [k]: listOf(C, []) }); }
Object.setPrototypeOf(Window.prototype, EventTarget.prototype);
Object.setPrototypeOf(G, Window.prototype);
def(G, evs);
// Memory cannot be shared with workers here, which scripts find out by looking for this.
delete G.SharedArrayBuffer;
const plainText = m => String(m).replace(/\r\n?/g, '\n');
hide(G, 'WebAssembly', WebAssembly);
const own = { XPathEvaluator, XPathExpression, XPathResult, EventTarget, SVGTextContentElement, Node, Element, HTMLElement, HTMLUnknownElement, CharacterData, Text, CDATASection, ProcessingInstruction, Comment, DocumentType, DocumentFragment, ShadowRoot, Document, HTMLDocument, XMLDocument, Attr, NamedNodeMap, NodeList, HTMLCollection, HTMLAllCollection, DOMTokenList, CSSStyleDeclaration, CSSStyleSheet, StyleSheet: CSSStyleSheet, MediaList, CSSRule, CSSStyleRule, CSSGroupingRule, CSSConditionRule, CSSMediaRule, CSSSupportsRule, CSSContainerRule, CSSLayerBlockRule, CSSLayerStatementRule, CSSKeyframeRule, CSSKeyframesRule, CSSFontFaceRule, CSSImportRule, CSSPropertyRule, CSS, HTMLOptionsCollection, HTMLFormControlsCollection, RadioNodeList, MathMLElement, FormDataEvent, SVGRect: DOMRect, SVGPoint: DOMPoint, SVGMatrix: DOMMatrix, DOMRect, DOMRectReadOnly, DOMPoint, DOMPointReadOnly: DOMPoint, DOMMatrix, DOMMatrixReadOnly: DOMMatrix, WebKitCSSMatrix: DOMMatrix, SVGElement, SVGGraphicsElement, SVGGeometryElement, SVGSVGElement, SVGPathElement, SVGUseElement,
  Cache, CacheStorage, caches, MutationObserver, WebKitMutationObserver: MutationObserver, MutationRecord, ResizeObserver, ResizeObserverEntry, IntersectionObserver, IntersectionObserverEntry, PerformanceObserver, PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceEventTiming, PerformancePaintTiming, PerformanceResourceTiming, PerformanceNavigationTiming, PerformanceLongTaskTiming, ReportingObserver, AbstractRange, Highlight, HighlightRegistry, StaticRange, Range, Selection, TreeWalker, NodeIterator, NodeFilter, DOMParser, XMLSerializer, DOMException, AbortController, AbortSignal, TextEncoder, TextDecoder, TextDecoderStream, btoa, atob, URL, webkitURL: URL, URLSearchParams, Blob, File, FileReader, FormData, Headers, Request, Response, fetch, XMLHttpRequest, XMLHttpRequestUpload, XMLHttpRequestEventTarget, ReadableStream, ReadableStreamDefaultReader, ReadableStreamBYOBReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter, WritableStreamDefaultController, TransformStream, TransformStreamDefaultController, TextEncoderStream, CompressionStream, DecompressionStream, CountQueuingStrategy, ByteLengthQueuingStrategy, structuredClone, MessagePort, MessageChannel, BroadcastChannel, WebSocket, EventSource, Worker,
  setTimeout, setInterval, clearTimeout, clearInterval: clearTimeout, requestAnimationFrame, cancelAnimationFrame, requestIdleCallback, cancelIdleCallback: clearTimeout, setImmediate: undefined, Window, Location, History, Navigator, Screen, Storage, Crypto, SubtleCrypto, CustomElementRegistry, MediaQueryList, FontFace, FontFaceSet, Animation: Animation_, console, navigator, clientInformation: navigator, history, screen, performance, crypto, customElements: new CustomElementRegistry(), localStorage: store(true), sessionStorage: store(false), getComputedStyle,
  window: G, self: G, frames: G, parent: N.above.length ? windowOf(N.above[0]) : G, top: N.above.length ? windowOf(N.above[N.above.length - 1]) : G, frameElement: null, closed: false, name: N.frameName, status: '', isSecureContext: true, origin: N.origin(), crossOriginIsolated: false, event: undefined, external: {}, scheduler: { postTask: (f, o) => new Promise((ok, no) => { const g = () => { try { ok(f()); } catch (e) { no(e); } }, t = o && o.delay; t > 0 ? setTimeout(g, t) : soon(g); }), yield: () => new Promise(soon) },
  ...Object.fromEntries(['locationbar', 'menubar', 'toolbar', 'statusbar', 'personalbar', 'scrollbars'].map(k => [k, brand('BarProp', { visible: true })])),
  matchMedia: q => new MediaQueryList(String(q)), getSelection: () => selection, alert(...m) { N.ask(0, m.length ? plainText(m[0]) : '', ''); }, confirm(m = '') { return N.ask(1, plainText(m), '') !== null; }, prompt(m = '', v = '') { return N.ask(2, plainText(m), String(v)); }, print() { }, stop() { }, focus() { }, blur() { }, close() { N.closeWindow(); }, moveTo() { }, moveBy() { }, resizeTo() { }, resizeBy() { }, find() { return false; }, captureEvents() { }, releaseEvents() { },
  open(u, t, f) {
    let h = ''; if (u != null && u !== '') try { h = abs(u); } catch { throw new DOMException(`Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '${u}'.`, 'SyntaxError'); }
    t = t === undefined ? '' : String(t); const k = t.toLowerCase(), w = k === '_self' || t && t === G.name ? G : k === '_top' ? G.top : k === '_parent' ? G.parent : null, e = t && !w && frameNamed(t);
    if (e) { if (h) N.frameGo(e[I], h); return e.contentWindow; } if (w) { if (h) w.location.href = h; return w; }
    const on = {}; for (const p of String(f ?? '').toLowerCase().split(/[\s,]+/)) { const [n, v = ''] = p.split('='); on[n] = v === '' || v === 'yes' || v === 'true' || !!parseInt(v); }
    const id = N.winOpen(h, k[0] === '_' ? '' : t, !on.noopener && !on.noreferrer, !!on.noreferrer); return id ? windowOf(id) : null;
  },
  postMessage(d, o, x) { if (arguments.length === 0) throw new TypeError("Failed to execute 'postMessage' on 'Window': 1 argument required, but only 0 present."); const [t, l] = mailTo(o, x); if (t !== '*' && t !== N.origin()) return; const p = transfers(l).filter(p => p instanceof MessagePort); d = structuredClone(d, l); soon(() => deliver(G, new MessageEvent('message', { data: d, origin: N.origin(), source: G, ports: p }))); },
  scrollTo(x, y) { document.documentElement && document.documentElement.scrollTo(x, y); }, scrollBy(x, y) { document.documentElement && document.documentElement.scrollBy(x, y); }, reportError: report,
  Image: function Image(w, h) { const i = document.createElement('img'); if (w !== undefined) i.width = w; if (h !== undefined) i.height = h; return i; }, Option: function Option(t = '', v, d, s) { const o = document.createElement('option'); if (t) o.textContent = t; if (v !== undefined) o.value = v; if (d) o.defaultSelected = true; if (s) o.selected = true; return o; }, Audio: function Audio(s) { const a = document.createElement('audio'); if (s) a.src = s; return a; },
};
def(G, own);
if (!bare) { Object.defineProperty(G, 'opener', { get() { const id = N.winOpener(); return id ? windowOf(id) : null; }, set(v) { if (v === null) N.winDisown(); else Object.defineProperty(G, 'opener', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true }); Object.defineProperty(G, 'length', { get: () => document.getElementsByTagName('iframe').length, set(v) { Object.defineProperty(G, 'length', { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: true, configurable: true }); for (let i = 0; i < 20; i++) Object.defineProperty(Window.prototype, i, { get: () => frameAt(i), configurable: true }); }
// Frames without an origin have nowhere to store something.
if (N.origin() === 'null' && (N.above.length || N.href().startsWith('http'))) for (const k of ['localStorage', 'sessionStorage']) Object.defineProperty(G, k, { get() { throw new DOMException(`Failed to read the '${k}' property from 'Window': Access is denied for this document.`, 'SecurityError'); }, enumerable: true, configurable: true });
G.scroll = G.scrollTo; hide(G, 'scroll', G.scrollTo);
// Those made in a loop do not know what they are called; pages look at that to see whether they are the real ones.
for (const o of [console, ...['WebGLRenderingContext', 'WebGL2RenderingContext'].map(k => G[k] && G[k].prototype), { setTimeout, setInterval, reportError: report }]) for (const k of o ? Object.getOwnPropertyNames(o) : []) {
  const d = Object.getOwnPropertyDescriptor(o, k), f = d.value;
  if (typeof f === 'function' && k !== 'constructor' && f.name !== k) Object.defineProperty(f, 'name', { value: k, configurable: true });
}
G.Image.prototype = HTMLImageElement.prototype; G.Option.prototype = HTMLOptionElement.prototype; G.Audio.prototype = G.HTMLAudioElement.prototype;
Object.defineProperty(G, 'document', { value: document, enumerable: true, configurable: !!bare });
Object.defineProperty(G, 'location', { get: () => location, set: v => { location.href = v; }, enumerable: true, configurable: !!bare });
for (const [k, f] of Object.entries({ innerWidth: () => N.view(0), innerHeight: () => N.view(1), outerWidth: () => N.view(2), outerHeight: () => N.view(3), devicePixelRatio: () => N.view(4), scrollX: () => N.scroll(0, 0), scrollY: () => N.scroll(0, 1), pageXOffset: () => N.scroll(0, 0), pageYOffset: () => N.scroll(0, 1), screenX: () => 0, screenY: () => 0, screenLeft: () => 0, screenTop: () => 0, visualViewport: () => vv }))
  Object.defineProperty(G, k, { get: f, set(v) { Object.defineProperty(G, k, { value: v, writable: true, configurable: true }); }, configurable: true, enumerable: true });
const vv = new EventTarget(); for (const [k, f] of Object.entries({ width: () => N.view(0), height: () => N.view(1), scale: () => 1, offsetLeft: () => 0, offsetTop: () => 0, pageLeft: () => G.scrollX, pageTop: () => G.scrollY })) Object.defineProperty(vv, k, { get: f });
brand('VisualViewport', vv, EventTarget);
for (const n in named) { hide(G, n, named[n]); Object.defineProperty(named[n].prototype, Symbol.toStringTag, { value: n, configurable: true }); }
addHandlers(Window.prototype, [...handlers, 'afterprint', 'beforeprint', 'beforeunload', 'hashchange', 'languagechange', 'message', 'messageerror', 'offline', 'online', 'pagehide', 'pageshow', 'popstate', 'rejectionhandled', 'storage', 'unhandledrejection', 'unload']);
// Frameworks tell by these names what is no plain object that they may wrap.
const tagged = l => { for (const C of l) if (typeof C === 'function' && C.prototype && /^[A-Z]/.test(C.name) && !Object.hasOwn(C.prototype, Symbol.toStringTag)) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name.replace(/_$/, ''), configurable: true }); };
tagged([...Object.values(evs), ...Object.values(own)]);
// Players and older libraries copy events and rectangles with for…in, so what these have has to turn up there. Doing
// that for every class would cost some milliseconds for each page.
for (const C of new Set([Event, ...Object.values(evs), DOMRectReadOnly, DOMRect])) if (typeof C === 'function' && C.prototype) for (const k of Object.getOwnPropertyNames(C.prototype)) if (k !== 'constructor' && k[0] !== '_') Object.defineProperty(C.prototype, k, { enumerable: true });
Object.defineProperty(G, Symbol.toStringTag, { value: 'Window', configurable: true });
for (const k of Object.getOwnPropertyNames(svgProto)) Object.defineProperty(svgProto[k].prototype, Symbol.toStringTag, { value: svgProto[k].name, configurable: true });
for (const k of Object.getOwnPropertyNames(tagProto)) if (tagProto[k] !== HTMLElement) Object.defineProperty(tagProto[k].prototype, Symbol.toStringTag, { value: tagProto[k].name, configurable: true });
__IDB__
__CANVAS__
__WEBGL__
tagged([HTMLCanvasElement, CanvasRenderingContext2D, CanvasGradient, CanvasPattern, ImageData, TextMetrics, Path2D, OffscreenCanvas]);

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
  for (const k of ['caches', 'Cache', 'CacheStorage', 'CustomElementRegistry']) delete G[k];
  hide(G, 'customElements', null);
}
return {
  event(id, cls, type, bubbles, cancelable, props) {
    if (given !== null) { const ev = given; given = null; return dispatch(wrap(id), ev); }
    const o = props || {}; o.bubbles = bubbles; o.cancelable = cancelable; o.composed = cls !== 'Event' || bubbles; o.view = G;
    if (o.relatedTarget) o.relatedTarget = wrap(o.relatedTarget);
    if (o.carried) o.dataTransfer = carry(type, wrap(id));
    if (o.submitter) o.submitter = wrap(o.submitter);
    const ev = new evs[cls](type, o);
    // These are about the document, although only the window hears them.
    if (id === -1 && /^(load|pageshow|pagehide|beforeunload)$/.test(type)) ev[S].about = document;
    return outside(() => deliver(id === -1 ? G : wrap(id), ev)) && !(cls === 'BeforeUnloadEvent' && ev.returnValue);
  },
  timer(id) { const t = timers.get(id); if (!t) return; if (!t.rep) timers.delete(id); try { t.f.apply(G, t.a); } catch (e) { report(e); } },
  glShow,
  raf(ts) { rafNow = rafs; rafs = []; while (rafNow.length) try { rafNow.shift()[1](ts); } catch (e) { report(e); } return rafs.length > 0; },
  observe,
  socket(id, what, a, b, c) {
    const s = sockets.get(id); if (!s) return; const w = s._w;
    if (what === 'close') { sockets.delete(id); w.st = 3; if (!c && !w.bye) deliver(s, new Event('error')); return deliver(s, new CloseEvent('close', { code: a, reason: b, wasClean: c })); }
    if (w.st > 1) return;
    if (what === 'open') { w.st = 1; w.proto = a; return deliver(s, new Event('open')); }
    deliver(s, new MessageEvent('message', { data: typeof a === 'string' || s.binaryType === 'arraybuffer' ? a : new Blob([a]), origin: new URL(w.url).origin }));
  },
  crypted: cryptoAnswer,
  fetched(id, ...a) { const f = inflight.get(id); if (f) { inflight.delete(id); try { f(...a); } catch (e) { report(e); } } },
  flow(id, ...a) { const f = inflight.get(id); if (f) try { f.flow(...a); } catch (e) { report(e); } },
  sent(id, n) { const f = inflight.get(id); if (f) f.sent(n); }, blobRead(id, b) { const r = blobReads.get(id); blobReads.delete(id); if (b) r[0](new Uint8Array(b)); else r[1](unreadable()); }, chosen: fileChosen, choose(id) { filePick(wrap(id)); },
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
  report, reportFar, farTrace,
  // For extensions, which may look into what a page has closed.
  shade(e) { return e instanceof Element ? wrap(N.shadow(e[I])) : null; },
  // ---- between worlds
  apart() { apart = true; mended(); }, farAsks(bits) { farAsks = bits; },
  hears: l => fromEvents.hears(l), open: l => fromEvents.open(l), step: l => fromEvents.step(l), shut: l => fromEvents.shut(l),
  changed([what, id, added, removed, prev, next, name, old]) { const l = askers(what, id, name); if (l) record(l, what, id, added, removed, wrap(prev), wrap(next), name, old); },
  change([what, id, a, b, c]) {
    switch (what) {
      case 'insert': insert(wrap(id), wrap(a), wrap(b)); break;
      case 'remove': removeNode(id); break;
      case 'clear': clear(wrap(id)); break;
      case 'data': putData(id, a); break;
      case 'attr': setAttr(wrap(id), a, b); break;
      case 'bare': dropAttr(wrap(id), a); break;
      case 'style': putStyle(id, a, b, c); break;
      case 'shadows': shadows = true; break;
    }
  },
  use, settled,
  worker: workerNews,
  workerModule(u) { bring('', u).catch(report).then(() => N.workerReady()); },
  imported(id, p, err) { const i = imps.get(id); imps.delete(id); if (i) err === null ? i[0](p) : i[1](new TypeError(err)); },
  moduleDone(p, id) { p.then(() => { if (id) deliver(wrap(id), new Event('load')); }, e => { report(e); if (id) deliver(wrap(id), new Event('load')); }); },
  farMail,
  mail(from, origin, v) { deliver(G, new MessageEvent('message', { ...received(v), origin, source: windowOf(from) })); },
  stored(session, key, oldValue, newValue, url) { deliver(G, new StorageEvent('storage', { key: stBack(key), oldValue: stBack(oldValue), newValue: stBack(newValue), url, storageArea: session ? G.sessionStorage : G.localStorage })); },
  // A channel never brings ports, and what is said in it may come from another process, which may have been taken
  // over: nothing is taken for the numbers that it names.
  cast(name, v) { const { data } = received([v[0], v[1], []]); for (const c of [...chans]) if (c.name === name) deliver(c, new MessageEvent('message', { data, origin: location.origin })); },
  port(id, v) { const p = ports.get(id); if (p) p._got(received(v)); },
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
  named(l) { for (const k of l) if (byName(k) && !(k in document)) Object.defineProperty(document, k, { get: () => byName(k), set(v) { Object.defineProperty(document, k, { value: v, writable: true, enumerable: true, configurable: true }); }, configurable: true });
    for (const k of l) if (!(k in G)) Object.defineProperty(G, k, { get() { const e = document.getElementById(k); if (e && N.tag(e[I]) !== 'iframe') return e; const f = frameNamed(k); return f ? f.contentWindow : e || byName(k); }, set(v) { Object.defineProperty(G, k, { value: v, writable: true, enumerable: true, configurable: true }); }, configurable: true }); },
  handlers(l) { for (const id of l) { const e = wrap(id), a = N.attrs(id); for (let i = 0; i < a.length; i += 2) if (a[i].startsWith('on')) attrHandler(e, a[i], a[i + 1]); } },
  // What the parser has put into the page. Returns whether anybody observes that.
  added(l) { let any = false; for (const id of l) { const p = N.parent(id), a = p ? askers(KIDS, p) : null; if (a) { any = true; record(a, KIDS, p, [id], NIL, wrap(N.prev(id)), null, null, null); } } return any; },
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
  // Detached trees nobody references any more are handed back to be freed.
  sweep(roots, gc) { attrsOf = attrList = null; const cand = loosen(roots); gc(); return fasten(cand); },
  bridge: bridgeEntry,
  winFnCall,
  wrap,
};
})
