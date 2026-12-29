// Runs in a page before its own scripts, with the calls that filter lists make for its site, one per line:
// `name, argument, …`. The names are those of uBlock Origin's scriptlets.
(function (calls) {
'use strict';
const G = globalThis, wrap = (o, k, apply) => { const f = o && o[k]; if (typeof f === 'function') { const p = new Proxy(f, { apply }), d = Object.getOwnPropertyDescriptor(o, k); if (!d || d.configurable) Object.defineProperty(o, k, { configurable: true, enumerable: !!d && d.enumerable, writable: true, value: p }); else o[k] = p; } };
const noop = () => { }, parse = JSON.parse, text = JSON.stringify;
// Nothing matches everything, `/…/` is a regular expression, anything else is found literally; `!` turns it round.
const like = s => { if (!s) return () => true; if (s[0] === '!') { const f = like(s.slice(1)); return t => !f(t); } const m = /^\/(.+)\/([a-z]*)$/.exec(s); if (m) try { const r = new RegExp(m[1], m[2].replace(/[gy]/g, '')); return t => r.test(t); } catch { } return t => t.includes(s); };
const source = f => { try { return Function.prototype.toString.call(f); } catch { return String(f); } };
const isObj = v => v !== null && (typeof v === 'object' || typeof v === 'function');
// Calls `end(object, key)` for the last part of `a.b.c`, also for objects that are only assigned later.
const at = (o, path, end) => {
  const i = path.indexOf('.'); if (i < 0) return end(o, path);
  const k = path.slice(0, i), rest = path.slice(i + 1), d = Object.getOwnPropertyDescriptor(o, k); let v = d && 'value' in d ? d.value : o[k];
  if (isObj(v)) { at(v, rest, end); if (o === G) return; }
  if (d && !d.configurable) return;
  // What is new stays out of `for (… in …)`: it may be on the prototype of everything.
  Object.defineProperty(o, k, { configurable: true, enumerable: !!d && d.enumerable, get() { return d && d.get ? d.get.call(this) : v; }, set(n) { if (d && d.set) d.set.call(this, n); else v = n; if (isObj(n)) try { at(n, rest, end); } catch { } } });
};
const BAD = {}, VALUES = { undefined: undefined, null: null, true: true, false: false, "''": '', '""': '', '': '', noopFunc: noop, trueFunc: () => true, falseFunc: () => false, throwFunc: () => { throw new Error(); }, noopPromiseResolve: () => Promise.resolve(new Response()), noopPromiseReject: () => Promise.reject(new Error()), noopCallbackFunc: () => noop, yes: 'yes', no: 'no', on: 'on', off: 'off' };
const value = s => Object.hasOwn(VALUES, s) ? VALUES[s] : s === '[]' || s === 'emptyArr' ? [] : s === '{}' || s === 'emptyObj' ? {} : /^-?\d+(\.\d+)?$/.test(s) ? +s : BAD;
// A page that puts something of another type there means something else by the name, and gets its way.
const set = (path, v) => { v = value(v || ''); if (v === BAD) return; let off = false; const other = n => off = off || n != null && v != null && typeof n !== typeof v; at(G, path, (o, k) => { const d = Object.getOwnPropertyDescriptor(o, k); if (d && !d.configurable || other(o[k])) return; Object.defineProperty(o, k, { configurable: true, enumerable: !!d && d.enumerable, get: () => v, set(n) { if (other(n)) v = n; } }); }); };

// Paths into JSON: `a.b`, `a.[].b` for each item, `a.*.b` for each value, `a.[-].b` and `a.{-}.b` drop those that have `b`.
const has = (o, p) => walk(o, p, () => true), kill = (o, p) => walk(o, p, (o, k) => delete o[k]);
const walk = (o, p, f) => {
  if (!isObj(o)) return false;
  const i = p.indexOf('.'), k = i < 0 ? p : p.slice(0, i), rest = i < 0 ? '' : p.slice(i + 1);
  if (k === '[-]') { let r = false; if (Array.isArray(o)) for (let j = o.length; j--;) if (has(o[j], rest)) { o.splice(j, 1); r = true; } return r; }
  if (k === '{-}') { let r = false; for (const j of Object.keys(o)) if (has(o[j], rest)) r = delete o[j]; return r; }
  if (k === '[]' || k === '*' || k === '{}') { let r = false; if (k !== '[]' || Array.isArray(o)) for (const j of Object.keys(o)) if (rest ? walk(o[j], rest, f) : k === '*' && f(o, j)) r = true; return r; }
  return Object.hasOwn(o, k) && (rest ? walk(o[k], rest, f) : f(o, k));
};
const list = s => (s || '').split(/\s+/).filter(Boolean);
const pruner = (paths, needs) => { paths = list(paths); needs = list(needs); return o => { if (!isObj(o) || !needs.every(n => has(o, n))) return false; let r = false; for (const p of paths) if (kill(o, p)) r = true; return r; }; };
let prunes, answers;
const everywhere = f => {
  if (prunes) return prunes.push(f); prunes = [f];
  const all = (o, s) => { for (const f of prunes) try { f(o, s); } catch { } return o; };
  wrap(JSON, 'parse', (t, me, a) => all(Reflect.apply(t, me, a), a[0])); wrap(Response.prototype, 'json', (t, me, a) => Reflect.apply(t, me, a).then(o => all(o)));
};
// Changes an answer from the network before the page reads it: `prune` what it says as JSON, `raw` its text.
const clean = (url, s) => {
  const l = answers.filter(a => a.match(url || '')); if (!l.length || typeof s !== 'string') return s;
  for (const a of l) if (a.raw) try { s = a.raw(s); } catch { }
  const p = l.filter(a => a.prune); if (!p.length) return s;
  try { const o = parse(s); let r = false; for (const a of p) if (a.prune(o, s)) r = true; return r ? text(o) : s; } catch { return s; }
};
const bytes = (url, b) => { if (!answers.some(a => a.raw && a.match(url || ''))) return b; const s = new TextDecoder().decode(b), n = clean(url, s); return n === s ? b : new TextEncoder().encode(n).buffer; };
// `propsToMatch, url:… method:…`; only the address is looked at.
const target = a => { const i = a.indexOf('propsToMatch'), s = i < 0 ? '' : a[i + 1] || '', m = /(?:^|\s)url:(\S+)/.exec(s); return like(m ? m[1] : /^\w+:(?!\/)/.test(s) ? '' : s); };
const answer = r => {
  if (answers) return answers.push(r); answers = [r];
  const all = (url, o) => { for (const a of answers) if (a.prune && a.match(url || '')) try { a.prune(o); } catch { } return o; };
  wrap(Response.prototype, 'text', (t, me, a) => Reflect.apply(t, me, a).then(s => clean(me.url, s)));
  wrap(Response.prototype, 'json', (t, me, a) => Reflect.apply(t, me, a).then(o => all(me.url, o)));
  wrap(Response.prototype, 'arrayBuffer', (t, me, a) => Reflect.apply(t, me, a).then(b => bytes(me.url, b)));
  const seen = new WeakMap();
  for (const k of ['responseText', 'response']) {
    const d = Object.getOwnPropertyDescriptor(XMLHttpRequest.prototype, k); if (!d || !d.get) continue;
    Object.defineProperty(XMLHttpRequest.prototype, k, { ...d, get() {
      const v = d.get.call(this); if (this.readyState !== 4) return v;
      const c = seen.get(this); if (c && c[0] === v) return c[1];
      const n = !isObj(v) ? clean(this.responseURL, v) : this.responseType === 'json' ? all(this.responseURL, v) : this.responseType === 'arraybuffer' ? bytes(this.responseURL, v) : v;
      seen.set(this, [v, n]); return n;
    } });
  }
};
// A list of segments of a film, without those that `needle` is about.
const m3u = needle => {
  const m = /^\/(.+)\/([a-z]*m[a-z]*)$/.exec(needle), f = like(needle);
  return s => {
    if (!/^\s*#EXTM3U/.test(s)) return s; if (m) return s.replace(new RegExp(m[1], m[2].includes('g') ? m[2] : m[2] + 'g'), '');
    const out = []; let own = 0;
    // What is said about a segment stands in the lines before its address.
    for (const l of s.split('\n')) { if (l[0] === '#' || !l.trim()) { if (/^#EXTINF/.test(l)) own = out.length; if (!f(l) || /^#EXT(M3U|INF|-X-(VERSION|TARGETDURATION|MEDIA-SEQUENCE|ENDLIST))/.test(l)) out.push(l); } else { if (f(l)) out.length = Math.min(own, out.length); else out.push(l); own = out.length; } }
    return out.join('\n');
  };
};
const xpath = (q, at) => { const r = (at.ownerDocument || at).evaluate(q, at, null, 7, null), l = []; for (let i = 0; i < r.snapshotLength; i++) l.push(r.snapshotItem(i)); return l; };
const xml = (sel, needs) => s => {
  if (!/^\s*</.test(s)) return s;
  const d = new DOMParser().parseFromString(s, 'text/xml'), m = /^xpath\(([^]*)\)$/.exec(sel); if (d.querySelector('parsererror') || needs && !d.querySelector(needs)) return s;
  const l = m ? xpath(m[1], d) : [...d.querySelectorAll(sel)]; for (const n of l) if (n.nodeType === 2) n.ownerElement.removeAttribute(n.name); else n.remove();
  return l.length ? new XMLSerializer().serializeToString(d) : s;
};

// JSONPath, as far as lists use it: `.a.b`, `..a` at any depth, `*`, `./…/`, `['a']`, `[0]`, and `[?.a.b=="c"]`,
// which keeps what has that in it. Returns a function that takes everything out that the path leads to.
const jsonPath = src => {
  const s = src.replace(/^v\d+:/, ''); let i = 0; const bad = () => { throw new SyntaxError(`JSONPath ${src}`); };
  const regex = () => { let j = i + 1, set = false; for (; j < s.length && (set || s[j] !== '/'); j++) if (s[j] === '\\') j++; else if (s[j] === '[') set = true; else if (s[j] === ']') set = false; const f = /^[a-z]*/.exec(s.slice(j + 1))[0], r = new RegExp(s.slice(i + 1, j), f.replace(/[gy]/g, '')); i = j + 1 + f.length; return r; };
  const quoted = () => { const q = s[i++]; let t = ''; for (; i < s.length && s[i] !== q; i++) t += s[i] === '\\' ? s[++i] : s[i]; i++; return t; };
  const test = () => {
    const m = /^(==|!=|\*=|\^=|\$=|<=|>=|=(?=\/)|<|>)/.exec(s.slice(i)); if (!m) return () => true; i += m[0].length;
    if (s[i] === '/') { const r = regex(); return v => typeof v === 'string' && r.test(v) === (m[0] !== '!='); }
    let w; if (s[i] === '"' || s[i] === "'") w = quoted(); else { const t = /^[^\]&|\s]*/.exec(s.slice(i))[0]; i += t.length; w = t === 'null' ? null : t === 'true' ? true : t === 'false' ? false : t !== '' && !isNaN(t) ? +t : t; }
    const has = f => v => typeof v === 'string' && f.call(v, String(w)), S = String.prototype;
    return { '==': v => v === w, '!=': v => v !== w, '*=': has(S.includes), '^=': has(S.startsWith), '$=': has(S.endsWith), '<': v => v < w, '>': v => v > w, '<=': v => v <= w, '>=': v => v >= w }[m[0]] || bad();
  };
  const path = () => {
    const l = []; if (s[i] === '$') i++;
    while (s[i] === '.' || s[i] === '[') {
      let deep = false;
      if (s[i] === '.') {
        i++; if (s[i] === '.') { deep = true; i++; }
        // `..[?…]` is about all that is in there, and `..["a"]` is another way to write `..a`.
        if (s[i] !== '[' || s[i + 1] === '?') {
          if (s[i] === '[') l.push({ deep, key: () => true }); else if (s[i] === '*') { i++; l.push({ deep, key: () => true }); } else if (s[i] === '/') { const r = regex(); l.push({ deep, key: k => r.test(k) }); }
          else { const m = /^[^.[\]=!*^$<>&|\s()]+/.exec(s.slice(i)) || bad(); i += m[0].length; l.push({ deep, key: k => k === m[0] }); }
          continue;
        }
      }
      i++;
      if (s[i] === '?') { i++; const not = s[i] === '!' && !!++i, p = path(), t = test(); l.push({ where: v => find(v, p).some(r => t(r[0][r[1]])) !== not }); }
      else { let k; if (s[i] === '*') { i++; k = () => true; } else if (s[i] === '"' || s[i] === "'") { const t = quoted(); k = x => x === t; } else { const t = /^\d+/.exec(s.slice(i)) || bad(); i += t[0].length; k = x => x === t[0]; } l.push({ deep, key: k }); }
      if (s[i++] !== ']') bad();
    }
    return l;
  };
  // Places are pairs of an object and a key in it.
  const find = (root, steps) => {
    let l = [[{ '': root }, '']], left = 300000;
    for (const p of steps) {
      const n = [], into = o => { if (!isObj(o)) return; for (const k of Object.keys(o)) { if (left-- < 0) return; if (p.key(k)) n.push([o, k]); if (p.deep) into(o[k]); } };
      for (const r of l) if (p.where) { if (p.where(r[0][r[1]])) n.push(r); } else into(r[0][r[1]]);
      l = n;
    }
    return l;
  };
  const steps = path(); if (i < s.length || !steps.length) bad();
  return o => { const l = find(o, steps); for (const [o, k] of l.reverse()) if (Array.isArray(o)) o.splice(+k, 1); else delete o[k]; return l.length > 0; };
};
const after = (l, k) => { const i = l.indexOf(k); return i < 0 ? undefined : l[i + 1] || ''; };
const editor = (path, more) => { const f = jsonPath(path), m = after(more, 'matches'), t = m && like(m); return (o, s) => isObj(o) && (!t || s === undefined || t(s)) && f(o); };
const lines = f => s => s.split('\n').map(l => { try { const o = parse(l); return f(o, l) ? text(o) : l; } catch { return l; } }).join('\n');

// Scripts that touch a property end with an error that is not reported.
const stop = () => { throw new ReferenceError('blocked-' + token); }, token = Math.random().toString(36).slice(2);
let quiet = () => { quiet = noop; G.addEventListener('error', e => { if (String(e.message).includes(token)) { e.stopImmediatePropagation(); e.preventDefault(); } }, true); };
const guard = (path, test, read, write) => { quiet(); at(G, path, (o, k) => { const d = Object.getOwnPropertyDescriptor(o, k); if (d && !d.configurable) return; let v = o[k]; Object.defineProperty(o, k, { configurable: true, enumerable: !!d && d.enumerable, get() { if (read && test()) stop(); return d && d.get ? d.get.call(this) : v; }, set(n) { if (write && test()) stop(); if (d && d.set) d.set.call(this, n); else v = n; } }); }); };
// `500`, `100-500`, `100-`, `-500`, `!500`.
const span = s => { const m = /^(!?)(\d*)(-?)(\d*)$/.exec(s || ''); if (!m || !m[2] && !m[4]) return () => true; const lo = +m[2], hi = !m[3] ? lo : m[4] ? +m[4] : Infinity; return n => (n >= lo && n <= hi) !== !!m[1]; };
const timer = (name, needle, delay) => { if (!needle && !delay) return; const f = like(needle), g = span(delay); wrap(G, name, (t, me, a) => { if (f(source(a[0])) && g(Math.trunc(+a[1] || 0))) a[0] = noop; return Reflect.apply(t, me, a); }); };
const speed = (name, needle, delay, by) => { const f = like(needle), n = delay === '*' ? NaN : parseInt(delay || 1000), y = parseFloat(by), x = isNaN(y) ? .05 : Math.min(50, Math.max(.001, y)); wrap(G, name, (t, me, a) => { if ((isNaN(n) || +a[1] === n) && f(source(a[0]))) a[1] *= x; return Reflect.apply(t, me, a); }); };
const props = s => { const l = list(s).map(p => { const m = /^(url|method|body|mode|credentials):(.+)$/.exec(p); return m ? [m[1], like(m[2])] : ['url', like(p)]; }); return o => l.every(([k, f]) => f(String(o[k] === undefined ? '' : o[k]))); };
// Calls `f` when the document has been parsed, with `complete` when all has loaded, with `stay` after every change since then, and with `asap` also before.
const watch = (how, f) => {
  const has = w => new RegExp(`\\b${w}\\b`).test(how || ''); let due = false, o = null;
  const go = () => { due = false; f(); }, look = () => { f(); if (!o) (o = new MutationObserver(() => { if (!due) { due = true; requestAnimationFrame(go); } })).observe(document, { subtree: true, childList: true, attributes: true }); };
  const end = has('stay') ? look : () => { f(); if (o) o.disconnect(); };
  if (has('asap')) look();
  if (has('complete')) G.addEventListener('load', end, { once: true }); else document.addEventListener('DOMContentLoaded', end, { once: true });
};
// The functions that are running, one after the other: how many there are, then `name address:line:column` of each.
// The page's own address stands there as `inlineScript`, and that of a text that has been run as `injectedScript`.
const trace = () => {
  const here = location.href.replace(/#.*$/, ''), l = [];
  for (const s of (new Error().stack || '').split('\n')) { const m = /^\s*at (.*?) \((.*?)(:\d+:\d+)?\)$/.exec(s); if (m && !m[2].startsWith('graviton:')) l.push(`${/^</.test(m[1]) ? '' : m[1] + ' '}${m[2].split('#')[0] === here ? 'inlineScript' : m[2] === '<input>' ? 'injectedScript' : m[2]}${m[3] || ''}`); }
  return `stackDepth:${l.length}\t${l.join('\t')}`;
};
// Empties elements before the page gets to use them, above all scripts before they run.
let strips; const strip = (name, needle, ...more) => {
  const f = like(needle), no = after(more, 'excludes'), and = after(more, 'includes'), not = no ? like(no) : () => false, also = like(and || ''), n = name.toLowerCase();
  const rule = { n, seen: new WeakSet(), look(e) { if (this.seen.has(e)) return; this.seen.add(e); const t = e.textContent; if (t && f(t) && also(t) && !not(t)) e.textContent = ''; } };
  if (strips) return strips.push(rule); strips = [rule];
  const go = l => { for (const r of strips) if (r.n !== '#text') for (const e of [...document.getElementsByTagName(r.n)]) r.look(e); else for (const m of l) for (const e of m.addedNodes) if (e.nodeType === 3) r.look(e); else if (e.nodeType === 1) for (const t of xpath('.//text()', e)) r.look(t); };
  const o = new MutationObserver(go); o.observe(document, { childList: true, subtree: true }); G.addEventListener('load', () => { go(o.takeRecords()); if (!more.includes('stay')) o.disconnect(); }, { once: true });
};
// Only words that say yes or no to something: a list cannot sign anybody in with them.
const WORDS = /^(?:\d{1,5}|t|true|f|false|y|yes|n|no|none|ok|on|off|i|in|out|accept(?:ed|all)?|reject(?:ed|all)?|allow(?:ed)?|disallow(?:ed)?|den(?:y|ied)|agreed?|disagreed?|enabled?|disabled?|necessary|required|essential|approved?|granted|declined?|(?:un)?checked|hidden?|hide|shown?|dismiss(?:ed)?|closed?|done|seen|visited|default|undefined|null)?$/i;
const cookies = () => document.cookie.split(/;\s*/).filter(Boolean).map(c => { const i = c.indexOf('='); return i < 0 ? ['', c] : [c.slice(0, i), c.slice(i + 1)]; });
const setCookie = (k, v, path, ...more) => {
  if (!k || /[=;\s]/.test(k) || !WORDS.test(v = v === "''" ? '' : v || '') || /[;\s]/.test(path || '')) return;
  const now = () => cookies().find(c => c[0] === k), old = now(); if (old && (old[1] === v || after(more, 'dontOverwrite'))) return;
  document.cookie = `${k}=${v}${path === 'none' ? '' : `; path=${path || '/'}`}${/^__(Secure|Host)-/.test(k) ? '; secure' : ''}`;
  // Only if the cookie is there now, or this would go on for ever.
  if (after(more, 'reload')) { const c = now(); if (c && c[1] === v) location.reload(); }
};
const dropCookies = (needle, ...more) => {
  const f = like(needle), go = () => {
    for (const [k] of cookies()) if (f(k)) { const h = location.hostname.split('.'), end = `${k}=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=`; for (const p of new Set(['/', location.pathname, location.pathname.replace(/\/[^/]*$/, '') || '/'])) { document.cookie = end + p; for (let i = 0; i < h.length - 1; i++) document.cookie = `${end}${p}; domain=${h.slice(i).join('.')}`; } }
  };
  go(); document.addEventListener('DOMContentLoaded', go, { once: true }); G.addEventListener('beforeunload', go);
  let due = false; for (const e of list(after(more, 'when'))) document.addEventListener(e, () => { if (!due) { due = true; setTimeout(() => { due = false; go(); }, 1000); } }, { passive: true, capture: true });
};
// Where a link leads in the end: `?name` from its address, `[name]` from an attribute, or its `text`. More steps may follow.
const clear = (sel, how) => {
  const steps = (how || 'text').match(/\/(?:\\.|[^/\\])+\/[a-z]*|\S+/g) || [], http = s => { try { const u = new URL(s); return /^https?:$/.test(u.protocol) ? u.href : ''; } catch { return ''; } };
  const lead = e => {
    let s = /^[?&#/]/.test(steps[0]) ? e.href : '';
    for (const p of steps) {
      if (p === 'text') s = e.textContent.trim(); else if (/^\[.+\]$/.test(p)) s = e.getAttribute(p.slice(1, -1)) || '';
      else if (/^[?&]/.test(p)) s = new URL(s, location.href).searchParams.get(p.slice(1)) || ''; else if (p === '#') s = new URL(s, location.href).hash.slice(1);
      else if (p[0] === '/') { const m = /^\/(.+)\/([a-z]*)$/.exec(p), r = m && new RegExp(m[1], m[2]).exec(s); s = r ? r[1] || r[0] : ''; }
      else if (p === '-base64' || p === '-safebase64') s = atob(s.replace(/-/g, '+').replace(/_/g, '/')); else if (p === '-uricomponent') s = decodeURIComponent(s); else if (p === '+https') s = s.replace(/^http:/, 'https:').replace(/^(?!https:)/, 'https://'); else return '';
      if (!s) return '';
    }
    return http(s);
  };
  watch('stay', () => { for (const e of document.querySelectorAll(sel)) try { const u = lead(e); if (u && u !== e.href) e.setAttribute('href', u); } catch { } });
};
// A script that looks for blockers, and always finds none: the interface of FuckAdBlock and BlockAdBlock.
const noDetector = () => {
  class Detector { setOption() { return this; } check() { return true; } emitEvent() { return this; } clearEvent() { return this; } on(found, f) { return found ? this : this.onNotDetected(f); } onDetected() { return this; } onNotDetected(f) { if (typeof f === 'function') setTimeout(f, 1); return this; } }
  const d = new Detector(); for (const k of ['FuckAdBlock', 'BlockAdBlock', 'SniffAdBlock']) keep(k, Detector); for (const k of ['fuckAdBlock', 'blockAdBlock', 'sniffAdBlock', 'duckAdBlock']) keep(k, d);
};
const keep = (k, v) => { const d = Object.getOwnPropertyDescriptor(G, k); if (!d || d.configurable) Object.defineProperty(G, k, { configurable: false, enumerable: true, get: () => v, set: noop }); };
const chars = 'abcdefghijklmnopqrstuvwxyz0123456789 ';
// What a request gets that is not sent.
const body = s => {
  if (!s || s === "''" || s === 'emptyStr') return ''; if (s === 'emptyObj' || s === '{}') return '{}'; if (s === 'emptyArr' || s === '[]') return '[]';
  const m = /^length:(\d+)(?:-(\d+))?$/.exec(s), lo = m ? Math.min(+m[1], 500000) : s === 'true' ? 10 : s.startsWith('war:') ? 5000 : 0, hi = m && m[2] ? Math.min(+m[2], 500000) : lo;
  let t = ''; for (let n = lo + Math.floor(Math.random() * (hi - lo + 1)); t.length < n;) t += chars[Math.floor(Math.random() * chars.length)]; return t;
};
const store = (s, k, v) => { if (/^(undefined|null|true|false|yes|no|on|off|\d{1,5}|''|\{\}|\[\]|\$remove\$|)$/.test(v || '')) try { if (v === '$remove$') s.removeItem(k); else s.setItem(k, v === "''" ? '' : v || ''); } catch { } };

const RUN = {
  set, 'json-prune': (a, b) => everywhere(pruner(a, b)), 'json-prune-fetch-response': (...a) => answer({ match: target(a), prune: pruner(a[0], a[1]) }),
  'json-edit': (p, ...more) => everywhere(editor(p, more)), 'json-edit-fetch-response': (p, ...more) => answer({ match: target(more), prune: editor(p, more) }), 'jsonl-edit-xhr-response': (p, ...more) => answer({ match: target(more), raw: lines(editor(p, more)) }),
  'json-edit-fetch-request': (p, ...more) => { const f = editor(p, more), m = target(more); wrap(G, 'fetch', (t, me, a) => { const o = a[1]; if (o && typeof o.body === 'string' && m(String(isObj(a[0]) && a[0].url || a[0]))) try { const b = parse(o.body); if (f(b, o.body)) a[1] = { ...o, body: text(b) }; } catch { } return Reflect.apply(t, me, a); }); },
  'edit-object-on-setter': (path, p) => { const f = jsonPath(p), go = v => { if (isObj(v)) try { f(v); } catch { } return v; }; at(G, path, (o, k) => { const d = Object.getOwnPropertyDescriptor(o, k); if (d && !d.configurable) return; let v = go(o[k]); Object.defineProperty(o, k, { configurable: true, enumerable: !!d && d.enumerable, get: () => v, set(n) { v = go(n); } }); }); },
  'xml-prune': (sel, needs, url) => answer({ match: like(url), raw: xml(sel, needs) }), 'm3u-prune': (needle, url) => answer({ match: like(url), raw: m3u(needle) }),
  aopr: p => guard(p, () => true, true, false), aopw: p => guard(p, () => true, false, true), aost: (p, needle) => { const f = like(needle); guard(p, () => f(trace()), true, false); },
  acs: (p, needle, src) => { const f = like(needle), g = src && like(src); guard(p, () => { const s = document.currentScript; return !!s && (g ? g(s.src || '') : !s.src || !needle) && f(s.textContent); }, true, true); },
  nostif: (n, d) => timer('setTimeout', n, d), nosiif: (n, d) => timer('setInterval', n, d), 'nano-stb': (...a) => speed('setTimeout', ...a), 'nano-sib': (...a) => speed('setInterval', ...a),
  aeld: (type, needle, ...more) => { const t = like(type), f = like(needle), i = more.indexOf('elements'), q = i < 0 ? '' : more[i + 1], on = e => !q || (q === 'window' ? !e || e === G : q === 'document' ? e === document : e instanceof Element && e.matches(q)); wrap(EventTarget.prototype, 'addEventListener', (x, me, a) => { if (on(me) && t(String(a[0])) && f(isObj(a[1]) && a[1].handleEvent ? source(a[1].handleEvent) : source(a[1]))) return; return Reflect.apply(x, me, a); }); },
  'no-fetch-if': (p, say, kind) => { if (!p) return; const f = props(p), m = /"type"\s*:\s*"(\w+)"/.exec(kind || ''), type = m ? m[1] : kind && /^\w+$/.test(kind) ? kind : 'basic'; wrap(G, 'fetch', (t, me, a) => { const r = a[0], o = { ...(isObj(r) && !(r instanceof URL) ? { url: r.url, method: r.method } : { url: String(r) }), ...(a[1] || {}) }; o.method = o.method || 'GET'; if (!f(o)) return Reflect.apply(t, me, a); const n = new Response(body(say)); try { Object.defineProperties(n, { url: { value: new URL(o.url, location.href).href }, type: { value: type } }); } catch { } return Promise.resolve(n); }); },
  'no-xhr-if': (p, say) => { if (!p) return; const f = props(p), hit = new WeakSet(); wrap(XMLHttpRequest.prototype, 'open', (t, me, a) => { if (f({ method: String(a[0]), url: String(a[1]) })) hit.add(me); else hit.delete(me); return Reflect.apply(t, me, a); }); wrap(XMLHttpRequest.prototype, 'send', (t, me, a) => { if (!hit.has(me)) return Reflect.apply(t, me, a); const s = body(say); let r = s; if (me.responseType === 'json') try { r = parse(s); } catch { r = null; } for (const [k, v] of [['readyState', 4], ['status', 200], ['statusText', 'OK'], ['response', r], ['responseText', s]]) Object.defineProperty(me, k, { value: v, configurable: true }); setTimeout(() => { for (const e of ['readystatechange', 'load', 'loadend']) me.dispatchEvent(new Event(e)); }, 1); }); },
  nowoif: p => { const f = like(p === '1' || p === '0' ? '' : p); wrap(G, 'open', (t, me, a) => f(a.join(' ')) ? null : Reflect.apply(t, me, a)); },
  'noeval-if': n => { const f = like(n); wrap(G, 'eval', (t, me, a) => f(String(a[0])) ? undefined : Reflect.apply(t, me, a)); }, noeval: () => { G.eval = noop; },
  ra: (names, sel, how) => { const l = (names || '').split(/\s*\|\s*/), q = sel || l.map(n => `[${n}]`).join(), f = () => { for (const e of document.querySelectorAll(q)) for (const n of l) if (e.hasAttribute(n)) e.removeAttribute(n); }; watch(how, f); },
  rc: (names, sel, how) => { const l = (names || '').split(/\s*\|\s*/), q = sel || l.map(n => '.' + n).join(), f = () => { for (const e of document.querySelectorAll(q)) for (const n of l) if (e.classList.contains(n)) e.classList.remove(n); }; watch(how, f); },
  'set-local-storage-item': (k, v) => store(G.localStorage, k, v), 'set-session-storage-item': (k, v) => store(G.sessionStorage, k, v),
  norafif: n => { if (!n) return; const f = like(n); wrap(G, 'requestAnimationFrame', (t, me, a) => { if (f(source(a[0]))) a[0] = noop; return Reflect.apply(t, me, a); }); },
  rmnt: strip, 'href-sanitizer': clear, 'set-cookie': setCookie, 'set-cookie-reload': (k, v, path, ...more) => setCookie(k, v, path, ...more, 'reload', '1'), 'remove-cookie': dropCookies,
  'set-attr': (sel, k, v, how) => { if (!k || /^(on|srcdoc$|style$)/i.test(k)) return; const m = /^\[(.+)\]$/.exec(v || ''); if (!m && !/^(\d{1,5}|true|false|)$/.test(v || '')) return; watch(how || 'stay', () => { for (const e of document.querySelectorAll(sel)) { const n = m ? e.getAttribute(m[1]) : v || ''; if (n !== null && n !== e.getAttribute(k) && !/^\s*javascript:/i.test(n)) e.setAttribute(k, n); } }); },
  'spoof-css': (sel, ...more) => { const v = new Map(); for (let i = 0; i + 1 < more.length; i += 2) v.set(more[i].replace(/-[a-z]/g, c => c[1].toUpperCase()), more[i + 1]); const say = k => v.get(String(k).replace(/-[a-z]/g, c => c[1].toUpperCase())); wrap(G, 'getComputedStyle', (t, me, a) => { const s = Reflect.apply(t, me, a); if (!(a[0] instanceof Element) || !a[0].matches(sel)) return s; return new Proxy(s, { get(o, k) { if (k === 'getPropertyValue') return n => { const x = say(n); return x === undefined ? o.getPropertyValue(n) : x; }; const x = typeof k === 'string' ? say(k) : undefined; if (x !== undefined) return x; const y = o[k]; return typeof y === 'function' ? y.bind(o) : y; } }); }); },
  'prevent-innerHTML': (sel, needle) => { const d = Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML'), f = like(needle); if (d && d.set) Object.defineProperty(Element.prototype, 'innerHTML', { ...d, set(v) { if ((!sel || sel === '*' || this.matches(sel)) && f(String(v))) return; d.set.call(this, v); } }); },
  // Pages that want people to run a command have put it on the clipboard for them.
  'prevent-clipboard-write': needle => {
    if (!needle) return; const f = like(needle), c = navigator.clipboard, C = c && (Object.hasOwn(c, 'writeText') ? c : Object.getPrototypeOf(c)), D = G.DataTransfer && DataTransfer.prototype;
    const picked = () => { const e = document.activeElement; try { if (e && typeof e.value === 'string' && e.selectionEnd > e.selectionStart) return e.value.slice(e.selectionStart, e.selectionEnd); } catch { } return String(getSelection()); };
    if (C) { wrap(C, 'writeText', (t, me, a) => f(String(a[0])) ? Promise.resolve() : Reflect.apply(t, me, a)); wrap(C, 'write', (t, me, a) => Promise.all([...a[0] || []].map(i => i.types.includes('text/plain') ? i.getType('text/plain').then(b => typeof b === 'string' ? b : b.text()) : '')).then(l => l.some(s => s && f(s)) ? undefined : Reflect.apply(t, me, a))); }
    if (D) wrap(D, 'setData', (t, me, a) => f(String(a[1])) ? undefined : Reflect.apply(t, me, a)); wrap(Document.prototype, 'execCommand', (t, me, a) => /^(copy|cut)$/i.test(a[0]) && f(picked()) ? true : Reflect.apply(t, me, a));
  },
  'prevent-canvas': kind => { const f = like(kind); wrap(HTMLCanvasElement.prototype, 'getContext', (t, me, a) => f(String(a[0])) ? null : Reflect.apply(t, me, a)); },
  'disable-newtab-links': () => G.addEventListener('click', e => { const a = e.target instanceof Element && e.target.closest('a[target="_blank"]'); if (a) e.preventDefault(); }, true),
  'window-close-if': needle => { if (like(needle)(/^\/\^?https?/.test(needle || '') ? location.href : location.pathname + location.search)) G.close(); }, 'alert-buster': () => { G.alert = m => console.info(m); },
  nofab: noDetector, 'popads-dummy': () => { keep('PopAds', {}); keep('popns', {}); }, 'popads.net': () => { for (const k of ['PopAds', 'popns']) guard(k, () => true, false, true); },
  // Texts that are run and are made to look for blockers.
  nobab: () => { const f = s => typeof s === 'string' && (/blockadblock|babasbm/i.test(s) || /\bbabn\b/.test(s) || ['clientWidth', 'fromCharCode', 'DOMContentLoaded', 'sessionStorage', 'Math.random', 'adblock'].filter(w => s.toLowerCase().includes(w.toLowerCase())).length > 4); wrap(G, 'eval', (t, me, a) => { if (!f(a[0])) return Reflect.apply(t, me, a); const e = document.body; if (e) e.style.removeProperty('visibility'); }); wrap(G, 'setTimeout', (t, me, a) => { if (f(a[0])) a[0] = noop; return Reflect.apply(t, me, a); }); },
  // Nothing to do here: the browser has no WebRTC, and looks itself after the last one.
  nowebrtc: noop, 'refresh-defuser': noop,
  // Graviton's own: jumps to the end of ads that are part of the player, and uses its skip button.
  'skip-player-ads': (player, showing, skip) => {
    let seen, muted = false, again = 0;
    const go = () => {
      const v = seen.querySelector('video'); clearTimeout(again); if (!v) return;
      if (!seen.matches(showing)) { if (muted) v.muted = muted = false; return; }
      if (!v.muted) v.muted = muted = true;
      const b = seen.querySelector(skip); if (b) b.click();
      if (v.duration > 0 && isFinite(v.duration) && v.currentTime < v.duration - .2) v.currentTime = v.duration - .1;
      again = setTimeout(go, 300);
    };
    // Only the player is watched, not the whole page.
    const find = () => { const p = document.querySelector(player); if (p && p !== seen) { seen = p; new MutationObserver(go).observe(p, { attributes: true, attributeFilter: ['class'] }); go(); } setTimeout(find, seen && seen.isConnected ? 5000 : 400); };
    find();
  },
};
const ALSO = { 'json-prune-xhr-response': 'json-prune-fetch-response', 'json-edit-xhr-response': 'json-edit-fetch-response', 'jsonl-edit-fetch-response': 'jsonl-edit-xhr-response', 'abort-on-stack-trace': 'aost', 'remove-node-text': 'rmnt', 'cookie-remover': 'remove-cookie', 'prevent-requestAnimationFrame': 'norafif', 'no-requestAnimationFrame-if': 'norafif', 'nofab.js': 'nofab', 'prevent-fab': 'nofab', 'prevent-bab': 'nobab', 'prevent-refresh': 'refresh-defuser', 'close-window': 'window-close-if', 'set-constant': 'set', 'abort-on-property-read': 'aopr', 'abort-on-property-write': 'aopw', 'abort-current-script': 'acs', 'abort-current-inline-script': 'acs', acis: 'acs', 'prevent-setTimeout': 'nostif', 'no-setTimeout-if': 'nostif', 'prevent-setInterval': 'nosiif', 'no-setInterval-if': 'nosiif', 'adjust-setTimeout': 'nano-stb', 'adjust-setInterval': 'nano-sib', 'prevent-addEventListener': 'aeld', 'addEventListener-defuser': 'aeld', 'prevent-fetch': 'no-fetch-if', 'prevent-xhr': 'no-xhr-if', 'prevent-window-open': 'nowoif', 'window.open-defuser': 'nowoif', 'prevent-eval-if': 'noeval-if', 'remove-attr': 'ra', 'remove-class': 'rc' };
for (const line of calls.split('\n')) {
  // Commas that belong to an argument are written `\,`, unless there are quotes around all of it.
  const v = []; let i = 0;
  for (; ;) {
    while (line[i] === ' ') i++;
    const q = line[i]; let s = '', end = -1;
    if (q === '"' || q === "'" || q === '`') for (let j = i + 1; j < line.length; j++) if (line[j] === '\\') j++; else if (line[j] === q && /^\s*(,|$)/.test(line.slice(j + 1, j + 9))) { end = j; break; }
    if (end > i + 1) { s = line.slice(i + 1, end).replace(/\\([,"'`])/g, (m, c) => c === ',' || c === q ? c : m); i = line.indexOf(',', end); if (i < 0) i = line.length; }
    else { for (; i < line.length && line[i] !== ','; i++) if (line[i] === '\\' && line[i + 1] === ',') s += line[++i]; else if (line[i] === '\\') s += line[i] + (line[++i] ?? ''); else s += line[i]; s = s.trim(); }
    v.push(s); if (i++ >= line.length) break;
  }
  const n = v.shift().replace(/\.js$/, ''), f = Object.hasOwn(RUN, ALSO[n] || n) && RUN[ALSO[n] || n];
  if (f) try { f(...v); } catch (e) { console.debug('scriptlet', line, e); }
}
})
