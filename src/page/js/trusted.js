// ---- Trusted Types: a page can say in its policy that text only becomes markup, code or the address of code after one of its
// own functions has seen it. What such a function has let through is an object, which knows what kind it is: 0 is markup, 1 code
// and 2 the address of code.
const ttKinds = ['HTML', 'Script', 'ScriptURL'], ttWords = ttKinds.map(k => 'Trusted' + k), ttMakes = ttKinds.map(k => 'create' + k);
class TrustedHTML { constructor() { throw new TypeError('Illegal constructor'); } toString() { return ttSaid(this, 0); } toJSON() { return ttSaid(this, 0); } }
class TrustedScript { constructor() { throw new TypeError('Illegal constructor'); } toString() { return ttSaid(this, 1); } toJSON() { return ttSaid(this, 1); } }
class TrustedScriptURL { constructor() { throw new TypeError('Illegal constructor'); } toString() { return ttSaid(this, 2); } toJSON() { return ttSaid(this, 2); } }
const ttProtos = [TrustedHTML.prototype, TrustedScript.prototype, TrustedScriptURL.prototype];
const ttMake = (k, s) => { const o = Object.create(ttProtos[k]); o._tt = [k, s, o]; return o; };
// What such an object says, or undefined if it is none of this kind. An object that only inherits from one is none.
const ttOf = (v, k) => { if (typeof v !== 'object' || v === null) return undefined; const t = v._tt; return t !== undefined && t[0] === k && t[2] === v ? t[1] : undefined; };
const ttSaid = (o, k) => { const s = ttOf(o, k); if (s === undefined) throw new TypeError('Illegal invocation'); return s; };

// Runs the function of a policy. Null is no text, which only the policy named `default` can use to refuse.
const ttRun = (p, k, l, must) => {
  const f = p._ttf[k];
  if (f === undefined) { if (must) throw new TypeError(`Failed to execute '${ttMakes[k]}' on 'TrustedTypePolicy': Policy ${p._ttn}'s TrustedTypePolicyOptions did not specify a '${ttMakes[k]}' member.`); return null; }
  const s = Reflect.apply(f, undefined, l); return s == null ? null : String(s);
};
const ttCreate = (p, k, l) => { if (p === null || typeof p !== 'object' || p._ttf === undefined) throw new TypeError('Illegal invocation'); need('TrustedTypePolicy', ttMakes[k], l, 1); l[0] = String(l[0]); return ttMake(k, ttRun(p, k, l, true) ?? ''); };
class TrustedTypePolicy {
  constructor() { throw new TypeError('Illegal constructor'); }
  get name() { return this._ttn; }
  createHTML(...l) { return ttCreate(this, 0, l); }
  createScript(...l) { return ttCreate(this, 1, l); }
  createScriptURL(...l) { return ttCreate(this, 2, l); }
}
const ttNames = new Set(), ttEmpty = [ttMake(0, ''), ttMake(1, '')]; let ttDefault = null;
class TrustedTypePolicyFactory {
  constructor() { throw new TypeError('Illegal constructor'); }
  createPolicy(name, o = undefined) {
    need('TrustedTypePolicyFactory', 'createPolicy', arguments, 1); name = String(name);
    if (o != null && typeof o !== 'object' && typeof o !== 'function') throw new TypeError("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': The provided value is not of type 'TrustedTypePolicyOptions'.");
    const l = ttMakes.map(k => { const f = o == null ? undefined : o[k]; if (f !== undefined && typeof f !== 'function') throw new TypeError(`Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': Failed to read the '${k}' property from 'TrustedTypePolicyOptions': The given value is not a function.`); return f; });
    if (N.ttPolicy(name, ttNames.has(name), ttPlace())) throw new TypeError(`Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': Policy "${name}" disallowed.`);
    if (name === 'default' && ttDefault !== null) throw new TypeError("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': Policy with name \"default\" already exists.");
    const p = Object.create(TrustedTypePolicy.prototype); p._ttn = name; p._ttf = l; ttNames.add(name); if (name === 'default') ttDefault = p; return p;
  }
  isHTML(v) { need('TrustedTypePolicyFactory', 'isHTML', arguments, 1); return ttOf(v, 0) !== undefined; }
  isScript(v) { need('TrustedTypePolicyFactory', 'isScript', arguments, 1); return ttOf(v, 1) !== undefined; }
  isScriptURL(v) { need('TrustedTypePolicyFactory', 'isScriptURL', arguments, 1); return ttOf(v, 2) !== undefined; }
  get emptyHTML() { return ttEmpty[0]; } get emptyScript() { return ttEmpty[1]; } get defaultPolicy() { return ttDefault; }
  getAttributeType(tag, attr, ns = '', attrNs = '') {
    need('TrustedTypePolicyFactory', 'getAttributeType', arguments, 2); tag = low(String(tag)); attr = low(String(attr)); ns = ns === null ? '' : String(ns); attrNs = attrNs === null ? '' : String(attrNs);
    const t = ttAttrOf(ns || HTML_NS, tag, attrNs, attr); return t === null ? null : ttWords[t[0]];
  }
  getPropertyType(tag, p, ns = '') {
    need('TrustedTypePolicyFactory', 'getPropertyType', arguments, 2); tag = low(String(tag)); p = String(p); ns = ns === null ? '' : String(ns);
    if (ns === '' || ns === HTML_NS) { if (tag === 'iframe' && p === 'srcdoc') return ttWords[0]; if (tag === 'script') { if (p === 'src') return ttWords[2]; if (p === 'text' || p === 'textContent' || p === 'innerText') return ttWords[1]; } }
    return p === 'innerHTML' || p === 'outerHTML' ? ttWords[0] : null;
  }
}
const trustedTypes = Object.create(TrustedTypePolicyFactory.prototype);

// Where the page is right now, for what it is told of its policy: the address of the file, the line and the column.
const ttPlace = () => { const m = /^ +at (?:.*\()?((?!graviton:)[a-z][a-z\d+.-]*:[^\s()#]*?)(?:#[^\s()]*?)?:(\d+)(?::(\d+))?\)?$/m.exec(new Error().stack); return m ? [m[1], m[2], m[3] || '0'] : []; };
// The text of what goes to a place that `sink` names. If the policy of the page wants something trusted there and this is not,
// the policy named `default` can still make it so.
const ttText = (k, v, sink) => {
  const t = ttOf(v, k); if (t !== undefined) return t;
  v = String(v); if (N.ttMode() === 0) return v;
  if (ttDefault !== null) { const s = ttRun(ttDefault, k, [v, ttWords[k], sink], false); if (s !== null) return s; }
  if (!N.ttSink(sink, sink === 'Function' ? v.replace(/^(async )?function\*? anonymous/, '') : v, ttPlace())) return v;
  throw new TypeError(`This document requires '${ttWords[k]}' assignment.`);
};
// Which attributes say something of that kind: the kind, and what the place is called. `on` and something is code everywhere.
const ttOns = new Set(handlers.concat('afterprint beforeprint beforeunload hashchange languagechange message messageerror offline online pagehide pageshow popstate rejectionhandled storage unhandledrejection unload'.split(' ')));
const MATH_NS = 'http://www.w3.org/1998/Math/MathML', ttSpaces = [HTML_NS, SVG_NS, MATH_NS, ''];
function ttAttrOf(ns, tag, attrNs, k) {
  if (attrNs === '') {
    if (k.charCodeAt(0) === 111 && k.charCodeAt(1) === 110 && ttOns.has(k.slice(2)) && (ns === HTML_NS || ns === SVG_NS || ns === MATH_NS)) return [1, 'Element ' + k];
    if (ns === HTML_NS) return tag === 'iframe' && k === 'srcdoc' ? [0, 'HTMLIFrameElement srcdoc'] : tag === 'script' && k === 'src' ? [2, 'HTMLScriptElement src'] : null;
  }
  return ns === SVG_NS && tag === 'script' && k === 'href' && (attrNs === '' || attrNs === spaces.xlink) ? [2, 'SVGScriptElement href'] : null;
}
// The text for an attribute of `e`, by its name and namespace.
const ttAttr = (e, ns, k, v) => { const id = e[I], t = id === undefined || N.ttMode() === 0 ? null : ttAttrOf(ttSpaces[N.ns(id)], N.tag(id), ns, k); return t === null ? String(v) : ttText(t[0], v, t[1]); };
// Every way to put text into a script notes it. If it says something else once it should run, somebody has got around them.
const ttScript = (e, v, how) => { v = ttText(1, v, 'HTMLScriptElement ' + how); if (N.ttMode() !== 0) e._ttx = v; return v; };
const ttTell = f => { for (const e of f.querySelectorAll('script')) e._ttx = e.textContent; };
// What the engine asks before a text becomes code: `v` is what `eval` got, or the whole text of a function that is made of the
// texts in `parts`. False is no, another text is what runs instead, and undefined means that this is no text.
function mayEval(v, parts) {
  // What one of those texts says, for which a page may not have put a function of its own in the way.
  if (parts === null) return ttOf(v, 1);
  if (N.passed()) return true;
  let sure = false;
  if (typeof v !== 'string') { v = ttOf(v, 1); if (v === undefined) return undefined; sure = true; }
  else if (parts !== undefined && parts.length) { sure = true; for (let i = 0; i < parts.length; i++) if (ttOf(parts[i], 1) === undefined) sure = false; }
  if (!sure && N.ttMode() !== 0) {
    // Around a function are brackets that nobody has written.
    const code = parts === undefined ? v : v.slice(1, -1); let s = null; try { s = ttText(1, code, parts === undefined ? 'eval' : 'Function'); } catch { }
    if (s !== code) throw new EvalError("Refused to evaluate a string as JavaScript because this document requires 'Trusted Type' assignment.");
  }
  return N.mayEval(v) && (parts !== undefined || v);
}
