// XPath 1.0 for `document.evaluate()`. An expression becomes a function of the node, its place among
// its neighbours and their number; sets of nodes are arrays in the order of the document.
const HTML_NS = 'http://www.w3.org/1999/xhtml';
const xpSyntax = s => new DOMException(`The string '${s}' is not a valid XPath expression.`, 'SyntaxError');
function xpTokens(src) {
  const re = /\s*(?:(\d+(?:\.\d*)?|\.\d+)|"([^"]*)"|'([^']*)'|(::|\/\/|\.\.|!=|<=|>=|[()[\]@,|+\-=<>*\/$.])|([\p{L}_][\p{L}\p{N}_.\-]*(?::(?!:)(?:\*|[\p{L}_][\p{L}\p{N}_.\-]*))?))/uy, out = [];
  const text = src.trimEnd();
  while (re.lastIndex < text.length) {
    const m = re.exec(text); if (!m) throw xpSyntax(src);
    let k = m[1] !== undefined ? 'num' : m[2] !== undefined || m[3] !== undefined ? 'str' : m[4] !== undefined ? 'op' : 'name', v = m[1] ?? m[2] ?? m[3] ?? m[4] ?? m[5];
    // After something that has a value, `*` and these names are operators.
    const p = out[out.length - 1];
    if (p && (p.k !== 'op' || /^(\)|\]|\.|\.\.|\*n)$/.test(p.v)) && p.k !== 'bin' && (v === '*' && k === 'op' || k === 'name' && /^(and|or|div|mod)$/.test(v))) k = 'bin';
    else if (k === 'op' && v === '*') v = '*n';
    out.push({ k, v });
  }
  return out;
}
const xpText = n => { const t = n.nodeType; return t === 9 ? (n.documentElement ? n.documentElement.textContent : '') : t === 1 || t === 11 ? n.textContent : n.nodeValue || ''; };
const xpStr = v => Array.isArray(v) ? (v.length ? xpText(v[0]) : '') : String(v);
const xpNum = v => typeof v === 'number' ? v : typeof v === 'boolean' ? +v : /^\s*-?(\d+(\.\d*)?|\.\d+)\s*$/.test(v = xpStr(v)) ? +v : NaN;
const xpBool = v => Array.isArray(v) ? v.length > 0 : !!v;
const xpRel = { '=': (a, b) => a === b, '!=': (a, b) => a !== b, '<': (a, b) => a < b, '>': (a, b) => a > b, '<=': (a, b) => a <= b, '>=': (a, b) => a >= b };
function xpCompare(op, a, b) {
  const f = xpRel[op], eq = op === '=' || op === '!=', A = Array.isArray(a), B = Array.isArray(b);
  if (A && typeof b === 'boolean' || B && typeof a === 'boolean') return f(+xpBool(a), +xpBool(b));
  if (A || B) {
    const l = A ? a.map(xpText) : [a], r = B ? b.map(xpText) : [b], num = !eq || typeof a === 'number' || typeof b === 'number';
    return l.some(x => r.some(y => num ? f(xpNum(x), xpNum(y)) : f(x, y)));
  }
  if (!eq || typeof a === 'number' || typeof b === 'number') return typeof a === 'boolean' && eq || typeof b === 'boolean' && eq ? f(xpBool(a), xpBool(b)) : f(xpNum(a), xpNum(b));
  return typeof a === 'boolean' || typeof b === 'boolean' ? f(xpBool(a), xpBool(b)) : f(a, b);
}
const xpUp = n => n.nodeType === 2 ? n.ownerElement : n.parentNode;
const xpBelow = (n, o = []) => { for (let c = n.firstChild; c; c = c.nextSibling) { o.push(c); if (c.firstChild) xpBelow(c, o); } return o; };
const xpBeside = (n, k) => { const o = []; if (n.nodeType !== 2) for (let c = n[k]; c; c = c[k]) o.push(c); return o; };
const xpAbove = n => { const o = []; for (let p = xpUp(n); p; p = xpUp(p)) o.push(p); return o; };
// Axes that go backwards give the nearest first.
const xpAxes = {
  child: n => n.nodeType === 2 ? [] : [...n.childNodes], descendant: n => n.nodeType === 2 ? [] : xpBelow(n), 'descendant-or-self': n => n.nodeType === 2 ? [n] : [n, ...xpBelow(n)], self: n => [n],
  parent: n => { const p = xpUp(n); return p ? [p] : []; }, ancestor: xpAbove, 'ancestor-or-self': n => [n, ...xpAbove(n)], attribute: n => n.nodeType === 1 ? [...n.attributes] : [], namespace: () => [],
  'following-sibling': n => xpBeside(n, 'nextSibling'), 'preceding-sibling': n => xpBeside(n, 'previousSibling'),
  following: n => [n, ...xpAbove(n)].flatMap(p => p === n && n.nodeType === 2 ? [] : xpBeside(p, 'nextSibling')).flatMap(s => [s, ...xpBelow(s)]),
  preceding: n => [n, ...xpAbove(n)].flatMap(p => xpBeside(p, 'previousSibling')).flatMap(s => [s, ...xpBelow(s)].reverse()),
};
const xpBack = /^(ancestor|preceding|parent)/;
function xpSort(l) {
  l = [...new Set(l)];
  const late = (a, b) => { a = a.ownerElement || a; b = b.ownerElement || b; return a === b ? 0 : a.compareDocumentPosition(b) & 2 ? 1 : -1; };
  for (let i = 1; i < l.length; i++) if (late(l[i - 1], l[i]) > 0) return l.sort(late);
  return l;
}
const xpName = n => n.nodeType === 1 ? (n.prefix ? n.prefix + ':' : '') + n.localName : n.nodeType === 2 ? n.name : n.nodeType === 7 ? n.target : '';
const xpFns = {
  position: [0, 0, c => c.i], last: [0, 0, c => c.of], count: [1, 1, (c, a) => a.length], true: [0, 0, () => true], false: [0, 0, () => false], not: [1, 1, (c, a) => !xpBool(a)], boolean: [1, 1, (c, a) => xpBool(a)],
  id: [1, 1, (c, a) => xpSort((Array.isArray(a) ? a.map(xpText).join(' ') : xpStr(a)).split(/\s+/).map(i => i && (c.n.ownerDocument || c.n).getElementById(i)).filter(Boolean))],
  name: [0, 1, (c, a = [c.n]) => a.length ? xpName(a[0]) : ''], 'local-name': [0, 1, (c, a = [c.n]) => a.length ? xpName(a[0]).replace(/^.*:/, '') : ''], 'namespace-uri': [0, 1, (c, a = [c.n]) => a.length && a[0].namespaceURI || ''],
  string: [0, 1, (c, a = [c.n]) => xpStr(a)], number: [0, 1, (c, a = [c.n]) => xpNum(a)], 'string-length': [0, 1, (c, a = [c.n]) => [...xpStr(a)].length], 'normalize-space': [0, 1, (c, a = [c.n]) => xpStr(a).replace(/[ \t\r\n]+/g, ' ').replace(/^ | $/g, '')],
  concat: [2, 1e9, (c, ...a) => a.map(xpStr).join('')], 'starts-with': [2, 2, (c, a, b) => xpStr(a).startsWith(xpStr(b))], contains: [2, 2, (c, a, b) => xpStr(a).includes(xpStr(b))],
  'substring-before': [2, 2, (c, a, b) => { a = xpStr(a); return a.slice(0, Math.max(0, a.indexOf(xpStr(b)))); }], 'substring-after': [2, 2, (c, a, b) => { a = xpStr(a); b = xpStr(b); const i = a.indexOf(b); return i < 0 ? '' : a.slice(i + b.length); }],
  substring: [2, 3, (c, s, a, n) => { const f = Math.floor(xpNum(a) + 0.5), t = n === undefined ? Infinity : f + Math.floor(xpNum(n) + 0.5); return [...xpStr(s)].filter((_, i) => i + 1 >= f && i + 1 < t).join(''); }],
  translate: [3, 3, (c, s, a, b) => { a = [...xpStr(a)]; b = [...xpStr(b)]; return [...xpStr(s)].map(x => { const i = a.indexOf(x); return i < 0 ? x : b[i] || ''; }).join(''); }],
  lang: [1, 1, (c, a) => { const l = xpStr(a).toLowerCase(), e = [c.n, ...xpAbove(c.n)].find(e => e.nodeType === 1 && e.hasAttribute('lang')), v = e ? e.getAttribute('lang').toLowerCase() : null; return v !== null && (v === l || v.startsWith(l + '-')); }],
  sum: [1, 1, (c, a) => a.reduce((s, n) => s + xpNum(xpText(n)), 0)], floor: [1, 1, (c, a) => Math.floor(xpNum(a))], ceiling: [1, 1, (c, a) => Math.ceil(xpNum(a))], round: [1, 1, (c, a) => Math.floor(xpNum(a) + 0.5)],
};
function xpCompile(src, resolver) {
  const t = xpTokens(src); let i = 0, placed = 0;
  const is = (v, k = 'op') => i < t.length && t[i].k === k && t[i].v === v, eat = (v, k) => is(v, k) && ++i > 0, need = v => { if (!eat(v)) throw xpSyntax(src); };
  const space = p => { const u = typeof resolver === 'function' ? resolver(p) : resolver ? resolver.lookupNamespaceURI(p) : null; if (!u) throw new DOMException(`The string '${src}' contains unresolvable namespaces.`, 'NamespaceError'); return u; };
  const binary = (next, ops, k, f) => () => { let a = next(); for (let o; o = ops.find(o => is(o, k));) { i++; const l = a, r = next(); a = f(o, l, r); } return a; };
  const test = axis => {
    if (eat('*n')) return axis === 'attribute' ? () => true : n => n.nodeType === 1;
    const v = i < t.length && t[i].k === 'name' ? t[i++].v : ''; if (!v) throw xpSyntax(src);
    if (/^(node|text|comment|processing-instruction)$/.test(v) && eat('(')) {
      const w = i < t.length && t[i].k === 'str' ? t[i++].v : null; need(')');
      return v === 'node' ? () => true : v === 'text' ? n => n.nodeType === 3 || n.nodeType === 4 : v === 'comment' ? n => n.nodeType === 8 : n => n.nodeType === 7 && (w === null || n.target === w);
    }
    const [, p, l] = /^(?:(.*):)?(.*)$/.exec(v), u = p ? space(p) : null, low = l.toLowerCase();
    if (axis === 'attribute') return n => p ? n.namespaceURI === u && (l === '*' || n.localName === l) : n.name === l || n.name === low && n.ownerElement.namespaceURI === HTML_NS;
    return n => n.nodeType === 1 && (p ? n.namespaceURI === u && (l === '*' || n.localName === l) : n.namespaceURI === HTML_NS ? n.localName === low : !n.namespaceURI && n.localName === l);
  };
  const predicates = () => { const o = []; while (eat('[')) { const at = placed, f = or(); need(']'); f.placed = placed > at || !f.bool && !f.set; o.push(f); } return o; };
  const pick = (l, ps) => { for (const p of ps) { const of = l.length; l = l.filter((n, k) => { const v = p({ n, i: k + 1, of }); return typeof v === 'number' ? v === k + 1 : xpBool(v); }); } return l; };
  const all = { axis: 'descendant-or-self', test: () => true, ps: [] };
  const step = () => {
    if (eat('.')) return { axis: 'self', test: () => true, ps: [] };
    if (eat('..')) return { axis: 'parent', test: () => true, ps: [] };
    let axis = 'child';
    if (eat('@')) axis = 'attribute';
    else if (t[i + 1]?.v === '::' && t[i].k === 'name') { axis = t[i].v; i += 2; if (!Object.hasOwn(xpAxes, axis)) throw xpSyntax(src); }
    return { axis, test: test(axis), ps: predicates() };
  };
  const steps = l => { do l.push(step()); while (eat('/') || is('//') && ++i && l.push(all)); return l; };
  const walk = (from, l) => {
    // `//a` looks at every node once, unless the place among the siblings matters.
    l = l.reduce((o, s) => { const p = o[o.length - 1]; if (p === all && s.axis === 'child' && !s.ps.some(f => f.placed)) o[o.length - 1] = { ...s, axis: 'descendant' }; else o.push(s); return o; }, []);
    const f = c => {
      let set = from(c);
      for (const s of l) {
        const o = set.map(n => { const r = pick(xpAxes[s.axis](n).filter(s.test), s.ps); return xpBack.test(s.axis) ? r.reverse() : r; });
        set = o.length === 1 ? o[0] : xpSort(o.flat());
      }
      return set;
    };
    f.set = true; return f;
  };
  const root = c => [(c.n.ownerElement || c.n).getRootNode()];
  const path = () => {
    if (eat('//')) return walk(root, steps([all]));
    if (eat('/')) return i < t.length && (t[i].k === 'name' || /^(\*n|@|\.|\.\.)$/.test(t[i].v)) ? walk(root, steps([])) : Object.assign(c => root(c), { set: true });
    const x = t[i], call = x && x.k === 'name' && t[i + 1]?.k === 'op' && t[i + 1].v === '(' && !/^(node|text|comment|processing-instruction)$/.test(x.v);
    let f;
    if (!x) throw xpSyntax(src);
    if (x.k === 'num' || x.k === 'str') { i++; const v = x.k === 'num' ? +x.v : x.v; f = () => v; }
    else if (eat('(')) { f = or(); need(')'); }
    else if (call) {
      const d = Object.hasOwn(xpFns, x.v) ? xpFns[x.v] : null, a = []; i += 2; if (!d) throw xpSyntax(src);
      if (!eat(')')) { do a.push(or()); while (eat(',')); need(')'); }
      if (a.length < d[0] || a.length > d[1] || /^(count|sum)$/.test(x.v) && !a[0].set) throw xpSyntax(src);
      if (x.v === 'position' || x.v === 'last') placed++;
      f = c => d[2](c, ...a.map(g => g(c))); f.set = x.v === 'id'; f.bool = /^(not|boolean|true|false|lang|contains|starts-with)$/.test(x.v);
    } else if (eat('$')) throw xpSyntax(src);
    else return walk(c => [c.n], steps([]));
    const ps = predicates(), more = is('/') ? (i++, steps([])) : is('//') ? (i++, steps([all])) : [];
    if (!ps.length && !more.length) return f;
    if (!f.set) throw xpSyntax(src);
    return walk(c => pick(f(c), ps), more);
  };
  const flag = (f, k) => { f[k] = true; return f; };
  const union = binary(path, ['|'], 'op', (o, a, b) => { if (!a.set || !b.set) throw xpSyntax(src); return flag(c => xpSort([...a(c), ...b(c)]), 'set'); });
  const minus = () => { if (!eat('-')) return union(); const f = minus(); return c => -xpNum(f(c)); };
  const times = binary(minus, ['*', 'div', 'mod'], 'bin', (o, a, b) => o === '*' ? c => xpNum(a(c)) * xpNum(b(c)) : o === 'div' ? c => xpNum(a(c)) / xpNum(b(c)) : c => xpNum(a(c)) % xpNum(b(c)));
  const plus = binary(times, ['+', '-'], 'op', (o, a, b) => o === '+' ? c => xpNum(a(c)) + xpNum(b(c)) : c => xpNum(a(c)) - xpNum(b(c)));
  const relate = (o, a, b) => flag(c => xpCompare(o, a(c), b(c)), 'bool');
  const less = binary(plus, ['<=', '>=', '<', '>'], 'op', relate), same = binary(less, ['=', '!='], 'op', relate);
  const and = binary(same, ['and'], 'bin', (o, a, b) => flag(c => xpBool(a(c)) && xpBool(b(c)), 'bool')), or = binary(and, ['or'], 'bin', (o, a, b) => flag(c => xpBool(a(c)) || xpBool(b(c)), 'bool'));
  const f = or(); if (i < t.length) throw xpSyntax(src);
  return f;
}
class XPathResult {
  constructor(v, type) {
    type = +type || 0;
    const own = Array.isArray(v) ? 4 : typeof v === 'number' ? 1 : typeof v === 'string' ? 2 : 3;
    if (type > 3 && own !== 4) throw new TypeError('The result is not a node set, and therefore cannot be converted to the desired type.');
    hide(this, '_t', type || own); hide(this, '_v', this._t === 1 ? xpNum(v) : this._t === 2 ? xpStr(v) : this._t === 3 ? xpBool(v) : v); hide(this, '_i', 0);
  }
  _is(a, b, w) { if (this._t < a || this._t > b) throw new TypeError(`The result type is not ${w}.`); return this._v; }
  get resultType() { return this._t; } get numberValue() { return this._is(1, 1, 'a number'); } get stringValue() { return this._is(2, 2, 'a string'); } get booleanValue() { return this._is(3, 3, 'a boolean'); }
  get singleNodeValue() { return this._is(8, 9, 'a single node')[0] || null; } get invalidIteratorState() { return false; } get snapshotLength() { return this._is(6, 7, 'a snapshot').length; }
  snapshotItem(i) { return this._is(6, 7, 'a snapshot')[i] || null; } iterateNext() { return this._is(4, 5, 'an iterator')[this._i++] || null; }
}
['ANY_TYPE', 'NUMBER_TYPE', 'STRING_TYPE', 'BOOLEAN_TYPE', 'UNORDERED_NODE_ITERATOR_TYPE', 'ORDERED_NODE_ITERATOR_TYPE', 'UNORDERED_NODE_SNAPSHOT_TYPE', 'ORDERED_NODE_SNAPSHOT_TYPE', 'ANY_UNORDERED_NODE_TYPE', 'FIRST_ORDERED_NODE_TYPE'].forEach((k, i) => { XPathResult[k] = i; hide(XPathResult.prototype, k, i); });
class XPathExpression {
  constructor(s, r) { hide(this, '_f', xpCompile(String(s), r)); }
  evaluate(n, type) { if (!n || !n.nodeType) throw new TypeError("parameter 1 is not of type 'Node'."); return new XPathResult(this._f({ n, i: 1, of: 1 }), type); }
}
const xpath = { createExpression(s, r) { return new XPathExpression(s, r); }, createNSResolver: n => n, evaluate(s, n, r, type) { return new XPathExpression(s, r).evaluate(n, type); } };
class XPathEvaluator { }
def(XPathEvaluator.prototype, xpath); def(Document.prototype, xpath);
