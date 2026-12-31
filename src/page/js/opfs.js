// ---------------------------------------------------------------- files that a site makes for itself
// They are elsewhere (`src/opfs.rs`). A handle is only the way to a file, from the folder that is the origin's own: whether
// there is anything shows when it is used. A question has a number, by which the answer comes back; with the number 0 it is the answer.
const [ownGet, ownList, ownRemove, ownMove, ownSee, ownStart, ownPut, ownTake, ownSize, ownCut, ownFlush, ownClose, ownDrop, ownUsage] = Array.from({ length: 14 }, (_, i) => i + 1);
const ownAsks = new Map(); let ownId = BASE;
const ownRead = r => { if (r[0] !== null) throw new DOMException(r[1], r[0]); return r; };
const ownAsk = (what, path, a = 0, b = 0, data = null, to = []) => new Promise((ok, no) => { ownAsks.set(ownId = after(ownId), [ok, no]); N.ownDo(ownId, what, path, to, +a, +b, data); });
const ownNow = (what, a, b = 0, data = null) => ownRead(N.ownDo(0, what, [], [], a, b, data));
const ownPart = 1 << 20;
// The way of a handle, which has to be one for a folder or for a file.
const ownWay = (h, dir) => { if (h._dir !== dir) throw new TypeError('Illegal invocation'); return h._way; };
const ownHandle = (dir, path) => { const h = Object.create((dir ? FileSystemDirectoryHandle : FileSystemFileHandle).prototype); hide(h, '_dir', dir); hide(h, '_way', path); return h; };
const ownName = (n, f) => { n = `${n}`.toWellFormed(); if (n === '' || n === '.' || n === '..' || /[/\\\0]/.test(n) || n.length > 255) throw new TypeError(`Failed to execute '${f}': Name is not allowed.`); return n; };
const ownDict = (o, f) => { if (o !== undefined && o !== null && typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`Failed to execute '${f}': The provided value is not of type 'object'.`); return o || {}; };
const ownMode = (m, l, f, type) => { if (m === undefined) return l[0]; m = `${m}`; if (!l.includes(m)) throw new TypeError(`Failed to execute '${f}': The provided value '${m}' is not a valid enum value of type ${type}.`); return m; };
// A whole number that is not negative, as `[EnforceRange] unsigned long long` and without that.
const ownWhole = (v, f) => { v = Math.trunc(+v); if (!(v >= 0 && v <= Number.MAX_SAFE_INTEGER)) throw new TypeError(`Failed to execute '${f}': Value is outside the 'unsigned long long' value range.`); return v + 0; };
const ownLong = v => { v = Math.trunc(+v); return Number.isFinite(v) ? v < 0 ? v + 2 ** 64 : v + 0 : 0; };
class FileSystemHandle {
  constructor() { throw new TypeError('Illegal constructor'); }
  get kind() { return this._dir ? 'directory' : 'file'; } get name() { const w = this._way; return w.length ? w[w.length - 1] : ''; }
  async isSameEntry(h) { if (!(h instanceof FileSystemHandle)) throw new TypeError("Failed to execute 'isSameEntry' on 'FileSystemHandle': parameter 1 is not of type 'FileSystemHandle'."); const a = this._way, b = h._way; return this._dir === h._dir && a.length === b.length && a.every((n, i) => n === b[i]); }
  async queryPermission(o = undefined) { ownMode(ownDict(o, 'queryPermission').mode, ['read', 'readwrite'], 'queryPermission', 'FileSystemPermissionMode'); return 'granted'; }
  async requestPermission(o = undefined) { ownMode(ownDict(o, 'requestPermission').mode, ['read', 'readwrite'], 'requestPermission', 'FileSystemPermissionMode'); return 'granted'; }
  async remove(o = undefined) { await ownAsk(ownRemove, this._way, !!ownDict(o, 'remove').recursive); }
}
class FileSystemFileHandle extends FileSystemHandle {
  async getFile() { const [, from, size, time] = await ownAsk(ownSee, ownWay(this, false)), name = this.name; return fileGiven(from, name, N.mimeOf(name), size, time, ''); }
  async createWritable(o = undefined) {
    o = ownDict(o, 'createWritable'); const keep = !!o.keepExistingData, mode = ownMode(o.mode, ['siloed', 'exclusive'], 'createWritable', 'FileSystemWritableFileStreamMode');
    const [, no] = await ownAsk(ownStart, ownWay(this, false), mode === 'siloed' ? 0 : 1, keep), s = { no, at: 0, mode }, drop = () => ownAsk(ownDrop, [], no).then(() => { }, () => { });
    const w = Reflect.construct(WritableStream, [{ write: v => ownWrite(s, v).catch(e => drop().then(() => { throw e; })), close: () => ownAsk(ownClose, [], no).then(() => { }), abort: drop }, { highWaterMark: 1 }], FileSystemWritableFileStream);
    hide(w, '_own', s); return w;
  }
  async move(a, b) {
    need('FileSystemFileHandle', 'move', arguments, 1); const w = ownWay(this, false), into = a instanceof FileSystemHandle;
    if (into && !a._dir) throw new TypeError("Failed to execute 'move' on 'FileSystemFileHandle': parameter 1 is not of type 'FileSystemDirectoryHandle'.");
    const to = [...into ? a._way : w.slice(0, -1), into ? b === undefined ? this.name : ownName(b, 'move') : ownName(a, 'move')]; await ownAsk(ownMove, w, 0, 0, null, to); this._way = to;
  }
}
const ownSteps = Object.create(Object.getPrototypeOf(Object.getPrototypeOf(async function* () { }.prototype)), {
  next: { value: function next() { const s = this._st, go = async () => { if (!s.l) { const [, names, dirs] = await ownAsk(ownList, s.way); s.l = names.map((n, i) => [n, dirs[i]]); } if (s.i >= s.l.length) { s.l = []; return { value: undefined, done: true }; } const [n, dir] = s.l[s.i++]; return { value: s.f(n, () => ownHandle(dir, [...s.way, n])), done: false }; }; return s.p = s.p.then(go, go); }, writable: true, enumerable: true, configurable: true },
  [Symbol.toStringTag]: { value: 'FileSystemDirectoryHandle AsyncIterator', configurable: true },
});
const ownEach = (h, f) => { const i = Object.create(ownSteps); hide(i, '_st', { way: ownWay(h, true), f, l: null, i: 0, p: Promise.resolve() }); return i; };
class FileSystemDirectoryHandle extends FileSystemHandle {
  async getDirectoryHandle(name, o = undefined) { const w = [...ownWay(this, true), ownName(name, 'getDirectoryHandle')]; await ownAsk(ownGet, w, true, !!ownDict(o, 'getDirectoryHandle').create); return ownHandle(true, w); }
  async getFileHandle(name, o = undefined) { const w = [...ownWay(this, true), ownName(name, 'getFileHandle')]; await ownAsk(ownGet, w, false, !!ownDict(o, 'getFileHandle').create); return ownHandle(false, w); }
  async removeEntry(name, o = undefined) { await ownAsk(ownRemove, [...ownWay(this, true), ownName(name, 'removeEntry')], !!ownDict(o, 'removeEntry').recursive); }
  async resolve(h) { if (!(h instanceof FileSystemHandle)) throw new TypeError("Failed to execute 'resolve' on 'FileSystemDirectoryHandle': parameter 1 is not of type 'FileSystemHandle'."); const a = ownWay(this, true), b = h._way; return b.length < a.length || a.some((n, i) => n !== b[i]) || a.length === b.length && !h._dir ? null : b.slice(a.length); }
  keys() { return ownEach(this, n => n); } values() { return ownEach(this, (n, h) => h()); } entries() { return ownEach(this, (n, h) => [n, h()]); }
}
hide(FileSystemDirectoryHandle.prototype, Symbol.asyncIterator, FileSystemDirectoryHandle.prototype.entries);
// What a writer gets: bytes, text or a blob, which go where it is, or an object that says what to do.
async function ownWrite(s, v) {
  const text = v => typeof v !== 'object' && typeof v !== 'function', bin = v => v instanceof ArrayBuffer || ArrayBuffer.isView(v), wrong = (t, n = 'SyntaxError') => { throw n === 'TypeError' ? new TypeError(t) : new DOMException(t, n); };
  const num = (v, k) => v === undefined || v === null ? wrong(`Invalid params passed. ${k} requires a ${k === 'seek' ? 'position' : 'size'} argument`) : ownLong(v);
  if (v === null || v === undefined) wrong(v === null ? "Failed to execute 'write' on 'UnderlyingSinkBase': The provided value is not of type 'WriteParams'." : "Failed to read the 'type' property from 'WriteParams': Required member is undefined.", 'TypeError');
  if (!text(v) && !bin(v) && !(v instanceof Blob)) {
    const { data, position, size, type } = v; if (type === undefined) wrong("Failed to read the 'type' property from 'WriteParams': Required member is undefined.", 'TypeError');
    const how = ownMode(type, ['write', 'seek', 'truncate'], 'write', 'WriteCommandType');
    if (how === 'seek') { s.at = num(position, how); return; }
    if (how === 'truncate') { const n = num(size, how); await ownAsk(ownCut, [], s.no, n); s.at = Math.min(s.at, n); return; }
    if (data === undefined) wrong('Invalid params passed. write requires a data argument'); if (data === null) wrong("Failed to execute 'write' on 'UnderlyingSinkBase': The provided value is not of type '(ArrayBuffer or ArrayBufferView or Blob or USVString)'.", 'TypeError');
    if (position !== undefined && position !== null) s.at = ownLong(position); v = data;
    if (!text(v) && !bin(v) && !(v instanceof Blob)) v = `${v}`;
  }
  const b = v instanceof Blob ? v : bin(v) ? bytes(v).slice() : enc(`${v}`), n = v instanceof Blob ? v.size : b.length; let at = s.at;
  for (let i = 0; i < n || i === 0; i += ownPart) {
    let p; if (b instanceof Blob) { try { p = await blobAll(b.slice(i, i + ownPart)); } catch { wrong('A requested file or directory could not be found at the time an operation was processed.', 'NotFoundError'); } } else p = b.subarray(i, i + ownPart);
    await ownAsk(ownPut, [], s.no, at + i, copyBuf(p));
  }
  s.at = at + n;
}
class FileSystemWritableFileStream extends WritableStream {
  constructor() { throw new TypeError('Illegal constructor'); }
  get mode() { return this._own.mode; }
  async write(v) { need('FileSystemWritableFileStream', 'write', arguments, 1); const w = WritableStream.prototype.getWriter.call(this), p = w.write(v); w.releaseLock(); await p; }
  async seek(v) { need('FileSystemWritableFileStream', 'seek', arguments, 1); await this.write({ type: 'seek', position: ownLong(v) }); }
  async truncate(v) { need('FileSystemWritableFileStream', 'truncate', arguments, 1); await this.write({ type: 'truncate', size: ownLong(v) }); }
}
// Reading and writing without waiting for anything, which only a worker can do.
class FileSystemSyncAccessHandle {
  constructor() { throw new TypeError('Illegal constructor'); }
  get mode() { return this._hs.mode; }
  read(b, o = undefined) {
    const [s, u, at] = ownUse(this, 'read', arguments, b, o); let n = 0;
    while (n < u.length) { const want = new BigUint64Array([BigInt(Math.min(u.length - n, 1 << 24))]), got = new Uint8Array(ownNow(ownTake, s.no, at + n, want.buffer)[1]); if (!got.length) break; u.set(got, n); n += got.length; }
    s.at = at + n; return n;
  }
  write(b, o = undefined) { const [s, u, at] = ownUse(this, 'write', arguments, b, o); ownFree(s, 'write'); for (let i = 0; i < u.length; i += 1 << 24) { const p = u.subarray(i, i + (1 << 24)); ownNow(ownPut, s.no, at + i, copyBuf(p)); } s.at = at + u.length; return u.length; }
  truncate(n) { need('FileSystemSyncAccessHandle', 'truncate', arguments, 1); const s = ownUp(this, 'truncate'); n = ownWhole(n, 'truncate'); ownFree(s, 'truncate'); ownNow(ownCut, s.no, n); s.at = Math.min(s.at, n); }
  getSize() { return ownNow(ownSize, ownUp(this, 'getSize').no)[1]; }
  flush() { const s = ownUp(this, 'flush'); ownFree(s, 'flush'); ownNow(ownFlush, s.no); }
  close() { const s = this._hs; if (s.shut) return; s.shut = true; try { ownNow(ownClose, s.no); } catch { } }
}
const ownUp = (h, f) => { const s = h._hs; if (s.shut) throw new DOMException(`Failed to execute '${f}' on 'FileSystemSyncAccessHandle': The access handle was already closed`, 'InvalidStateError'); return s; };
const ownFree = (s, f) => { if (s.mode === 'read-only') throw new DOMException(`Failed to execute '${f}' on 'FileSystemSyncAccessHandle': The access handle is read-only`, 'NoModificationAllowedError'); };
const ownUse = (h, f, a, b, o) => {
  need('FileSystemSyncAccessHandle', f, a, 1); if (!(b instanceof ArrayBuffer || ArrayBuffer.isView(b))) throw new TypeError(`Failed to execute '${f}' on 'FileSystemSyncAccessHandle': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.`);
  const at = ownDict(o, f).at, i = at === undefined ? null : ownWhole(at, f), s = ownUp(h, f); return [s, bytes(b), i === null ? s.at : i];
};
if (bare) hide(FileSystemFileHandle.prototype, 'createSyncAccessHandle', { async createSyncAccessHandle(o = undefined) {
  const l = ['readwrite', 'read-only', 'readwrite-unsafe'], mode = ownMode(ownDict(o, 'createSyncAccessHandle').mode, l, 'createSyncAccessHandle', 'FileSystemSyncAccessHandleMode'), [, no] = await ownAsk(ownStart, ownWay(this, false), 2 + l.indexOf(mode));
  const h = Object.create(FileSystemSyncAccessHandle.prototype); hide(h, '_hs', { no, at: 0, mode, shut: false }); return h;
} }.createSyncAccessHandle);
const ownRoot = async () => { if (!N.ownOpen()) throw new DOMException('Storage directory access is denied because the context is not allowed to store anything.', 'SecurityError'); return ownHandle(true, []); };
// How much there is of everything that is stored.
const storageUse = async () => { const r = await idbUsage(), c = await chDisk.size(); if (c) { r.usage += c; r.usageDetails.caches = c; } if (!N.ownOpen()) return r; const [, n] = await ownAsk(ownUsage, []); if (n) { r.usage += n; r.usageDetails.fileSystem = n; } return r; };
