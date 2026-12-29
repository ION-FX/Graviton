// Hides what CSS cannot describe, by rules of filter lists: selectors with `:has-text()`, `:upward()` and the like,
// one per line. The names are those of uBlock Origin. Runs in a page before its own scripts.
(function (rules) {
'use strict';
// Selectors are made of steps. A step gets elements and gives others; `null` stands for the whole page.
const OPS = 'has-text contains -abp-contains upward nth-ancestor xpath matches-css matches-css-before matches-css-after matches-attr matches-prop matches-path matches-media min-text-length watch-attr others if if-not -abp-has'.split(' ');
const ENDS = ['remove', 'style', 'remove-attr', 'remove-class'], NEST = ['has', 'not', 'is', 'where'], bad = why => { throw new SyntaxError(why); };
const own = new RegExp(`:(?:${[...OPS, ...ENDS].join('|')})\\(`);
const bare = s => { s = s.trim(); return s.length > 1 && /^(['"])[^]*\1$/.test(s) ? s.slice(1, -1) : s; };
const regex = s => { const m = /^\/([^]+)\/([a-z]*)$/.exec(s); return m ? new RegExp(m[1], m[2].replace(/[gy]/g, '')) : null; };
const like = s => { s = bare(s); const r = regex(s); return r ? t => r.test(t) : t => t.includes(s); };
const same = s => { s = bare(s); const r = regex(s); return r ? t => r.test(t) : t => t === s || bare(t) === s; };
// Where the bracket ends that is open at `i`. In a regular expression anything can stand.
const close = (s, i) => {
  if (s[i] === '/' && s[i - 1] === '(') for (let j = s.indexOf(')', i); j > 0; j = s.indexOf(')', j + 1)) if (/^\/(?:\\.|[^\\])+\/[a-z]*$/.test(s.slice(i, j).trim())) try { regex(s.slice(i, j).trim()); return j; } catch { }
  let deep = 0, q = '';
  for (; i < s.length; i++) { const c = s[i], r = c === '/' && !q && /[:=,]\s*$/.test(s.slice(Math.max(0, i - 3), i)) && /^\/(?:\\.|\[(?:\\.|[^\]\\])*\]|[^/\\])+\/[a-z]*(?=\s*[),])/.exec(s.slice(i)); if (r) i += r[0].length - 1; else if (c === '\\') i++; else if (q) { if (c === q) q = ''; } else if (c === '"' || c === "'") q = c; else if (c === '(' || c === '[') deep++; else if (c === ')' || c === ']') { if (!deep--) return i; } }
  return bad('open bracket');
};
// At the commas that are not in brackets or quotes.
const split = s => { const l = []; let from = 0; for (let i = 0; i < s.length; i++) { const c = s[i]; if (c === '\\') i++; else if (c === '(') i = close(s, i + 1); else if (c === '[') i = close(s, i + 1); else if (c === ',') { l.push(s.slice(from, i)); from = i + 1; } } return [...l, s.slice(from)].map(x => x.trim()); };
const all = s => document.querySelectorAll(s);
// `.a > .b` behind another step: the first part is about the elements themselves, the rest about others.
const css = s => {
  let i = 0; for (; i < s.length && !/[\s>+~]/.test(s[i]); i++) if (s[i] === '\\') i++; else if (s[i] === '(' || s[i] === '[') i = close(s, i + 1);
  const me = s.slice(0, i), rest = s.slice(i), whole = s.trim(), side = /^\s*[+~]/.test(rest); if (whole) document.createDocumentFragment().querySelector(whole.replace(/^[>+~]/, '* $&'));
  const from = e => { if (!rest.trim()) return [e]; if (!side) return e.querySelectorAll(':scope' + rest); let n = 1; for (let p = e; (p = p.previousElementSibling);) n++; return e.parentElement ? e.parentElement.querySelectorAll(`:scope > :nth-child(${n})${rest}`) : []; };
  return l => l === null ? all(whole) : (me ? l.filter(e => e.matches(me)) : l).flatMap(e => [...from(e)]);
};
const near = l => l === null ? [...all('*')] : l, keep = f => l => near(l).filter(f), page = f => l => f() ? l : [];
const styles = (s, pseudo) => { const m = /^\s*([\w-]+)\s*:\s*([^]+)$/.exec(s) || bad(s), f = same(m[2]); return keep(e => f(getComputedStyle(e, pseudo).getPropertyValue(m[1]) || '')); };
const pair = s => { const m = /^\s*("[^"]*"|'[^']*'|\/(?:\\.|[^/\\])+\/[a-z]*|[^=]+?)\s*(?:=\s*([^]+))?$/.exec(s) || bad(s); return [same(m[1]), m[2] === undefined ? () => true : same(m[2])]; };
const make = (op, a) => {
  switch (op) {
    case 'has-text': case 'contains': case '-abp-contains': { const f = like(a); return keep(e => f(e.textContent)); }
    case 'min-text-length': { const n = parseInt(a); return keep(e => e.textContent.length >= n); }
    case 'upward': case 'nth-ancestor': { const n = /^\s*\d+\s*$/.test(a) ? +a : 0, q = bare(a); if (!n) document.createDocumentFragment().querySelector(q); return l => near(l).map(e => { if (!n) return e.parentElement && e.parentElement.closest(q); for (let i = n; i-- && e;) e = e.parentElement; return e; }).filter(Boolean); }
    case 'xpath': { const q = bare(a); document.createExpression(q, null); return l => (l || [document]).flatMap(e => { const r = document.evaluate(q, e, null, 7, null), o = []; for (let i = 0; i < r.snapshotLength; i++) if (r.snapshotItem(i).nodeType === 1) o.push(r.snapshotItem(i)); return o; }); }
    case 'matches-css': { const m = /^\s*(before|after)\s*,([^]+)$/.exec(a); return m ? styles(m[2], '::' + m[1]) : styles(a, null); }
    case 'matches-css-before': return styles(a, '::before');
    case 'matches-css-after': return styles(a, '::after');
    case 'matches-attr': { const [k, v] = pair(a); return keep(e => e.getAttributeNames().some(n => k(n) && v(e.getAttribute(n)))); }
    case 'matches-prop': { const m = /^\s*([\w$.]+)\s*(?:=\s*([^]+))?$/.exec(a) || bad(a), v = m[2] === undefined ? null : same(m[2]); return keep(e => { let o = e; for (const k of m[1].split('.')) { if (o === null || o === undefined) return false; o = o[k]; } return v ? v(String(o)) : o !== undefined; }); }
    case 'matches-path': { const no = a.trim()[0] === '~', f = like(no ? a.trim().slice(1) : a); return page(() => f(location.pathname + location.search) !== no); }
    case 'matches-media': return page(() => matchMedia(a).matches);
    case 'watch-attr': return l => l;
    // Everything but these elements, what is in them and what they are in.
    case 'others': return l => { l = near(l); const on = new Set(), up = new Set(l); for (const e of l) for (let p = e.parentElement; p && !up.has(p); p = p.parentElement) { up.add(p); on.add(p); } return [...on].flatMap(p => [...p.children].filter(c => !up.has(c) && !/^(head|script|style|link|meta|title)$/i.test(c.localName))); };
    case 'if': case 'has': case '-abp-has': case 'if-not': { const l = split(a).map(s => chain(/^[>+~]/.test(s) ? s : ' ' + s.replace(/^:scope(?=[\s>+~])\s*/, ''))); return keep(e => l.some(f => f([e]).length) !== (op === 'if-not')); }
    case 'is': case 'where': { const l = split(a).map(s => chain(s)); return keep(e => l.some(f => f([e]).length)); }
    case 'not': { const l = split(a).map(s => chain(s)), where = /^:matches-(path|media)\(/.test(a.trim()); return where ? page(() => !l.some(f => { const r = f(null); return r === null || r.length; })) : keep(e => !l.some(f => f([e]).length)); }
  }
  return bad(op);
};
// One selector without commas, as a function from elements to elements. `end` gets what is to be done with them.
const chain = (s, end) => {
  const steps = []; let from = 0; const plain = to => { let t = s.slice(from, to); if (to < s.length && /[\s>+~]$/.test(t) && (t.trim() || steps.length)) t += '*'; if (t.trim()) steps.push(css(steps.length ? t : t.replace(/^\s+(?=[^>+~\s])/, ' '))); };
  for (let i = 0; i < s.length; i++) {
    const c = s[i]; if (c === '\\') { i++; continue; } if (c === '[') { i = close(s, i + 1); continue; } if (c !== ':') continue;
    const m = /^:([\w-]+)\(/.exec(s.slice(i)); if (!m) continue;
    const at = i + m[0].length, to = close(s, at), a = s.slice(at, to), n = m[1], last = ENDS.includes(n);
    if (OPS.includes(n) || last || NEST.includes(n) && own.test(a)) {
      if (last && (!end || to < s.length - 1)) bad(n);
      plain(i); if (last) { end.what = n; end.with = a; } else steps.push(make(n, a)); from = to + 1;
    }
    i = to;
  }
  plain(s.length); if (!steps.length) bad('nothing');
  return l => { for (const f of steps) { l = f(l); if (l !== null) { l = [...new Set(l)]; if (!l.length) break; } } return l; };
};
const todo = [];
for (const r of rules.split('\n')) if (r) try {
  const end = {}, l = split(r), f = l.map((s, i) => chain(s, i === l.length - 1 ? end : null));
  todo.push({ find: () => { const o = new Set(); for (const g of f) for (const e of g(null) || []) o.add(e); return o; }, ...end, looks: /:matches-css/.test(r), attrs: /:watch-attr/.test(r), was: new Set(), done: new WeakSet() });
} catch (e) { console.debug('hide', r, e); }
if (!todo.length) return;
const hide = e => { if (e.style) e.style.setProperty('display', 'none', 'important'); }, show = e => { e.style.removeProperty('display'); if (!e.getAttribute('style')) e.removeAttribute('style'); };
const names = s => { const r = regex(bare(s)); return r ? n => r.test(n) : n => s.split('|').some(x => bare(x) === n); };
const go = () => {
  for (const r of todo) {
    let l; try { l = r.find(); } catch { continue; }
    if (!r.what) { for (const e of l) if (!r.was.has(e) || e.style && e.style.display !== 'none') hide(e); if (!r.looks) for (const e of r.was) if (!l.has(e)) show(e); r.was = l; continue; }
    const f = r.with ? names(r.with) : null;
    for (const e of l) {
      if (e === document.documentElement || e === document.body && r.what === 'remove') continue;
      if (r.what === 'remove') e.remove();
      else if (r.what === 'style') { if (!r.done.has(e) && e.style) { r.done.add(e); e.style.cssText += ';' + r.with; } }
      else if (r.what === 'remove-attr') { for (const n of e.getAttributeNames()) if (f(n)) e.removeAttribute(n); }
      else for (const n of [...e.classList]) if (f(n)) e.classList.remove(n);
    }
  }
};
// After changes, but so rarely that it takes no more than a small part of the time.
let due = 0, next = 0; const run = () => { due = 0; const t = performance.now(); go(); o.takeRecords(); const n = performance.now(); next = n + Math.max(80, (n - t) * 20); }, soon = () => { if (!due) due = setTimeout(run, Math.max(0, next - performance.now())); };
const o = new MutationObserver(soon); o.observe(document, { childList: true, subtree: true, characterData: true, ...(todo.some(r => r.attrs) ? { attributes: true } : {}) });
document.addEventListener('DOMContentLoaded', () => { clearTimeout(due); run(); }, { once: true }); globalThis.addEventListener('load', soon, { once: true });
})
