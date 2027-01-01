// Nodes that go to a window of the same origin. Every window has a thread, a document and a script engine of its own, so a
// node cannot really be moved: it is made anew over there (`moves.rs`), and what scripts have of it goes along.
//
// Its object in this window stays what it is, with its class and what a page has put on it, but without a number: it has
// `TO` instead, which says where the node is. Whatever a page asks of the browser about such an object is asked over there:
// the engine gives calls of our functions on it to `farCall`, and the native ones come to `farAsk` by themselves.
//
// The proxies that stand for things of other windows have `TO` as well. When a node comes here for which there is one, then
// that one becomes its object, so that a script has a single object for a node, wherever it goes and however often.
const foreign = n => { const r = typeof n === 'object' && n !== null && n[I] === undefined ? brRefs.get(n) : undefined; return r !== undefined && r.id !== undefined && r.ev === undefined ? r : undefined; };
const noNode = () => new TypeError('parameter is not of type \'Node\'');
// The number of a node that has to be in this window to be in the right place.
const idHere = n => { if (n?.[I] === undefined && foreign(n)) throw new DOMException('The node is not a child of this node.', 'NotFoundError'); return ids(n); };
const isNode = x => x instanceof Node || foreign(x) !== undefined && typeof brGet(x, 'nodeType') === 'number';
const typeOf = n => foreign(n) ? brGet(n, 'nodeType') : N.type(ids(n));

// ---- asking
// Asks a window for something. The windows of two frames next to each other do not know one another, but one around them
// both does. It passes on what one of them wants if it may ask that itself, so nobody learns more by this way.
//
// While a node is on its way, each of two windows can take it to be in the other one: the one that gets it has not read the
// answer yet. What is asked about it then goes to and fro. After some times (`h`) it goes back to where it came from, so
// that all of them can go on with what they were doing, and is asked again. The same goes for a question about a node that
// this window waits for (`coming`) and does not know yet.
let brHops = 0, coming = 0;
const noObj = t => ({ ok: false, again: coming !== 0 && t !== undefined && typeof t.o === 'string' });
const brBusy = { __proto__: null }, onward = (req, f) => { if (req.h > 8) throw brBusy; brHops = (req.h || 0) + 1; try { return f(); } finally { brHops = 0; } };
function brAsk(win, req) {
  const h = brHops; if (h !== 0) { brHops = 0; req.h = h; }
  // What belongs to lists and records that windows share, see `shared.js`.
  if (brUsed) req.u = brTurn; if (brGoneAt !== 0 && brGone[win] !== undefined) { req.z = brGone[win]; delete brGone[win]; }
  for (let i = 0; i < 2000; i++) {
    const r = brWay(win, req); if (r && r.ok === false && r.again === true) { if (h !== 0) throw brBusy; continue; }
    if (!r || r.ok !== true && r.denied === true) brRefused(req); if (brUsed && (r ? r.s === true || brLoud[req.op] === true && r.q !== true : brLoud[req.op] === true)) brEnd();
    return r;
  }
  return null;
}
function brWay(win, req) {
  const r = N.frameBridge(win, req);
  if (r || win === N.win || N.kidWin(win) || brIncludes(N.above, win)) return r;
  for (let i = 0; i < N.above.length; i++) { const r = N.frameBridge(N.above[i], { op: 'via', win, req }); if (r && r.ok && r.v) return r.v; }
  return null;
}
// Things that belong to a node and that scripts keep, by the names that they have for the other side.
const farParts = { __proto__: null, words: w => w.classList, context: w => w._cx };
// The name of a property and what is done with it if somebody calls `f`: 0 for reading, 1 for writing, 2 for a call.
const farNames = brMap(WeakMap);
function farName(w, f) {
  let n = farNames.get(f); if (n) return n;
  for (let o = w; o && !n; o = brProto(o)) { const l = brAllKeys(o); for (let i = 0; i < l.length && !n; i++) { const d = typeof l[i] === 'string' && brDesc(o, l[i]); if (d) n = d.get === f ? [l[i], 0] : d.set === f ? [l[i], 1] : d.value === f ? [l[i], 2] : undefined; } }
  if (!n) { const m = brExec(/^(?:([gs])et )?(.*)$/, String(brOwnValue(f, 'name'))); n = [m[2], m[1] === 'g' ? 0 : m[1] === 's' ? 1 : 2]; }
  farNames.set(f, n); return n;
}
const farCall = (w, f, args) => { const n = farName(w, f); return farAsk(w, n[0], n[1], ...args); };
// Reads (0), writes (1) or calls (2) the property `k` of what `w` stands for. With 3 it only has to be something else than a
// node of this window.
function farAsk(w, k, how, ...args) {
  const to = w !== null && (typeof w === 'object' || typeof w === 'function') ? w[TO] : undefined;
  if (to === undefined) { if (how === 3) throw noNode(); if (how !== 1 && w != null && w[AN] !== undefined && k in attrParts) return attrParts[k](w, args[0]); throw new TypeError('Illegal invocation'); }
  if (how === 3) return true;
  if (to.ev !== undefined) { const s = to.ev; if (how === 0 && ('$' + k in s || k === 'type' || k === 'isTrusted')) return k === 'type' ? s.type : k === 'isTrusted' ? s.trusted : s['$' + k]; }
  if (how === 0) return k === 'classList' && w[CL] || k === 'style' && w[ST] || brGetProp(to.st, to.t, k);
  if (how === 1) return void brSetProp(to.st, to.t, k, args[0]);
  if (k === 'getContext' && w._cx && args[0] === '2d') return w._cx;
  if (k === 'dispatchEvent' && args[0] instanceof Event) return farSend(w, to, args[0]);
  const l = brEach(args, a => brPack(a, to.win));
  if (k === 'addEventListener' || k === 'removeEventListener') {
    const o = args[2], f = args[1];
    // The other side has to know such a listener again.
    if (f !== null && typeof f === 'object' && !brRefs.has(f)) l[1] = brRefTo(f);
    if (typeof o === 'object' && o !== null) {
      const sig = o.signal; if (sig !== undefined && !(sig instanceof AbortSignal)) throw new TypeError("Failed to execute 'addEventListener' on 'EventTarget': member signal is not of type AbortSignal.");
      if (sig && sig.aborted) return; l[2] = { capture: !!o.capture, once: !!o.once, passive: o.passive === undefined ? undefined : !!o.passive };
      if (sig && k === 'addEventListener') sig.addEventListener('abort', () => w.removeEventListener(args[0], f, !!o.capture));
    }
  }
  return brVal(brAsk(to.win, { op: 'call', i: to.inst, t: to.t, k, args: l }), null);
}
const brRefTo = v => ({ __o: brStore(v), __w: N.win, __i: brInst });
// An event that a script makes here for something over there: listeners of this window get the event itself.
let sends = 0;
function farSend(w, to, ev) {
  const s = ev[S], init = { bubbles: s.bubbles, cancelable: s.cancelable, composed: s.composed }, key = `e${N.win}.${++sends}`;
  if (s.raw) throw new DOMException("Failed to execute 'dispatchEvent' on 'EventTarget': The event provided is uninitialized.", 'InvalidStateError');
  if (s.phase) throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
  for (const k in s) if (k[0] === '$') init[k.slice(1)] = brPack(s[k], to.win);
  s.phase = 2; s.trusted = false; ev[TO] = { id: key, win: to.win, inst: to.inst, st: to.st, t: { o: key }, on: null, ev: s };
  try { if (brVal(brAsk(to.win, { op: 'event', i: to.inst, t: to.t, c: evName(ev), k: s.type, init, key, id: brStore(ev), w: N.win, j: brInst }))) s.prevented = true; } finally { delete ev[TO]; s.phase = 0; }
  s.target = w; return !s.prevented;
}

// ---- coming
// A node that has moved has the same key in every window, so that all of them know it again. Windows can hear late where it
// is, so each move has a number as well (`m`): only what is newer counts, or two of them could send others to and fro forever.
let moves = 0;
// The object of this window for the node with such a key, which another one takes to be in the window of `st`.
function brAgain(st, key, m) {
  const here = brObjs.get(key); if (here !== undefined && here[I] !== undefined) return here;
  for (const r of brStates.values()) {
    const s = brLive(r), w = s && s.objs[key]; if (!w) continue;
    if (!(w[TO].m >= m)) { delete s.objs[key]; st.objs[key] = w; assignTo(w[TO], { id: key, win: st.win, inst: st.inst, st, t: { o: key }, m }); }
    return w;
  }
}
// What a window has to know to take the node of `n`, or to see it.
const askFor = (to, op, more) => { const r = brAsk(to.win, { op, i: to.inst, t: to.t, ...more }); if (!r || r.ok !== true) { brVal(r); throw noNode(); } return r.v; };
const lookOf = (n, all) => askFor(foreign(n), 'look', { all });
// Whether `n` can be in `p`, before `b` or in the place of `old`, before anything changes. Then `n` comes here. Returns it, or
// a fragment with what was in it if it is one: that stays where it is.
function bringIn(p, n, b, old) {
  const doc = N.type(p) === 9; fits(p, 0, b, old);
  if (doc) fitted(N.wrongAs(p, lookOf(n, false), b, old));
  return come(n, doc ? 1 : 0, wrap(doc ? p : N.docOf(p)));
}
// `how`: 0 for what will be in something, 1 for a document, 2 for `adoptNode`. `doc`: which document it will belong to.
function come(n, how, doc) {
  // The object that scripts here have for it, whatever else stands for it on the way.
  const as = n; let r, to;
  coming++; try { for (let i = 0; ; i++) {
    // Somebody else can have brought it here in the meantime.
    if (n[I] !== undefined) return n; to = foreign(n); if (!to || i === 5000) throw noNode();
    // The window around both takes it first, so that its objects stay the same as well.
    let m; if (to.win !== N.win && !N.kidWin(to.win) && !brIncludes(N.above, to.win)) for (let i = 0; i < N.above.length && !m; i++) {
      const r = N.frameBridge(N.above[i], { op: 'lend', v: brPack(n, 0), how }); if (r && r.ok === true) m = brUnpack(r.v); else if (r && r.name) brVal(r);
    }
    if (!m) {
      r = askFor(to, 'take', { how, j: brInst, m: to.m });
      // It is somewhere else by now, perhaps here, or it has come twice (`handed`).
      if (r.to) { m = brUnpack(r.to); if (!m) throw noNode(); } else { const h = r.held[0]; m = r.f ? undefined : brObjs.get(h.k); if (m === undefined || !(brMoves.get(m) >= h.m)) break; }
    }
    if (m[I] !== undefined) return m; n = m;
  } } finally { coming--; }
  const [l, on, shades] = N.unpack(r.b) ?? [NIL]; if (l.length === 0) throw noNode();
  if (shades) shadows = true;
  const st = brState(to.win, to.inst), objs = [];
  for (let i = 0; i < r.held.length; i++) { const h = r.held[i]; objs.push(arrive(l[h.n], h, st, h.n === 0 && !r.f ? as : undefined)); }
  if (N.type(doc[I]) === 9 && doc !== document) N.home(l[0], doc[I]);
  if (on.length) handlersIn(on);
  // Everything has to be in its place by now, as others may ask while this window does. What a page has put on the nodes over
  // there is fetched, as nobody else could find it. Then custom elements are told.
  const top = wrap(l[0]);
  for (let i = 0; i < objs.length; i++) { const h = r.held[i], w = objs[i]; if (h.x) for (const k of h.x) if (!(k in w)) { const r = brAsk(st.win, { op: 'own', i: st.inst, t: { o: h.k }, k }); if (r && r.ok && !(k in w)) w[k] = brUnpack(r.v); } }
  for (let i = 0; i < objs.length; i++) { const h = r.held[i], w = objs[i]; if (h.c) { for (const x of h.r || NIL) react(w, x); react(w, { k: 'adoptedCallback', a: [brUnpack(r.doc), doc] }); } }
  return top;
}
// Gives the node `id` the object that this window has had for it, and all that was known of it in the other one.
function arrive(id, h, st, w) {
  const old = h.o !== undefined && st.objs[h.o] || brAgain(st, h.k, h.m); w ??= old;
  if (w === undefined) w = wrap(id);
  else {
    const me = w[ME], to = w[TO]; delete w[TO]; brRefs.delete(w); delete st.objs[h.o]; delete st.objs[h.k]; if (to) delete to.st.objs[to.id];
    w[I] = id;
    if (me) { const p = protoOf(id); me.on = p === FormProto ? formParts : p === SelectProto ? selectParts : brPlain; brSetProto(w, p); keep(id, w); } else { delete h.x; keep(id, w); }
    if (w[ST] && w[ST][S].was) w[ST][S] = w[ST][S].was; if (w[CL]) delete w[CL][TO];
  }
  brObjs.set(h.k, w); brIds.set(w, h.k); brMoves.set(w, h.m);
  // What it hears is what comes with it, also for an event that was on its way when it left.
  if (left !== null) left.delete(w);
  for (const x of h.v || NIL) w[x[0]] = brUnpack(x[1]);
  for (const [type, f, as, once, passive] of h.l || NIL) if (typeof as === 'string') setHandler(w, as, brUnpack(f)); else EventTarget.prototype.addEventListener.call(w, type, brUnpack(f), { capture: as, once, passive });
  for (const [what, f, o] of h.w || NIL) watchFor(w, what, brUnpack(f), o);
  if (h.c) {
    const [win, inst, o, obs] = h.c; living = true; N.customToo(N.tag(id));
    if (win !== N.win || inst !== brInst) { hide(w, S, 'custom'); w[BY] = { win, inst, id: o, obs }; }
  }
  if (h.d) {
    const c = w._cx ? (delete w._cx[TO], w._sz(), w._cx) : w.getContext('2d', h.d.at);
    if (h.d.px) N.cvPut(id, h.d.px, h.d.w, [0, 0, 0, 0, h.d.w, h.d.h]);
    c.setTransform(...h.d.m); for (const x in h.d.s) c[x] = h.d.s[x]; if (h.d.dash.length) c.setLineDash(h.d.dash);
  }
  return w;
}

// ---- leaving
// What has been given away of late, by the object of the topmost node. The window that has asked for it can have to do
// something else with it before it reads the answer, for a third one that has asked meanwhile: then it gets the same again.
const handed = brMap(Map); let handedAt = 0;
const hand = () => { const now = performance.now(); for (const [o, g] of handed) if (now - g.at > 1000) handed.delete(o); handedAt = handed.size ? setTimeout(hand, 1000) : 0; };
// Another window wants the node of `o`. All that is in it goes, and what is left here are objects that know where it is.
function brTake(o, q, from) {
  const to = brRefs.get(o); if (to) { const g = handed.get(o)?.r; return g && to.win === from && to.inst === q.j && to.m === g.held[0].m && !(q.m >= to.m) ? g : { to: brPack(o, true) }; }
  const id = o[I]; if (id === undefined) throw noNode();
  const t = N.type(id), adopt = q.how === 2, no = (m, n = 'HierarchyRequestError') => new DOMException(m, n);
  if (t === 9) throw adopt ? no('A document cannot be adopted.', 'NotSupportedError') : no('The new child cannot be there.');
  if (t === 11 && N.host(id) || t === 10 && q.how === 0) throw no('The new child cannot be there.');
  if (N.frameIn(id, from)) throw no('The frame that wants the node is in it.');
  const frag = t === 11 && !adopt, st = brState(from, q.j), doc = brPack(wrap(N.docOf(id)), true), was = begin();
  // What its elements have to be told about this waits until it is in its new place.
  if (!frag) removeNodeIn(id);
  const told = new Map(); for (const w of touched || NIL) if (!told.has(w)) told.set(w, queues.get(w)?.splice(0) || NIL); touched = was;
  const [b, l] = N.pack(id), held = [], k = `m${brInst}.${++moves}.`;
  if (frag && l.length > 1) { const l = N.kids(id), to = askers(KIDS, id); N.clear(id); if (to) record(to, KIDS, id, NIL, l, null, null, null, null); }
  for (let i = frag ? 1 : 0; i < l.length; i++) { const w = W[l[i]]; if (w !== undefined) held.push(leave(w, l[i], i, k + i, st, told.get(w))); }
  const r = { b, held, doc, f: frag };
  if (!frag) { handed.set(o, { r, at: performance.now() }); if (!handedAt) handedAt = setTimeout(hand, 1000); }
  return r;
}
function leave(w, id, n, key, st, told) {
  const known = brIds.get(w), h = { n, o: known }; if (typeof known === 'string') key = known; else { brIds.set(w, key); brObjs.set(key, w); } h.k = key; h.m = (brMoves.get(w) || 0) + 1;
  const { win } = st, has = w[H], me = w[ME], put = (k, v) => { (h[k] || (h[k] = [])).push(v); };
  if (ways !== 0) { left ??= brMap(Map); left.set(id, { w }); left.set(w, w[L]); }
  // Listeners, in their order. Those from attributes are made there again.
  if (w[L]) for (const type in w[L]) for (const e of w[L][type]) {
    if (e.gone || e.fn === noop) continue;
    const as = has && brKeys(has).find(k => has[k].wrap === e.fn), f = as === undefined ? e.fn : has[as].fn;
    if (as === undefined || !has[as].code) put('l', [type, typeof f === 'function' || brRefs.has(f) ? brPack(f, win) : brRefTo(f), as ?? e.cap, e.once, e.passive]);
  }
  delete w[L]; delete w[H];
  const r = regs.get(id);
  if (r) { for (let i = 0; i < r.length; i += 2) { count(r[i + 1], -1); r[i]._t.delete(w); put('w', ['mo', hearing(r[i], 'mo', st), r[i + 1]]); } regsAt(id, []); }
  for (const [what, all] of [['ro', ROs], ['io', IOs]]) for (const o of all) if (o._t.has(w)) { put('w', [what, hearing(o, what, st), aimOf(o)]); o._t.delete(w); hide(o, '_f', null); if (!o._t.size) all.delete(o); }
  // Nobody sees its animations over there, but they come to their end. What it plays starts again.
  for (const a of w._an || NIL) N.cancelAnim(id, a._n);
  if (w[M]) { const m = w[M]; m.gen++; mReject(takePlays(m), 'AbortError', 'The play() request was interrupted because the media was moved to another document.'); mClose(w); delete w[M]; }
  if (w[S] === 'custom') { const by = w[BY]; h.c = by ? [by.win, by.inst, by.id, by.obs] : [N.win, brInst, brStore(w), w.constructor[OBS] || []]; h.r = told; if (by) { delete w[BY]; hide(w, S, undefined); } }
  // Attributes that somebody has keep what they said.
  const m = heldAttrs.get(w); if (m) for (const n of [...m.keys()]) freeAttr(w, n, N.attr(id, n)); if (attrsOf === w) attrsOf = attrList = null;
  const to = { id: key, win, inst: st.inst, st, t: { o: key }, on: null, m: h.m };
  if (w[ST]) { const s = w[ST][S], css = () => brGetProp(st, to.t, 'style'); w[ST][S] = { ...s, was: s, get: p => css().getPropertyValue(p), set: (p, v, i) => css().setProperty(p, v, i ? 'important' : ''), names: () => [...css()] }; }
  const part = (o, p) => { o[TO] = { ...to, t: { o: key, p } }; }; if (w[CL]) part(w[CL], 'words');
  if (w._cx && w._ctxKind === '2d') {
    const c = w._cx, s = {}, wide = w.width, high = w.height; for (const k in cvProps) if (typeof c[k] !== 'object') s[k] = c[k];
    h.d = { at: { alpha: c._at.alpha, willReadFrequently: c._at.often }, s, dash: c._s.dash, m: N.cvOp(id, 35, []), w: wide, h: high, px: wide > 0 && high > 0 ? N.cvGet(id, 0, 0, wide, high) : null }; part(c, 'context');
  }
  // What a page has put on a proxy goes to the object that it stands for from now on. Else only the names go along.
  const own = me || h.o !== undefined ? brKeys(w).filter(k => !placed(k)) : NIL;
  if (me) { for (const k of own) { put('v', [k, brPack(w[k], win)]); delete w[k]; } } else if (own.length) h.x = own;
  delete w[I]; W[id] = undefined;
  if (me) { assignTo(me, to); w[TO] = me; brSetProto(w, Object.prototype); } else w[TO] = to;
  brRefs.set(w, w[TO]); st.objs[key] = w;
  return h;
}

// ---- observing
const hearers = brMap(WeakMap), watchers = brMap(Map), aimOf = o => o instanceof IntersectionObserver ? { rootMargin: o._rootMargin, threshold: [...o._thresholds] } : undefined;
// Lists of this window with what is in those of another one, and in the lists in there.
const brOwn = v => brIsArray(v) ? brEach(v, brOwn) : v;
// The function of an observer that hears what others of its kind have seen in other windows, and the other way round.
function hearing(o, what, st) {
  if (o._for) return brPack(o._for, st.win);
  let f = o._hear;
  if (!f) {
    f = hide(o, '_hear', what === 'mo' ? l => { for (const r of brOwn(l)) o._q.push(moRecord(...r)); MOs.add(o); if (!moQueued) { moQueued = true; queueMicrotask(flushMO); } } : l => { if (o._at.size) o._cb.call(o, brOwn(l).map(r => what === 'ro' ? roEntry(...r) : ioEntry(...r)), o); })._hear;
    hearers.set(f, o); hide(o, '_at', new Set());
  }
  o._at.add(st); return brPack(f, st.win);
}
const relays = {
  __proto__: null,
  mo: f => new MutationObserver(l => f(l.map(r => [r.type, r.target, [...r.addedNodes], [...r.removedNodes], r.previousSibling, r.nextSibling, r.attributeName, r.attributeNamespace, r.oldValue]))),
  ro: f => new ResizeObserver(l => f(l.map(e => { const c = e.contentRect, b = e.borderBoxSize[0], d = e.devicePixelContentBoxSize[0]; return [e.target, c.x, c.y, c.width, c.height, b.inlineSize, b.blockSize, d.inlineSize, d.blockSize]; }))),
  io: (f, o) => { const to = r => [r.x, r.y, r.width, r.height]; return new IntersectionObserver(l => f(l.map(e => [e.target, e.isIntersecting, e.intersectionRatio, to(e.boundingClientRect), to(e.intersectionRect), to(e.rootBounds)])), o); },
};
function watchFor(w, what, f, o) {
  if (hearers.has(f)) return hearers.get(f).observe(w, o);
  let ob = watchers.get(f); if (!ob) { ob = relays[what](f, o); hide(ob, '_for', f); watchers.set(f, ob); }
  ob.observe(w, o);
}
// An observer of this window gets something to look at that is in another one, and lets go of that or of everything.
const farWatch = (ob, what, to, o) => void brVal(brAsk(to.win, { op: 'watch', i: to.inst, t: to.t, c: what, f: hearing(ob, what, to.st), o }));
const farUnwatch = (ob, to) => { if (ob._hear) brAsk(to.win, { op: 'unwatch', i: to.inst, t: to.t, f: brPack(ob._hear, to.win) }); };
const farRest = ob => { if (!ob._at || !ob._at.size) return; const l = [...ob._at]; ob._at.clear(); for (const st of l) brAsk(st.win, { op: 'unwatch', i: st.inst, f: brPack(ob._hear, st.win) }); };

// ---- answering
// What other windows ask about nodes.
// Who answers a question: `farEntry`, or `brAnswer` in `shared.js`, or else `bridgeEntry` itself. And whether it is a loud one.
const ofNodes = 1, ofShared = 2, isLoud = 4, brOps = { __proto__: null };
for (const [how, l] of [[ofNodes, ['via', 'for', 'lend', 'take', 'look', 'copy', 'react', 'own', 'watch', 'unwatch', 'event']], [ofShared, ['plain', 'added', 'share', 'left', 'heirs', 'blame']], [isLoud, brKeys(brLoud)]]) for (const k of l) brOps[k] |= how;
function farEntry(req, from) {
  if (req.op === 'via') { const r = { op: 'for', from, req: req.req }; return { ok: true, v: req.tell ? N.frameTell(req.win, r) : N.frameBridge(req.win, r) }; }
  // The window around both has said for whom that is.
  if (req.op === 'for') return bridgeEntry(req.req, req.from);
  if (req.op === 'lend') { const n = brUnpack(req.v), f = foreign(n) && brGet(n, 'nodeType') === 11 && req.how !== 2; if (!foreign(n)) return n && n[I] !== undefined ? { ok: true, v: brPack(n, true) } : { ok: false }; return { ok: true, f, v: brPack(come(n, req.how, document), true) }; }
  if (req.i !== brInst) return { ok: false };
  const o = brTarget(req.t); if (!o && req.op !== 'unwatch') return noObj(req.t);
  switch (req.op) {
    case 'take': return { ok: true, v: brTake(o, req, from) };
    case 'look': { const to = foreign(o); if (to) return { ok: true, v: onward(req, () => lookOf(o, req.all)) }; if (o[I] === undefined) throw noNode(); return { ok: true, v: N.look(o[I], req.all) }; }
    case 'copy': { const to = foreign(o); return { ok: true, v: to ? onward(req, () => askFor(to, 'copy', { deep: req.deep })) : copyFor(o, req.deep) }; }
    // The class of a custom element is in the window that has made it.
    case 'react': { const f = o[req.k]; if (typeof f === 'function') try { brApply(f, o, brEach(req.args, x => brUnpack(x))); } catch (e) { report(e); } return { ok: true }; }
    case 'own': return { ok: true, v: brPack(brOwnValue(o, req.k), true) };
    case 'watch': onward(req, () => watchFor(o, req.c, brUnpack(req.f), req.o)); return { ok: true };
    case 'unwatch': { const f = brUnpack(req.f), ob = watchers.get(f); if (ob) if (o) ob.unobserve(o); else { ob.disconnect(); watchers.delete(f); } return { ok: true }; }
    case 'event': {
      if (!brOwns(evs, req.c)) return { ok: false };
      const init = {}; for (const k in req.init) init[k] = brUnpack(req.init[k]);
      const ev = new evs[req.c](req.k, init), st = brState(req.w, req.j); brObjs.set(req.key, ev); brRefs.set(ev, { id: req.id, win: req.w, inst: req.j, st, t: { o: req.id }, on: null });
      try { return { ok: true, v: !(o[TO] ? onward(req, () => farAsk(o, 'dispatchEvent', 2, ev)) : o.dispatchEvent(ev)) }; } finally { brObjs.delete(req.key); }
    }
  }
}
function copyFor(o, deep) {
  const id = o[I]; if (id === undefined) throw noNode(); const t = N.type(id);
  if (t === 9 || t === 11 && N.host(id)) throw new DOMException('This node cannot be copied into a document.', 'NotSupportedError');
  return N.copyOf(id, deep);
}
// Something that this window knows, but that is in another one: what is asked for is passed on, except for what a page has
// put on the object, and for the functions of its class.
function farPass(o, req) {
  if (req.op === 'get') { let d; for (let p = o; p && !d; p = o[ME] ? null : brProto(p)) d = brDesc(p, req.k); return d && brOwns(d, 'value') ? d.value : onward(req, () => farAsk(o, req.k, 0)); }
  if (req.op === 'set') { if (o[ME] || req.k in brProto(o)) onward(req, () => farAsk(o, req.k, 1, brUnpack(req.v))); else o[req.k] = brUnpack(req.v); return true; }
  return onward(req, () => farAsk(o, req.k, 2, ...brEach(req.args || [], x => brUnpack(x))));
}
// Tells the class of a custom element that is from another window what has happened to it.
function relay(w, r) {
  const by = w[BY], [k, args] = typeof r === 'string' ? [r, []] : brIsArray(r) ? ['attributeChangedCallback', [r[0], r[1], r[2], null]] : [r.k, r.a];
  if (typeof r === 'function' || brIsArray(r) && !brIncludes(by.obs, r[0])) return;
  brAsk(by.win, { op: 'react', i: by.inst, t: { o: by.id }, k, args: brEach(args, a => brPack(a, by.win)) });
}
