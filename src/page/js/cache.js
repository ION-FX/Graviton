// ---------------------------------------------------------------- caches
// Answers that a page puts aside. They are in a database that no page can name (`idb().mine`), for all pages, workers and
// service workers of the origin. What another site has answered without letting the page read it is in there as well, and
// all that scripts ever get of it is a number: see `secret.rs`.
let chSecretEnds = null;
const chSecret = no => { const f = { no }; (chSecretEnds ||= new FinalizationRegistry(no => N.secretDrop(no))).register(f, no); return f; };
const chKey = (u, short) => { u = new URL(u); u.hash = ''; if (short) u.search = ''; return u.href; };
const chHead = (l, k) => { let r = null; for (let i = 0; i < l.length; i += 2) if (l[i] === k) r = r === null ? l[i + 1] : r + ', ' + l[i + 1]; return r; };
const chVaries = (q, e) => (chHead(e.rh, 'vary') || '').split(',').map(h => h.trim().toLowerCase()).filter(Boolean).every(h => h !== '*' && q.headers.get(h) === chHead(e.h, h));
// Those that have been taken away are still there for whoever has the cache: they go after this time.
const CH_LATE = 300000;
// What there is of it on the disk: the names; what was asked and how it was answered; the bodies; those of other sites;
// and the caches without a name.
const chDisk = {
  d: null,
  base() {
    if (this.d === null || this.d.then === undefined && this.d.closed) this.d = idb().mine.open('caches', make => {
      make('names', { keyPath: 'n', autoIncrement: true }, [['name', 'name', true]]); make('list', { keyPath: 'n', autoIncrement: true }, [['c', 'c'], ['k', ['c', 'k']], ['s', ['c', 's']]]);
      make('bodies', { autoIncrement: true }, []); make('secrets', { autoIncrement: true }, []); make('dead', { keyPath: 'c' }, []);
    }).then(d => this.d = d, e => { this.d = null; throw e; });
    return this.d;
  },
  async run(write, stores, f) { return idb().mine.run(await this.base(), write, stores, f); },
  async names() { let r; await this.run(false, ['names'], t => t.all('names', null, null, l => { r = l; })); return r; },
  async open(name) {
    let id = 0;
    await this.run(true, ['names'], t => t.all('names', 'name', name, l => { if (l.length) id = l[0].n; else t.put('names', { name }, k => { id = k; }); }));
    this.sweep(false).catch(noop); return id;
  },
  async drop(name) {
    let was = false;
    await this.run(true, ['names', 'dead'], t => t.all('names', 'name', name, l => { for (const e of l) { was = true; t.remove('names', e.n); t.put('dead', { c: e.n, t: Date.now() }); } }));
    return was;
  },
  // `all`: room is wanted now.
  async sweep(all) {
    await this.run(true, ['dead', 'list', 'bodies', 'secrets'], t => t.all('dead', null, null, l => {
      for (const { c, t: at } of l) if (all || !(Date.now() - at < CH_LATE)) t.all('list', 'c', c, l => { for (const e of l) this.gone(t, e); t.remove('dead', c); });
    }));
  },
  gone(t, e) { t.remove('list', e.n); if (e.b) t.remove('bodies', e.b); if (e.x) t.remove('secrets', e.x); },
  find(t, c, key, short, then) { if (key === null) t.all('list', 'c', c, then); else t.all('list', short ? 's' : 'k', [c, key], then); },
  async list(c, key, short) { let r; await this.run(false, ['list'], t => this.find(t, c, key, short, l => { r = l; })); return r; },
  // The answers to those that `fit` has nothing against, as `[entry, bytes, secret]`; only the first one if that is enough.
  async read(c, key, short, fit, one) {
    const r = [];
    await this.run(false, ['list', 'bodies', 'secrets'], t => this.find(t, c, key, short, l => {
      for (const e of l) if (fit(e)) { const a = [e, null, null]; r.push(a); if (e.b) t.get('bodies', e.b, b => { a[1] = new Uint8Array(b); }); if (e.x) t.secret('secrets', e.x, no => { a[2] = chSecret(no); }); if (one) break; }
    }));
    return r;
  },
  // Takes out what `fit` says and puts the new ones in, each as `[entry, bytes, secret, fit]`.
  async write(c, l) {
    const go = () => this.run(true, ['list', 'bodies', 'secrets'], t => {
      const next = i => {
        if (i === l.length) return; const [e, b, x, fit] = l[i];
        this.find(t, c, e.k, false, old => { for (const o of old) if (fit(o)) this.gone(t, o); const put = () => { t.put('list', { ...e, c }); next(i + 1); }; if (x) t.hide('secrets', x.no, k => { e.x = k; put(); }); else if (b) t.put('bodies', copyBuf(b), k => { e.b = k; put(); }); else put(); });
      };
      next(0);
    });
    try { await go(); } catch (e) { if (e.name !== 'QuotaExceededError') throw e; await this.sweep(true); for (const [e] of l) e.b = e.x = 0; await go(); }
  },
  async take(c, key, short, fit) { let n = 0; await this.run(true, ['list', 'bodies', 'secrets'], t => this.find(t, c, key, short, l => { for (const e of l) if (fit(e)) { n++; this.gone(t, e); } })); return n; },
  // How much all of it is. Nobody can see how large those of other sites are, so they all count for the same.
  async size() { let n = 0; await this.run(false, ['list'], t => t.all('list', null, null, l => { for (const e of l) n += e.x ? 7e6 : e.z + 512; })); return n; },
};
const chPlace = () => { if (!N.iStart()) throw new DOMException("Cache storage is disabled because the context is sandboxed and lacks the 'allow-same-origin' flag.", 'SecurityError'); return chDisk; };
const chRequest = e => { const q = new Request(e.u); for (const k in e.o) q._r[k] = e.o[k]; q._r.method = e.m; q._r.headers = headsOf(e.h); return q; };
const chResponse = ([e, b, x]) => { const r = made(e.st, e.tx, headsOf(e.rh)); r._url = e.ru; r._redirected = e.rd; r._type = e.ty; r._bd = b; if (x) hide(r, '_sec', x); return r; };
const chAsk = q => q instanceof Request ? q : new Request(q);
// What to look for: the cache, the address, whether that is only the beginning, and what else has to be right.
const chWanted = (q, o) => { o = o || {}; q = chAsk(q); if (q.method !== 'GET' && !o.ignoreMethod) return null; const s = !!o.ignoreSearch; return [chKey(q.url, s), s, e => o.ignoreVary ? true : chVaries(q, e)]; };
const chAny = () => true;
const chNo = (m, t) => new TypeError(`Failed to execute '${m}' on 'Cache': ${t}`);
// A request and its answer as they are kept.
const chEntry = async (m, q, r) => {
  if (!/^https?:/.test(q.url)) throw chNo(m, `Request scheme '${q.url.split(':')[0]}' is unsupported`); if (q.method !== 'GET') throw chNo(m, `Request method '${q.method}' is unsupported`);
  if (r.status === 206) throw chNo(m, 'Partial response (status code 206) is unsupported'); if ((r.headers.get('vary') || '').split(',').some(v => v.trim() === '*')) throw chNo(m, 'Vary header contains *');
  if (shut(r)) throw chNo(m, 'Response body is already used');
  const u = q._r, o = {}; for (const k in reqDefaults) if (u[k] !== reqDefaults[k]) o[k] = u[k]; const h = [...u.headers].flat(), rh = [...r._headers].flat(), b = r._bd == null ? null : await r._take();
  const e = { k: chKey(u.url), s: chKey(u.url, true), u: u.url, m: u.method, h, o, st: r._status, tx: r._statusText, rh, ru: r._url, rd: r._redirected, ty: r._type, b: 0, x: 0, z: b ? b.length : 0, t: Date.now() };
  return [e, b, r._sec || null, old => chVaries(q, old)];
};
class Cache {
  constructor() { throw new TypeError('Illegal constructor'); }
  async match(q, o) { const w = chWanted(q, o); if (!w) return; const l = await chPlace().read(this._c, ...w, true); if (l.length) return chResponse(l[0]); }
  async matchAll(q, o) { const w = q === undefined ? [null, false, chAny] : chWanted(q, o); return Object.freeze(w ? (await chPlace().read(this._c, ...w, false)).map(chResponse) : []); }
  async keys(q, o) { const w = q === undefined ? [null, false, chAny] : chWanted(q, o); return Object.freeze(w ? (await chPlace().list(this._c, w[0], w[1])).filter(w[2]).map(chRequest) : []); }
  async put(q, r) { q = chAsk(q); const f = ofFar(r, 'Response'); if (f) return (await windowOf(f.win).caches.open(this._cn)).put(q, r); if (!(r instanceof Response)) throw chNo('put', "parameter 2 is not of type 'Response'."); await chPlace().write(this._c, [await chEntry('put', q, r)]); }
  async add(q) { await chAdd(this, 'add', [q]); }
  async addAll(l) { await chAdd(this, 'addAll', l); }
  async delete(q, o) { const w = chWanted(q, o); return !!w && await chPlace().take(this._c, ...w) > 0; }
}
const chAdd = async (c, m, l) => {
  if (l === null || typeof l !== 'object' || typeof l[Symbol.iterator] !== 'function') throw chNo(m, 'The provided value cannot be converted to a sequence.'); const place = chPlace(), stop = new AbortController();
  l = [...l].map(q => { if (q instanceof Request && q.method !== 'GET') throw chNo(m, `Request method '${q.method}' is unsupported`); q = new Request(q); if (!/^https?:/.test(q.url)) throw chNo(m, `Request scheme '${q.url.split(':')[0]}' is unsupported`); return q; });
  const r = await Promise.all(l.map(async q => { const r = await fetch(q.clone(), { signal: AbortSignal.any([q.signal, stop.signal]) }); if (!r.ok || r.status === 206) throw chNo(m, 'Request failed'); return chEntry(m, q, r); })).catch(e => { stop.abort(); throw e; });
  // None of them may take the place of another.
  for (let i = 0; i < r.length; i++) for (let j = 0; j < i; j++) if (r[i][0].k === r[j][0].k && chVaries(l[i], r[j][0])) throw new DOMException(`Failed to execute '${m}' on 'Cache': duplicate requests`, 'InvalidStateError');
  await place.write(c._c, r);
};
class CacheStorage {
  constructor() { throw new TypeError('Illegal constructor'); }
  async match(q, o) {
    const w = chWanted(q, o), place = chPlace(), name = o && o.cacheName !== undefined ? String(o.cacheName) : null; if (!w) return;
    for (const e of await place.names()) if (name === null || e.name === name) { const l = await place.read(e.n, ...w, true); if (l.length) return chResponse(l[0]); }
  }
  async has(n) { n = String(n); return (await chPlace().names()).some(e => e.name === n); }
  async open(n) { const id = await chPlace().open(String(n)), c = Object.create(Cache.prototype); hide(c, '_c', id); hide(c, '_cn', String(n)); return c; }
  async delete(n) { return chPlace().drop(String(n)); }
  async keys() { return (await chPlace().names()).map(e => e.name); }
}
const caches = Object.create(CacheStorage.prototype);
