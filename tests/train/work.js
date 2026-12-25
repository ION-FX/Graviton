// What scripts of websites typically do, for tools/release.sh. Needs no document, see page.js for that.
// `times` is how often everything is repeated.
var Work = (function () {
  'use strict';
  // A bundle as bundlers write them: modules in an object, exports as getters.
  const mods = {
    11: (e, t, r) => {
      r.d(t, { A: () => o, clamp: () => i, noop: () => n });
      function n() {}
      const i = (e, t, r) => Math.max(t, Math.min(r, e));
      class o { static from(e) { return new this(e); } constructor(e) { this.v = e; this.next = null; } get twice() { return this.v * 2; } add(e) { return this.v += e, this; } }
    },
    12: (e, t, r) => {
      r.d(t, { memo: () => i, compose: () => o, assign: () => c });
      function i(e) { const t = new Map; return function (r) { const n = t.get(r); if (n !== void 0) return n; const i = e.call(this, r); return t.set(r, i), i; }; }
      function o(...e) { return e.length === 0 ? e => e : e.length === 1 ? e[0] : e.reduce((e, t) => (...r) => e(t(...r))); }
      var c = function () { return c = Object.assign || function (e) { for (var t = 1; t < arguments.length; t++) { var r = arguments[t]; for (var n in r) Object.prototype.hasOwnProperty.call(r, n) && (e[n] = r[n]); } return e; }, c.apply(this, arguments); };
    },
    13: (e, t, r) => {
      var n = r(11), i = r(12), a = Symbol.for('node');
      r.d(t, { h: () => s, render: () => p, diff: () => u, Component: () => l });
      function s(e, t) {
        for (var r, n, i = arguments.length, o = Array(i > 2 ? i - 2 : 0), c = 2; c < i; c++) o[c - 2] = arguments[c];
        const { key: u = null, ref: l, ...f } = t ?? {};
        return { $$typeof: a, type: e, key: u === null ? null : '' + u, ref: l, props: { ...f, children: o.length === 1 ? o[0] : o } };
      }
      class l { constructor(e) { this.props = e; this.state = {}; this.dirty = !1; } setState(e) { this.state = { ...this.state, ...(typeof e == 'function' ? e(this.state, this.props) : e) }; this.dirty = !0; } render() { return null; } }
      const f = /[&<>"]/g, d = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }, h = i.memo(e => e.replace(/[A-Z]/g, e => '-' + e.toLowerCase()));
      function p(e) {
        if (e == null || typeof e == 'boolean') return '';
        if (typeof e == 'string' || typeof e == 'number') return ('' + e).replace(f, e => d[e]);
        if (Array.isArray(e)) return e.map(p).join('');
        const { type: t, props: r } = e;
        if (typeof t == 'function') return p(t.prototype instanceof l ? new t(r).render() : t(r));
        let n = '<' + t;
        for (const e in r) {
          const t = r[e];
          if (e === 'children' || t == null || t === !1 || e.startsWith('on')) continue;
          if (e === 'style') { n += ' style="' + Object.entries(t).map(([e, t]) => h(e) + ':' + (typeof t == 'number' ? t + 'px' : t)).join(';') + '"'; continue; }
          n += ` ${e === 'className' ? 'class' : h(e)}="${p('' + t)}"`;
        }
        return n + '>' + p(r.children) + `</${t}>`;
      }
      // Compares two trees like the libraries do and returns the number of changes.
      function u(e, t, r = []) {
        if (e === t) return 0;
        if (!e || !t || typeof e != 'object' || typeof t != 'object') return e === t ? 0 : (r.push(t), 1);
        if (Array.isArray(e) && Array.isArray(t)) {
          let n = 0; const i = new Map;
          e.forEach((e, t) => i.set(e?.key ?? t, e));
          for (let e = 0; e < t.length; e++) { const o = t[e], a = o?.key ?? e; n += u(i.get(a), o, r), i.delete(a); }
          return n + i.size;
        }
        if (e.type !== t.type) return r.push(t), 1;
        let o = 0; const a = e.props || e, s = t.props || t;
        for (const e in a) e in s || o++;
        for (const e in s) if (e !== 'children' && !Object.is(a[e], s[e])) switch (e) { case 'style': for (const t in s[e]) a[e]?.[t] !== s[e][t] && o++; break; case 'onClick': break; default: o++; r.push([e, s[e]]); }
        return o + u(a.children, s.children, r);
      }
    },
    14: (e, t, r) => {
      // A store with reducers, selectors and listeners.
      const n = { id: 0, items: [], filter: 'all', user: { name: 'Ada', langs: ['en', 'de'] } };
      e.exports = {
        create(e, t = n) { let r = t, i = new Set; return { get: () => r, on(e) { i.add(e); return () => i.delete(e); }, dispatch(t) { const n = e(r, t); if (n !== r) { r = n; i.forEach(e => e(r, t)); } return t; } }; },
        reduce(e = n, t) {
          switch (t.type) {
            case 'items/add': return { ...e, id: e.id + 1, items: [...e.items, { id: e.id, title: t.title, done: !1, tags: t.tags || [], at: 17e11 + e.id * 36e5 }] };
            case 'items/toggle': return { ...e, items: e.items.map(e => e.id === t.id ? { ...e, done: !e.done } : e) };
            case 'items/remove': return { ...e, items: e.items.filter(({ id: e }) => e !== t.id) };
            case 'filter/set': return { ...e, filter: t.filter };
            default: return e;
          }
        },
        visible: e => e.items.filter(t => e.filter === 'all' || (e.filter === 'done') === t.done),
      };
    },
  };
  const cache = {};
  function req(id) { const c = cache[id]; if (c !== undefined) return c.exports; const m = cache[id] = { exports: {} }; mods[id].call(m.exports, m, m.exports, req); return m.exports; }
  req.d = (e, t) => { for (const r in t) req.o(t, r) && !req.o(e, r) && Object.defineProperty(e, r, { enumerable: !0, get: t[r] }); };
  req.o = (e, t) => Object.prototype.hasOwnProperty.call(e, t);

  // Classes the way older compilers write them.
  var __extends = function (d, b) { for (var p in b) if (Object.prototype.hasOwnProperty.call(b, p)) d[p] = b[p]; function __() { this.constructor = d; } d.prototype = (__.prototype = b.prototype, new __()); };
  var Emitter = function () { function E() { this.h = {}; this.count = 0; } E.prototype.on = function (n, f, c) { (this.h[n] || (this.h[n] = [])).push({ f: f, c: c }); return this; }; E.prototype.emit = function (n) { var a = Array.prototype.slice.call(arguments, 1), l = this.h[n]; if (!l) return !1; for (var i = 0; i < l.length; i++) l[i].f.apply(l[i].c || this, a); this.count++; return !0; }; return E; }();
  var Player = function (s) { __extends(P, s); function P(o) { var t = s.call(this) || this; t.o = o; t.time = 0; t.parts = []; t.on('tick', function (d) { t.time += d; }); t.on('tick', t.load, t); return t; } P.prototype.load = function () { if (this.parts.length > 40) this.parts.shift(); this.parts.push({ s: this.time, e: this.time + this.o.len, q: this.time % 3 ? 'hd' : 'sd' }); }; Object.defineProperty(P.prototype, 'end', { get: function () { return this.parts.length ? this.parts[this.parts.length - 1].e : 0; } }); return P; }(Emitter);

  const words = 'the of and a to in is you that it he was for on are as with his they at be this have from or one had by word but not what all were we when your can said there use an each which she do how their if will up other about out many then them these so some her would make like him into time has look two more write go see number no way could people my than first water been call who oil its now find long down day did get come made may part'.split(' ');
  let seed = 1;
  const rnd = n => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) % n;
  const text = n => { let s = ''; while (n--) s += (s && ' ') + words[rnd(words.length)]; return s; };

  const parts = {
    tree() {
      const { h, render, diff, Component } = req(13), S = req(14), st = S.create(S.reduce);
      let seen = 0; const off = st.on(s => { seen += s.items.length; });
      class Row extends Component { render() { const { item: t, onPick: p } = this.props; return h('li', { className: ['row', t.done && 'done', t.id % 2 ? 'odd' : 'even'].filter(Boolean).join(' '), 'data-id': t.id, style: { top: t.id * 20, opacity: t.done ? .5 : 1 }, onClick: () => p(t.id) }, h('b', null, t.title), t.tags.map((x, i) => h('i', { key: i, title: `#${x}` }, x)), h(When, { at: t.at })); } }
      const When = ({ at }) => { const d = new Date(at); return h('time', { dateTime: d.toISOString() }, `${d.getUTCDate()}.${d.getUTCMonth() + 1}.`); };
      const App = s => h('ul', { id: 'app', ariaLabel: s.user.name }, S.visible(s).map(t => h(Row, { key: t.id, item: t, onPick() {} })));
      for (let i = 0; i < 24; i++) st.dispatch({ type: 'items/add', title: text(4), tags: [words[i], words[i + 9]] });
      let old = App(st.get()), n = 0, len = 0;
      for (let i = 0; i < 24; i++) { st.dispatch({ type: 'items/toggle', id: i * 7 % 24 }); if (i % 6 === 5) st.dispatch({ type: 'items/remove', id: i }); st.dispatch({ type: 'filter/set', filter: i % 4 === 3 ? 'open' : 'all' }); const t = App(st.get()); n += diff(old, t); len += render(t).length; old = t; }
      off(); return n + len + seen;
    },
    json() {
      const a = Array.from({ length: 60 }, (_, i) => ({ id: i, name: text(3), price: rnd(9999) / 100, ok: i % 3 === 0, none: null, nested: { list: [i, -i, i / 7], 'long key': 'caf\u00e9 \u{1f600} "quoted"\n' } }));
      const s = JSON.stringify(a), b = JSON.parse(s, (k, v) => k === 'none' ? undefined : v);
      return s.length + JSON.stringify(JSON.parse(s), null, 2).length + b.reduce((x, { price: p }) => x + p, 0) + structured(a).length;
    },
    text() {
      let s = text(300), n = 0;
      n += s.split(' ').map(w => w[0].toUpperCase() + w.slice(1)).join(' ').length;
      n += s.replace(/\b(\w)(\w*)\b/g, (_, a, b) => b + a).length + (s.match(/th[aeiou]\w*/g) || []).length;
      for (const m of s.matchAll(/(?<first>[a-z]+)\s+(?<second>\w{3,})/g)) n += m.index + m.groups.first.length;
      for (const u of ['https://user@www.example.org:8080/a/b.html?x=1&y=%20#top', '/just/a/path', 'mailto:someone@example.com']) { const m = /^(?:([a-z][a-z0-9+.-]*):)?(?:\/\/([^/?#]*))?([^?#]*)(?:\?([^#]*))?(?:#(.*))?$/i.exec(u); n += m.filter(Boolean).length; n += encodeURIComponent(u).length + decodeURIComponent('%C3%A4%20' + encodeURI(u)).length; }
      const ua = 'Mozilla/5.0 (X11; Linux x86_64) Test/1.0'; if (/\b(?:MSIE |Trident\/|Edge\/|Firefox\/|OPR\/)(\d+)/.test(ua) || ua.indexOf('Mobi') >= 0) n++;
      for (let i = 0; i < 200; i++) { const c = s.charCodeAt(i); n += c > 96 && c < 123 ? 1 : 0; n ^= c << (i & 7); n += s.charAt(i) === ' ' ? 1 : s.at(-i - 1) === 'e' ? 2 : 0; }
      const css = '.a{color:red;margin:0 1px}.b .c>d{width:calc(100% - 3px)}'; let t = '', depth = 0; for (const c of css) { if (c === '{') depth++; else if (c === '}') depth--; else if (depth) t += c; } n += t.length;
      n += [...'na\u00efve \u{1f600}'].length + 'a-b_c d'.replace(/[-_ ](.)/g, (m, c) => c.toUpperCase()).length + '  x '.trim().padStart(9, '-').length + 'x'.repeat(50).lastIndexOf('x');
      return n + (12345.678).toFixed(2).length + (0.1 + 0.2 + '').length + parseInt('42px', 10) + parseFloat('3.5e2') + Number('0x1f') + (255).toString(16).length + [3, 1, 2].toString().length;
    },
    collections() {
      const m = new Map, s = new Set, w = new WeakMap, o = Object.create(null); let n = 0;
      for (let i = 0; i < 400; i++) { const k = words[i % words.length] + (i & 63), v = { i, k }; m.set(k, v); s.add(k.length > 5 ? v : k); w.set(v, i); o[k] = (o[k] || 0) + 1; }
      for (const [k, { i }] of m) n += k.length + i; for (const k in o) n += o[k]; s.forEach(v => { n += w.get(v) || 0; }); for (const v of m.values()) if (v.i % 3 === 0) m.delete(v.k);
      const a = [...m.keys()].sort(), b = [...m.values()].sort((x, y) => y.i - x.i || (x.k < y.k ? -1 : 1)), g = b.reduce((r, v) => ((r[v.k[0]] ||= []).push(v), r), {});
      n += a.indexOf('the0') + b.findIndex(v => v.i === 9) + Object.keys(g).length + a.concat(b).slice(3, 90).length + a.some(x => x === 'no') + a.every(x => x) + (a.includes('of1') ? 1 : 0);
      const q = []; for (let i = 0; i < 300; i++) { q.push(i); if (i % 3 === 0) n += q.shift(); if (i % 50 === 0) q.splice(1, 4, -1), q.reverse(); } return n + q.length + [1, [2, [3]]].flat(2).length + Math.max(...q);
    },
    numbers() {
      // Hashing, encoding and drawing maths on typed arrays.
      const b = new Uint8Array(1024), w = new Uint32Array(64), f = new Float64Array(128); let a = 0x67452301, c = 0, x = 0;
      for (let i = 0; i < b.length; i++) b[i] = i * 7 ^ i >> 3;
      for (let k = 0; k < 16; k++) { for (let i = 0; i < 16; i++) w[i] = b[k * 64 + i * 4] << 24 | b[k * 64 + i * 4 + 1] << 16 | b[k * 64 + i * 4 + 2] << 8 | b[k * 64 + i * 4 + 3]; for (let i = 16; i < 64; i++) { const s = w[i - 15], t = w[i - 2]; w[i] = w[i - 16] + ((s >>> 7 | s << 25) ^ (s >>> 18 | s << 14) ^ s >>> 3) + w[i - 7] + ((t >>> 17 | t << 15) ^ (t >>> 19 | t << 13) ^ t >>> 10) | 0; } for (let i = 0; i < 64; i++) a = Math.imul(a ^ w[i], 16777619) + (a << 5 | a >>> 27) >>> 0; }
      const t = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'; let s = ''; for (let i = 0; i < 300; i += 3) s += t[b[i] >> 2] + t[(b[i] & 3) << 4 | b[i + 1] >> 4] + t[(b[i + 1] & 15) << 2 | b[i + 2] >> 6] + t[b[i + 2] & 63];
      for (let i = 0; i < f.length; i++) { const r = i / 128 * Math.PI * 2; f[i] = Math.sin(r) * Math.sqrt(i) + Math.cos(r) / (i + 1); x += f[i] * f[i]; c += Math.round(x) % 3 - Math.floor(x / 7); }
      const g = (t, a, b, c, d) => { const u = 1 - t; return u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d; }; for (let i = 0; i < 200; i++) x += g(i / 200, 0, .1, .25, 1);
      return a + c + x + s.length + b.subarray(8, 80).reduce((p, q) => p + q) + new DataView(b.buffer).getUint16(4) + Array.from(b.slice(0, 9)).length;
    },
    classes() {
      const { A } = req(11), { compose, assign } = req(12), p = new Player({ len: 5 }); let n = 0, l = null;
      for (let i = 0; i < 200; i++) { const e = A.from(i).add(1); e.next = l; l = e; n += e.twice; p.emit('tick', i % 5); }
      for (; l; l = l.next) n += l.v; const f = compose(x => x + 1, x => x * 2, x => x - 3); for (let i = 0; i < 200; i++) n += f(i) + clamp(i, 9, 99);
      class V { #x; static made = 0; constructor(x, y) { this.#x = x; this.y = y; V.made++; } dot({ y } = this) { return this.#x * this.#x + y * y; } set x(v) { this.#x = v; } get x() { return this.#x; } *[Symbol.iterator]() { yield this.#x; yield this.y; } }
      class W extends V { constructor(...a) { super(...a); this.z = 1; } dot(o) { return super.dot(o) + (o?.z ?? 0); } }
      for (let i = 0; i < 100; i++) { const v = i & 1 ? new V(i, 2) : new W(i, 3); v.x += 1; const [a, b = 0] = v; n += v.dot() + a + b; }
      const px = new Proxy({ a: 1 }, { get: (t, k, r) => { n++; return Reflect.get(t, k, r); }, set: (t, k, v) => (t[k] = v, !0), has: () => !0 }); for (let i = 0; i < 80; i++) { px.a += i; n += 'q' in px; }
      function old() { var s = 0; for (var i = 0, a = arguments; i < a.length; i++) s += a[i]; return s; } for (let i = 0; i < 100; i++) n += old(i, 1, 2) + old.call(null, i) + old.apply(null, [i, i]) + old.bind(null, 1)(i);
      const o = {}; for (const k of words) o[k] = k.length; const u = assign({}, o, { extra: 1 }); for (const k of words) if (k.length > 3) delete u[k]; n += Object.keys(u).length + Object.values(u).length + (Object.freeze(u), Object.isFrozen(u));
      for (let i = 0; i < 100; i++) try { if (i % 4 === 0) throw new TypeError('no ' + i); n += JSON.parse(i % 7 ? '1' : '{'); } catch (e) { n += e instanceof TypeError ? 1 : e.message.length ? 2 : 0; } finally { n++; }
      label: for (let i = 0; i < 40; i++) { for (let j = 0; j < 9; j++) { if (j > i) continue label; if (i * j > 200) break label; n += typeof o[words[j]] === 'number' ? 1 : 0; } } return n + V.made + p.end + p.time;
      function clamp(a, b, c) { return req(11).clamp(a, b, c); }
    },
  };
  const structured = v => Array.isArray(v) ? v.map(structured) : v && typeof v == 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, structured(x)])) : v;

  // Promises, async functions and generators, partly as compilers for old browsers write them.
  const awaiter = (t, g) => new Promise((res, rej) => { const it = g.apply(t); const step = r => r.done ? res(r.value) : Promise.resolve(r.value).then(v => { try { step(it.next(v)); } catch (e) { rej(e); } }); step(it.next()); });
  async function later(times) {
    let n = 0; const sleep = v => new Promise(r => queueMicrotask(() => r(v))), it = async function* (k) { for (let i = 0; i < k; i++) yield await sleep(i); };
    for (let t = 0; t < times; t++) {
      for await (const v of it(8)) n += v;
      n += (await Promise.all([1, 2, 3].map(async x => (await sleep(x)) * 2))).reduce((a, b) => a + b); n += (await Promise.allSettled([sleep(1), Promise.reject(new Error('x'))])).length;
      n += await awaiter(this, function* () { let s = 0; for (let i = 0; i < 8; i++) s += yield sleep(i); return s; });
      await Promise.race([sleep(1), sleep(2)]).then(v => { throw v; }).catch(v => { n += v; }).finally(() => n++);
    }
    return n;
  }

  // Big bundles: the same source many times with other names, so that it is parsed as something new.
  function bundle(source, copies) { let s = ''; for (let i = 0; i < copies; i++) s += `(self.chunks||(self.chunks=[])).push([${i},()=>{` + source.replace(/\b(text|step|words|cache|items|props|state|title|parts|clamp|seen)\b/g, (_, w) => w + '_' + (i * 37).toString(36)) + '\n}]);\n'; return s; }
  function run(times) { let n = 0; for (let i = 0; i < times; i++) for (const k in parts) if (k !== 'tree' || i % 4 === 0) n += parts[k](); return n; }
  return { run, later, bundle, parts, text, h: req(13).h, store: req(14) };
})();
