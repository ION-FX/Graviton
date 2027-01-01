// Windows that this page has opened, and the one that has opened it: other tabs, see `windows.rs`.
// What goes there must not be read by the script engine's own reader, which believes what it gets,
// as the other end may have been taken over. So it is a text, and next to it plain bytes.
// `[n]` is the object number n; what JSON does not know has two or more parts, or none.
const flat = v => {
  const l = [], seen = new Map(), bin = [], str = JSON.stringify; let size = 0;
  const go = v => {
    if (v === undefined) return '[]'; if (typeof v === 'bigint') return `[0,"${v}"]`; if (typeof v === 'string') return str(v);
    if (typeof v === 'number') return Number.isFinite(v) && !Object.is(v, -0) ? String(v) : `[1,"${Object.is(v, -0) ? '-0' : v}"]`;
    if (typeof v !== 'object' || v === null) return String(v);
    let i = seen.get(v); if (i !== undefined) return `[${i}]`; seen.set(v, i = l.length); l.push('');
    const o = [], add = (...a) => { for (const x of a) o.push(go(x)); };
    if (Array.isArray(v)) { add('list', v.length); for (const k of Object.keys(v)) add(k, v[k]); }
    else if (v instanceof ArrayBuffer) { add('bytes', size, v.byteLength); bin.push(v); size += v.byteLength; }
    else if (ArrayBuffer.isView(v)) { const b = go(v.buffer); add('array', v[Symbol.toStringTag]); o.push(b); add(v.byteOffset, v.length); }
    else if (v instanceof Map) { add('map'); for (const [k, x] of v) add(k, x); } else if (v instanceof Set) add('set', ...v);
    else if (v instanceof Date) add('date', +v);
    else if (v instanceof Boolean || v instanceof Number || v instanceof String) add('box', v.valueOf());
    else { add('object'); for (const k of Object.keys(v)) add(k, v[k]); }
    l[i] = `[${o.join()}]`; return `[${i}]`;
  };
  const top = go(v), all = new Uint8Array(size); let at = 0; for (const b of bin) { all.set(new Uint8Array(b), at); at += b.byteLength; }
  return [`[${top},[${l.join()}]]`, all.buffer];
};
const arrays = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array, Float32Array, Float64Array };
if (typeof Float16Array === 'function') arrays.Float16Array = Float16Array;
const round = (text, bin) => {
  const [top, l] = JSON.parse(text), made = [];
  const val = v => typeof v !== 'object' || v === null ? v : v.length === 0 ? undefined : v.length === 1 ? at(v[0]) : v[0] === 0 ? BigInt(v[1]) : Number(v[1]);
  const at = i => {
    // Only the number of an object that came along: `in` finds what every list has, too, as `push`.
    if (typeof i !== 'number' || !(i >= 0 && i < l.length) || i % 1) throw new TypeError('No such object');
    if (i in made) return made[i]; const [k, a, b, c, d] = l[i];
    if (k === 'array') { const from = l[b[0]]; if (from[0] !== 'bytes' || !Object.hasOwn(arrays, a)) throw new TypeError('No such array'); return made[i] = new arrays[a](at(b[0]), c, d); }
    return made[i] = k === 'list' ? new Array(a) : k === 'bytes' ? bin.slice(a, a + b) : k === 'map' ? new Map() : k === 'set' ? new Set() : k === 'date' ? new Date(val(a)) : k === 'box' ? Object(val(a)) : {};
  };
  l.forEach((n, i) => {
    const o = at(i), k = n[0];
    if (k === 'set') for (let j = 1; j < n.length; j++) o.add(val(n[j])); else if (k === 'map') for (let j = 1; j < n.length; j += 2) o.set(val(n[j]), val(n[j + 1]));
    else if (k === 'object' || k === 'list') for (let j = k === 'list' ? 2 : 1; j < n.length; j += 2) Object.defineProperty(o, n[j], { value: val(n[j + 1]), writable: true, enumerable: true, configurable: true });
  });
  return val(top);
};
const farKinds = new Set(['view', 'image', 'blob', 'file', 'dom', 'error', 'regexp']);
function farMail(id, origin, text, bin) {
  let e; try { const [v, x] = round(text, bin); if (!x.every(p => farKinds.has(p[1]))) throw new TypeError('No such thing'); e = new MessageEvent('message', { ...received([v, x, []]), origin, source: windowOf(id) }); } catch { e = new MessageEvent('messageerror', { origin, source: windowOf(id) }); }
  deliver(G, e);
}
// What stands for the page in there if this one could look into it: an empty document. Text that is
// written into a new window can be seen, though.
function inert(id, w, blank) {
  const d = impl.createHTMLDocument(''), own = (k, v) => Object.defineProperty(d, k, { value: v, configurable: true, writable: true });
  let text = '', t = 0; const show = () => { clearTimeout(t); t = 0; N.winWrite(id, text); };
  blankDoc(d, w); own('URL', w.location.href);
  if (blank) { own('write', (...a) => { text += a.join(''); t = t || setTimeout(show, 50); }); own('writeln', (...a) => d.write(...a, '\n')); own('close', () => { if (t) show(); }); own('open', () => { text = ''; return d; }); }
  return assignTo(new EventTarget(), { document: d, navigator, console: G.console, setTimeout: pageTimeout, clearTimeout, setInterval: pageInterval, clearInterval: clearTimeout, Array, Object, JSON, Date, Math, Function, String, Promise, fetch, localStorage: G.localStorage, innerWidth: G.innerWidth, innerHeight: G.innerHeight, outerWidth: G.outerWidth, outerHeight: G.outerHeight, screen, print() { }, stop() { }, moveTo() { }, moveBy() { }, resizeTo() { }, resizeBy() { }, scrollTo() { }, history: { length: 1, state: null, back() { }, forward() { }, go() { }, pushState() { }, replaceState() { } } });
}
const urlParts = new Set('protocol host hostname port pathname search hash'.split(' ')), farOwn = new Set('window self frames top parent closed location length opener postMessage close focus blur then'.split(' '));
function farWindow(id) {
  let page, key; const gone = () => N.winAt(id)[0] === '-';
  // Its address, if it is one of this origin. A closed one stays where it was.
  const href = () => { const a = N.winAt(id).replace(/^-/, ''); if (a === '?') throw denied(); return a; };
  const go = (u, r) => N.winNav(id, abs(u), r), shut = { getPrototypeOf: () => null, setPrototypeOf: () => false, preventExtensions: () => false, ownKeys: () => [], getOwnPropertyDescriptor: () => undefined, defineProperty() { throw denied(); }, deleteProperty() { throw denied(); } };
  const loc = new Proxy({}, { ...shut,
    get(t, k) {
      if (k === 'replace') return u => go(u, true); if (typeof k === 'symbol' || k === 'then') return undefined; const a = href();
      if (k === 'href') return a; if (k === 'assign') return u => go(u, false); if (k === 'reload') return () => N.winReload(id); if (k === 'toString') return () => a; if (k === 'origin') return a === 'about:blank' ? 'null' : new URL(a).origin; return urlParts.has(k) ? new URL(a)[k] : undefined;
    },
    set(t, k, v) { if (k === 'href') { go(v, false); return true; } const u = new URL(href()); if (urlParts.has(k)) { u[k] = v; go(u.href, false); } return true; },
    has: (t, k) => k === 'href' || k === 'replace' || typeof k === 'string' && k !== 'then' && (href(), k === 'origin' || urlParts.has(k)),
  });
  const inside = () => { const u = href().split('#')[0]; if (key !== u) { key = u; page = inert(id, w, u === 'about:blank'); } return page; };
  const own = {
    postMessage(d, o, x) {
      const [t, l] = mailTo(o, x); if (transfers(l).some(p => p instanceof MessagePort)) throw new DOMException('A MessagePort cannot be sent to another tab.', 'DataCloneError');
      const [[v, how], done] = packed(d, l); if (how.some(p => p[1] === 'module')) throw new DOMException('A WebAssembly.Module cannot be sent to another tab.', 'DataCloneError');
      if (!N.winSay(id, t, ...flat([v, how]))) throw new DOMException('This is too much for one message.', 'DataCloneError'); done();
    },
    close() { N.winClose(id); }, focus() { N.winFocus(id); }, blur() { },
  };
  const w = new Proxy({}, { ...shut,
    get(t, k) {
      if (Object.hasOwn(own, k)) return own[k];
      switch (k) { case 'window': case 'self': case 'frames': return w; case 'top': case 'parent': return gone() ? null : w; case 'closed': return gone(); case 'location': return loc; case 'length': return 0; case 'then': return undefined; case 'opener': return gone() || id === N.winOpener() ? null : G; }
      if (typeof k === 'symbol' && /^-?\?/.test(N.winAt(id))) return undefined; const a = href();
      return k === 'name' ? gone() ? '' : N.winName(id) : k === 'origin' ? a === 'about:blank' ? N.origin() : new URL(a).origin : k === Symbol.toStringTag ? 'Window' : inside()[k];
    },
    // `opener = null` is for the page in there, and not for what stands for it here: the browser lets it go.
    set(t, k, v) { if (k === 'location') go(v, false); else { const p = inside(); if (k === 'opener' && v === null) N.winFree(id); p[k] = v; } return true; },
    has: (t, k) => farOwn.has(k) || k in inside(),
  });
  return w;
}
