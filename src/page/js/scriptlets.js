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
  const all = o => { for (const f of prunes) try { f(o); } catch { } return o; };
  wrap(JSON, 'parse', (t, me, a) => all(Reflect.apply(t, me, a))); wrap(Response.prototype, 'json', (t, me, a) => Reflect.apply(t, me, a).then(all));
};
const clean = (url, s) => { const l = answers.filter(a => a.match(url || '')); if (!l.length || typeof s !== 'string') return s; try { const o = parse(s); let r = false; for (const a of l) if (a.prune(o)) r = true; return r ? text(o) : s; } catch { return s; } };
// `propsToMatch, url:… method:…`; only the address is looked at.
const target = a => { const i = a.indexOf('propsToMatch'), s = i < 0 ? '' : a[i + 1] || '', m = /(?:^|\s)url:(\S+)/.exec(s); return like(m ? m[1] : /^\w+:(?!\/)/.test(s) ? '' : s); };
const answer = a => {
  const r = { prune: pruner(a[0], a[1]), match: target(a) }; if (answers) return answers.push(r); answers = [r];
  wrap(Response.prototype, 'text', (t, me, a) => Reflect.apply(t, me, a).then(s => clean(me.url, s)));
  wrap(Response.prototype, 'json', (t, me, a) => Reflect.apply(t, me, a).then(o => { for (const a of answers) if (a.match(me.url || '')) try { a.prune(o); } catch { } return o; }));
  const seen = new WeakMap();
  for (const k of ['responseText', 'response']) {
    const d = Object.getOwnPropertyDescriptor(XMLHttpRequest.prototype, k); if (!d || !d.get) continue;
    Object.defineProperty(XMLHttpRequest.prototype, k, { ...d, get() {
      const v = d.get.call(this); if (this.readyState !== 4) return v;
      if (isObj(v)) { if (this.responseType === 'json' && !seen.has(v)) { seen.set(v, 1); for (const a of answers) if (a.match(this.responseURL || '')) try { a.prune(v); } catch { } } return v; }
      const c = seen.get(this); if (c && c[0] === v) return c[1]; const n = clean(this.responseURL, v); seen.set(this, [v, n]); return n;
    } });
  }
};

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
const store = (s, k, v) => { if (/^(undefined|null|true|false|yes|no|on|off|\d{1,5}|''|\{\}|\[\]|\$remove\$|)$/.test(v || '')) try { if (v === '$remove$') s.removeItem(k); else s.setItem(k, v === "''" ? '' : v || ''); } catch { } };

const RUN = {
  set, 'json-prune': (a, b) => everywhere(pruner(a, b)), 'json-prune-fetch-response': (...a) => answer(a), 'json-prune-xhr-response': (...a) => answer(a),
  aopr: p => guard(p, () => true, true, false), aopw: p => guard(p, () => true, false, true),
  acs: (p, needle, src) => { const f = like(needle), g = src && like(src); guard(p, () => { const s = document.currentScript; return !!s && (g ? g(s.src || '') : !s.src || !needle) && f(s.textContent); }, true, true); },
  nostif: (n, d) => timer('setTimeout', n, d), nosiif: (n, d) => timer('setInterval', n, d), 'nano-stb': (...a) => speed('setTimeout', ...a), 'nano-sib': (...a) => speed('setInterval', ...a),
  aeld: (type, needle, ...more) => { const t = like(type), f = like(needle), i = more.indexOf('elements'), q = i < 0 ? '' : more[i + 1], on = e => !q || (q === 'window' ? !e || e === G : q === 'document' ? e === document : e instanceof Element && e.matches(q)); wrap(EventTarget.prototype, 'addEventListener', (x, me, a) => { if (on(me) && t(String(a[0])) && f(isObj(a[1]) && a[1].handleEvent ? source(a[1].handleEvent) : source(a[1]))) return; return Reflect.apply(x, me, a); }); },
  'no-fetch-if': p => { if (!p) return; const f = props(p); wrap(G, 'fetch', (t, me, a) => { const r = a[0], o = { ...(isObj(r) && !(r instanceof URL) ? { url: r.url, method: r.method } : { url: String(r) }), ...(a[1] || {}) }; o.method = o.method || 'GET'; return f(o) ? Promise.resolve(new Response('')) : Reflect.apply(t, me, a); }); },
  'no-xhr-if': p => { if (!p) return; const f = props(p), hit = new WeakSet(); wrap(XMLHttpRequest.prototype, 'open', (t, me, a) => { if (f({ method: String(a[0]), url: String(a[1]) })) hit.add(me); else hit.delete(me); return Reflect.apply(t, me, a); }); wrap(XMLHttpRequest.prototype, 'send', (t, me, a) => { if (!hit.has(me)) return Reflect.apply(t, me, a); for (const [k, v] of [['readyState', 4], ['status', 200], ['statusText', 'OK'], ['response', ''], ['responseText', '']]) Object.defineProperty(me, k, { value: v, configurable: true }); setTimeout(() => { for (const e of ['readystatechange', 'load', 'loadend']) me.dispatchEvent(new Event(e)); }, 1); }); },
  nowoif: p => { const f = like(p === '1' || p === '0' ? '' : p); wrap(G, 'open', (t, me, a) => f(a.join(' ')) ? null : Reflect.apply(t, me, a)); },
  'noeval-if': n => { const f = like(n); wrap(G, 'eval', (t, me, a) => f(String(a[0])) ? undefined : Reflect.apply(t, me, a)); }, noeval: () => { G.eval = noop; },
  ra: (names, sel, how) => { const l = (names || '').split(/\s*\|\s*/), q = sel || l.map(n => `[${n}]`).join(), f = () => { for (const e of document.querySelectorAll(q)) for (const n of l) if (e.hasAttribute(n)) e.removeAttribute(n); }; watch(how, f); },
  rc: (names, sel, how) => { const l = (names || '').split(/\s*\|\s*/), q = sel || l.map(n => '.' + n).join(), f = () => { for (const e of document.querySelectorAll(q)) for (const n of l) if (e.classList.contains(n)) e.classList.remove(n); }; watch(how, f); },
  'set-local-storage-item': (k, v) => store(G.localStorage, k, v), 'set-session-storage-item': (k, v) => store(G.sessionStorage, k, v),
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
const ALSO = { 'set-constant': 'set', 'abort-on-property-read': 'aopr', 'abort-on-property-write': 'aopw', 'abort-current-script': 'acs', 'abort-current-inline-script': 'acs', acis: 'acs', 'prevent-setTimeout': 'nostif', 'no-setTimeout-if': 'nostif', 'prevent-setInterval': 'nosiif', 'no-setInterval-if': 'nosiif', 'adjust-setTimeout': 'nano-stb', 'adjust-setInterval': 'nano-sib', 'prevent-addEventListener': 'aeld', 'addEventListener-defuser': 'aeld', 'prevent-fetch': 'no-fetch-if', 'prevent-xhr': 'no-xhr-if', 'prevent-window-open': 'nowoif', 'window.open-defuser': 'nowoif', 'prevent-eval-if': 'noeval-if', 'remove-attr': 'ra', 'remove-class': 'rc' };
for (const line of calls.split('\n')) {
  // Commas that belong to an argument are written `\,`; an argument may be quoted.
  const a = []; let s = ''; for (let i = 0; i < line.length; i++) if (line[i] === '\\' && line[i + 1] === ',') { s += ','; i++; } else if (line[i] === ',') { a.push(s); s = ''; } else s += line[i];
  a.push(s); const v = a.map(x => { x = x.trim(); return x.length > 1 && /^(['"`])[^]*\1$/.test(x) && x !== "''" ? x.slice(1, -1) : x; }), n = v.shift().replace(/\.js$/, ''), f = RUN[ALSO[n] || n];
  if (f) try { f(...v); } catch (e) { console.debug('scriptlet', line, e); }
}
})
