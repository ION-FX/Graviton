// Ranges, the selection, and what typing does in elements with `contenteditable`.
const isText = n => { const t = n.nodeType; return t === 3 || t === 4 || t === 7 || t === 8; };
const lenOf = n => { const t = N.type(ids(n)); return t === 10 || t === 2 ? 0 : isText(n) ? n.length : N.kidCount(n[I]); };
const indexOf = n => N.index(n[I]);
const placeErr = () => new DOMException('The offset is larger than the length of the node.', 'IndexSizeError');
const badNode = () => new DOMException('The node cannot be the end of a range.', 'InvalidNodeTypeError');
const alien = () => new DOMException('The nodes are not in the same tree.', 'WrongDocumentError');
// Which of two places in the document comes first.
const order = (a, i, b, j) => N.places(a[I], i, b[I], j);
const oneTree = (a, b) => a === b || N.rootOf(a[I]) === N.rootOf(b[I]);
// A place that somebody gives, after a look at it.
function spotOf(n, o) { const t = N.type(ids(n)); o = o >>> 0; if (t === 10) throw badNode(); if (o > lenOf(n)) throw placeErr(); return o; }
// The place of a node in its parent.
function inParent(n) { ids(n); const p = n.parentNode; if (!p) throw badNode(); return p; }
class AbstractRange {
  constructor(k) { if (k !== S) throw new TypeError('Illegal constructor'); }
  get startContainer() { return this[S].ends()[0]; } get startOffset() { return this[S].ends()[1]; } get endContainer() { return this[S].ends()[2]; } get endOffset() { return this[S].ends()[3]; }
  get collapsed() { const p = this[S].ends(); return p[0] === p[2] && p[1] === p[3]; }
}
class StaticRange extends AbstractRange {
  constructor(o) {
    super(S); if (arguments.length === 0) throw new TypeError("Failed to construct 'StaticRange': 1 argument required, but only 0 present.");
    const p = [o.startContainer, o.startOffset, o.endContainer, o.endOffset]; if (p.includes(undefined)) throw new TypeError("Failed to construct 'StaticRange': a member of the init is missing.");
    for (const i of [0, 2]) if (!(p[i] instanceof Attr)) { const t = N.type(ids(p[i])); p[i + 1] >>>= 0; if (t === 10) throw badNode(); } else throw badNode();
    this[S] = { ends: () => p };
  }
}
// The native side has where the ranges are, by their numbers, and moves them with the document. The nodes are here too,
// so that they stay as long as the range does.
let rangeNo = BASE;
const rangesNow = new Map(), rangesGone = new FinalizationRegistry(k => { rangesNow.delete(k); N.unspot(k); });
class RangeState {
  constructor(p) { this.no = rangeNo = after(rangeNo); this.a = this.b = null; this.lit = false; this.put(p); }
  put(p) { this.a = p[0]; this.b = p[2]; N.spot(this.no, p[0][I], p[1], p[2][I], p[3]); }
  ends() { const p = N.spotAt(this.no); if (p[0] !== this.a[I]) this.a = wrap(p[0]); if (p[2] !== this.b[I]) this.b = wrap(p[2]); return [this.a, p[1], this.b, p[3]]; }
}
// Before nodes that nobody has any more go away: a range can be in one that no script has seen.
const holdRanges = () => { for (const r of rangesNow.values()) { const s = r.deref(); if (s) s.ends(); } };
const rangeAt = (...p) => { const r = new Range(); r[S].put(p); return r; };
// What is in a range: copied, taken out, or both, as the standard has it.
function contents(r, copy, del) {
  const f = copy ? r[S].ends()[0].ownerDocument?.createDocumentFragment() ?? r[S].ends()[0].createDocumentFragment() : null, [a, i, b, j] = r[S].ends();
  if (a === b && i === j) return f;
  const chars = (n, s, e) => { if (copy) { const c = n.cloneNode(false); c.data = n.data.slice(s, e); f.appendChild(c); } if (del) n.replaceData(s, e - s, ''); };
  if (a === b && isText(a)) { chars(a, i, j); return f; }
  let top = a; while (!N.contains(top[I], b[I])) top = top.parentNode;
  const under = n => { while (n.parentNode !== top) n = n.parentNode; return n; }, first = a === top ? null : under(a), last = b === top ? null : under(b), kids = [];
  for (let k = first ? first.nextSibling : a.childNodes[i], z = last || b.childNodes[j] || null; k && k !== z; k = k.nextSibling) kids.push(k);
  if (copy && kids.some(k => k.nodeType === 10)) throw new DOMException('A doctype cannot be in a fragment.', 'HierarchyRequestError');
  let at = [a, i]; if (del && first) { let n = a; while (n.parentNode && !N.contains(n.parentNode[I], b[I])) n = n.parentNode; at = [n.parentNode, indexOf(n) + 1]; }
  const part = (n, ...p) => { let c; if (copy) { c = n.cloneNode(false); f.appendChild(c); } const s = contents(rangeAt(...p), copy, del); if (copy) c.appendChild(s); };
  if (first) isText(first) ? chars(first, i, first.length) : part(first, a, i, first, lenOf(first));
  for (const k of kids) if (!del) f.appendChild(k.cloneNode(true)); else if (copy) f.appendChild(k); else removeNode(k[I]);
  if (last) isText(last) ? chars(last, 0, j) : part(last, last, 0, b, j);
  if (del) r[S].put([...at, ...at]);
  return f;
}
class Range extends AbstractRange {
  constructor() { super(S); const s = this[S] = new RangeState([document, 0, document, 0]); rangesGone.register(this, s.no); rangesNow.set(s.no, new WeakRef(s)); }
  // Sets one end, and the other one if it is in another tree or on the wrong side.
  setStart(n, o) { o = spotOf(n, o); const s = this[S], p = s.ends(); s.put(!oneTree(n, p[0]) || order(n, o, p[2], p[3]) > 0 ? [n, o, n, o] : [n, o, p[2], p[3]]); rangeMoved(this); }
  setEnd(n, o) { o = spotOf(n, o); const s = this[S], p = s.ends(); s.put(!oneTree(n, p[0]) || order(n, o, p[0], p[1]) < 0 ? [n, o, n, o] : [p[0], p[1], n, o]); rangeMoved(this); }
  setStartBefore(n) { this.setStart(inParent(n), indexOf(n)); } setStartAfter(n) { this.setStart(inParent(n), indexOf(n) + 1); }
  setEndBefore(n) { this.setEnd(inParent(n), indexOf(n)); } setEndAfter(n) { this.setEnd(inParent(n), indexOf(n) + 1); }
  selectNode(n) { const p = inParent(n), i = indexOf(n); this[S].put([p, i, p, i + 1]); rangeMoved(this); }
  selectNodeContents(n) { spotOf(n, 0); this[S].put([n, 0, n, lenOf(n)]); rangeMoved(this); }
  collapse(s = false) { const p = this[S].ends(); this[S].put(s ? [p[0], p[1], p[0], p[1]] : [p[2], p[3], p[2], p[3]]); rangeMoved(this); }
  get commonAncestorContainer() { const p = this[S].ends(); let n = p[0]; while (!N.contains(n[I], p[2][I])) n = n.parentNode; return n; }
  cloneRange() { return rangeAt(...this[S].ends()); }
  createContextualFragment(h) {
    need('Range', 'createContextualFragment', arguments, 1); return this._frag(ttText(0, h, 'Range createContextualFragment'));
  }
  _frag(h) {
    const n = this.startContainer, e = n.nodeType === 1 ? n : n.parentNode, c = e && e.nodeType === 1 && e.localName !== 'html' ? e : document.body || document.createElement('body');
    const f = wrap(N.parse(c[I], h)); N.unstart(f[I]); if (N.ttMode() !== 0) ttTell(f); return f;
  }
  deleteContents() { contents(this, false, true); rangeMoved(this); } extractContents() { const f = contents(this, true, true); rangeMoved(this); return f; } cloneContents() { return contents(this, true, false); }
  insertNode(n) {
    if (foreign(n)) {
      const [c, o] = this[S].ends(), t = c.nodeType, text = t === 3 || t === 4; if (t === 7 || t === 8 || text && !c.parentNode) throw new DOMException('The new node cannot be there.', 'HierarchyRequestError');
      const next = text ? c : c.childNodes[o] || null, p = text ? c.parentNode : c, was = begin();
      try { return this.insertNode(bringIn(ids(p), n, next ? next[I] : 0, 0)); } finally { end(was); }
    }
    const [c, o] = this[S].ends(), t = c.nodeType, text = t === 3 || t === 4; ids(n);
    if (t === 7 || t === 8 || text && !c.parentNode || c === n) throw new DOMException('The new node cannot be there.', 'HierarchyRequestError');
    let next = text ? c : c.childNodes[o] || null; const p = text ? c.parentNode : c; fits(p[I], n[I], next ? next[I] : 0, 0);
    if (text) next = c.splitText(o); if (next === n) next = n.nextSibling;
    if (n.parentNode) removeNode(n[I]);
    const at = (next ? indexOf(next) : lenOf(p)) + (n.nodeType === 11 ? lenOf(n) : 1);
    insert(p, n, next); if (this.collapsed) { const q = this[S].ends(); this[S].put([q[0], q[1], p, at]); } rangeMoved(this);
  }
  surroundContents(n) {
    const [a, , b] = this[S].ends(), t = typeOf(n), out = (x, y) => { if (x.nodeType === 3 || x.nodeType === 4) x = x.parentNode; return x && !N.contains(x[I], y[I]); };
    if (out(a, b) || out(b, a)) throw new DOMException('The range has a part of a node that is not a text.', 'InvalidStateError');
    if (t === 9 || t === 10 || t === 11) throw badNode();
    const f = this.extractContents(); if (n.hasChildNodes()) n.replaceChildren(); this.insertNode(n); n.appendChild(f); this.selectNode(n);
  }
  getClientRects() { return listOf(DOMRectList, rectsIn(this)); }
  getBoundingClientRect() { const r = rectsIn(this); if (!r.length) return new DOMRect(); const x = Math.min(...r.map(q => q.left)), y = Math.min(...r.map(q => q.top)); return new DOMRect(x, y, Math.max(...r.map(q => q.right)) - x, Math.max(...r.map(q => q.bottom)) - y); }
  toString() {
    const [a, i, b, j] = this[S].ends(); if (a === b && (a.nodeType === 3 || a.nodeType === 4)) return a.data.slice(i, j);
    let s = '', n = a; const z = m => { while (m && !m.nextSibling) m = m.parentNode; return m && m.nextSibling; };
    const next = n => n.firstChild || z(n), end = !isText(b) && b.childNodes[j] || z(b);
    if (!isText(a)) n = a.childNodes[i] || z(a);
    for (; n && n !== end; n = next(n)) if (n.nodeType === 3 || n.nodeType === 4) s += n.data.slice(n === a ? i : 0, n === b ? j : undefined);
    return s;
  }
  compareBoundaryPoints(h, r) {
    h = Number(h) & 65535; if (!(r instanceof Range)) throw new TypeError("parameter 2 is not of type 'Range'"); if (h > 3) throw new DOMException('Unknown comparison.', 'NotSupportedError');
    const p = this[S].ends(), q = r[S].ends(), a = h === 1 || h === 2 ? 2 : 0, b = h === 2 || h === 3 ? 2 : 0; if (!oneTree(p[0], q[0])) throw alien();
    return order(p[a], p[a + 1], q[b], q[b + 1]);
  }
  comparePoint(n, o) { ids(n); const p = this[S].ends(); if (!oneTree(n, p[0])) throw alien(); o = spotOf(n, o); return order(n, o, p[0], p[1]) < 0 ? -1 : order(n, o, p[2], p[3]) > 0 ? 1 : 0; }
  isPointInRange(n, o) { ids(n); const p = this[S].ends(); if (!oneTree(n, p[0])) return false; o = spotOf(n, o); return order(n, o, p[0], p[1]) >= 0 && order(n, o, p[2], p[3]) <= 0; }
  intersectsNode(n) { ids(n); const p = this[S].ends(), q = n.parentNode; if (!oneTree(n, p[0])) return false; if (!q) return true; const i = indexOf(n); return order(q, i, p[2], p[3]) < 0 && order(q, i + 1, p[0], p[1]) > 0; }
  detach() { }
}
['START_TO_START', 'START_TO_END', 'END_TO_END', 'END_TO_START'].forEach((k, i) => { Range[k] = i; hide(Range.prototype, k, i); });
// Texts and whole elements between the ends of a range.
function partsOf(r) {
  const [a, i, b, j] = r[S].ends(), out = [];
  const within = (n, o) => order(n, o, a, i) >= 0 && order(n, o, b, j) <= 0;
  const walk = n => {
    if (isText(n)) { const s = n === a ? i : 0, e = n === b ? j : n.length; if (n.nodeType === 3) out.push([n, s, e]); return; }
    const k = indexOf(n), whole = within(n.parentNode, k) && within(n.parentNode, k + 1);
    if (whole) out.push([n]);
    for (const k of n.childNodes) if (r.intersectsNode(k) && (!whole || k.nodeType === 3)) walk(k);
  };
  if (a === b && isText(a)) return [[a, i, j]];
  for (const k of r.commonAncestorContainer.childNodes) if (r.intersectsNode(k)) walk(k);
  return out;
}
const rectsIn = r => partsOf(r).flatMap(([n, s, e]) => (s === undefined ? N.rects(n[I]) : N.textRects(n[I], s, e)).map(mkRect));

// Places that a style sheet can give a look with `::highlight(name)`, without a change to the document.
const lit = new Map(); let marking = false;
const marked = () => {
  if (marking) return; marking = true;
  queueMicrotask(() => {
    marking = false; const names = [], first = [], n = [], at = []; let left = 20000;
    for (const [k, h] of lit) { const l = [...h._r].slice(0, left).filter(r => r.startContainer.isConnected && !r.collapsed); left -= l.length; names.push(k); first.push(h._pr); n.push(l.length); for (const r of l) { const p = r[S].ends(); at.push(p[0][I], p[1], p[2][I], p[3]); } }
    N.marks(names, first, n, at);
  });
};
class Highlight {
  constructor(...l) { hide(this, '_r', new Set()); hide(this, '_pr', 0); hide(this, '_ty', 'highlight'); for (const r of l) this.add(r); }
  get priority() { return this._pr; } set priority(v) { this._pr = v | 0; marked(); } get type() { return this._ty; } set type(v) { if (/^(highlight|spelling-error|grammar-error)$/.test(v)) this._ty = String(v); }
  add(r) { if (!(r instanceof AbstractRange)) throw new TypeError("Failed to execute 'add' on 'Highlight': parameter 1 is not of type 'AbstractRange'."); this._r.add(r); r[S].lit = true; marked(); return this; }
  delete(r) { const had = this._r.delete(r); if (had) marked(); return had; } clear() { this._r.clear(); marked(); } has(r) { return this._r.has(r); } get size() { return this._r.size; }
  keys() { return this._r.keys(); } values() { return this._r.values(); } entries() { return this._r.entries(); } forEach(f, t) { this._r.forEach((v, k) => f.call(t, v, k, this)); }
}
hide(Highlight.prototype, Symbol.iterator, Highlight.prototype.values);
class HighlightRegistry {
  constructor() { throw new TypeError('Illegal constructor'); }
  set(k, v) { if (!(v instanceof Highlight)) throw new TypeError("Failed to execute 'set' on 'HighlightRegistry': parameter 2 is not of type 'Highlight'."); lit.set(String(k), v); marked(); return this; }
  delete(k) { const had = lit.delete(String(k)); if (had) marked(); return had; } clear() { lit.clear(); marked(); } get(k) { return lit.get(String(k)); } has(k) { return lit.has(String(k)); } get size() { return lit.size; }
  keys() { return lit.keys(); } values() { return lit.values(); } entries() { return lit.entries(); } forEach(f, t) { lit.forEach((v, k) => f.call(t, v, k, this)); }
}
hide(HighlightRegistry.prototype, Symbol.iterator, HighlightRegistry.prototype.entries);
const highlights = Object.create(HighlightRegistry.prototype);

// The range that scripts have of the selection: the same one as long as nothing else has moved that.
let selRange = null;
const sameAs = (s, p) => s.length && (s[0] === p[0][I] && s[1] === p[1] && s[2] === p[2][I] && s[3] === p[3] || s[2] === p[0][I] && s[3] === p[1] && s[0] === p[2][I] && s[1] === p[3]);
// After a script has moved a range.
function rangeMoved(r) { const s = r[S]; if (s.lit) marked(); if (r === selRange) { const p = s.ends(); if (N.rootOf(p[0][I], true) === N.doc) N.selSet(p[0][I], p[1], p[2][I], p[3]); else { selRange = null; N.selSet(0, 0, 0, 0); } } }
// `o` as a place in `n`, and whether that is in the document: nothing else can be selected.
const spot = (n, o) => { ids(n); if (n.nodeType === 10) throw new DOMException('A doctype has nothing in it.', 'InvalidNodeTypeError'); o >>>= 0; if (o > lenOf(n)) throw placeErr(); return o; };
const choosable = n => N.rootOf(ids(n), true) === N.doc;
const needSel = s => { if (!s.rangeCount) throw new DOMException('There is no selection.', 'InvalidStateError'); };
class Selection {
  // The document keeps it: where it starts, and where it is moved.
  get _s() { return N.chosen(); }
  // With a new range, even if it is the same place.
  _pick(a, i, b, j) { selRange = null; N.selSet(a, i, b, j); }
  get rangeCount() { return this._s.length ? 1 : 0; } get type() { return !this.rangeCount ? 'None' : this.isCollapsed ? 'Caret' : 'Range'; }
  get isCollapsed() { const s = this._s; return s[0] === s[2] && s[1] === s[3]; }
  get anchorNode() { const s = this._s; return s.length ? wrap(s[0]) : null; } get anchorOffset() { return this._s[1] || 0; }
  get focusNode() { const s = this._s; return s.length ? wrap(s[2]) : null; } get focusOffset() { return this._s[3] || 0; }
  get baseNode() { return this.anchorNode; } get baseOffset() { return this.anchorOffset; } get extentNode() { return this.focusNode; } get extentOffset() { return this.focusOffset; }
  get _back() { const s = this._s; return s.length ? order(wrap(s[0]), s[1], wrap(s[2]), s[3]) > 0 : false; }
  get direction() { return this.isCollapsed ? 'none' : this._back ? 'backward' : 'forward'; }
  getRangeAt(i = 0) {
    const s = this._s; if (i || !s.length) throw new DOMException('There is no such range.', 'IndexSizeError');
    if (selRange && sameAs(s, selRange[S].ends())) return selRange;
    const a = [wrap(s[0]), s[1]], z = [wrap(s[2]), s[3]]; return selRange = rangeAt(...this._back ? [...z, ...a] : [...a, ...z]);
  }
  addRange(r) { if (!(r instanceof Range)) throw new TypeError("Failed to execute 'addRange' on 'Selection': parameter 1 is not of type 'Range'."); if (!this.rangeCount) { const p = r[S].ends(); if (N.rootOf(p[0][I], true) === N.doc) { N.selSet(p[0][I], p[1], p[2][I], p[3]); selRange = r; } } }
  removeRange(r) { if (!(r instanceof Range)) throw new TypeError("Failed to execute 'removeRange' on 'Selection': parameter 1 is not of type 'Range'."); if (!this.rangeCount || this.getRangeAt() !== r) throw new DOMException('The range is not the selected one.', 'NotFoundError'); this.removeAllRanges(); }
  removeAllRanges() { N.selSet(0, 0, 0, 0); } empty() { this.removeAllRanges(); }
  collapse(n, o = 0) { if (n == null) return this.removeAllRanges(); o = spot(n, o); if (choosable(n)) this._pick(n[I], o, n[I], o); } setPosition(n, o) { this.collapse(n, o); }
  collapseToStart() { needSel(this); const r = this.getRangeAt(); this.collapse(r.startContainer, r.startOffset); }
  collapseToEnd() { needSel(this); const r = this.getRangeAt(); this.collapse(r.endContainer, r.endOffset); }
  extend(n, o = 0) { if (!choosable(n)) return; needSel(this); o = spot(n, o); const s = this._s; this._pick(s[0], s[1], n[I], o); }
  setBaseAndExtent(a, i, b, j) { if (a === null || b === null) return this.removeAllRanges(); i = spot(a, i); j = spot(b, j); if (choosable(a) && choosable(b)) this._pick(a[I], i, b[I], j); }
  selectAllChildren(n) { spot(n, 0); if (choosable(n)) this._pick(n[I], 0, n[I], n.childNodes.length); }
  containsNode(n, part = false) { if (!this.rangeCount) return false; const r = this.getRangeAt(); return part ? r.intersectsNode(n) : !!n.parentNode && r.comparePoint(n.parentNode, indexOf(n)) === 0 && r.comparePoint(n.parentNode, indexOf(n) + 1) === 0; }
  modify(alter, dir, by) {
    const s = this._s; if (!s.length) return; const back = dir === 'backward' || (dir === 'left' || dir === 'right') && (dir === 'left') !== N.turned(s[2], s[3]);
    const how = { character: back ? 'left' : 'right', word: back ? 'wordLeft' : 'wordRight', line: back ? 'up' : 'down', lineboundary: back ? 'lineStart' : 'lineEnd', documentboundary: back ? 'start' : 'end' }[by];
    if (how) { const [n, o] = N.step(s[2], s[3], how); alter === 'extend' ? N.selSet(s[0], s[1], n, o) : N.selSet(n, o, n, o); }
  }
  deleteFromDocument() { if (this.rangeCount) this.getRangeAt().deleteContents(); }
  toString() { return N.selText(); }
}
const selection = new Selection();

// ---------------------------------------------------------------- editing
const hostOf = n => wrap(N.hostOf(n[I]));
const blocky = n => n.nodeType === 1 && !/^(inline|contents|none)/.test(getComputedStyle(n).display);
// The paragraph around a place, or the edited element itself.
const blockAt = (host, n) => { while (n !== host && !blocky(n)) n = n.parentNode; return n; };
const place = (n, o) => N.selSet(n[I], o, n[I], o);
const before = n => place(n.parentNode, indexOf(n));
const plain = h => /^plaintext-only$/i.test(h.getAttribute('contenteditable') || '');
const shows = n => n.nodeType === 3 ? n.data !== '' : n.nodeType === 11 ? [...n.childNodes].some(shows) : n.nodeType === 1 && (/^(BR|IMG|INPUT|HR|VIDEO|CANVAS|SVG|BUTTON)$/i.test(n.tagName) || [...n.childNodes].some(shows));
// An empty paragraph has the height of a line only if there is something in it.
const fill = b => { if (![...b.childNodes].some(shows)) { b.replaceChildren(document.createElement('br')); return true; } return false; };

function erase(host, r) {
  const a = blockAt(host, r.startContainer), b = blockAt(host, r.endContainer), at = [r.startContainer, r.startOffset];
  r.deleteContents(); const back = () => { if (host.contains(at[0]) && at[1] <= lenOf(at[0])) { r.setStart(...at); r.collapse(true); } }; back();
  if (a !== b && a.isConnected && b.isConnected && !b.contains(a)) {
    // Two paragraphs become one.
    if (a.lastChild && a.lastChild.nodeName === 'BR') a.lastChild.remove();
    if (b.childNodes.length === 1 && b.firstChild.nodeName === 'BR') b.firstChild.remove();
    const end = lenOf(a); a.append(...a.contains(b) ? [...b.childNodes] : b.childNodes);
    let p = b; while (p !== host && !shows(p)) { const q = p.parentNode; p.remove(); p = q; }
    r.setStart(a, Math.min(end, lenOf(a))); r.collapse(true); if (a.contains(at[0])) back();
  }
  const c = blockAt(host, r.startContainer);
  if (c !== host && fill(c)) { r.setStart(c, 0); r.collapse(true); }
  else {
    // An empty last line needs a line break of its own to be there.
    const e = new Range(); e.setStart(r.startContainer, r.startOffset); e.setEnd(c, lenOf(c)); let [n, o] = [r.startContainer, r.startOffset];
    while (n !== c && !o) { o = indexOf(n); n = n.parentNode; }
    let p = n.nodeType === 1 ? n.childNodes[o - 1] : null; while (p && p.nodeType === 3 && !p.data) p = p.previousSibling;
    if (p && p.nodeName === 'BR' && !shows(e.cloneContents())) { p.after(document.createElement('br')); r.setStart(p.parentNode, indexOf(p) + 1); r.collapse(true); }
  }
  place(r.startContainer, r.startOffset);
}
function put(host, text) {
  let [n, o] = [selection.focusNode, selection.focusOffset];
  if (n.nodeType !== 3) {
    const p = n.childNodes[o - 1], k = n.childNodes[o];
    if (p && p.nodeType === 3) [n, o] = [p, p.length]; else if (k && k.nodeType === 3) [n, o] = [k, 0];
    else { const t = document.createTextNode(''); n.insertBefore(t, k || null); [n, o] = [t, 0]; if (k && k.nodeName === 'BR' && !k.nextSibling && (!p || p.nodeName === 'BR')) k.remove(); }
  }
  // Spaces that would not show are written as fixed ones, and turned back once something follows.
  if (!/pre|break-spaces/.test(getComputedStyle(n.parentNode).whiteSpace)) {
    const d = n.data, edge = c => c === undefined || /[ \n\t]/.test(c);
    if (text[0] === ' ' && edge(d[o - 1])) text = '\xa0' + text.slice(1);
    if (text.at(-1) === ' ' && edge(d[o])) text = text.slice(0, -1) + '\xa0';
    if (!/[\s\xa0]/.test(text[0]) && d[o - 1] === '\xa0' && o > 1 && !/[\s\xa0]/.test(d[o - 2])) n.replaceData(o - 1, 1, ' ');
  }
  n.insertData(o, text);
  // The line break that kept an empty last line open has done its work.
  if (n.data.slice(o + text.length) === '\n' && n.data[o - 1] === '\n' && !n.nextSibling && plain(host) && /pre|break-spaces/.test(getComputedStyle(n.parentNode).whiteSpace) && text !== '\n' && text !== '\n\n') n.data = n.data.slice(0, -1);
  place(n, o + text.length);
}
function breakLine(host) {
  let [n, o] = [selection.focusNode, selection.focusOffset];
  const pre = /pre|break-spaces/.test(getComputedStyle(n.nodeType === 1 ? n : n.parentNode).whiteSpace);
  const r = new Range(), b = blockAt(host, n); r.setStart(n, o); r.setEnd(b, lenOf(b));
  const last = !shows(r.cloneContents());
  if (plain(host) && pre) { put(host, last ? '\n\n' : '\n'); if (last) place(selection.focusNode, selection.focusOffset - 1); return; }
  const br = document.createElement('br'); r.collapse(true); r.insertNode(br); if (last) br.after(document.createElement('br'));
  place(br.parentNode, indexOf(br) + 1);
}
function breakParagraph(host) {
  if (plain(host)) return breakLine(host);
  let b = blockAt(host, selection.focusNode); const r = new Range(); r.setStart(selection.focusNode, selection.focusOffset);
  if (b.tagName === 'PRE') return put(host, '\n');
  let next;
  if (b === host || /^(TD|TH)$/.test(b.tagName)) {
    // Lines without a paragraph around them: the rest of this one moves into a new one.
    let top = selection.focusNode, k; if (top === b) k = b.childNodes[selection.focusOffset]; else { while (top.parentNode !== b) top = top.parentNode; k = top; }
    while (k && !blocky(k)) k = k.nextSibling;
    k ? r.setEndBefore(k) : r.setEnd(b, lenOf(b));
    next = document.createElement('div'); next.append(r.extractContents()); b.insertBefore(next, k || null);
    if (!next.previousSibling) { const d = document.createElement('div'); next.before(d); fill(d); }
  } else {
    if (b.tagName === 'LI' && b.parentNode !== host && (!shows(b) || b.childNodes.length === 1 && b.firstChild.nodeName === 'BR')) {
      // Enter in an empty item leaves the list, and what comes after it is a list of its own.
      const list = b.parentNode, d = document.createElement(/^(UL|OL)$/.test(list.parentNode.tagName) ? 'li' : 'div'), rest = list.cloneNode(false); rest.removeAttribute('id');
      while (b.nextSibling) rest.append(b.nextSibling); b.remove(); list.after(d); if (rest.firstElementChild) d.after(rest); if (!list.firstElementChild) list.remove(); fill(d); return place(d, 0);
    }
    r.setEnd(b, lenOf(b)); const f = r.extractContents(), end = !shows(f);
    next = end && /^H[1-6]$/.test(b.tagName) ? document.createElement('div') : b.cloneNode(false); next.removeAttribute('id'); next.append(f); b.after(next); fill(b);
  }
  fill(next); let n = next; while (n.firstChild && n.firstChild.nodeName !== 'BR') n = n.firstChild; place(n, 0);
}
function format(r, tag) {
  const like = { b: 'b,strong', i: 'i,em', u: 'u', s: 's,strike,del' }[tag], l = partsOf(r).filter(p => p[1] !== undefined && p[2] > p[1]).map(([t, s, e]) => { if (e < t.length) t.splitText(e); return s ? t.splitText(s) : t; });
  if (!l.length) return; const off = l.every(t => t.parentNode.closest(like));
  for (const t of l) {
    if (!off) { if (!t.parentNode.closest(like)) { const w = document.createElement(tag); t.before(w); w.append(t); } continue; }
    // Out of the element: what is before and after stays in one of its own.
    const w = t.parentNode.closest(like), q = new Range(); q.setStartAfter(t); q.setEndAfter(w); const rest = q.extractContents(); if (shows(rest)) w.after(rest);
    let keep = t; for (let p = t.parentNode; p !== w; p = p.parentNode) { const c = p.cloneNode(false); c.append(keep); keep = c; } w.after(keep); if (!shows(w)) w.remove();
  }
  N.selSet(l[0][I], 0, l.at(-1)[I], l.at(-1).length);
}
// Earlier states, for editors that do not keep their own.
const undo = new WeakMap(), path = (h, n) => { const l = []; while (n && n !== h) { l.unshift(indexOf(n)); n = n.parentNode; } return l; };
const shot = h => ({ html: h.innerHTML, a: [path(h, selection.anchorNode), selection.anchorOffset], z: [path(h, selection.focusNode), selection.focusOffset] });
function recall(h, from, to) {
  const s = from.pop(); if (!s) return false; to.push(shot(h)); h.innerHTML = s.html;
  const at = ([l, o]) => { let n = h; for (const i of l) n = n && n.childNodes[i]; return n && o <= lenOf(n) ? [n, o] : [h, 0]; };
  const a = at(s.a), z = at(s.z); N.selSet(a[0][I], a[1], z[0][I], z[1]); return true;
}
const steps = { deleteContentBackward: 'left', deleteContentForward: 'right', deleteWordBackward: 'wordLeft', deleteWordForward: 'wordRight', deleteSoftLineBackward: 'lineStart', deleteSoftLineForward: 'lineEnd' };
const formats = { formatBold: 'b', formatItalic: 'i', formatUnderline: 'u', formatStrikeThrough: 's' };
// In two steps: with a key, the page's promises get their turn between them.
function* writing(host, type, text, html) {
  if (!host || !selection.rangeCount || !host.contains(selection.focusNode)) return false;
  if (type === 'insertParagraph' && plain(host)) type = 'insertLineBreak';
  const span = () => {
    const r = selection.getRangeAt().cloneRange(); if (!r.collapsed || !steps[type]) return r;
    const [n, o] = N.step(r.startContainer[I], r.startOffset, steps[type]), w = wrap(n);
    order(w, o, r.startContainer, r.startOffset) < 0 ? r.setStart(w, o) : r.setEnd(w, o); return r;
  };
  const paste = type === 'insertFromPaste' || type === 'insertFromDrop'; let dt = null;
  if (paste) { dt = new DataTransfer(); dt.setData('text/plain', text); if (html) dt.setData('text/html', html); }
  const ev = (t, c) => { const e = new InputEvent(t, { bubbles: true, cancelable: c, composed: true, inputType: type, data: paste && !plain(host) || !text ? null : text, dataTransfer: dt, view: G }); hide(e, '_r', c ? [new StaticRange(span())] : []); return deliver(host, e); };
  if (!ev('beforeinput', true)) return false;
  yield;
  if (!host.isConnected || !selection.rangeCount || !host.contains(selection.focusNode)) return false;
  if (!undo.has(host)) undo.set(host, { u: [], r: [], t: 0, k: '' });
  const u = undo.get(host), now = performance.now();
  if (type === 'historyUndo' || type === 'historyRedo') { if (!(type === 'historyUndo' ? recall(host, u.u, u.r) : recall(host, u.r, u.u))) return false; u.k = ''; ev('input', false); return true; }
  const r = span(), fmt = formats[type]; if (r.collapsed && (type.startsWith('delete') || fmt)) return false;
  // Typing runs undo together.
  if (type !== 'insertText' || u.k !== type || now - u.t > 1000) { u.u.push(shot(host)); if (u.u.length > 60) u.u.shift(); }
  u.r = []; u.t = now; u.k = type;
  if (fmt) format(r, fmt);
  else {
    if (!r.collapsed) erase(host, r);
    if (type === 'insertParagraph') breakParagraph(host);
    else if (type === 'insertLineBreak') breakLine(host);
    else if (html) { const q = selection.getRangeAt().cloneRange(), f = q._frag(html), last = f.lastChild; q.insertNode(f); if (last) place(last.parentNode, indexOf(last) + 1); }
    else if (text) text.replace(/\r\n?/g, '\n').split('\n').forEach((s, i) => { if (i) breakParagraph(host); if (s) put(host, s); });
  }
  ev('input', false); return true;
}
const write = (...a) => { const w = writing(...a); let r; do r = w.next(); while (!r.done); return r.value; };
let begun = null;
const commands = { inserttext: 'insertText', inserthtml: 'insertFromPaste', insertparagraph: 'insertParagraph', insertlinebreak: 'insertLineBreak', delete: 'deleteContentBackward', forwarddelete: 'deleteContentForward', undo: 'historyUndo', redo: 'historyRedo', bold: 'formatBold', italic: 'formatItalic', underline: 'formatUnderline', strikethrough: 'formatStrikeThrough' };
function command(c, v) {
  c = String(c).toLowerCase(); v = v == null ? '' : c === 'inserthtml' ? ttText(0, v, 'Document execCommand') : String(v); const f = document.activeElement;
  if (c === 'copy' || c === 'cut') { const t = N.selText(); if (!t || !N.copy(t)) return false; if (c === 'cut') command('delete'); return true; }
  const field = f && f.selectionStart !== undefined && f.selectionStart !== null && !f.disabled && !f.readOnly;
  if (c === 'selectall') { if (field) f.select(); else selection.selectAllChildren(f && f.isContentEditable ? hostOf(f) : document.body); return true; }
  const type = commands[c]; if (!type) return false;
  if (field) {
    let s = f.selectionStart, e = f.selectionEnd; if (!/^(insert|delete)/.test(type) || c === 'inserthtml') return false;
    if (s === e && c === 'delete') s = Math.max(0, s - 1); else if (s === e && c === 'forwarddelete') e++;
    const t = { inserttext: v, insertlinebreak: '\n', insertparagraph: '\n' }[c] || '';
    if (!deliver(f, new InputEvent('beforeinput', { bubbles: true, cancelable: true, composed: true, inputType: type, data: t || null }))) return true;
    f.setRangeText(t, s, e, 'end'); deliver(f, new InputEvent('input', { bubbles: true, composed: true, inputType: type, data: t || null })); return true;
  }
  const n = selection.focusNode, h = n && hostOf(n); return !!h && write(h, type, c === 'inserthtml' ? '' : v, c === 'inserthtml' ? v : '');
}
