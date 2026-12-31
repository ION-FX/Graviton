// A blob has its bytes in `_b`, unless files that the user has given to the page are part of it. Those stay on
// the disk: then `_b` is null, `_n` the size, and `_p` are the parts: bytes, or `n` of them from `at` on in the file `f`.
let fileEnds = null;
// The engine gives a file back when nobody has this object any more.
const fileRef = no => { const f = { no }; (fileEnds ||= new FinalizationRegistry(no => N.fileDrop(no))).register(f, no); return f; };
const partLen = p => p.f ? p.n : p.length;
// Puts parts into a new blob.
function blobFill(b, l) {
  const join = l => { const u = new Uint8Array(l.reduce((a, p) => a + p.length, 0)); let i = 0; for (const p of l) { u.set(p, i); i += p.length; } return u; };
  if (!l.some(p => p.f)) { hide(b, '_b', join(l)); return b; }
  const out = []; let run = [];
  for (const p of l) if (!p.f) run.push(p); else { if (run.length) out.push(join(run)); run = []; if (p.n) out.push(p); }
  if (run.length) out.push(join(run)); hide(b, '_b', null); hide(b, '_p', out); hide(b, '_n', out.reduce((a, p) => a + partLen(p), 0)); return b;
}
// What the native side takes for a blob, or for bytes.
const blobWire = b => !(b instanceof Blob) ? copyBuf(b) : b._b ? copyBuf(b._b) : b._p.map(p => p.f ? [p.f.no, p.at, p.n] : copyBuf(p));
const unreadable = () => new DOMException('The requested file could not be read, typically due to permission problems that have occurred after a reference to a file was acquired.', 'NotReadableError');
const blobReads = new Map(); let blobReadId = BASE;
const blobRead = (b, at, n) => new Promise((ok, no) => { blobReads.set(blobReadId = after(blobReadId), [ok, no]); N.blobRead(blobReadId, blobWire(b.slice(at, at + n))); });
// All bytes, for reading only.
const blobAll = b => b._b ? Promise.resolve(b._b) : blobRead(b, 0, b._n);
const blobNow = b => { if (b._b) return b._b; const u = N.blobNow(blobWire(b)); if (!u) throw unreadable(); return new Uint8Array(u); };
// Takes a blob to another thread, where `blobFrom` makes one of it. A file has to be there before it is let go here.
// It goes by a ticket, which the native side gives only for a file that this page has: what is in `_p` is no proof.
const blobTo = b => b._b ? copyBuf(b._b) : b._p.map(p => p.f ? [N.fileSend(p.f.no), p.at, p.n] : copyBuf(p));
const blobFrom = (b, w) => blobFill(b, Array.isArray(w) ? w.map(p => Array.isArray(p) ? { f: fileRef(N.fileTake(p[0])), at: p[1], n: p[2] } : new Uint8Array(p)) : [new Uint8Array(w)]);

class Blob {
  constructor(parts = [], o) {
    if (typeof parts !== 'object' || typeof parts[Symbol.iterator] !== 'function') throw new TypeError("Failed to construct 'Blob': The provided value cannot be converted to a sequence."); const t = o && o.type !== undefined ? String(o.type) : '';
    blobFill(this, [...parts].map(nearBlob).flatMap(p => p instanceof Blob ? p._b ? [p._b] : p._p : [typeof p === 'object' && p !== null && (p instanceof ArrayBuffer || ArrayBuffer.isView(p)) ? bytes(p) : enc(p)]));
    hide(this, '_ty', /[^ -~]/.test(t) ? '' : t.toLowerCase());
  }
  get size() { return this._b ? this._b.length : this._n; } get type() { return this._ty; }
  slice(a = 0, b = this.size, t = '') {
    const r = new Blob([], { type: t }); if (this._b) { r._b = this._b.slice(a, b); return r; }
    const at = v => { v = Math.trunc(+v) || 0; return v < 0 ? Math.max(this._n + v, 0) : Math.min(v, this._n); }, l = []; a = at(a); b = at(b); let i = 0;
    for (const p of this._p) { const n = partLen(p), from = Math.max(a - i, 0), to = Math.min(b - i, n); if (from < to) l.push(p.f ? { f: p.f, at: p.at + from, n: to - from } : p.subarray(from, to)); i += n; } return blobFill(r, l);
  }
  async text() { return N.decode(copyBuf(await blobAll(this)), 'utf-8', false); } async arrayBuffer() { const u = await blobAll(this); return this._b ? copyBuf(u) : u.buffer; } async bytes() { const u = await blobAll(this); return this._b ? u.slice() : u; }
  stream() {
    if (this._b) return streamOf(this._b); const b = this, all = b._n; let at = 0;
    return new ReadableStream({ type: 'bytes', async pull(c) { const u = await blobRead(b, at, Math.min(1 << 18, all - at)); at += u.length; c.enqueue(u); if (at >= all) c.close(); } });
  }
}
class File extends Blob { constructor(p, n, o) { if (arguments.length < 2) throw new TypeError("Failed to construct 'File': 2 arguments required."); super(p, o); hide(this, '_na', String(n)); hide(this, '_lm', o && o.lastModified !== undefined ? Math.trunc(+o.lastModified) || 0 : Date.now()); } get name() { return this._na; } get lastModified() { return this._lm; } get lastModifiedDate() { return new Date(this._lm); } get webkitRelativePath() { return this._rp || ''; } }
// One that the user has given. `path` is only that inside of a folder which was given as a whole.
function fileGiven(no, name, type, size, lastModified, path) {
  const f = new File([], name, { type, lastModified }); if (path) hide(f, '_rp', path);
  return typeof no === 'object' ? blobFill(f, [new Uint8Array(no)]) : blobFill(f, [{ f: fileRef(no), at: 0, n: size }]);
}
const filesGiven = l => { const r = []; for (let i = 0; i < l.length; i += 6) r.push(fileGiven(...l.slice(i, i + 6))); return r; };
class FileReader extends EventTarget {
  constructor() { super(); this._readyState = 0; this._result = this._error = null; hide(this, '_n', 0); }
  _r(b, f) {
    b = nearBlob(b);
    if (!(b instanceof Blob)) throw new TypeError("parameter 1 is not of type 'Blob'."); if (this._readyState === 1) throw new DOMException('The object is already busy reading Blobs.', 'InvalidStateError');
    const n = ++this._n, total = b.size, on = () => n === this._n, ev = (t, loaded = total) => { if (on()) deliver(this, new ProgressEvent(t, { lengthComputable: true, loaded, total })); }; this._readyState = 1; this._result = this._error = null;
    const end = u => { if (!on()) return; this._readyState = 2; this._result = f(u); ev('load'); ev('loadend'); };
    if (b._b) return soon(() => { ev('loadstart', 0); if (total) ev('progress'); end(b._b); });
    soon(async () => {
      ev('loadstart', 0); let all, last = N.now();
      try {
        if (total > 1 << 29) throw null; all = new Uint8Array(total);
        for (let at = 0; at < total && on();) { const u = await blobRead(b, at, Math.min(1 << 22, total - at)); all.set(u, at); at += u.length; if (at === total || N.now() - last > 50) { last = N.now(); ev('progress', at); } }
      } catch { if (on()) { this._readyState = 2; this._error = unreadable(); ev('error', 0); ev('loadend', 0); } return; }
      end(all);
    });
  }
  abort() { if (this._readyState !== 1) return; this._n++; this._readyState = 2; this._result = null; for (const t of ['abort', 'loadend']) deliver(this, new ProgressEvent(t)); }
  readAsText(b, l) { this._r(b, u => asText(u, l, b)); } readAsArrayBuffer(b) { this._r(b, u => b._b ? copyBuf(u) : u.buffer); } readAsDataURL(b) { this._r(b, u => asDataURL(u, b)); } readAsBinaryString(b) { this._r(b, asBinary); }
}
const asText = (u, l, b) => { let d; try { d = new TextDecoder(l || /charset=([^;]+)|$/.exec(b.type)[1] || 'utf-8'); } catch { d = new TextDecoder(); } return d.decode(u); };
const asDataURL = (u, b) => `data:${b.type || 'application/octet-stream'};base64,${N.b64(copyBuf(u))}`, asBinary = u => { let o = ''; for (let i = 0; i < u.length; i += 8192) o += String.fromCharCode.apply(null, u.subarray(i, i + 8192)); return o; };
['EMPTY', 'LOADING', 'DONE'].forEach((k, i) => { FileReader[k] = i; hide(FileReader.prototype, k, i); });
addHandlers(FileReader.prototype, ['load', 'loadend', 'loadstart', 'error', 'progress', 'abort']);
// For workers.
class FileReaderSync { readAsText(b, l = undefined) { return asText(blobNow(b), l, b); } readAsArrayBuffer(b) { return copyBuf(blobNow(b)); } readAsDataURL(b) { return asDataURL(blobNow(b), b); } readAsBinaryString(b) { return asBinary(blobNow(b)); } }

// ---- `<input type=file>`
// What is in it, for script and on the screen.
const fileList = e => { if (!e._fl) hide(e, '_fl', listOf(FileList, [])); return e._fl; };
function fileSet(e, l) { const old = fileList(e); if (l.length) hide(e, '_fl', l instanceof FileList ? l : listOf(FileList, l)); else { for (let i = 0; i < old.length; i++) delete old[i]; old.length = 0; } N.setValue(e[I], l.length > 1 ? `${l.length} files` : l.length ? l[0].name : ''); }
// The one that the user is choosing files for. Also if it is in no document, it stays until then.
let filePicking = null;
function filePick(e) {
  if (N.off(e[I])) return; const t = N.choose(e.multiple, e.hasAttribute('webkitdirectory'), e.accept);
  if (t) filePicking = [t, e]; else N.log('warn', 'File chooser dialog can only be shown with a user activation.');
}
function fileChosen(t, l) {
  if (!filePicking || filePicking[0] !== t) return; const e = filePicking[1], old = fileList(e), n = []; filePicking = null; if (e.type !== 'file') return;
  if (l) n.push(...filesGiven(l));
  const same = (a, b) => a.name === b.name && a.size === b.size && a.lastModified === b.lastModified && a.webkitRelativePath === b.webkitRelativePath;
  if (!l || n.length === old.length && n.every((f, i) => same(f, old[i]))) return void deliver(e, new Event('cancel', { bubbles: true }));
  fileTold(e, n);
}
function fileTold(e, l) { fileSet(e, l); deliver(e, new Event('input', { bubbles: true, composed: true })); deliver(e, new Event('change', { bubbles: true })); }

// ---- Files that another program drags over the page. Before they are dropped, `file: true` stands for each.
function guest(kinds) {
  if (!kinds) { carried = null; return; }
  if (!carried) { carried = new DataTransfer(); carried._a = 'all'; } carried._d = kinds.map(type => ({ type, file: true }));
}
const guestFiles = l => { carried._d = filesGiven(l).map(file => ({ type: file.type, file })); };
function dropInto(id) { const e = wrap(id), l = [...carried.files]; if (l.length) fileTold(e, e.multiple ? l : l.slice(0, 1)); }
// What `webkitGetAsEntry` gives. Folders are not taken over.
class FileSystemEntry { get isFile() { return true; } get isDirectory() { return false; } get name() { return this._f.name; } get fullPath() { return '/' + this._f.name; } get filesystem() { return { name: location.origin + ':Isolated', root: null }; } getParent(ok, no) { if (no) soon(() => no(new DOMException('A requested file or directory could not be found at the time an operation was processed.', 'NotFoundError'))); } }
class FileSystemFileEntry extends FileSystemEntry { file(ok) { soon(() => ok(this._f)); } getMetadata(ok) { soon(() => ok({ size: this._f.size, modificationTime: new Date(this._f.lastModified) })); } }
const fileEntry = f => { const e = Object.create(FileSystemFileEntry.prototype); hide(e, '_f', f); return e; };
