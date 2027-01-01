// ---------------------------------------------------------------- IndexedDB
// The databases are elsewhere (`src/idb`): this asks for things by number, and hands out the answers in the order
// in which they were asked for. All of it is made when a script wants something of it for the first time.
let idbAll = null;
const idb = () => idbAll || (idbAll = idbMake());
for (const k of 'IDBCursor IDBCursorWithValue IDBDatabase IDBFactory IDBIndex IDBKeyRange IDBObjectStore IDBOpenDBRequest IDBRecord IDBRequest IDBTransaction IDBVersionChangeEvent indexedDB'.split(' ')) Object.defineProperty(G, k, {
  get() { const v = idb().all[k]; if (k !== 'indexedDB') hide(G, k, v); return v; },
  set: k === 'indexedDB' ? undefined : v => { Object.defineProperty(G, k, { value: v, writable: true, enumerable: true, configurable: true }); }, enumerable: k === 'indexedDB', configurable: true,
});
// How things are stored that are no plain objects: a name and what belongs to it, and back again. These are on
// the disks of users: a name and what comes with it never changes its meaning, only new names can come.
// For keys of `crypto` that is what a key consists of: { type, name, ext, uses, b, hash, bits, curve, e }.
const idbWhole = b => b.byteLength === b.buffer.byteLength ? b.buffer : b.slice().buffer;
const idbKeyParts = v => { if (typeof cryptoKeyOf === 'function') { const k = cryptoKeyOf(v); if (!k) return null; const { shown, list, ...o } = k; return o; } const b = keyBytes.get(v); return b && v.algorithm.name === 'HMAC' ? { type: v.type, name: 'HMAC', ext: v.extractable, uses: [...v.usages], b: copyBuf(b), hash: v.algorithm.hash.name, bits: v.algorithm.length } : null; };
const idbForms = {
  bigint: [v => typeof v === 'bigint' && [v.toString(16)], l => l[0][0] === '-' ? -BigInt('0x' + l[0].slice(1)) : BigInt('0x' + l[0])],
  map: [v => v instanceof Map && [...Map.prototype.entries.call(v)].flat(), (l, m) => { if (!l) return new Map(); for (let i = 0; i < l.length; i += 2) m.set(l[i], l[i + 1]); return m; }],
  set: [v => v instanceof Set && [...Set.prototype.values.call(v)], (l, s) => { if (!l) return new Set(); for (let i = 0; i < l.length; i++) s.add(l[i]); return s; }],
  regexp: [v => v instanceof RegExp && [v.source, v.flags], l => new RegExp(l[0], l[1])],
  file: [v => v instanceof File && [v.type, idbWhole(blobNow(v)), v.name, v.lastModified], l => { const f = new File([], l[2], { type: l[0], lastModified: l[3] }); f._b = new Uint8Array(l[1]); return f; }],
  blob: [v => v instanceof Blob && [v.type, idbWhole(blobNow(v))], l => { const f = new Blob([], { type: l[0] }); f._b = new Uint8Array(l[1]); return f; }],
  dom: [v => v instanceof DOMException && [v.message, v.name], l => build.dom(l[0], l[1])],
  error: [v => v instanceof Error && [String(v.name), String(v.message), String(v.stack)], l => build.error(l[0], l[1], l[2])],
  object: [v => (v instanceof Boolean || v instanceof Number || v instanceof String || v instanceof BigInt) && [v.valueOf()], l => Object(l[0])],
  image: [v => v instanceof ImageData && [idbWhole(v.data), v.width, v.height], l => new ImageData(new Uint8ClampedArray(l[0]), l[1], l[2])],
  key: [v => { const k = idbKeyParts(v); return k && [k]; }, l => typeof newCryptoKey === 'function' ? newCryptoKey(l[0]) : cryptoKey(l[0].type, { name: l[0].name, hash: { name: l[0].hash }, length: l[0].bits }, l[0].ext, l[0].uses, l[0].b)],
  handle: [v => v instanceof FileSystemHandle && [v._dir, [...v._way]], l => ownHandle(l[0], [...l[1]])],
  view: [() => null, l => new DataView(l[0], l[1], l[2])],
};
// `bad`: the native side knows already that this cannot be stored, unless it stands for something of another window.
let idbWho = '';
function idbOut(v, bad) {
  if (bad) { const kind = brShared(v); if (kind !== 0) return kind; }
  if (!bad && (typeof v === 'object' || typeof v === 'bigint')) {
    for (const k in idbForms) { const l = idbForms[k][0](v); if (l) { l.unshift(k); return l; } }
    if (v[I] === undefined && !hasOwn(v, S) && !(v instanceof EventTarget) && !fixed.some(C => v instanceof C)) return undefined;
  }
  throw new DOMException(`${idbWho}${bad ? '#<Object>' : typeof v === 'object' ? `${v[Symbol.toStringTag] || v.constructor && v.constructor.name || 'An'} object` : String(v).slice(0, 80)} could not be cloned.`, 'DataCloneError');
}
const idbIn = (k, l, made) => idbForms[k][1](l, made);
function idbUsage() {
  if (!N.iStart()) return Promise.reject(new TypeError('The operation is not supported.'));
  return idb().question('usage').then(([usage, quota]) => ({ quota, usage, usageDetails: usage ? { indexedDB: usage } : {} }));
}

function idbMake() {
  const BACK = 1, ONCE = 2, VALUES = 4, ALL = 8, LOWER_OPEN = 16, UPPER_OPEN = 32;
  const DOMStringList = listType('DOMStringList'); def(DOMStringList.prototype, { contains(s) { return Array.prototype.includes.call(this, `${s}`); } }); Object.defineProperty(DOMStringList.prototype, Symbol.toStringTag, { value: 'DOMStringList', configurable: true });
  if (!('DOMStringList' in G)) hide(G, 'DOMStringList', DOMStringList);
  const names = l => listOf(DOMStringList, [...l].sort());
  const err = (name, text) => new DOMException(text, name);
  const no = (at, name, text) => err(name, `Failed to execute '${at[1]}' on '${at[0]}': ${text}`);
  const need = (at, a, n) => { if (a.length < n) throw new TypeError(`Failed to execute '${at[1]}' on '${at[0]}': ${n} argument${n > 1 ? 's' : ''} required, but only ${a.length} present.`); };
  const whole = (at, v, most, what) => { const n = Math.trunc(+v); if (!(n >= 0 && n <= most)) throw new TypeError(`Failed to execute '${at[1]}' on '${at[0]}': ${Number.isFinite(+v) ? `Value is outside the '${what}' value range.` : `Value is not of type '${what}'.`}`); return n; };
  const illegal = () => { throw new TypeError('Illegal constructor'); };
  const make = (C, s) => { const o = Object.create(C.prototype); o[S] = s; return o; };

  // Requests that wait for an answer, connections and transactions, by their numbers.
  let last = BASE;
  const reqs = new Map(), conns = new Map(), txs = new Map(), questions = new Map();
  const question = what => new Promise((ok, no) => { questions.set(last = after(last), [ok, no]); N.iTell(what, last, false); });

  // ---- one thing after the other: functions, and transactions of which the next request is answered
  let work = [], at = 0, called = false;
  const soon = f => { work.push(f); if (!called) { called = true; N.iSoon(); } };
  function run() {
    called = false;
    const end = N.now() + 8;
    while (at < work.length) {
      const f = work[at++];
      if (typeof f === 'function') f(); else next(f);
      if (N.now() > end) break;
    }
    if (at === work.length) { work = []; at = 0; } else { if (at > 1000) { work.splice(0, at); at = 0; } if (!called) { called = true; N.iSoon(); } }
  }
  const hears = (o, type) => { const l = o[L]; return l !== undefined && l[type] !== undefined && l[type].length > 0; };
  // Sends an event through a request, its transaction and its database. Returns 1 if it was cancelled, and 2 if a listener has thrown something.
  function send(ev, way) {
    const s = ev[S], type = s.type, was = threw;
    s.trusted = true; s.target = way[0]; s.way = way;
    outside(() => {
      for (let i = way.length - 1; i > 0 && !s.stop; i--) if (hears(way[i], type)) { s.phase = 1; fire(way[i], ev, true); }
      for (let i = 0; i < way.length && !s.stop && (i === 0 || s.bubbles); i++) if (hears(way[i], type)) { s.phase = i ? 3 : 2; fire(way[i], ev, false, i === 0); }
    });
    s.phase = 0; s.cur = null; s.way = null; s.stop = s.now = false;
    return threw > was ? 2 : s.prevented ? 1 : 0;
  }
  const news = (o, type, oldVersion, newVersion) => send(new IDBVersionChangeEvent(type, { oldVersion, newVersion }), [o]);

  // ---- requests
  const done = (q, what) => { if (q.state !== 'done') throw err('InvalidStateError', `Failed to read the '${what}' property from 'IDBRequest': The request has not finished.`); };
  class IDBRequest extends EventTarget {
    constructor() { illegal(); }
    get result() { const q = this[S]; done(q, 'result'); if (q.make) { const f = q.make; q.make = null; q.result = f(); } return q.result; }
    get error() { const q = this[S]; done(q, 'error'); return q.error; }
    get source() { return this[S].source; }
    get transaction() { const t = this[S].tx; return t ? t.t : null; }
    get readyState() { return this[S].state; }
  }
  class IDBOpenDBRequest extends IDBRequest { }
  const request = (C, source, tx) => { const q = { r: null, n: last = after(last), state: 'pending', result: undefined, make: null, error: null, source, tx, ready: false, cur: null, got: null, step: null }; q.r = make(C, q); reqs.set(q.n, q); return q; };
  const place = (tx, source) => { const q = request(IDBRequest, source, tx); tx.q.push(q); return q; };
  const answer = q => { q.ready = true; reqs.delete(q.n); work.push(q.tx); };
  // Hands out the next answer, if it is there.
  function next(tx) {
    const q = tx.q[tx.h];
    if (q === undefined || !q.ready) return;
    if (++tx.h === tx.q.length) { tx.q = []; tx.h = 0; } else if (tx.h > 1000) { tx.q.splice(0, tx.h); tx.h = 0; }
    if (tx.h < tx.q.length && tx.q[tx.h].ready) work.push(tx);
    q.state = 'done'; q.ready = false;
    if (q.step) q.step();
    const type = q.error === null ? 'success' : 'error';
    let r = 0;
    if (hears(q.r, type) || hears(tx.t, type) || hears(tx.d.d, type)) {
      tx.active = tx.state === 'open';
      r = send(new Event(type, type === 'error' ? { bubbles: true, cancelable: true } : undefined), [q.r, tx.t, tx.d.d]);
      tx.active = false;
    }
    if (tx.state === 'done') return;
    if (r === 2 && tx.state === 'open') abort(tx, err('AbortError', 'Uncaught exception in event handler.'));
    else if (type === 'error' && r === 0) abort(tx, q.error);
    else settle(tx);
  }

  // ---- transactions
  class IDBTransaction extends EventTarget {
    constructor() { illegal(); }
    get db() { return this[S].d.d; } get mode() { return this[S].mode; } get durability() { return this[S].durability; } get error() { return this[S].error; }
    get objectStoreNames() { const t = this[S]; return names(t.up ? t.d.stores.keys() : t.scope); }
    objectStore(name) {
      const on = ['IDBTransaction', 'objectStore'], t = this[S]; need(on, arguments, 1); name = `${name}`;
      if (t.state === 'done') throw no(on, 'InvalidStateError', 'The transaction has finished.');
      const s = t.up || t.scope.includes(name) ? t.d.stores.get(name) : undefined;
      if (!s) throw no(on, 'NotFoundError', 'The specified object store was not found.');
      return storeOf(t, s);
    }
    commit() {
      const t = this[S]; if (!t.active) throw no(['IDBTransaction', 'commit'], 'InvalidStateError', t.state === 'done' ? 'The transaction has finished.' : 'The transaction is not active.');
      t.active = false; t.state = 'committing'; N.iTell('commit', t.n, t.h === t.q.length);
    }
    abort() {
      const t = this[S]; if (t.state !== 'open') throw no(['IDBTransaction', 'abort'], 'InvalidStateError', 'The transaction has finished.');
      abort(t, null);
    }
  }
  // Those that a running script has just made.
  let fresh = [];
  function begin(d, n, mode, scope, durability, up) {
    // `w` counts what it has written, `q` and `h` are its requests and where the next one is.
    const tx = { t: null, n, d, mode, scope, durability, up, active: true, state: 'open', error: null, q: [], h: 0, w: 0, stores: new Map(), kept: null, made: null };
    tx.t = make(IDBTransaction, tx); txs.set(n, tx); d.txs.add(tx);
    return tx;
  }
  function rest() { const l = fresh; fresh = []; for (const tx of l) { tx.active = false; settle(tx); } }
  // A transaction is complete when nobody can want anything of it any more.
  function settle(tx) {
    if (tx.active || tx.h < tx.q.length || tx.state === 'done') return;
    tx.state = 'committing'; N.iTell('commit', tx.n, true);
  }
  function abort(tx, error, gone) {
    if (tx.state === 'done') return;
    if (!gone) N.iTell('abort', tx.n, false);
    tx.state = 'done'; tx.active = false; tx.error = error;
    if (tx.up) back(tx);
    const l = tx.q.slice(tx.h); tx.q = []; tx.h = 0;
    for (const q of l) {
      reqs.delete(q.n); q.ready = false;
      soon(() => { q.state = 'done'; q.result = undefined; q.make = null; q.error = err('AbortError', 'The transaction was aborted, so the request cannot be fulfilled.'); send(new Event('error', { bubbles: true, cancelable: true }), [q.r, tx.t, tx.d.d]); });
    }
    soon(() => over(tx, 'abort'));
  }
  function over(tx, type) {
    const { d, up } = tx;
    if (tx.h < tx.q.length) return soon(() => over(tx, type));
    tx.state = 'done'; tx.active = false; txs.delete(tx.n); d.txs.delete(tx);
    if (up) d.up = null;
    send(new Event(type, { bubbles: type === 'abort' }), [tx.t, d.d]);
    if (!up) return;
    reqs.delete(up.n);
    soon(() => {
      up.tx = null;
      const e = type === 'abort' ? 'Version change transaction was aborted in upgradeneeded event handler.' : d.closed ? 'The connection was closed.' : null;
      if (e === null) { send(new Event('success'), [up.r]); return; }
      d.closed = true; conns.delete(d.n); up.result = undefined; up.error = err('AbortError', e);
      send(new Event('error', { bubbles: true, cancelable: true }), [up.r]);
    });
  }
  // What stores there were before an upgrade.
  const keepAll = d => [...d.stores.values()].map(s => [s, s.name, [...s.xs.values()].map(x => [x, x.name])]);
  function back(tx) {
    const d = tx.d; d.version = tx.kept.version; for (const s of tx.made) { s.gone = true; if (s.xs) s.xs = new Map(); }
    d.stores = new Map(tx.kept.map(([s, name, xs]) => { s.name = name; s.gone = false; s.xs = new Map(xs.map(([x, name]) => { x.name = name; x.gone = false; return [name, x]; })); return [name, s]; }));
  }

  // ---- databases
  const pathOf = v => v === null || v === undefined ? null : typeof v === 'object' && typeof v[Symbol.iterator] === 'function' ? [...v].map(v => `${v}`) : `${v}`;
  const oneGood = p => p === '' || /^[\p{ID_Start}$_][\p{ID_Continue}$\u200c\u200d]*(?:\.[\p{ID_Start}$_][\p{ID_Continue}$\u200c\u200d]*)*$/u.test(p);
  const goodPath = p => Array.isArray(p) ? p.length > 0 && p.every(oneGood) : oneGood(p);
  const upgrade = (d, on) => {
    if (!d.up) throw no(on, 'InvalidStateError', 'The database is not running a version change transaction.');
    return live(d.up, on);
  };
  const live = (tx, on) => { if (!tx.active) throw no(on, 'TransactionInactiveError', tx.state === 'done' ? 'The transaction has finished.' : 'The transaction is not active.'); return tx; };
  class IDBDatabase extends EventTarget {
    constructor() { illegal(); }
    get name() { return this[S].name; } get version() { return this[S].version; } get objectStoreNames() { return names(this[S].stores.keys()); }
    close() { const d = this[S]; if (d.closed) return; d.closed = true; conns.delete(d.n); N.iTell('close', d.n, false); }
    transaction(stores, mode = 'readonly', o) {
      const on = ['IDBDatabase', 'transaction'], d = this[S]; need(on, arguments, 1);
      const l = typeof stores === 'object' && stores !== null && typeof stores[Symbol.iterator] === 'function' ? [...new Set([...stores].map(v => `${v}`))] : [`${stores}`], how = o === undefined || o === null || o.durability === undefined ? 'default' : String(o.durability);
      mode = `${mode}`;
      if (!['readonly', 'readwrite', 'versionchange'].includes(mode)) throw new TypeError(`Failed to execute 'transaction' on 'IDBDatabase': The provided value '${mode}' is not a valid enum value of type IDBTransactionMode.`);
      if (!['default', 'strict', 'relaxed'].includes(how)) throw new TypeError(`Failed to execute 'transaction' on 'IDBDatabase': Failed to read the 'durability' property from 'IDBTransactionOptions': The provided value '${how}' is not a valid enum value of type IDBTransactionDurability.`);
      if (d.up) throw no(on, 'InvalidStateError', 'A version change transaction is running.');
      if (d.closed) throw no(on, 'InvalidStateError', 'The database connection is closing.');
      if (!l.length) throw no(on, 'InvalidAccessError', 'The storeNames parameter was empty.');
      const ids = l.map(k => { const s = d.stores.get(k); if (!s) throw no(on, 'NotFoundError', 'One of the specified object stores was not found.'); return s.id; });
      if (mode === 'versionchange') throw new TypeError("Failed to execute 'transaction' on 'IDBDatabase': The mode provided ('versionchange') is not one of 'readonly' or 'readwrite'.");
      const tx = begin(d, last = after(last), mode, l, how, null);
      N.iBegin(tx.n, d.n, mode === 'readwrite', how === 'strict', ids); N.iFresh(); fresh.push(tx);
      return tx.t;
    }
    createObjectStore(name, o) {
      const on = ['IDBDatabase', 'createObjectStore'], d = this[S]; need(on, arguments, 1); name = `${name}`;
      const path = o ? pathOf(o.keyPath) : null, auto = !!(o && o.autoIncrement), tx = upgrade(d, on);
      if (path !== null && !goodPath(path)) throw no(on, 'SyntaxError', 'The keyPath option is not a valid key path.');
      if (d.stores.has(name)) throw no(on, 'ConstraintError', 'An object store with the specified name already exists.');
      if (auto && (path === '' || Array.isArray(path))) throw no(on, 'InvalidAccessError', 'The autoIncrement option was set but the keyPath option was empty or an array.');
      const s = { id: d.next++, name, path, auto, xs: new Map(), gone: false };
      d.stores.set(name, s); tx.made.push(s); N.iAddStore(tx.n, s.id, N.iKey(name, brShared), path, auto);
      return storeOf(tx, s);
    }
    deleteObjectStore(name) {
      const on = ['IDBDatabase', 'deleteObjectStore'], d = this[S]; need(on, arguments, 1);
      const tx = upgrade(d, on), s = d.stores.get(name = `${name}`);
      if (!s) throw no(on, 'NotFoundError', 'The specified object store was not found.');
      s.gone = true; d.stores.delete(name); tx.w++; N.iDrop(tx.n, s.id, false);
    }
  }
  const dbOf = (n, name, version, defs) => {
    const d = { d: null, n, name, version, next: defs.next, closed: false, up: null, txs: new Set(), stores: new Map(defs.stores.map(s => [s.name, { ...s, gone: false, xs: new Map(s.xs.map(x => [x.name, { ...x, gone: false }])) }])) };
    d.d = make(IDBDatabase, d); conns.set(n, d);
    return d;
  };

  // ---- ranges of keys
  const bare = { l: undefined, u: undefined, how: 0 };
  const keyOr = (on, v) => { const k = N.iKey(v, brShared); if (!k) throw no(on, 'DataError', 'The parameter is not a valid key.'); return k; };
  class IDBKeyRange {
    constructor() { illegal(); }
    get lower() { const r = this[S]; return 'lv' in r ? r.lv : r.lv = N.iUnkey(r.l); } get upper() { const r = this[S]; return 'uv' in r ? r.uv : r.uv = N.iUnkey(r.u); }
    get lowerOpen() { return !!(this[S].how & LOWER_OPEN); } get upperOpen() { return !!(this[S].how & UPPER_OPEN); }
    includes(key) {
      const on = ['IDBKeyRange', 'includes'], r = this[S]; need(on, arguments, 1); const k = keyOr(on, key);
      const a = r.l ? N.iCmp(k, r.l) : 1, b = r.u ? N.iCmp(k, r.u) : -1;
      return (a > 0 || a === 0 && !(r.how & LOWER_OPEN)) && (b < 0 || b === 0 && !(r.how & UPPER_OPEN));
    }
    static only(v) { const on = ['IDBKeyRange', 'only']; need(on, arguments, 1); const k = keyOr(on, v); return make(IDBKeyRange, { l: k, u: k, how: 0 }); }
    static lowerBound(v, open) { const on = ['IDBKeyRange', 'lowerBound']; need(on, arguments, 1); return make(IDBKeyRange, { l: keyOr(on, v), u: undefined, how: (open ? LOWER_OPEN : 0) | UPPER_OPEN }); }
    static upperBound(v, open) { const on = ['IDBKeyRange', 'upperBound']; need(on, arguments, 1); return make(IDBKeyRange, { l: undefined, u: keyOr(on, v), how: (open ? UPPER_OPEN : 0) | LOWER_OPEN }); }
    static bound(a, b, ao, bo) {
      const on = ['IDBKeyRange', 'bound']; need(on, arguments, 2); const l = keyOr(on, a), u = keyOr(on, b), c = N.iCmp(l, u);
      if (c > 0) throw no(on, 'DataError', 'The lower key is greater than the upper key.');
      if (c === 0 && (ao || bo)) throw no(on, 'DataError', 'The lower key and upper key are equal and one of the bounds is open.');
      return make(IDBKeyRange, { l, u, how: (ao ? LOWER_OPEN : 0) | (bo ? UPPER_OPEN : 0) });
    }
  }
  const rangeOf = (on, v, must) => {
    if (v === undefined || v === null) { if (must) throw no(on, 'DataError', 'No key or key range specified.'); return bare; }
    if (v instanceof IDBKeyRange) return v[S];
    const k = keyOr(on, v); return { l: k, u: k, how: 0 };
  };

  // ---- stores and indexes
  // A handle has the transaction, what it is about, and the store; for a store both are the same.
  const storeOf = (tx, s) => { let h = tx.stores.get(s); if (!h) tx.stores.set(s, h = { h: null, tx, x: s, s, xs: new Map(), path: undefined }).get(s).h = make(IDBObjectStore, h); return h.h; };
  const indexOf = (h, x) => { let i = h.xs.get(x); if (!i) h.xs.set(x, i = { h: null, tx: h.tx, x, s: h.s, path: undefined }).get(x).h = make(IDBIndex, i); return i.h; };
  function check(h, on, write) {
    if (h.x.gone || h.s.gone) throw no(on, 'InvalidStateError', h.x === h.s ? 'The object store has been deleted.' : 'The index or its object store has been deleted.');
    live(h.tx, on);
    if (write && h.tx.mode === 'readonly') throw no(on, 'ReadOnlyError', 'The transaction is read-only.');
    return h;
  }
  // Always the same list, but not for others.
  const pathIn = h => h.path === undefined ? h.path = Array.isArray(h.x.path) ? [...h.x.path] : h.x.path : h.path;
  const xid = h => h.x === h.s ? 0 : h.x.id;
  const dirs = { next: 0, nextunique: ONCE, prev: BACK, prevunique: BACK | ONCE };
  const dirOf = (on, v) => { v = v === undefined ? 'next' : String(v); if (!Object.hasOwn(dirs, v)) throw new TypeError(`Failed to execute '${on[1]}' on '${on[0]}': The provided value '${v}' is not a valid enum value of type IDBCursorDirection.`); return v; };
  // `get` and the like. `what`: 0 the key, 1 the key in the store, 2 the value.
  function one(h, on, a, what) {
    need(on, a, 1); check(h, on); const r = rangeOf(on, a[0], true), q = place(h.tx, h.h);
    q.got = (b, far) => { if (b.byteLength) q.make = () => N.iRead(b, 0, what, far, 0, idbIn); };
    N.iGet(h.tx.n, q.n, h.s.id, xid(h), r.l, r.u, r.how | (what === 2 ? VALUES : 0), 1, 0, null);
    return q.r;
  }
  const isKeyLike = v => v === null || typeof v !== 'object' || v instanceof IDBKeyRange || v instanceof Date || Array.isArray(v) || v instanceof ArrayBuffer || ArrayBuffer.isView(v);
  // What 3: everything about each.
  function many(h, on, a, what) {
    let [range, count, dir] = a; if (what !== 3 && count !== undefined) whole(on, count, 0xffffffff, 'unsigned long'); const o = what === 3 || !isKeyLike(range) && range !== undefined ? range || {} : null;
    if (o) ({ query: range, count, direction: dir } = o);
    const most = count === undefined ? 0 : whole(on, count, 0xffffffff, 'unsigned long'), how = dirs[dirOf(on, o ? dir : undefined)];
    check(h, on); const r = rangeOf(on, range, false), q = place(h.tx, h.h), parts = [];
    q.got = (b, far, more) => {
      parts.push([b, far]);
      if (!more) q.make = () => { const l = []; for (const [b, far] of parts) for (const v of what === 3 ? records(b, far) : N.iAll(b, what, far, idbIn)) l.push(v); return l; };
    };
    N.iGet(h.tx.n, q.n, h.s.id, xid(h), r.l, r.u, r.how | how | ALL | (what >= 2 ? VALUES : 0), most || 0xffffffff, 0, null);
    return q.r;
  }
  class IDBRecord { constructor() { illegal(); } get key() { return this[S].key; } get primaryKey() { return this[S].prime; } get value() { return this[S].value; } }
  const records = (b, far) => { const l = [], i = N.iItems(b); for (let k = 0; k < i.length; k += 2) l.push(make(IDBRecord, { key: keyIn(b, i[k], 0), prime: keyIn(b, i[k], 1), value: N.iRead(b, i[k], 2, far, i[k + 1], idbIn) })); return l; };
  function countOf(h, on, a) { check(h, on); const r = rangeOf(on, a[0], false), q = place(h.tx, h.h); N.iCount(h.tx.n, q.n, h.s.id, xid(h), r.l, r.u, r.how); return q.r; }
  function rename(h, name, has, set) {
    const on = [h.x === h.s ? 'IDBObjectStore' : 'IDBIndex', 'name'], tx = h.tx, bad = (n, t) => err(n, `Failed to set the 'name' property on '${on[0]}': ${t}`); name = `${name}`;
    if (!tx.up) throw bad('InvalidStateError', 'The database is not running a version change transaction.');
    if (h.x.gone || h.s.gone) throw bad('InvalidStateError', h.x === h.s ? 'The object store has been deleted.' : 'The index or its object store has been deleted.');
    if (!tx.active) throw bad('TransactionInactiveError', tx.state === 'done' ? 'The transaction has finished.' : 'The transaction is not active.');
    if (name === h.x.name) return;
    if (has(name)) throw bad('ConstraintError', `An ${h.x === h.s ? 'object store' : 'index'} with the specified name already exists.`);
    set().delete(h.x.name); h.x.name = name; set().set(name, h.x); N.iName(tx.n, h.x.id, h.x !== h.s, N.iKey(name, brShared));
  }
  function store(h, on, value, key, add, cur) {
    const { tx, s } = h, inline = s.path !== null;
    if (inline && key !== undefined && !cur) throw no(on, 'DataError', 'The object store uses in-line keys and the key parameter was provided.');
    if (!inline && !s.auto && key === undefined) throw no(on, 'DataError', 'The object store uses out-of-line keys and has no key generator and the key parameter was not provided.');
    let k = cur ? key : key === undefined ? undefined : keyOr(on, key);
    // Getters in the value cannot use the transaction.
    tx.active = false; idbWho = `Failed to execute '${on[1]}' on '${on[0]}': `;
    try { N.iPack(value, idbOut, inline && s.auto && !cur ? s.path : null); } finally { tx.active = tx.state === 'open'; }
    live(tx, on);
    if (inline) {
      const f = N.iFind(s.path);
      if (cur) { if (typeof f === 'number' || N.iCmp(f, key)) throw no(on, 'DataError', "The effective object store of this cursor uses in-line keys and evaluating the key path of the value parameter results in a different value than the cursor's effective key."); }
      else if (f === 1) throw no(on, 'DataError', s.auto ? 'A generated key could not be inserted into the value.' : "Evaluating the object store's key path did not yield a value.");
      else if (f === 2) throw no(on, 'DataError', "Evaluating the object store's key path yielded a value that is not a valid key.");
      else k = f === 3 ? undefined : f;
    }
    tx.w++;
    const q = place(tx, cur || h.h); N.iPut(tx.n, q.n, s.id, add, k);
    return q.r;
  }
  function remove(tx, source, s, r) { tx.w++; const q = place(tx, source); N.iRemove(tx.n, q.n, s.id, r.l, r.u, r.how); return q.r; }
  class IDBObjectStore {
    constructor() { illegal(); }
    get name() { return this[S].x.name; } set name(v) { const h = this[S], d = h.tx.d; rename(h, v, k => d.stores.has(k), () => d.stores); }
    get keyPath() { return pathIn(this[S]); } get autoIncrement() { return this[S].x.auto; } get transaction() { return this[S].tx.t; } get indexNames() { const { s } = this[S]; return names(s.gone ? [] : s.xs.keys()); }
    put(v, key) { const on = ['IDBObjectStore', 'put']; need(on, arguments, 1); return store(check(this[S], on, true), on, v, key, false); }
    add(v, key) { const on = ['IDBObjectStore', 'add']; need(on, arguments, 1); return store(check(this[S], on, true), on, v, key, true); }
    delete(r) { const on = ['IDBObjectStore', 'delete']; need(on, arguments, 1); const h = check(this[S], on, true); return remove(h.tx, this, h.s, rangeOf(on, r, true)); }
    clear() { const h = check(this[S], ['IDBObjectStore', 'clear'], true); h.tx.w++; const q = place(h.tx, this); N.iClear(h.tx.n, q.n, h.s.id); return q.r; }
    get(r) { return one(this[S], ['IDBObjectStore', 'get'], arguments, 2); }
    getKey(r) { return one(this[S], ['IDBObjectStore', 'getKey'], arguments, 1); }
    getAll(r, n) { return many(this[S], ['IDBObjectStore', 'getAll'], arguments, 2); }
    getAllKeys(r, n) { return many(this[S], ['IDBObjectStore', 'getAllKeys'], arguments, 1); }
    getAllRecords(o) { return many(this[S], ['IDBObjectStore', 'getAllRecords'], arguments, 3); }
    count(r) { return countOf(this[S], ['IDBObjectStore', 'count'], arguments); }
    openCursor(r, d) { return openCursor(this[S], ['IDBObjectStore', 'openCursor'], arguments, VALUES); }
    openKeyCursor(r, d) { return openCursor(this[S], ['IDBObjectStore', 'openKeyCursor'], arguments, 0); }
    index(name) {
      const on = ['IDBObjectStore', 'index'], h = this[S]; need(on, arguments, 1);
      if (h.s.gone) throw no(on, 'InvalidStateError', 'The object store has been deleted.'); if (h.tx.state === 'done') throw no(on, 'InvalidStateError', 'The transaction has finished.');
      const x = h.s.xs.get(`${name}`); if (!x) throw no(on, 'NotFoundError', 'The specified index was not found.');
      return indexOf(h, x);
    }
    createIndex(name, path, o) {
      const on = ['IDBObjectStore', 'createIndex'], h = this[S], { tx, s } = h; need(on, arguments, 2); name = `${name}`; path = pathOf(path) ?? `${path}`;
      const unique = !!(o && o.unique), many = !!(o && o.multiEntry);
      if (!tx.up) throw no(on, 'InvalidStateError', 'The database is not running a version change transaction.');
      check(h, on);
      if (s.xs.has(name)) throw no(on, 'ConstraintError', 'An index with the specified name already exists.');
      if (!goodPath(path)) throw no(on, 'SyntaxError', 'The keyPath argument contains an invalid key path.');
      if (many && Array.isArray(path)) throw no(on, 'InvalidAccessError', 'The keyPath argument was an array and the multiEntry option is true.');
      const x = { id: tx.d.next++, name, path, unique, many, gone: false };
      s.xs.set(name, x); tx.made.push(x); N.iAddIndex(tx.n, s.id, x.id, N.iKey(name, brShared), path, unique, many);
      return indexOf(h, x);
    }
    deleteIndex(name) {
      const on = ['IDBObjectStore', 'deleteIndex'], h = this[S], { tx, s } = h; need(on, arguments, 1); name = `${name}`;
      if (!tx.up) throw no(on, 'InvalidStateError', 'The database is not running a version change transaction.');
      check(h, on); const x = s.xs.get(name); if (!x) throw no(on, 'NotFoundError', 'The specified index was not found.');
      x.gone = true; s.xs.delete(name); tx.w++; N.iDrop(tx.n, x.id, true);
    }
  }
  class IDBIndex {
    constructor() { illegal(); }
    get name() { return this[S].x.name; } set name(v) { const h = this[S], s = h.s; rename(h, v, k => s.xs.has(k), () => s.xs); }
    get objectStore() { const h = this[S]; return storeOf(h.tx, h.s); } get keyPath() { return pathIn(this[S]); } get multiEntry() { return this[S].x.many; } get unique() { return this[S].x.unique; }
    get(r) { return one(this[S], ['IDBIndex', 'get'], arguments, 2); }
    getKey(r) { return one(this[S], ['IDBIndex', 'getKey'], arguments, 1); }
    getAll(r, n) { return many(this[S], ['IDBIndex', 'getAll'], arguments, 2); }
    getAllKeys(r, n) { return many(this[S], ['IDBIndex', 'getAllKeys'], arguments, 1); }
    getAllRecords(o) { return many(this[S], ['IDBIndex', 'getAllRecords'], arguments, 3); }
    count(r) { return countOf(this[S], ['IDBIndex', 'count'], arguments); }
    openCursor(r, d) { return openCursor(this[S], ['IDBIndex', 'openCursor'], arguments, VALUES); }
    openKeyCursor(r, d) { return openCursor(this[S], ['IDBIndex', 'openKeyCursor'], arguments, 0); }
  }

  // ---- cursors
  // The next records come before they are asked for, more and more of them, as long as the transaction writes nothing.
  function openCursor(h, on, a, values) {
    const dir = dirOf(on, a[1]); check(h, on); const r = rangeOf(on, a[0], false), tx = h.tx, q = place(tx, h.h);
    const c = { c: null, q, h, r, dir, how: r.how | dirs[dir] | values, most: 4, list: null, on: false, b: null, at: 0, far: null, first: 0, key: undefined, prime: undefined, value: undefined };
    c.c = make(values ? IDBCursorWithValue : IDBCursor, c); q.cur = c;
    fetchTo(c, 0, null);
    return q.r;
  }
  function fetchTo(c, skip, where) {
    const { q, h, r } = c, w = h.tx.w, most = c.most;
    q.got = (b, far, more) => { const i = N.iItems(b); c.list = { b, far, i, at: 0, w, end: !more && i.length / 2 < most }; q.step = () => stand(c); };
    N.iGet(h.tx.n, q.n, h.s.id, xid(h), r.l, r.u, c.how, most, skip, where);
  }
  function stand(c) {
    const l = c.list, k = l.at * 2; c.key = c.prime = c.value = undefined; c.q.step = null;
    if (k < l.i.length) { c.on = true; c.b = l.b; c.far = l.far; c.at = l.i[k]; c.first = l.i[k + 1]; c.q.result = c.c; } else { c.on = false; c.b = null; c.q.result = null; }
  }
  const keyIn = (b, at, what) => N.iRead(b, at, what, null, 0, null), rawKey = (c, at) => N.iRaw(c.list.b, at, 0), rawPrime = (c, at) => N.iRaw(c.list.b, at, 1);
  // Goes on: by so many, or to a key, and then to one of the store.
  function move(c, by, key, prime) {
    const { q, h } = c, tx = h.tx, l = c.list; c.on = false; q.state = 'pending'; q.result = undefined; q.make = null; q.n = last = after(last); tx.q.push(q);
    if (l.w === tx.w) {
      const sign = c.how & BACK ? -1 : 1; let k = l.at + by;
      if (key) while (k * 2 < l.i.length) { const d = N.iCmp(rawKey(c, l.i[k * 2]), key) * sign; if (d > 0 || d === 0 && (!prime || N.iCmp(rawPrime(c, l.i[k * 2]), prime) * sign >= 0)) break; k++; }
      if (k * 2 < l.i.length || l.end) { l.at = k; q.step = () => stand(c); q.ready = true; soon(tx); return; }
      c.most = Math.min(c.most * 4, 256);
    } else c.most = 1;
    reqs.set(q.n, q); fetchTo(c, by - 1, [rawKey(c, c.at), xid(h) ? rawPrime(c, c.at) : undefined, key, prime]);
  }
  const onCursor = (c, on, write) => {
    live(c.h.tx, on);
    if (write && c.h.tx.mode === 'readonly') throw no(on, 'ReadOnlyError', 'The record may not be ' + write + ' inside a read-only transaction.');
    if (c.h.x.gone || c.h.s.gone) throw no(on, 'InvalidStateError', "The cursor's source or effective object store has been deleted.");
    if (!c.on) throw no(on, 'InvalidStateError', 'The cursor is being iterated or has iterated past its end.');
    if (write && !(c.how & VALUES)) throw no(on, 'InvalidStateError', 'The cursor is a key cursor.');
  };
  const wrongWay = (on, back) => no(on, 'DataError', back ? "The parameter is greater than or equal to this cursor's position." : "The parameter is less than or equal to this cursor's position.");
  class IDBCursor {
    constructor() { illegal(); }
    get source() { return this[S].h.h; } get direction() { return this[S].dir; } get request() { return this[S].q.r; }
    get key() { const c = this[S]; return c.b === null ? undefined : c.key === undefined ? c.key = keyIn(c.b, c.at, 0) : c.key; }
    get primaryKey() { const c = this[S]; return c.b === null ? undefined : c.prime === undefined ? c.prime = keyIn(c.b, c.at, 1) : c.prime; }
    continue(key) {
      const on = ['IDBCursor', 'continue'], c = this[S], back = c.how & BACK; onCursor(c, on); let k = null;
      if (key !== undefined) { k = keyOr(on, key); const d = N.iCmp(k, rawKey(c, c.at)); if (back ? d >= 0 : d <= 0) throw wrongWay(on, back); }
      move(c, 1, k, null);
    }
    advance(n) {
      const on = ['IDBCursor', 'advance'], c = this[S]; need(on, arguments, 1); n = whole(on, n, 0xffffffff, 'unsigned long'); if (!n) throw new TypeError("Failed to execute 'advance' on 'IDBCursor': A count argument with value 0 (zero) was supplied, must be greater than 0.");
      onCursor(c, on); move(c, n, null, null);
    }
    continuePrimaryKey(key, prime) {
      const on = ['IDBCursor', 'continuePrimaryKey'], c = this[S], back = c.how & BACK; need(on, arguments, 2); live(c.h.tx, on);
      if (c.h.x.gone || c.h.s.gone) throw no(on, 'InvalidStateError', "The cursor's source or effective object store has been deleted.");
      if (!xid(c.h)) throw no(on, 'InvalidAccessError', "The cursor's source is not an index."); if (c.how & ONCE) throw no(on, 'InvalidAccessError', "The cursor's direction is not 'next' or 'prev'.");
      onCursor(c, on); const k = keyOr(on, key), p = keyOr(on, prime), d = N.iCmp(k, rawKey(c, c.at)) || N.iCmp(p, rawPrime(c, c.at));
      if (back ? d >= 0 : d <= 0) throw wrongWay(on, back);
      move(c, 1, k, p);
    }
    update(v) { const on = ['IDBCursor', 'update'], c = this[S]; need(on, arguments, 1); onCursor(c, on, 'updated'); return store(c.h, on, v, rawPrime(c, c.at), false, this); }
    delete() { const on = ['IDBCursor', 'delete'], c = this[S]; onCursor(c, on, 'deleted'); const k = rawPrime(c, c.at); return remove(c.h.tx, this, c.h.s, { l: k, u: k, how: 0 }); }
  }
  class IDBCursorWithValue extends IDBCursor { get value() { const c = this[S]; return c.b === null ? undefined : c.value === undefined ? c.value = N.iRead(c.b, c.at, 2, c.far, c.first, idbIn) : c.value; } }

  // ---- the beginning of it all
  const IDBVersionChangeEvent = evClass('IDBVersionChangeEvent', Event, { oldVersion: 0, newVersion: null });
  const start = on => { if (!N.iStart()) throw no(on, 'SecurityError', 'access to the Indexed Database API is denied in this context.'); };
  class IDBFactory {
    constructor() { illegal(); }
    open(name, version) {
      const on = ['IDBFactory', 'open']; need(on, arguments, 1); name = `${name}`;
      if (version !== undefined && whole(on, version, Number.MAX_SAFE_INTEGER, 'unsigned long long') === 0) throw new TypeError("Failed to execute 'open' on 'IDBFactory': The version provided must not be 0.");
      start(on); const q = request(IDBOpenDBRequest, null, null); q.name = name;
      N.iOpen(q.n, N.iKey(name, brShared), version === undefined ? undefined : Math.trunc(+version));
      return q.r;
    }
    deleteDatabase(name) { const on = ['IDBFactory', 'deleteDatabase']; need(on, arguments, 1); name = `${name}`; start(on); const q = request(IDBOpenDBRequest, null, null); N.iDelete(q.n, N.iKey(name, brShared)); return q.r; }
    async databases() { start(['IDBFactory', 'databases']); return (await question('list')).map(([name, version]) => ({ name, version })); }
    cmp(a, b) { const on = ['IDBFactory', 'cmp']; need(on, arguments, 2); return N.iCmp(keyOr(on, a), keyOr(on, b)); }
  }
  const indexedDB = make(IDBFactory, {});
  addHandlers(IDBRequest.prototype, ['success', 'error']); addHandlers(IDBOpenDBRequest.prototype, ['blocked', 'upgradeneeded']);
  addHandlers(IDBTransaction.prototype, ['abort', 'complete', 'error']); addHandlers(IDBDatabase.prototype, ['abort', 'close', 'error', 'versionchange']);

  // What the databases say. Whatever is not about a request in a transaction has its turn after what came before.
  const heard = {
    open(n, version, defs) { const q = reqs.get(n); if (!q) return; reqs.delete(n); q.state = 'done'; q.result = dbOf(n, q.name, version, defs).d; send(new Event('success'), [q.r]); },
    upgrade(n, [old, version], defs) {
      const q = reqs.get(n); if (!q) return; const d = dbOf(n, q.name, version, defs), tx = begin(d, n, 'versionchange', [], 'default', q);
      tx.kept = keepAll(d); tx.kept.version = old; tx.made = []; d.up = tx; q.tx = tx; q.state = 'done'; q.result = d.d;
      const r = news(q.r, 'upgradeneeded', old, version); tx.active = false;
      if (r === 2) abort(tx, err('AbortError', 'Uncaught exception in event handler.')); else settle(tx);
    },
    blocked(n, old, version) { const q = reqs.get(n); if (q) news(q.r, 'blocked', old, version); },
    version(n, old, version) { const d = conns.get(n); if (!d || d.closed) return; news(d.d, 'versionchange', old, version); if (!d.closed) N.iTell('told', n, false); },
    deleted(n, old) { const q = reqs.get(n); if (!q) return; reqs.delete(n); q.state = 'done'; news(q.r, 'success', old, null); },
    failed(n, name, text) { const q = reqs.get(n); if (!q) return; reqs.delete(n); q.state = 'done'; q.error = err(name, text); send(new Event('error', { bubbles: true, cancelable: true }), [q.r]); },
    done(n) { const tx = txs.get(n); if (tx && tx.state !== 'done') over(tx, 'complete'); },
    aborted(n, name, text) { const tx = txs.get(n); if (tx) abort(tx, err(name, text), true); },
    closed(n) { const d = conns.get(n); if (!d) return; d.closed = true; conns.delete(n); for (const tx of d.txs) abort(tx, err('AbortError', 'The database is gone.'), true); soon(() => send(new Event('close'), [d.d])); },
  };
  function came(l) {
    for (let i = 0; i < l.length; i += 4) {
      const what = l[i], n = l[i + 1], x = l[i + 2], y = l[i + 3], q = reqs.get(n), m = asked.get(n);
      if (m !== undefined) { work.push(() => m(what, x, y)); continue; }
      if (what === 'listed' || what === 'usage') { const w = questions.get(n); questions.delete(n); if (w) w[0](what === 'usage' ? [x, y] : x); }
      else if (q === undefined || q.tx === null || q.tx.up === q) { const f = heard[what]; if (f) work.push(() => f(n, x, y)); }
      // A cursor asks for the rest when it is there.
      else if (what === 'some' && q.cur === null) q.got(x, y, true);
      else {
        if (what === 'key') q.make = () => N.iUnkey(x); else if (what === 'got' || what === 'some') q.got(x, y, what === 'some'); else if (what === 'count') q.result = x; else if (what === 'failed') q.error = err(x, y);
        answer(q);
      }
    }
    run();
  }

  // ---- databases of the browser itself (`cache.js`), which no page can name: functions instead of objects and events
  // `asked`: who hears what is said about a number.
  const asked = new Map(), number = f => { asked.set(last = after(last), f); return last; };
  const mine = {
    // `define(make)` says what stores there are: `make(name, { keyPath, autoIncrement }, [[index, path, unique]])`.
    open: (name, define) => new Promise((ok, bad) => {
      const d = { n: 0, stores: {}, closed: false, runs: new Set() }, keep = s => { d.stores[s.name] = { id: s.id, auto: s.auto, path: s.path, xs: Object.fromEntries(s.xs.map(x => [x.name, x.id])) }; };
      d.n = number((what, x, y) => {
        if (what === 'open') { y.stores.forEach(keep); ok(d); }
        else if (what === 'upgrade') {
          let next = y.next;
          define((name, o, xs) => {
            const s = { id: next++, name, path: o.keyPath || null, auto: !!o.autoIncrement, xs: xs.map(([name, path, unique]) => ({ id: next++, name, path, unique: !!unique })) };
            N.iAddStore(d.n, s.id, N.iKey(name, brShared), s.path, s.auto); for (const x of s.xs) N.iAddIndex(d.n, s.id, x.id, N.iKey(x.name, brShared), x.path, x.unique, false); keep(s);
          });
          N.iTell('commit', d.n, true);
        } else if (what === 'done') ok(d);
        else if (what === 'version') N.iTell('told', d.n, false);
        else if (what === 'failed' || what === 'aborted' || what === 'closed') { d.closed = true; asked.delete(d.n); const e = what === 'closed' ? err('AbortError', 'The database is gone.') : err(x, y); bad(e); for (const end of [...d.runs]) end(e); }
      });
      N.iOpenOwn(d.n, name, 1);
    }),
    // Everything that `f` and what it calls ask for is one transaction. It is over when nothing of it is left.
    run: (d, write, stores, f) => new Promise((ok, bad) => {
      if (d.closed) throw err('AbortError', 'The database is gone.');
      let left = 0, over = false; const l = new Set();
      const end = e => { if (over) return; over = true; d.runs.delete(end); asked.delete(n); for (const q of l) asked.delete(q); if (e) bad(e); else ok(); };
      const n = number((what, x, y) => { if (what === 'done') end(); else if (what === 'aborted') end(err(x, y)); });
      const go = f => { try { f(); if (!left && !over) N.iTell('commit', n, true); } catch (e) { if (!over) N.iTell('abort', n, false); end(e); } };
      const ask = then => { left++; const q = number((what, x, y) => { if (what === 'some') return then(what, x, y); asked.delete(q); l.delete(q); left--; go(() => { if (then && what !== 'failed') then(what, x, y); }); }); l.add(q); return q; };
      const key = v => N.iKey(v, brShared), to = name => d.stores[name];
      const t = {
        all(name, index, k, then) { const s = to(name), r = []; k = k === null ? undefined : key(k); N.iGet(n, ask((what, b, far) => { for (const v of N.iAll(b, 2, far, idbIn)) r.push(v); if (what !== 'some') then(r); }), s.id, index === null ? 0 : s.xs[index], k, k, k ? ALL | VALUES : ALL | VALUES | LOWER_OPEN | UPPER_OPEN, 0xffffffff, 0, null); },
        get(name, k, then) { k = key(k); N.iGet(n, ask((what, b, far) => { if (b.byteLength) then(N.iRead(b, 0, 2, far, 0, idbIn)); }), to(name).id, 0, k, k, VALUES, 1, 0, null); },
        put(name, v, then) { const s = to(name); N.iPack(v, idbOut, s.auto && s.path ? s.path : null); const k = s.path ? N.iFind(s.path) : undefined; N.iPut(n, ask((what, x) => { if (then) then(N.iUnkey(x)); }), s.id, false, typeof k === 'object' ? k : undefined); },
        remove(name, k) { k = key(k); N.iRemove(n, ask(null), to(name).id, k, k, 0); },
        // For what no script may see: it goes in and comes out as a number of `secret.rs`.
        hide(name, no, then) { N.iPutSecret(n, ask((what, x) => then(N.iUnkey(x))), to(name).id, no); },
        secret(name, k, then) { N.iGetSecret(n, ask((what, no) => { if (no) then(no); }), to(name).id, key(k)); },
      };
      d.runs.add(end); N.iBegin(n, d.n, write, false, stores.map(s => to(s).id)); go(() => f(t));
    }),
  };
  const all = { IDBCursor, IDBCursorWithValue, IDBDatabase, IDBFactory, IDBIndex, IDBKeyRange, IDBObjectStore, IDBOpenDBRequest, IDBRecord, IDBRequest, IDBTransaction, IDBVersionChangeEvent, indexedDB };
  const made = Object.values(all); tagged(made); for (const C of made) if (typeof C === 'function') F.shaped(C);
  return { all, came, rest, question, mine };
}
