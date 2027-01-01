// WebAssembly. The numbers are those of `crate::wasm`; what a page makes stays until it is gone.
const wasmErrors = {}; for (const n of ['CompileError', 'LinkError', 'RuntimeError']) {
  // Like the errors of the language: made with or without `new`.
  const C = { [n]: function (message) { return Reflect.construct(Error, arguments, new.target || C); } }[n]; Object.setPrototypeOf(C, Error); Object.setPrototypeOf(C.prototype, Error.prototype);
  Object.defineProperty(C, 'prototype', { writable: false }); hide(C.prototype, 'name', n); hide(C.prototype, 'message', ''); wasmErrors[n] = C;
}
const wasmError = (n, m) => new (wasmErrors[n] || G[n] || Error)(m);
const wasmBytes = (b, who) => { if (!(b instanceof ArrayBuffer || ArrayBuffer.isView(b))) throw new TypeError(`WebAssembly.${who}: Argument 0 must be a buffer source`); return copyBuf(b); };
const wasmNum = new WeakMap(), numOf = (o, C) => { const n = o instanceof C ? wasmNum.get(o) : undefined; if (n === undefined) throw new TypeError(`Receiver is not a WebAssembly.${C.name}`); return n; };
// What a module imports and exports. Not a property of the module, which the page could change: the list of imports for an instance is made from this.
const wasmParts = new WeakMap();
const typeCode = { i32: 0x7f, i64: 0x7e, f32: 0x7d, f64: 0x7c, anyfunc: 0x70, funcref: 0x70, externref: 0x6f };
const u32Of = (v, what) => { const n = Number(v); if (!(n > -1 && n < 4294967296)) throw new TypeError(`${what} must be convertible to a valid number`); return Math.trunc(n); };
// One object for each thing, however often it is asked for.
const wasmFns = new Map(), wasmFnIds = new WeakMap();
const wasmFn = id => { let f = wasmFns.get(id); if (!f) { const [i, n] = N.wasmAbout(id); f = (...a) => N.wasmCall(id, a); Object.defineProperties(f, { name: { value: String(i), configurable: true }, length: { value: n, configurable: true } }); wasmFns.set(id, f); wasmFnIds.set(f, id); } return f; };
const wasmThings = new Map(), thing = (C, id) => { const k = C.name + id; let o = wasmThings.get(k); if (!o) { o = Object.create(C.prototype); wasmNum.set(o, id); wasmThings.set(k, o); } return o; };
const named_ = (o, C, id) => { if (id < 0) throw new RangeError(`WebAssembly.${C.name}(): could not allocate`); wasmNum.set(o, id); wasmThings.set(C.name + id, o); };
class WasmModule {
  constructor(b) { const n = N.wasmModule(wasmBytes(b, 'Module()')); if (typeof n === 'string') throw wasmError('CompileError', 'WebAssembly.Module(): ' + n); wasmNum.set(this, n); wasmParts.set(this, JSON.parse(N.wasmParts(n))); }
  static imports(m) { numOf(m, WasmModule); return wasmParts.get(m).imports.map(({ module, name, kind }) => ({ module, name, kind })); }
  static exports(m) { numOf(m, WasmModule); return wasmParts.get(m).exports.map(e => ({ ...e })); }
  static customSections(m, n) { return N.wasmCustoms(numOf(m, WasmModule), String(n)); }
}
class WasmMemory {
  constructor(d) { if (!d || typeof d !== 'object') throw new TypeError('WebAssembly.Memory(): Argument 0 must be a memory descriptor'); const a = u32Of(d.initial === undefined ? d.minimum : d.initial, 'initial'), z = d.maximum === undefined ? -1 : u32Of(d.maximum, 'maximum'); if (a > 65536 || z > 65536) throw new TypeError('A memory has at most 65536 pages'); if (d.shared) throw new TypeError('Shared memories are not supported'); if (z >= 0 && z < a) throw new RangeError('The maximum is below the initial size'); named_(this, WasmMemory, N.wasmMemory(a, z)); }
  get buffer() { return N.wasmBuffer(numOf(this, WasmMemory)); }
  grow(n) { const r = N.wasmGrow(numOf(this, WasmMemory), u32Of(n, 'delta')); if (r < 0) throw new RangeError('WebAssembly.Memory.grow(): Maximum memory size exceeded'); return r; }
}
class WasmTable {
  constructor(d, v = undefined) { if (!d || typeof d !== 'object') throw new TypeError('WebAssembly.Table(): Argument 0 must be a table descriptor'); const t = typeCode[d.element]; if (t !== 0x70 && t !== 0x6f) throw new TypeError("WebAssembly.Table(): Descriptor property 'element' must be a WebAssembly reference type"); const a = u32Of(d.initial === undefined ? d.minimum : d.initial, 'initial'), z = d.maximum === undefined ? -1 : u32Of(d.maximum, 'maximum'); if (z >= 0 && z < a) throw new RangeError('The maximum is below the initial size'); named_(this, WasmTable, N.wasmTable(t, a, z, v === undefined && (t === 0x70 || arguments.length < 2) ? t === 0x70 ? null : undefined : v)); }
  get length() { return N.wasmTableLen(numOf(this, WasmTable)); }
  get(i) { return N.wasmTableGet(numOf(this, WasmTable), u32Of(i, 'index')); }
  set(i, v = undefined) { N.wasmTableSet(numOf(this, WasmTable), u32Of(i, 'index'), arguments.length < 2 ? null : v); }
  grow(n, v = undefined) { const r = N.wasmTableGrow(numOf(this, WasmTable), u32Of(n, 'delta'), arguments.length < 2 ? null : v); if (r < 0) throw new RangeError('WebAssembly.Table.grow(): failed to grow table'); return r; }
}
class WasmGlobal {
  constructor(d, v = undefined) { if (!d || typeof d !== 'object') throw new TypeError('WebAssembly.Global(): Argument 0 must be a global descriptor'); const t = typeCode[d.value]; if (!t) throw new TypeError("WebAssembly.Global(): Descriptor property 'value' must be a WebAssembly type"); if (v === undefined && t !== 0x6f) v = t === 0x7e ? 0n : t === 0x70 ? null : 0; named_(this, WasmGlobal, N.wasmGlobal(t, !!d.mutable, v)); }
  get value() { return N.wasmGlobalGet(numOf(this, WasmGlobal)); }
  set value(v) { if (!N.wasmGlobalSet(numOf(this, WasmGlobal), v)) throw new TypeError("set WebAssembly.Global.value: Can't set the value of an immutable global."); }
  valueOf() { return N.wasmGlobalGet(numOf(this, WasmGlobal)); }
}
class WasmInstance {
  get exports() { const e = this?._ex; if (e === undefined) throw new TypeError('Receiver is not a WebAssembly.Instance'); return e; }
  constructor(m, im = undefined) {
    const id = numOf(m, WasmModule), p = wasmParts.get(m); if (im !== undefined && (im === null || typeof im !== 'object' && typeof im !== 'function')) throw new TypeError('WebAssembly.Instance(): Argument 1 must be an object');
    if (p.imports.length && im === undefined) throw new TypeError('WebAssembly.Instance(): Imports argument must be present and must be an object');
    const l = p.imports.map((x, i) => {
      const at = `WebAssembly.Instance(): Import #${i} "${x.module}"`, o = im[x.module]; if (o === null || typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`${at}: module is not an object or function`);
      const v = o[x.name], bad = w => wasmError('LinkError', `${at} "${x.name}": ${w}`);
      if (x.kind === 'function') { if (typeof v !== 'function') throw bad('function import requires a callable'); return wasmFnIds.has(v) ? wasmFnIds.get(v) : N.wasmHost(id, i, v); }
      if (x.kind === 'memory') { if (!(v instanceof WasmMemory)) throw bad('memory import must be a WebAssembly.Memory object'); return numOf(v, WasmMemory); }
      if (x.kind === 'table') { if (!(v instanceof WasmTable)) throw bad('table import requires a WebAssembly.Table'); return numOf(v, WasmTable); }
      if (v instanceof WasmGlobal) return numOf(v, WasmGlobal);
      if (x.ty === 0x7b) throw bad('global import of type v128 must be a WebAssembly.Global');
      if (x.mutable) throw bad('imported mutable global must be a WebAssembly.Global object');
      if (x.ty === 0x7e ? typeof v !== 'bigint' : x.ty > 0x7a && typeof v !== 'number' || x.ty === 0x70 && v !== null && !wasmFnIds.has(v)) throw bad(x.ty === 0x7e ? 'global import must be a BigInt' : 'global import must be a number, valid Wasm reference, or WebAssembly.Global object');
      return N.wasmGlobal(x.ty, false, v);
    });
    const n = N.wasmLink(id, l); if (typeof n === 'string') throw wasmError('LinkError', 'WebAssembly.Instance(): ' + n);
    const e = Object.create(null), ids = N.wasmExports(n), C = { table: WasmTable, memory: WasmMemory, global: WasmGlobal };
    p.exports.forEach((x, i) => { e[x.name] = x.kind === 'function' ? wasmFn(ids[i]) : thing(C[x.kind], ids[i]); });
    hide(this, '_ex', Object.freeze(e)); if (p.start) N.wasmStart(n);
  }
}
const wasmFetched = async r => { r = await r; if (!(r instanceof Response)) throw new TypeError('An argument must be provided, which must be a Response or Promise<Response> object'); if (!r.ok) throw new TypeError('HTTP status code is not ok'); if ((r.headers.get('content-type') || '').split(';')[0].trim().toLowerCase() !== 'application/wasm') throw new TypeError("Incorrect response MIME type. Expected 'application/wasm'."); return r.arrayBuffer(); };
const WebAssembly = {}; Object.defineProperty(WebAssembly, Symbol.toStringTag, { value: 'WebAssembly', configurable: true });
for (const [n, C] of Object.entries({ Module: WasmModule, Instance: WasmInstance, Memory: WasmMemory, Table: WasmTable, Global: WasmGlobal, ...wasmErrors })) { Object.defineProperty(C, 'name', { value: n, configurable: true }); hide(WebAssembly, n, C); if (!(n in wasmErrors)) F.shaped(C); if (!wasmErrors[n]) Object.defineProperty(C.prototype, Symbol.toStringTag, { value: 'WebAssembly.' + n, configurable: true }); }
const wasmMade = async (m, i) => new WasmInstance(m, i);
for (const [k, f] of Object.entries({
  validate(b) { return N.wasmValid(wasmBytes(b, 'validate()')); },
  async compile(b) { b = wasmBytes(b, 'compile()'); await null; return new WasmModule(b); },
  async instantiate(b, i) { if (b instanceof WasmModule) return wasmMade(b, i); b = wasmBytes(b, 'instantiate()'); await null; const module = new WasmModule(b); return { module, instance: await wasmMade(module, i) }; },
  async compileStreaming(r) { return new WasmModule(await wasmFetched(r)); },
  async instantiateStreaming(r, i) { const module = new WasmModule(await wasmFetched(r)); return { module, instance: await wasmMade(module, i) }; },
})) Object.defineProperty(WebAssembly, k, { value: f, writable: true, enumerable: true, configurable: true });
