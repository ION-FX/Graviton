// Lists and plain objects ("records") that windows of the same origin share. Such a thing stays in the window that has made
// it, and every other window has one stand-in for it: a proxy that a script takes for the thing itself.
//
// To ask for each element would be far too slow, so what is in a thing comes along with it, and the stand-in keeps that in
// its target. It counts for one turn of the scripts of this window: until they are done, or something has run that could
// have changed it. In a browser where all windows take turns nobody else could change it meanwhile either. During that
// turn the proxy has no traps for reading, so that the engine reads the target as fast as any object. All proxies of a turn
// inherit their traps from one object, and that gets those for reading when the turn ends: then all of them ask again.
//
// Changes are always made in the window of the thing. What had been known of it last is kept when that window goes away,
// and the stand-in is an ordinary object from then on.
const brLists = Array.prototype, brRecords = Object.prototype, brIter = Symbol.iterator, brValues = Array.prototype.values;
// A map that is made later than the page's own scripts have run.
const brPlainMap = Map, brPlainWays = brMethods(Map), brTable = () => brMap(brPlainMap, brPlainWays);
const brWeak = WeakRef, brSoon = queueMicrotask, { freeze: brFreeze, isFrozen: brIsFrozen } = Object, { preventExtensions: brStill, isExtensible: brGrows } = Reflect, brRegister = FinalizationRegistry.prototype.register;
// These two are never forgotten, and have the same numbers in every window.
const LISTS = -1, RECORDS = -2; brIds.set(brLists, LISTS); brIds.set(brRecords, RECORDS);
const brUsual = value => ({ value, writable: true, enumerable: true, configurable: true });

// ---- giving
// What has gone to another window in one message, `l`, stays reachable for it until nobody over there has any of it left.
// `to`: which window. `left`: how many more values may come along, `most`: how much of a single thing, and `few`: how much of
// a list if there are objects in it, which cost more than numbers. `u`: the turn of the one that asks. `f`: where in a list
// to begin. `up`: the maps and sets that are being looked into. `x`: which messages of other windows are in it, and `far` if
// this is such a message. `row` and `at`: where in which list it is now. `ahead`: see `brThird`.
const brShots = brMap(Map), brPids = brMap(WeakMap); let brShotNo = 0, brPid = 0, brAsker = 0, brRoom = 20000;
// Which functions of `Array.prototype` and `Object.prototype` a window has got. As long as all of these are still there it hears
// the same number with everything that it gets, so that it need not ask for them again.
const brHanded = { __proto__: null };
function brSame(to) {
  const h = brHanded[to]; if (h === undefined) return 0; const { l } = h;
  for (let i = 0; i < l.length; i++) { const [o, k, f] = l[i]; if (!F.quiet(o, k) || brSee(o, k) !== f) { h.n++; h.l = []; break; } }
  return h.n;
}
function brHand(to, o, k, f) {
  const n = brSame(to), h = brHanded[to] ??= { n, l: [] }, { l } = h; for (let i = 0; i < l.length; i++) if (l[i][0] === o && l[i][1] === k) return h.n;
  l[l.length] = [o, k, f]; return h.n;
}
// How often a window has asked again for what it had got in the same turn, as nobody there has held on to it. What it has
// got before that counts for nothing.
const brLost = { __proto__: null }, brTurnOf = to => brAsker === 0 ? 0 : brAsker + (brLost[to] ?? 0) * 4294967296;
// Windows that are gone cannot say that they have nothing left. Else only a page comes here that never lets go of anything, or
// one with many things of two windows that have each other in them: neither window can see that nobody else has those. What is
// let go of here stays in the other window as it is.
const MANY = 50000;
function brThin() {
  for (const k of brShots.keys()) if (!N.winAlive(brShots.get(k).to)) brShots.delete(k);
  if (brShots.size >= MANY) { let n = brShots.size - MANY / 2; for (const k of brShots.keys()) { if (n-- <= 0) break; brShots.delete(k); } }
  brRoom = 2 * brShots.size + 20000; if (brRoom > MANY) brRoom = MANY;
}
function brShot(res, most = 1024, left = 512) {
  const to = res === true ? brFrom : res, c = { n: ++brShotNo, to, l: [], most, left, few: left > 512 ? Infinity : 128, u: res === true ? brTurnOf(to) : 0, f: 0, up: null, x: undefined, far: false, row: undefined, at: 0, ahead: undefined };
  brShots.set(c.n, c); if (brShots.size > brRoom) brThin();
  return c;
}
// What `shape` in `nodes.rs` says of an object.
const TRAPS = 1, END = 2, HIDDEN = 4, UNUSUAL = 8, HOLES = 16, NAMES = 32;
// That of a list or a record, or -1 for everything else. A record has nothing hidden, or `Math` would be one; but one that
// gets something hidden later stays one.
function brKindOf(v) {
  if (brIsArray(v)) return v === brLists ? -1 : F.shape(v);
  const p = brProto(v); if (p !== brRecords && p !== null || v === brRecords) return -1;
  const how = F.shape(v); if (how & TRAPS) return brKeys(v).length === brAllKeys(v).length ? how : -1;
  return how & HIDDEN && !brPids.has(v) ? -1 : how;
}
// What such a thing is on its way: its number, its place in the message, what it is, and if there is room what is in it.
// After that may come the length (`n`) and the names (`x`) of a list, and which properties are unusual (`o`). Most things
// are `EASY`: nothing about them is unusual, and after that only come the names of what is more than a number or the like.
const LIST = 1, BARE = 2, LOOSE = 4, PART = 8, FROZEN = 16, SHUT = 32, EASY = 64;
const brForm = v => brIsArray(v) ? LIST : brProto(v) === null ? BARE : 0;
const brGive = (v, res, c, depth, how) => { c ??= brShot(res); const o = { __p: c.n, __w: N.win, __i: brInst, v: brEasy(v, c, depth) ?? brTuple(v, c, depth, how), g: brSame(c.to) }; if (c.x !== undefined) o.x = c.x; return o; };
// The same as `brTuple`, for those that the engine can copy by itself.
function brEasy(v, c, depth) {
  let e = brPids.get(v); if (c.left <= 0 || depth > 10 || e !== undefined && (e.m === c.n || c.u !== 0 && e.u === c.u && e.to === c.to)) return undefined;
  const q = F.part(v, c.most); if (q === undefined) return undefined;
  if (e === undefined) { e = { id: ++brPid, m: 0, j: 0, to: 0, u: 0 }; brPids.set(v, e); }
  e.m = c.n; if (c.u !== 0) { e.u = c.u; e.to = c.to; }
  c.left -= q[0]; q[0] = e.id; c.l[q[1] = e.j = c.l.length] = v;
  if (q.length > 4) { const o = q[3], l = q[4]; for (let i = 0; i < l.length; i++) o[l[i]] = brItem(o[l[i]], c, depth + 1); }
  return q;
}
function brTuple(v, c, depth, how) {
  // `m` and `j`: where it was in which message; `to` and `u`: who has got what is in it, and in which turn.
  let e = brPids.get(v); if (e === undefined) { e = { id: ++brPid, m: 0, j: 0, to: 0, u: 0 }; brPids.set(v, e); }
  const kind = brForm(v); if (e.m === c.n) return [e.id, e.j, kind];
  e.m = c.n; const j = e.j = c.l.length; c.l[j] = v;
  // The other side does not need again what it has got in the same turn.
  if (depth > 10 || c.left <= 0 || c.u !== 0 && e.u === c.u && e.to === c.to) return [e.id, j, kind];
  if (c.u !== 0) { e.u = c.u; e.to = c.to; }
  return brInside(v, c, depth, how, [e.id, j, kind]);
}
function brInside(v, c, depth, how, q) {
  const from = c.f; c.f = 0;
  if (q[2] & LIST) {
    const n = v.length;
    if (how & HOLES) { const l = brNamesOf(v), k = []; for (let i = 0; i < l.length; i++) if (l[i] !== 'length') k[k.length] = l[i]; const more = { n }; q[2] |= LOOSE; q[3] = brProps(v, k, c, depth, true, more); q[4] = more; }
    else {
      let end = n - from > c.most ? from + c.most : n; const l = []; c.left -= end - from;
      for (let i = from; i < end; i++) { const x = v[i]; if (typeof x === 'number' || typeof x === 'string') { l[i - from] = x; continue; } c.row = v; c.at = i; l[i - from] = brItem(x, c, depth + 1); if (i - from >= c.few) end = i + 1; }
      q[3] = l; if (from > 0 || end < n) q[2] |= PART;
      if (q[2] & PART || how & NAMES) { const more = q[4] = { n }; if (how & NAMES) { const l = brNamesOf(v), k = []; for (let i = 0; i < l.length; i++) if (l[i] !== 'length' && brIndex(l[i]) < 0) k[k.length] = l[i]; more.x = brProps(v, k, c, depth, true, more); } }
    }
  } else {
    const l = how & HIDDEN ? brNamesOf(v) : brKeys(v), more = {}; if (l.length > c.most) { q[2] |= PART; return q; }
    c.left -= l.length; q[3] = brProps(v, l, c, depth, (how & (HIDDEN | UNUSUAL)) !== 0, more); if (more.o !== undefined) q[4] = more;
  }
  if (how & END) q[2] |= !(q[2] & PART) && brIsFrozen(v) ? FROZEN : SHUT;
  return q;
}
// What is unusual of a property: that it has a getter (1) or a setter (2), is not listed (4), cannot be written (8) or
// deleted (16). A getter runs when somebody asks for its property, and not before.
function brProps(v, names, c, depth, look, more) {
  const o = { __proto__: null };
  for (let i = 0; i < names.length; i++) {
    const k = names[i]; let x;
    if (look) {
      const d = brDesc(v, k); if (d === undefined) continue;
      const b = (d.get ? 1 : 0) | (d.set ? 2 : 0) | (d.enumerable ? 0 : 4) | (d.writable === false ? 8 : 0) | (d.configurable ? 0 : 16);
      if (b !== 0) (more.o ??= { __proto__: null })[k] = b; x = d.value;
    } else x = v[k];
    o[k] = brItem(x, c, depth + 1);
  }
  return o;
}
function brItem(x, c, depth) {
  if (typeof x !== 'object' || x === null) return typeof x === 'function' || typeof x === 'symbol' ? brPack(x, c.to, c) : x;
  const q = brEasy(x, c, depth); if (q !== undefined) return q;
  const how = brRefs.has(x) ? -1 : brKindOf(x); return how < 0 ? brPack(x, c.to, c, depth) : brTuple(x, c, depth, how);
}
// What goes to the window `to` and is of a third one: that has to know who else has it, so it writes that part itself. If its
// part is `bare` then nothing of the contents is in it. That of such a part always is, as two windows can have things that are
// in each other, and would ask one another for ever.
function brThird(me, to, bare, c) {
  const { st } = me; let v = c && c.ahead !== undefined ? c.ahead.get(me) : undefined; if (v !== undefined) { c.ahead.delete(me); return v; }
  // A list often has more of them, and to ask for one after the other takes long.
  const l = [me], t = [brAt(me)], row = c ? c.row : undefined;
  if (row !== undefined && brRefs.get(row[c.at]) === me) for (let i = c.at + 1; i < row.length && l.length < c.few && l.length < 1000; i++) {
    const x = row[i], o = typeof x === 'object' && x !== null ? brRefs.get(x) : undefined; if (o !== undefined && o.pid !== undefined && o.st === st && !o.over) { t[l.length] = brAt(o); l[l.length] = o; }
  }
  const r = brAsk(st.win, { op: 'share', i: st.inst, t, to, bare });
  if (r && r.ok && r.v[0] !== undefined) {
    if (l.length > 1) { c.ahead ??= brTable(); for (let i = 1; i < l.length; i++) if (l[i] !== me && r.v[i] !== undefined) c.ahead.set(l[i], r.v[i]); }
    return r.v[0];
  }
  // It is in trouble, or busy, but still has it.
  if (r && r.name) throw brFail(r); if (!r && N.winAlive(st.win)) throw brError('Error', 'The window of this object does not answer');
  brKeep(me);
}
const brAlong = (c, v) => { if (v.__p === undefined) return; const l = c.x ??= []; l[l.length] = [v.__w, v.__i, v.__p]; if (v.x !== undefined) { for (let i = 0; i < v.x.length; i++) l[l.length] = v.x[i]; v.x = undefined; } };
// The other window has nothing of these messages left.
const brLetGo = (z, from) => { if (z === true) { delete brHanded[from]; for (const k of brShots.keys()) if (brShots.get(k).to === from) brShots.delete(k); } else if (z.i === brInst) for (let i = 0; i < z.l.length; i++) { const c = brShots.get(z.l[i]); if (c !== undefined && c.to === from) brShots.delete(z.l[i]); } };
// Nobody has taken what was in such a request.
const brRefused = req => { const f = x => { if (x && x.__p !== undefined && x.__w === N.win) brShots.delete(x.__p); }; f(req.v); f(req.self); if (req.args) brEach(req.args, f); if (req.op === 'define') for (const k in req.v) f(req.v[k]); };
// What describes a property, for the window that is to have it.
const brDescribed = (d, win) => { const v = { __proto__: null }, l = brKeys(d); for (let i = 0; i < l.length; i++) v[l[i]] = brPack(d[l[i]], win); return v; };
// Sends something that needs no answer.
function brTell(win, req) {
  if (N.frameTell(win, req)) return;
  for (let i = 0; i < N.above.length; i++) if (N.ancestors[i] === N.origin()) N.frameTell(N.above[i], { op: 'via', win, req, tell: true });
}
// This document goes away. It has nothing of others any more, and whoever has something of it gets what is in it, for the
// last time.
function bequeath() {
  for (const w of brStates.keys()) { const st = brLive(brStates.get(w)); if (st !== undefined && st.holds.size > 0) brTell(w, { op: 'left', z: true }); }
  const by = { __proto__: null };
  for (const k of brShots.keys()) {
    const s = brShots.get(k), b = by[s.to] ??= { n: ++brShotNo, to: s.to, l: [], most: Infinity, left: 100000, few: Infinity, u: 0, f: 0, up: null, x: undefined, far: false };
    for (let i = 0; i < s.l.length; i++) { const e = brPids.get(s.l[i]); if (e.m !== b.n) { e.m = b.n; e.j = b.l.length; b.l[e.j] = s.l[i]; } }
  }
  for (const w in by) {
    const b = by[w], n = b.l.length, v = [];
    for (let i = 0; i < n && b.left > -100000; i++) try { const x = b.l[i]; v[v.length] = brInside(x, b, 0, F.shape(x), [brPids.get(x).id, i, brForm(x)]); } catch { }
    brTell(+w, { op: 'heirs', i: brInst, v, x: b.x });
  }
}

// ---- turns
// The turn that this window is in, and whether anything is known that only counts for that.
let brTurn = 1, brUsed = false, brNow;
// Things that scripts do not hold on to, like the one in `parent.list[i]`, stay until the end of the turn, or each of them
// would have to be asked for again.
const RECENT = 64; let brRecent = [], brAtRecent = 0;
const brStay = p => { brRecent[brAtRecent] = p; brAtRecent = (brAtRecent + 1) % RECENT; brUse(); return p; };
const brUse = () => { if (!brUsed) { brUsed = true; brSoon(brEnd); } return brNow; };
function brEnd() {
  if (!brUsed) return;
  const o = brNow; brUsed = false; brTurn++; brNow = { __proto__: brWrites }; brRecent = []; brAtRecent = 0;
  o.get = brReads.get; o.has = brReads.has; o.ownKeys = brReads.ownKeys; o.getOwnPropertyDescriptor = brReads.getOwnPropertyDescriptor; o.isExtensible = brReads.isExtensible;
}
// Whether no script runs over here if somebody reads or writes this property.
const brTame = brMap(WeakMap);
function brCalm(o, k, writes) {
  if (!writes && F.quiet(o, k)) return true;
  for (; o !== null; o = brProto(o)) {
    if (F.shape(o, true)) return false;
    const d = brDesc(o, k); if (d === undefined) continue;
    if (brOwns(d, 'value')) return true; if (writes) return false; if (d.get === undefined) return true;
    let t = brTame.get(d.get); if (t === undefined) brTame.set(d.get, t = brIs(/^function (?!bound )[^{]*\{\s*\[native code\]\s*\}$/, brApply(brText, d.get, []))); return t;
  }
  return true;
}
// What can make scripts run, unless the answer says that it has not (`q`). Of everything else it says so if it has (`s`).
const brLoud = { __proto__: null }; for (const k of ['winFn', 'cb', 'call', 'callFn', 'set', 'define', 'delete', 'event', 'react', 'take', 'lend', 'watch', 'unwatch', 'blame']) brLoud[k] = true;

// ---- having
// When the last thing of a message is gone here, the other window can let go of it as well. It hears that with the next
// question, or else after a while.
let brGone = { __proto__: null }, brGoneAt = 0;
const brRelease = (win, inst, n) => { let d = brGone[win]; if (d === undefined || d.i !== inst) d = brGone[win] = { i: inst, l: [] }; d.l[d.l.length] = n; if (!brGoneAt) brGoneAt = setTimeout(brTidy, 1000); };
const brTidy = () => { const l = brGone; brGoneAt = 0; brGone = { __proto__: null }; for (const w in l) brTell(+w, { op: 'left', z: l[w] }); };
const brLeft = new FinalizationRegistry(h => { const st = brLive(brStates.get(h.w)); if (st !== undefined && st.inst === h.i && !st.holds.delete(h.n)) return; brRelease(h.w, h.i, h.n); });
// All that has come in the same message holds on to the same object, and that to those of the messages in it (`also`). A
// script that runs for long goes through many of them, and nobody is told about the end of an object before it is done.
function brHold(st, n, x) {
  const old = st.holds.get(n), had = old === undefined ? undefined : brLive(old); if (had !== undefined) return brWith(had, x);
  const s = { n, w: st.win, also: null }; st.holds.set(n, new brWeak(s)); brApply(brRegister, brLeft, [s, { w: st.win, i: st.inst, n }]);
  if (st.holds.size > st.many) { for (const k of st.holds.keys()) if (brLive(st.holds.get(k)) === undefined) { st.holds.delete(k); brRelease(st.win, st.inst, k); } st.many = 2 * st.holds.size + 2000; }
  return brWith(s, x);
}
function brWith(s, x) { if (x !== undefined) for (let i = 0; i < x.length; i++) { const m = x[i]; (s.also ??= { __proto__: null })[m[0] + ':' + m[2]] ??= brHold(brState(m[0], m[1]), m[2]); } return s; }
// A message that nobody here needs.
const brWaste = (win, inst, v) => { brRelease(win, inst, v.__p); if (v.x !== undefined) for (let i = 0; i < v.x.length; i++) brRelease(v.x[i][0], v.x[i][1], v.x[i][2]); };
// The thing that a message is about, or something in it.
function brTaken(v, shot, held) {
  if (v.__w === N.win) { const c = v.__i === brInst ? brShots.get(v.__p) : undefined; return c && c.l[v.v === undefined ? v.j : v.v[1]]; }
  const st = brState(v.__w, v.__i), q = v.v; if (shot !== undefined && shot.n === v.__p && shot.w === v.__w) return brStand(st, q, shot, false);
  if (v.g !== undefined) brSure(st, v.g);
  const s = shot !== undefined && shot.also !== null ? shot.also[v.__w + ':' + v.__p] : undefined; if (s !== undefined) return brStand(st, q, s, false);
  if (held === undefined) {
    // Often that says nothing new.
    const p = brLive(st.plain.get(q[0])); if (p !== undefined) { const me = brRefs.get(p); if (me === undefined || me.still || me.turn === brTurn) { brWaste(st.win, st.inst, v); return p; } }
    return brStay(brStand(st, q, brHold(st, v.__p, v.x), false));
  }
  return brStand(st, q, held[v.__w + ':' + v.__p] = brHold(st, v.__p, v.x), false);
}
const brShare = st => { st.plain = brTable(); st.sweep = 1000; st.holds = brTable(); st.many = 2000; st.ask = st.room = st.names = 0; st.lists = st.records = undefined; st.had = st.old = st.added = st.will = null; st.none = undefined; st.sure = st.same = 0; st.kept = { __proto__: null }; return st; };
// The number that has come from there, see `brHanded`: `kept` has the functions that go with it.
const brSure = (st, n) => { st.sure = brTurn; if (n !== st.same) { st.same = n; st.kept = { __proto__: null }; } };
const brAt = me => ({ s: me.s.n, j: me.j });
// What lists and records of another window inherit from.
function brBase(st, list) {
  const o = list ? LISTS : RECORDS; let p = st.objs[o]; if (p) return p;
  p = st.objs[o] = brMakeProxy(st, { o }, list, false); brSetProto(p, list ? brBase(st, false) : null); if (list) st.lists = p; else st.records = p; return p;
}
// The stand-in for what has come as `q`. A window has a single one for each thing, as long as somebody has it. `over`: the
// window of the thing is gone.
function brStand(st, q, shot, over) {
  if (over && q.length < 4 && st.will !== null) q = st.will.get(q[0]) ?? q;
  const kind = q[2], w = st.plain.get(q[0]); let p = w === undefined ? undefined : brLive(w), me;
  if (p === undefined) {
    // What has come can become the target itself: nobody else has it.
    const list = (kind & LIST) !== 0, t = q.length > 3 && !over && !(kind & (PART | LOOSE)) ? q[3] : list ? [] : {}, base = kind & BARE ? null : (list ? st.lists : st.records) ?? brBase(st, list);
    // If there is nothing in it but values, and others of these, then it can be read at once.
    const l = q[4]; let ready = (kind & EASY) !== 0 && !over; if (ready && l !== undefined) for (let i = 0; i < l.length; i++) if (!brIsArray(t[l[i]])) { ready = false; break; }
    me = { __proto__: ready ? brUse() : brOld, pid: q[0], st, t, list, base, s: shot, j: q[1], turn: ready ? brTurn : 0 }; if (over) me.over = true;
    brSetProto(t, base); p = new Proxy(t, me); brRefs.set(p, me); st.plain.set(q[0], new brWeak(p));
    if (--st.sweep < 0) { for (const k of st.plain.keys()) if (!brLive(st.plain.get(k))) st.plain.delete(k); st.sweep = st.plain.size + 1000; }
    if (ready) { if (l !== undefined) for (let i = 0; i < l.length; i++) t[l[i]] = brStand(st, t[l[i]], shot, false); return p; }
  } else {
    me = brRefs.get(p); if (me === undefined || me.still || me.turn === brTurn && !over) return p;
    me.s = shot; me.j = q[1]; if (over) { me.over = true; me.turn = 0; brSetProto(me, brOld); }
  }
  // Something that was on its way when it was changed from here is not news.
  if (q.length > 3 && me.wrote !== brTurn) { me.next = q; me.from = shot; me.at = brTurn; if (!over) brUse(); }
  return p;
}
// Sees to it that the target has what is in the thing now.
function brFresh(me) {
  if (me.still || me.turn === brTurn) return;
  if (me.over) return brKeep(me);
  let q = me.at === brTurn ? me.next : undefined;
  // What can get nothing new has to keep all that it has, or it could not be put back.
  if (!brGrows(me.t) && (q === undefined || q[2] & PART)) return brAll(me);
  if (q === undefined) {
    // The more a script wants to know in one go, the more it gets.
    const { st } = me; if (st.ask !== brTurn) { brUse(); st.ask = brTurn; st.room = 256; } else if (st.room < 200000) st.room *= 8;
    q = brFetch(me, 0, 1024, st.room); if (q === null) return;
  }
  brFilled(me, q);
}
function brFilled(me, q) { brFill(me, q); me.turn = brTurn; me.asked = 0; if (!me.still) brSetProto(me, me.part ? brParts : brUse()); }
function brFetch(me, f, n, left, k) {
  const { st } = me; let r;
  // Something else may run here while this waits, and what comes is from before that.
  for (let i = 0; i < 3; i++) { brUse(); const was = brTurn; r = brAsk(st.win, { op: 'plain', i: st.inst, t: brAt(me), f, n, left, k }); if (was === brTurn || i === 2) break; if (r && r.ok) brWaste(st.win, st.inst, r.v); }
  if (me.still) return null;
  if (r && r.ok) { brSure(st, r.v.g); const s = me.s = me.from = brHold(st, r.v.__p, r.v.x), l = r.v.l; me.j = r.v.v[1]; for (let i = 0; i < l.length; i++) brStand(st, l[i], s, false); return r.v.v; }
  if (r && r.name) throw brFail(r);
  // A window that is only busy still has it.
  if (!r && N.winAlive(st.win)) { if (me.next !== undefined) brFill(me, me.next); me.turn = brTurn; if (!me.still) brSetProto(me, brUse()); } else brKeep(me);
  return null;
}
// Its window is gone. What that has said last may still be waiting to be heard. It is a thing of this window from now on, but
// stays the one that others from there have in them (`plain`).
const brOrphans = brMap(WeakMap);
function brKeep(me) {
  if (!me.gone && !me.over) N.frameHear();
  if (me.gone) return; me.gone = true;
  const { st, t } = me, p = brLive(st.plain.get(me.pid)), q = me.next ?? (st.will !== null ? st.will.get(me.pid) : undefined);
  if (q !== undefined && !me.still) brFill(me, q);
  me.still = true; brSetProto(me, brFree); if (p !== undefined) { brRefs.delete(p); brOrphans.set(p, me); }
  if (me.base === st.objs[LISTS]) brSetProto(t, brLists); else if (me.base === st.objs[RECORDS]) brSetProto(t, brRecords);
}
// What a proxy stands for: 1 for a list and 2 for a record, or 0 if it is not one of these.
function brShared(v) { const me = brRefs.get(v) ?? brOrphans.get(v); return me === undefined || me.pid === undefined ? 0 : me.list ? 1 : 2; }
// What a window has told about its things before it went.
function brInherit(req, from) {
  const st = brLive(brStates.get(from)); if (st === undefined || st.inst !== req.i) return;
  st.will = brTable(); for (let i = 0; i < req.v.length; i++) st.will.set(req.v[i][0], req.v[i]);
  const s = brWith({ n: 0, w: 0, also: null }, req.x);
  for (const k of st.plain.keys()) { const p = brLive(st.plain.get(k)), q = st.will.get(k); if (p !== undefined && q !== undefined) brStand(st, q, s, true); }
}
// The length of a list, and a property, also where that cannot be.
const brLong = (t, n) => { if (t.length !== n) brSet(t, 'length', n); }, brForce = (t, k, v) => { if (!brPut(t, k, brUsual(v))) brPut(t, k, { value: v }); };
// Puts what has come into the target. That inherits nothing from the other window meanwhile, or it would be asked.
function brFill(me, q) {
  const { t, list } = me, kind = q[2], c = q[3];
  if (c === t && !me.hard && !me.odd && (kind & EASY || q.length === 4 && !(kind & (FROZEN | SHUT)))) {
    // It has come as the target itself, and only what is in it has to be looked at.
    me.next = undefined; const l = q[4];
    if (list) { const { st, from, over } = me; for (let i = 0; i < t.length; i++) { const x = t[i]; if (typeof x === 'object' && x !== null) if (brIsArray(x)) { me.deep = true; t[i] = brStand(st, x, from, over); } else t[i] = brKid(me, x, i); } }
    else if (l !== undefined) for (let i = 0; i < l.length; i++) t[l[i]] = brKid(me, t[l[i]], l[i]);
    else if (!(kind & EASY)) for (const k of brKeys(t)) { const x = t[k]; if (typeof x === 'object' && x !== null) t[k] = brKid(me, x, k); }
    return;
  }
  const more = kind & EASY ? undefined : q[4], was = [], firm = !brGrows(t);
  me.next = undefined; me.part = (kind & PART) !== 0;
  if (kind & BARE) me.base = null; else if (me.base === null) me.base = brBase(me.st, list);
  if (!brSetProto(t, list ? brLists : null)) me.hard = true;
  // Things that only change their places stay what they are: `was` holds on to them.
  if (list) {
    const n = more ? more.n : c.length;
    if (me.deep) for (let i = 0; i < t.length; i++) was[i] = t[i];
    if (firm) brTrim(t, c, more && more.x); else if (me.odd || kind & LOOSE) { brLong(t, 0); brClear(me); }
    if (kind & LOOSE) brLay(me, c, more.o);
    else {
      if (t.length > c.length) brLong(t, c.length);
      if (me.hard) for (let i = 0; i < c.length; i++) brForce(t, i, brKid(me, c[i], i)); else for (let i = 0; i < c.length; i++) { const x = c[i]; if (typeof x === 'object' && x !== null) t[i] = brKid(me, x, i); else if (c !== t) t[i] = x; }
      if (more && more.x) brLay(me, more.x, more.o);
    }
    brLong(t, n);
  } else if (c === undefined) brClear(me);
  else {
    if (firm) brTrim(t, c); else if (c !== t) {
      const a = brNamesOf(t), b = brNamesOf(c); let same = !me.odd && a.length === b.length; for (let i = 0; i < a.length && same; i++) same = a[i] === b[i];
      // In the same order as well.
      if (!same) { if (!me.odd) for (let i = 0; i < a.length; i++) was[i] = t[a[i]]; for (let i = 0; i < a.length; i++) brDrop(t, a[i]); }
    }
    me.odd = false; brLay(me, c, more && more.o);
  }
  brSetProto(t, me.base);
  if (kind & FROZEN) { brFreeze(t); me.still = true; brSetProto(me, brFree); }
  me.shut = (kind & SHUT) !== 0; if (me.shut && !me.part) { brStill(t); me.hard = true; }
}
// Takes away what is not there any more.
const brTrim = (t, c, x) => { const l = brNamesOf(t); for (let i = 0; i < l.length; i++) if (l[i] !== 'length' && !brOwns(c, l[i]) && (x === undefined || !brOwns(x, l[i]))) brDrop(t, l[i]); };
// The names of a list, or all of a record.
const brClear = me => { const l = brNamesOf(me.t); for (let i = 0; i < l.length; i++) if (!me.list || l[i] !== 'length' && brIndex(l[i]) < 0) brDrop(me.t, l[i]); me.odd = false; };
function brLay(me, c, odd) {
  const { t, list } = me, l = brNamesOf(c), easy = !list && !me.hard; if (list) me.odd = true;
  for (let i = 0; i < l.length; i++) {
    const k = l[i], b = odd === undefined ? 0 : odd[k] | 0, x = b & 3 ? undefined : c[k], v = typeof x === 'object' && x !== null ? brKid(me, x, k) : x;
    if (b === 0) { if (!easy) brForce(t, k, v); else if (c !== t || v !== x) t[k] = v; continue; }
    me.odd = true; if (b & 16) me.hard = true; const d = { enumerable: !(b & 4), configurable: !(b & 16) };
    if (b & 3) { d.get = b & 1 ? () => brGetProp(me.st, brAt(me), k) : undefined; d.set = b & 2 ? v => { brSetProp(me.st, brAt(me), k, v); } : undefined; } else { d.value = v; d.writable = !(b & 8); }
    if (!brPut(t, k, d) && !(b & 3)) brPut(t, k, { value: v });
  }
}
const brIndex = k => { const i = k >>> 0; return `${i}` === k && i !== 4294967295 ? i : -1; };
// Something in it that is not just a number or the like. Of dates, maps and others there are copies, and the one here stays
// what a script has made of it until that over there is another.
function brKid(me, x, k) {
  if (typeof x !== 'object' || x === null) return x;
  if (brIsArray(x)) { me.deep = true; return brStand(me.st, x, me.from, me.over); }
  if (x.__dt === undefined && x.__re === undefined && x.__ta === undefined && x.__map === undefined && x.__set === undefined && x.__err === undefined) return brUnpack(x, me.from);
  const o = me.own !== null ? me.own.get(k) : undefined; if (o !== undefined && brAlike(o.x, x)) return o.v;
  const v = brUnpack(x, me.from); (me.own ??= brTable()).set(k, { x, v }); return v;
}
function brAlike(a, b) {
  if (typeof a !== 'object' || a === null || typeof b !== 'object' || b === null) return a === b || a !== a && b !== b;
  if (brIsArray(a)) { if (!brIsArray(b) || a.length !== b.length) return false; for (let i = 0; i < a.length; i++) if (!brAlike(a[i], b[i])) return false; return true; }
  // The same thing has the same number in every message.
  if (a.__p !== undefined || b.__p !== undefined) return a.v !== undefined && b.v !== undefined && a.v[0] === b.v[0];
  const l = brKeys(a); if (l.length !== brKeys(b).length) return false; for (let i = 0; i < l.length; i++) if (!brAlike(a[l[i]], b[l[i]])) return false; return true;
}
// A long list or a large record of which only a part has come: gets what is missing for `k`, and everything if that goes on.
function brMore(me, k) {
  const i = me.list ? brIndex(k) : 0; if (i < 0 || me.list && i >= me.t.length) return;
  if (++me.asked > (me.list ? 2 : 8)) return brAll(me);
  const q = brFetch(me, i, me.list && me.asked === 1 ? 128 : 1024, 8192, me.list ? undefined : k); if (q === null) return;
  const { t } = me, c = q[3]; brSetProto(t, me.list ? brLists : null);
  if (me.list) for (let j = 0; j < c.length; j++) t[i + j] = brKid(me, c[j], i + j); else brLay(me, c, q[4] && q[4].o);
  brSetProto(t, me.base);
}
const brAll = me => { const q = brFetch(me, 0, Infinity, 200000); if (q !== null) brFilled(me, q); };
// What its class has, from the window that it is of. Names that nobody there has added are known here: 1 for its own ones
// and 2 for what it inherits.
const brNames = { __proto__: null }; for (const [o, l] of [[LISTS, brLists], [RECORDS, brRecords]]) { brNames[o] = { __proto__: null }; for (const k of brNamesOf(brRecords)) brNames[o][k] = 2; for (const k of brNamesOf(l)) brNames[o][k] = 1; }
const brAdded = () => { const v = {}, f = (o, l) => { const n = brNamesOf(l); for (let i = 0; i < n.length; i++) if (brNames[o][n[i]] !== 1) v[n[i]] = 1; }; f(LISTS, brLists); f(RECORDS, brRecords); return v; };
function brKnown(me, k) {
  // Those of the last turn stay for one more, as most of them are asked for again.
  const { st } = me; if (st.names !== brTurn) { brUse(); st.names = brTurn; st.old = st.had; st.had = { __proto__: null }; st.added = null; st.none = undefined; }
  const n = brNames[me.id][k]; if (n !== undefined) return n;
  if (st.added === null) { const r = brAsk(st.win, { op: 'added', i: st.inst }); st.added = r && r.ok && r.v || NIL; }
  return brOwns(st.added, k) ? 2 : 0;
}
function brInherited(me, k, r) {
  // `JSON.stringify` asks everything for the same.
  if (k === me.st.none && me.st.names === brTurn) return undefined;
  if (typeof k === 'symbol') return k === brIter && me.id === LISTS ? brValues : undefined;
  if (k === '__proto__') return brProto(r); if (brKnown(me, k) === 0) { me.st.none = k; return undefined; }
  const { st } = me, { had } = st, n = me.id + k; if (n in had) return had[n];
  // One that has been got before is still the same if the other window has said so in this turn.
  if (st.sure === brTurn && n in st.kept) return had[n] = st.kept[n];
  const q = brAsk(st.win, { op: 'get', i: st.inst, t: me.t, k }); if (q && q.h !== undefined) { brSure(st, q.h); return had[n] = st.kept[n] = brVal(q); }
  // Without that window it is what every list has.
  return had[n] = q && (q.ok || q.name) ? brVal(q) : brSee(me.id === LISTS ? brLists : brRecords, k);
}
// Whether `x` is of the class `Array` or `Object` of that window.
function brOfThere(st, x) {
  const id = st.home === 'Array' ? LISTS : st.home === 'Object' ? RECORDS : 0; if (id === 0 || typeof x !== 'object' || x === null) return false;
  for (x = brProto(x); x !== null; x = brProto(x)) { const r = brRefs.get(x); if (r !== undefined && r.id === id && r.win === st.win) return true; } return false;
}

// ---- traps. `this` is what the proxy is about.
const brNone = { __proto__: null };
// Asks for a change over there. What it says is null if the thing is an ordinary object by now.
function brChange(me, req) {
  if (me.at === brTurn && me.next !== undefined) brFresh(me);
  const { st } = me; if (me.over) brKeep(me); if (me.gone) return null;
  req.i = st.inst; req.t = brAt(me); const r = brAsk(st.win, req);
  if (r && r.name) throw brFail(r); if (!r || !r.ok) { if (r || !N.winAlive(st.win)) brKeep(me); return null; }
  me.wrote = brTurn; me.next = undefined; return r;
}
const brWorn = me => { if (!me.still) { me.turn = 0; brSetProto(me, brOld); } };
const brWrites = {
  __proto__: null,
  set(t, k, v, r) {
    // Symbols of another window are others, so these stay here.
    if (typeof k === 'symbol') return brPut(t, k, brUsual(v));
    // An object that inherits from it gets a property of its own.
    if (r !== brLive(this.st.plain.get(this.pid))) return brSet(brNone, k, v, r);
    const a = brChange(this, { op: 'set', k, v: brPack(v, this.st.win) }); if (a === null) return brSet(t, k, v, r);
    if (a.v && a.q && this.turn === brTurn && !this.hard) brPut(t, k, brOwns(t, k) ? { value: v } : brUsual(v)); else brWorn(this);
    return a.v;
  },
  defineProperty(t, k, d) {
    if (typeof k === 'symbol') return brPut(t, k, d);
    const a = brChange(this, { op: 'define', k, v: brDescribed(d, this.st.win) }); if (a === null) return brPut(t, k, d);
    // The engine wants the target to have what cannot be deleted.
    if (a.v && d.configurable === false) { this.hard = true; brPut(t, k, d); } brWorn(this); return a.v;
  },
  deleteProperty(t, k) {
    if (typeof k === 'symbol') return brDrop(t, k);
    const a = brChange(this, { op: 'delete', k }); if (a === null) return brDrop(t, k);
    // The engine wants it to be gone here as well.
    if (a.v) brDrop(t, k); if (!a.v || !a.q || this.turn !== brTurn) brWorn(this); return a.v;
  },
  preventExtensions(t) { const a = brChange(this, { op: 'end' }); if (a === null) return brStill(t); if (a.v) { brWorn(this); brFresh(this); if (this.part) brAll(this); brStill(t); this.hard = true; } return a.v; },
  setPrototypeOf(t, p) { const a = brChange(this, { op: 'set', k: '__proto__', v: brPack(p, this.st.win) }); brWorn(this); this.base = p; return brSetProto(t, p) && a !== null; },
};
const brReads = {
  __proto__: null,
  get(t, k, r) { if (typeof k === 'symbol') return brSee(t, k, r); brFresh(this); return this.get === undefined ? brSee(t, k, r) : this.get(t, k, r); },
  has(t, k) { if (typeof k === 'symbol') return brThere(t, k); brFresh(this); return this.has === undefined ? brThere(t, k) : this.has(t, k); },
  ownKeys(t) { brFresh(this); return this.ownKeys === undefined ? brAllKeys(t) : this.ownKeys(t); },
  getOwnPropertyDescriptor(t, k) { if (typeof k === 'symbol') return brDesc(t, k); brFresh(this); return this.getOwnPropertyDescriptor === undefined ? brDesc(t, k) : this.getOwnPropertyDescriptor(t, k); },
  isExtensible(t) { brFresh(this); if (this.part && this.shut) brAll(this); return brGrows(t); },
};
// What is known of a stand-in before anything has happened to it.
const brAtFirst = { next: undefined, from: undefined, at: 0, wrote: 0, part: false, asked: 0, still: false, shut: false, gone: false, over: false, own: null, odd: false, hard: false, deep: false };
// Before anything is known; when only a part has come; and when it is an ordinary object.
const brOld = { __proto__: brWrites, get: brReads.get, has: brReads.has, ownKeys: brReads.ownKeys, getOwnPropertyDescriptor: brReads.getOwnPropertyDescriptor, isExtensible: brReads.isExtensible }, brFree = { __proto__: null }, brParts = {
  __proto__: brWrites, isExtensible: brReads.isExtensible,
  get(t, k, r) { if (this.turn !== brTurn) return brApply(brReads.get, this, [t, k, r]); if (typeof k !== 'symbol' && !brOwns(t, k)) brMore(this, k); return brSee(t, k, r); },
  has(t, k) { if (this.turn !== brTurn) return brApply(brReads.has, this, [t, k]); if (typeof k !== 'symbol' && !brOwns(t, k)) brMore(this, k); return brThere(t, k); },
  ownKeys(t) { if (this.turn !== brTurn) return brApply(brReads.ownKeys, this, [t]); brAll(this); return brAllKeys(t); },
  getOwnPropertyDescriptor(t, k) { if (this.turn !== brTurn) return brApply(brReads.getOwnPropertyDescriptor, this, [t, k]); if (typeof k !== 'symbol' && !brOwns(t, k)) brMore(this, k); return brDesc(t, k); },
};
for (const o of [brWrites, brFree]) for (const k of brKeys(brAtFirst)) o[k] = brAtFirst[k];
brNow = { __proto__: brWrites };

// ---- functions of the language
// These change a list, which is best done where it is: in one go, so that two windows can do it at the same time.
const brGrowers = brMap(Map); for (const k of ['push', 'pop', 'shift', 'unshift', 'splice', 'reverse', 'fill', 'copyWithin', 'sort']) brGrowers.set('Array.prototype.' + k, brLists[k]);
// Does that for `list`, if `f` is one of them. Says nothing if it has to be done here.
function brGrow(me, home, f, args) {
  // The order that a script of this window wants is found out here.
  if (brGrowers.get(home) !== f || !me.list || f === brGrowers.get('Array.prototype.sort') && args.length > 0 && args[0] !== undefined) return undefined;
  if (me.at === brTurn && me.next !== undefined) brFresh(me);
  const { st } = me; if (me.over) brKeep(me); if (me.still) return undefined;
  const was = me.turn === brTurn && !me.odd && !me.hard, r = brAsk(st.win, { op: 'winFn', i: st.inst, fn: { o: 0 }, home, isNew: false, self: { __p: me.s.n, __w: st.win, __i: st.inst, j: me.j }, args: brEach(args, x => brPack(x, st.win)) });
  if (!r || !r.ok) { if (r && r.name) return r; if (r || !N.winAlive(st.win)) brKeep(me); return undefined; }
  me.wrote = brTurn; me.next = undefined;
  if (r.q && was && me.turn === brTurn) { brSetProto(me.t, brLists); try { brApply(f, me.t, args); } finally { brSetProto(me.t, me.base); } } else brWorn(me);
  return r;
}
// What these give is new, and nobody else has it: so it goes to whoever has asked for it.
const brNew = brMap(WeakMap); for (const [o, l] of [[Object, 'getOwnPropertyDescriptor getOwnPropertyDescriptors getOwnPropertyNames getOwnPropertySymbols keys values entries fromEntries'], [Reflect, 'getOwnPropertyDescriptor ownKeys'], [Array, 'from of'], [brLists, 'splice slice map filter concat flat flatMap'], [String.prototype, 'split match']]) for (const k of l.split(' ')) if (o[k]) brNew.set(o[k], true);
function brGift(v, res) {
  const how = typeof v !== 'object' || v === null || brRefs.has(v) ? -1 : brKindOf(v); if (how < 0 || how & HOLES) return brPack(v, res);
  const c = brShot(res); let o;
  if (brIsArray(v)) o = brEach(v, x => brPack(x, res, c, 1));
  else { o = {}; const l = brKeys(v); for (let i = 0; i < l.length; i++) { if (brWords[l[i]] === true) return brPack(v, res); o[l[i]] = brPack(v[l[i]], res, c, 1); } }
  if (c.l.length === 0) brShots.delete(c.n); return o;
}

// ---- errors
// What a script throws goes on in the window that has called it. There it is an error of that window with the same words,
// and the error itself once it is back where it comes from. Anything else that is thrown is what it is. When nodes go from
// window to window (`own`) it is the browser that asks, and what a script gets is an error of the window that it has called.
const brFaults = brMap(Map), brSource = brMap(WeakMap); let brFault = 0;
function brThrown(e, calls, own = false) {
  const dom = e instanceof DOMException; if (!dom && !(e instanceof Error)) return { ok: false, name: 'Error', message: '', x: [brPack(e, true)] };
  const out = { ok: false, name: e.name ? String(e.name) : 'Error', message: String(e.message), calls };
  let from = brSource.get(e); if (own) from = undefined; else if (from === undefined) { from = [N.win, brInst, ++brFault]; brSource.set(e, from); brFaults.set(brFault, e); if (brFaults.size > 100) brFaults.delete(brFaults.keys().next().value); }
  if (from !== undefined) out.e = from; if (!dom && !brOwns(brErrors, out.name)) out.own = true;
  const l = brKeys(e); if (l.length > 0 && l.length < 20) { out.more = []; for (let i = 0; i < l.length; i++) out.more[i] = [l[i], brPack(brOwnValue(e, l[i]), true)]; }
  return out;
}
// The other half: what to throw here. `st`: the window whose function has been called, or null for one of this window.
function brFail(r, st) {
  if (r.x !== undefined) return brUnpack(r.x[0]);
  const mine = r.e !== undefined && r.e[0] === N.win && r.e[1] === brInst ? brFaults.get(r.e[2]) : undefined; if (mine !== undefined) return mine;
  const e = brError(r.own ? 'Error' : r.name, r.message, r.calls); if (r.own) hide(e, 'name', r.name); if (r.e !== undefined) brSource.set(e, r.e);
  if (r.more !== undefined) for (let i = 0; i < r.more.length; i++) brPut(e, r.more[i][0], brUsual(brUnpack(r.more[i][1])));
  return st === null ? e : brClassed(e, r.e !== undefined ? r.e[0] : st && st.win);
}
// An error is of the class of the window that has made it.
function brClassed(e, win) {
  if (win !== undefined && win !== N.win) try {
    const st = brState(win), all = st.fails ??= { __proto__: null }, name = e instanceof DOMException ? 'DOMException' : brKeys(brErrors).find(k => brProto(e) === brErrors[k].prototype); if (name === undefined) return e;
    if (!all[name]) { const C = windowOf(win)[name]; if (typeof C !== 'function') return e; all[name] = Object.create(brProto(e), { constructor: { value: C, writable: true, configurable: true } }); }
    brSetProto(e, all[name]);
  } catch { }
  return e;
}
// The browser has called `f`, and nobody is there to catch `e`: the window that `f` is of hears about it.
function reportOf(f, e) {
  const from = brBack.has(f) ? brSource.get(e) : undefined, r = from && (from[0] !== N.win || from[1] !== brInst) ? brAsk(from[0], { op: 'blame', i: from[1], n: from[2] }) : null;
  if (!r || !r.ok) report(e);
}

// ---- answering
function brAnswer(req, from) {
  if (req.op === 'left') { brLetGo(req.z, from); return { ok: true }; }
  if (req.op === 'heirs') { brInherit(req, from); return { ok: true }; }
  if (req.i !== brInst) return { ok: false };
  if (req.op === 'added') return { ok: true, v: brAdded() };
  if (req.op === 'blame') { const e = brFaults.get(req.n); if (e === undefined) return { ok: false }; report(e); return { ok: true }; }
  // Somebody gives these to a third window, which has to know them here.
  if (req.op === 'share') {
    const c = brShot(req.to, 1024, req.t.length > 1 ? 4096 : 512); c.far = true; if (req.bare) c.left = 0;
    const v = brEach(req.t, t => { const o = brTarget(t); return o === undefined ? undefined : brPack(o, req.to, c); }); if (c.l.length === 0) brShots.delete(c.n); return { ok: true, v };
  }
  const o = brTarget(req.t), how = o === undefined ? 0 : F.shape(o); if (o === undefined) return { ok: false };
  const c = brShot(true, req.n, req.left), e = brPids.get(o), l = []; c.f = req.f;
  if (req.f === 0 && req.n === 1024 && req.k === undefined && c.u !== 0 && e.u === c.u && e.to === from) { brLost[from] = ((brLost[from] ?? 0) + 1) % 1000000; c.u = brTurnOf(from); if (c.left > 2048) c.left = 2048; }
  e.u = 0;
  const v = brTuple(o, c, 0, how);
  if (req.k !== undefined && v[2] & PART) { const more = {}; v[3] = brProps(o, brOwns(o, req.k) ? [req.k] : NIL, c, 0, true, more); v[4] = more; }
  // Whoever goes through a list of such things wants the next ones as well, or those before.
  const s = brShots.get(req.t.s).l, sent = x => { const e = brPids.get(x); return e.u === c.u && e.to === c.to; }, also = x => { l[l.length] = brEasy(x, c, 1) ?? brTuple(x, c, 1, F.shape(x)); };
  if (req.left > 256 && c.u !== 0) for (let j = req.t.j, by = j + 1 < s.length && !sent(s[j + 1]) ? 1 : -1; c.left > 0;) { j += by; if (j < 0 || j >= s.length || sent(s[j])) break; also(s[j]); }
  // The same if they have gone there one by one.
  if (req.left > 2048 && c.u !== 0) for (let n = req.t.s + 1, none = 0; n < c.n && none < 100 && c.left > 0; n++) { const m = brShots.get(n); if (m === undefined || m.to !== from) { none++; continue; } for (let i = 0; i < m.l.length && c.left > 0; i++) if (!sent(m.l[i])) also(m.l[i]); }
  return { ok: true, v: { __p: c.n, v, l, x: c.x, g: brSame(from) } };
}
