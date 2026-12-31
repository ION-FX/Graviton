// `crypto`: random numbers, and the rules around the keys of `crypto.subtle`. The arithmetic is in src/crypto.
const { Crypto, SubtleCrypto, CryptoKey, crypto, uuid, cryptoKeyOf, newCryptoKey, cryptoAnswer } = (() => {
const uuid = () => { const b = new Uint8Array(N.random(16)); b[6] = b[6] & 15 | 64; b[8] = b[8] & 63 | 128; let s = ''; for (let i = 0; i < 16; i++) s += (i === 4 || i === 6 || i === 8 || i === 10 ? '-' : '') + (b[i] < 16 ? '0' : '') + b[i].toString(16); return s; };
class Crypto { constructor() { throw new TypeError('Illegal constructor'); } } class SubtleCrypto { constructor() { throw new TypeError('Illegal constructor'); } }
const crypto = Object.create(Crypto.prototype), CryptoKey = iface('CryptoKey');
const intArrays = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array];
def(Crypto.prototype, {
  getRandomValues(v) {
    if (!ArrayBuffer.isView(v)) throw new TypeError("parameter 1 is not of type 'ArrayBufferView'"); if (!intArrays.some(C => v instanceof C)) throw new DOMException('The provided ArrayBufferView is not an integer array type', 'TypeMismatchError');
    if (v.byteLength > 65536) throw new DOMException(`The ArrayBufferView's byte length (${v.byteLength}) exceeds the number of bytes of entropy available via this API (65536)`, 'QuotaExceededError');
    bytes(v).set(new Uint8Array(N.random(v.byteLength))); return v;
  },
  randomUUID() { return uuid(); },
  subtle: Object.create(SubtleCrypto.prototype),
});

// What a key consists of is out of reach for scripts, also for those that change what arrays and promises do:
// `keyOf` gives { type, name, ext, uses, b, hash, bits, curve, e }, where b are the bytes.
const keyMap = new WeakMap(), keyOf = WeakMap.prototype.get.bind(keyMap), keep = WeakMap.prototype.set.bind(keyMap), bare = Object.setPrototypeOf;
const newKey = k => { const o = Object.create(CryptoKey.prototype); keep(o, k); return o; };
const ownKey = o => { const k = keyOf(o); if (!k) throw new TypeError('Illegal invocation'); return k; };
const shown = { AES: k => ({ name: k.name, length: k.bits }), HMA: k => ({ name: k.name, hash: { name: k.hash }, length: k.bits }), RSA: k => ({ name: k.name, hash: { name: k.hash }, modulusLength: k.bits, publicExponent: k.e.slice() }), EC: k => ({ name: k.name, namedCurve: k.curve }) };
def(CryptoKey.prototype, {
  get type() { return ownKey(this).type; }, get extractable() { return ownKey(this).ext; }, get usages() { const k = ownKey(this); return k.list ||= [...k.uses]; },
  get algorithm() { const k = ownKey(this); return k.shown ||= (shown[k.name.slice(0, 3)] || (k.curve ? shown.EC : k => ({ name: k.name })))(k); },
});

const cryptoError = (n, m) => new DOMException(m, n), noAlg = (m = 'Algorithm: Unrecognized name') => cryptoError('NotSupportedError', m), badData = m => cryptoError('DataError', m), failed = (m = '') => cryptoError('OperationError', m);
// What each algorithm can be used for: with a secret key, or with a private and a public one.
const seals = ['encrypt', 'decrypt', 'wrapKey', 'unwrapKey'], signs = [['sign'], ['verify']], gives = ['deriveKey', 'deriveBits'];
const keyUses = { 'AES-GCM': seals, 'AES-CBC': seals, 'AES-CTR': seals, 'AES-KW': ['wrapKey', 'unwrapKey'], HMAC: ['sign', 'verify'], HKDF: gives, PBKDF2: gives, 'RSA-OAEP': [['decrypt', 'unwrapKey'], ['encrypt', 'wrapKey']], 'RSASSA-PKCS1-v1_5': signs, 'RSA-PSS': signs, ECDSA: signs, Ed25519: signs, ECDH: [gives, []], X25519: [gives, []] };
const hashNames = ['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'], algNames = new Map([...Object.keys(keyUses), ...hashNames].map(n => [n.toUpperCase(), n]));
const isRsa = n => n.startsWith('RSA'), isAes = n => n.startsWith('AES'), is25519 = n => n.endsWith('25519'), isDerive = n => n === 'HKDF' || n === 'PBKDF2';
const canDo = {
  digest: n => hashNames.includes(n), encrypt: n => seals === keyUses[n] || n === 'RSA-OAEP', sign: n => n === 'HMAC' || signs === keyUses[n], deriveBits: n => isDerive(n) || n === 'ECDH' || n === 'X25519',
  wrapKey: n => n === 'AES-KW', generateKey: n => n in keyUses && !isDerive(n), importKey: n => n in keyUses, length: n => isAes(n) || n === 'HMAC' || isDerive(n),
};
canDo.decrypt = canDo.encrypt; canDo.verify = canDo.sign;

const isData = v => v instanceof ArrayBuffer || ArrayBuffer.isView(v);
const algData = (a, k, may) => { const v = a[k]; if (v === undefined && may) return undefined; if (!isData(v)) throw new TypeError(`Algorithm: ${k}: ${v === undefined ? 'Missing required property' : 'Not a BufferSource'}`); return copyBuf(v); };
const algInt = (a, k, most, may) => { let v = a[k]; if (v === undefined && may) return undefined; v = Math.trunc(Number(v)); if (!(v >= 0 && v <= most)) throw new TypeError(`Algorithm: ${k}: ${a[k] === undefined ? 'Missing required property' : 'Outside of numeric range'}`); return v; };
const algHash = a => { if (a.hash === undefined) throw new TypeError('Algorithm: hash: Missing or not an AlgorithmIdentifier'); return algOf(a.hash, 'digest').name; };
/** An algorithm with what it needs for `op`, read once. */
function algOf(a, op) {
  if (typeof a !== 'object' && typeof a !== 'function' || a === null) a = { name: String(a) }; if (a.name === undefined) throw new TypeError('Algorithm: name: Missing or not a string');
  const name = algNames.get(String(a.name).toUpperCase()), r = { name }; if (!name || !canDo[op](name)) throw noAlg();
  const mark = 0xffffffff, make = op === 'generateKey';
  if (op === 'encrypt' || op === 'decrypt') {
    if (name === 'AES-GCM') { r.iv = algData(a, 'iv'); r.more = algData(a, 'additionalData', true); r.tag = algInt(a, 'tagLength', 255, true) ?? 128; }
    if (name === 'AES-CBC') r.iv = algData(a, 'iv'); if (name === 'AES-CTR') { r.iv = algData(a, 'counter'); r.len = algInt(a, 'length', 255); } if (name === 'RSA-OAEP') r.label = algData(a, 'label', true);
  } else if (op === 'sign' || op === 'verify') { if (name === 'ECDSA') r.hash = algHash(a); if (name === 'RSA-PSS') r.salt = algInt(a, 'saltLength', mark); }
  else if (op === 'deriveBits') {
    if (isDerive(name)) { r.hash = algHash(a); r.salt = algData(a, 'salt'); if (name === 'HKDF') r.info = algData(a, 'info'); else r.rounds = algInt(a, 'iterations', mark); }
    else { r.key = keyOf(a.public); if (!r.key) throw new TypeError("Algorithm: public: Must be a CryptoKey"); }
  } else if (make || op === 'importKey' || op === 'length') {
    if (name === 'HMAC' || isRsa(name)) r.hash = algHash(a); if (name === 'HMAC') r.len = algInt(a, 'length', mark, true); if (isAes(name) && op !== 'importKey') r.len = algInt(a, 'length', 65535);
    if (make && isRsa(name)) { r.len = algInt(a, 'modulusLength', mark); r.e = a.publicExponent; if (!(r.e instanceof Uint8Array)) throw new TypeError('Algorithm: publicExponent: Missing or not a Uint8Array'); r.e = [...r.e]; }
    if (name.startsWith('EC')) { if (a.namedCurve === undefined) throw new TypeError('Algorithm: namedCurve: Missing or not a string'); r.curve = String(a.namedCurve); if (!/^P-(256|384|521)$/.test(r.curve)) throw noAlg('Algorithm: Unrecognized namedCurve'); }
  }
  return r;
}
const usesOf = (l, any) => { if (l == null || typeof l !== 'object' || typeof l[Symbol.iterator] !== 'function') throw new TypeError('The provided value cannot be converted to a sequence'); l = [...l].map(String); if (any) return l; const all = ['encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey'], bad = l.find(u => !all.includes(u)); if (bad !== undefined) throw new TypeError(`Value '${bad}' cannot be converted to KeyUsage`); return all.filter(u => l.includes(u)); };
const mayUse = (name, type) => { const l = keyUses[name]; return typeof l[0] === 'string' ? l : l[type === 'public' ? 1 : 0]; };
const checkUses = (l, name, type) => { const ok = mayUse(name, type); if (l.some(u => !ok.includes(u))) throw cryptoError('SyntaxError', 'Cannot create a key using the specified key usages.'); };
const someUse = (l, type) => { if (type !== 'public' && !l.length) throw cryptoError('SyntaxError', 'Usages cannot be empty when creating a key.'); };
/** The key for `use`, if it is one for this algorithm. */
const keyFor = (o, a, use) => { const k = keyOf(o); if (k.name !== a.name) throw cryptoError('InvalidAccessError', 'key.algorithm does not match that of operation'); if (!k.uses.includes(use)) throw cryptoError('InvalidAccessError', 'key.usages does not permit this operation'); return k; };

// Long work goes to another thread, and its answer comes later. Answers are lists, or nothing if it went wrong.
const works = new Map(); let workNo = BASE;
const answered = (id, r) => { const f = works.get(id); works.delete(id); if (f) f(r && bare(r, null)); };
const work = (op, name, hash, n, a, b, c, d) => { const id = workNo = after(workNo), u = v => v === undefined || v instanceof ArrayBuffer ? v : bytes(v), r = N.crypt(id, op, name, hash || '', n, a, u(b), u(c), u(d)); return r && r.length === 0 ? new Promise(ok => works.set(id, ok)) : r && bare(r, null); };
const worked = (r, e = failed) => { if (!r) throw e(); return r[0]; };

const b64url = b => btoa(Array.from(new Uint8Array(b), c => String.fromCharCode(c)).join('')).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const fromB64url = (j, k) => { const t = j[k]; if (t === undefined) throw badData(`The required JWK member "${k}" was missing`); const s = String(t); if (/[^\w-]/.test(s) || s.length % 4 === 1) throw badData(`The JWK member "${k}" could not be base64url decoded or contained padding`); return Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0)); };
/** Whether a JSON Web Key is of this kind and may be used like that. */
function checkJwk(j, kty, a, ext, uses, algs) {
  if (j.kty === undefined) throw badData('The required JWK member "kty" was missing'); if (String(j.kty) !== kty) throw badData(`The JWK "kty" member was not "${kty}"`);
  if (j.ext !== undefined && !j.ext && ext) throw badData('The JWK "ext" member was inconsistent with that specified by the Web Crypto call');
  if (j.alg !== undefined && algs && !algs.includes(String(j.alg))) throw badData('The JWK "alg" member was inconsistent with that specified by the Web Crypto call');
  if (j.use !== undefined && uses.length && String(j.use) !== (/^(HMAC|RSASSA-PKCS1-v1_5|RSA-PSS|ECDSA|Ed25519)$/.test(a.name) ? 'sig' : 'enc')) throw badData('The JWK "use" member was inconsistent with that specified by the Web Crypto call');
  if (j.key_ops !== undefined) { const l = usesOf(j.key_ops, true); if (new Set(l).size < l.length || uses.some(u => !l.includes(u))) throw badData('The JWK "key_ops" member was inconsistent with that specified by the Web Crypto call'); }
}
const shaNo = h => h.slice(4), jwkAlg = k => k.name === 'HMAC' ? 'HS' + shaNo(k.hash) : isAes(k.name) ? `A${k.bits}${k.name.slice(4)}` : k.name === 'RSA-OAEP' ? k.name + (k.hash === 'SHA-1' ? '' : '-' + shaNo(k.hash)) : isRsa(k.name) ? (k.name === 'RSA-PSS' ? 'PS' : 'RS') + shaNo(k.hash) : k.name === 'Ed25519' ? k.name : undefined;
const rsaParts = ['n', 'e', 'd', 'p', 'q', 'dp', 'dq', 'qi'], curveBytes = { 'P-256': 32, 'P-384': 48, 'P-521': 66 };

/** Keeps the first `n` bits of the last byte in use. */
const trim = (b, n) => { if (n % 8) new Uint8Array(b)[b.byteLength - 1] &= 0xff00 >> n % 8; return b; };
const oneKey = n => typeof keyUses[n][0] === 'string', kindOf = k => isRsa(k.name) ? 'RSA' : k.curve || k.name;

/** `importKey()` once everything has been read: `d` are bytes or a JSON Web Key. */
async function readKey(format, d, a, ext, uses) {
  const { name } = a, jwk = format === 'jwk', k = { type: 'secret', name, ext, uses };
  if (oneKey(name)) {
    if (format !== 'raw' && (!jwk || isDerive(name))) throw noAlg('Unsupported import key format for algorithm'); checkUses(uses, name);
    if (isDerive(name) && ext) throw cryptoError('SyntaxError', 'KDF keys must set extractable=false');
    if (jwk) { checkJwk(d, 'oct', a, ext, uses); k.b = fromB64url(d, 'k').buffer; } else k.b = d;
    if (!isDerive(name)) k.bits = k.b.byteLength * 8;
    if (isAes(name) && ![128, 192, 256].includes(k.bits)) throw badData('AES key data must be 128 or 256 bits');
    if (name === 'HMAC') { k.hash = a.hash; if (!k.bits) throw badData('HMAC key data must not be empty'); if (a.len !== undefined) { if (a.len > k.bits || a.len <= k.bits - 8) throw badData('The HMAC key length does not fit its data'); trim(k.b, k.bits = a.len); } }
    if (jwk) checkJwk(d, 'oct', a, ext, uses, [jwkAlg(k)]);
    someUse(uses); return newKey(k);
  }
  k.type = format === 'pkcs8' || jwk && d.d !== undefined ? 'private' : 'public'; const own = k.type === 'private'; let r;
  if (isRsa(name)) {
    if (format === 'raw') throw noAlg('Unsupported import key format for algorithm'); checkUses(uses, name, k.type); k.hash = a.hash;
    if (jwk) {
      checkJwk(d, 'RSA', a, ext, uses, [jwkAlg(k)]); if (own && d.oth !== undefined) throw noAlg('The JWK contains more than two primes'); const l = rsaParts.slice(0, own ? 8 : 2).map(p => fromB64url(d, p));
      r = N.crypt(workNo = after(workNo), 'join', 'RSA', '', [l.length], ...l); if (r && !r.length) r = await new Promise(ok => works.set(workNo, ok));
    } else r = await work('in', 'RSA', format, [], d);
    if (!r) throw badData(''); k.bits = +String.fromCharCode(...new Uint8Array(r[1])); k.e = new Uint8Array(r[2]);
  } else {
    checkUses(uses, name, k.type); if (name.startsWith('EC')) k.curve = a.curve; const kind = kindOf(k), size = curveBytes[kind];
    if (jwk) {
      checkJwk(d, size ? 'EC' : 'OKP', a, ext, uses, name === 'ECDSA' ? ['ES' + ({ 'P-256': 256, 'P-384': 384, 'P-521': 512 })[kind]] : name === 'Ed25519' ? ['Ed25519', 'EdDSA'] : undefined);
      if (d.crv === undefined) throw badData('The required JWK member "crv" was missing'); if (String(d.crv) !== kind) throw badData('The JWK "crv" member was inconsistent with that specified by the Web Crypto call');
      const part = p => { const b = fromB64url(d, p); if (b.length !== (size || 32)) throw badData(`The JWK's "${p}" member defines an octet string of a wrong length`); return b; };
      const p = size ? [4, ...part('x'), ...part('y')] : [...part('x')]; r = await work('in', kind, own ? 'private' : 'raw', [], Uint8Array.from(own ? [...part('d'), ...p] : p));
    } else r = await work('in', kind, format, [], d);
    if (!r) throw badData('');
  }
  k.b = r[0]; someUse(uses, k.type); return newKey(k);
}
/** `exportKey()`; the key has to allow it. */
async function writeKey(format, o) {
  needKey(o); const k = keyOf(o), { name, type } = k, kind = kindOf(k), own = type === 'private';
  if (isDerive(name)) throw noAlg('The operation is not supported.'); if (!k.ext) throw cryptoError('InvalidAccessError', 'key is not extractable');
  if (format === 'jwk') {
    const j = { alg: jwkAlg(k), ext: true, key_ops: [...k.uses] }, b = new Uint8Array(k.b), size = curveBytes[kind];
    if (type === 'secret') { j.kty = 'oct'; j.k = b64url(b); }
    else if (kind === 'RSA') { j.kty = 'RSA'; const r = await work('parts', 'RSA', '', [own ? 8 : 2], k.b); if (!r) throw failed(); for (let i = 0; i < r.length; i++) j[rsaParts[i]] = b64url(r[i]); }
    else { j.crv = kind; const p = own ? b.subarray(size || 32) : b; if (own) j.d = b64url(b.subarray(0, size || 32)); if (size) { j.kty = 'EC'; j.x = b64url(p.subarray(1, size + 1)); j.y = b64url(p.subarray(size + 1)); } else { j.kty = 'OKP'; j.x = b64url(p); } }
    return Object.fromEntries(Object.keys(j).filter(n => j[n] !== undefined).sort().map(n => [n, j[n]]));
  }
  if (type === 'secret' || kind === 'RSA' && format === 'raw') { if (format !== 'raw' || kind === 'RSA') throw noAlg('Unsupported export key format for algorithm'); return k.b.slice(0); }
  if (own !== (format === 'pkcs8')) throw cryptoError('InvalidAccessError', 'The key is not of the expected type');
  return format === 'raw' ? k.b.slice(0) : worked(await work('out', kind, format, [], k.b));
}

/** Encrypts or decrypts. */
async function seal(op, a, k, d) {
  const { name } = a, go = (n, b, c, d) => work(op, name, k.hash, n, k.b, b, c, d);
  if (name === 'AES-GCM') { if (![32, 64, 96, 104, 112, 120, 128].includes(a.tag)) throw failed('The tag length is invalid: Must be 32, 64, 96, 104, 112, 120, or 128 bits'); if (!a.iv.byteLength) throw failed(); return worked(await go([a.tag / 8], a.iv, a.more, d)); }
  if (name === 'AES-CBC' || name === 'AES-CTR') { if (a.iv.byteLength !== 16) throw failed(`The "${a.len === undefined ? 'iv' : 'counter'}" has an unexpected length -- must be 16 bytes`); if (a.len === 0 || a.len > 128) throw failed('The "length" member must be >= 1 and <= 128'); return worked(await go(a.len ? [a.len] : [], a.iv, d)); }
  return worked(await (name === 'RSA-OAEP' ? go([], a.label, d) : go([], d)));
}
const signer = (a, k) => a.name === 'ECDSA' ? [k.curve, a.hash, []] : [a.name, k.hash, a.name === 'RSA-PSS' ? [a.salt] : []];
/** Bits that follow from a secret; without a length as many as there are. */
async function bitsOf(a, k, n) {
  if (a.key) {
    const p = a.key; if (p.type !== 'public') throw cryptoError('InvalidAccessError', 'The public parameter is not a public key'); if (p.name !== k.name || p.curve !== k.curve) throw cryptoError('InvalidAccessError', 'The public parameter is not a key of the same kind');
    const b = worked(await work('agree', kindOf(k), '', [], k.b, p.b)); if (n === null) return b; if (n > b.byteLength * 8) throw failed('Length specified for ECDH key derivation is too large'); return trim(b.slice(0, Math.ceil(n / 8)), n);
  }
  if (n === null) throw failed('No length was specified'); if (n % 8) throw failed('The length provided is not a multiple of 8 bits.');
  if (a.rounds === 0) throw failed('PBKDF2 requires iterations > 0');
  return worked(await (a.info ? work('hkdf', '', a.hash, [n / 8], k.b, a.salt, a.info) : work('pbkdf2', '', a.hash, [a.rounds, n / 8], k.b, a.salt)));
}
/** How many bits a key for this needs. */
const keyLength = a => {
  if (isDerive(a.name)) return null; if (isAes(a.name)) { if (![128, 192, 256].includes(a.len)) throw failed('AES key length must be 128 or 256 bits'); return a.len; }
  if (a.len === 0) throw failed('HMAC key length must not be zero'); return a.len ?? (/1$|256/.test(a.hash) ? 512 : 1024);
};
const needKey = o => { if (!keyOf(o)) throw new TypeError("parameter 2 is not of type 'CryptoKey'."); };
const needData = (v, i) => { if (!isData(v)) throw new TypeError(`parameter ${i} is not of type 'ArrayBuffer' or 'ArrayBufferView'.`); return v; };
const keyFormat = f => { f = String(f); if (!['raw', 'spki', 'pkcs8', 'jwk'].includes(f)) throw new TypeError(`The provided value '${f.slice(0, 40)}' is not a valid enum value of type KeyFormat.`); return f; };
const wrapAlg = (a, op) => { try { return algOf(a, 'wrapKey'); } catch { return algOf(a, op); } };
def(SubtleCrypto.prototype, {
  async digest(a, d) { needData(d, 2); a = algOf(a, 'digest'); return worked(await work('digest', '', a.name, [], bytes(d))); },
  async encrypt(a, k, d) { needKey(k); needData(d, 3); a = algOf(a, 'encrypt'); return seal('encrypt', a, keyFor(k, a, 'encrypt'), d); },
  async decrypt(a, k, d) { needKey(k); needData(d, 3); a = algOf(a, 'decrypt'); return seal('decrypt', a, keyFor(k, a, 'decrypt'), d); },
  async sign(a, k, d) { needKey(k); needData(d, 3); a = algOf(a, 'sign'); k = keyFor(k, a, 'sign'); return worked(await (a.name === 'HMAC' ? work('hmac', '', k.hash, [], k.b, d) : work('sign', ...signer(a, k), k.b, d))); },
  async verify(a, k, s, d) { needKey(k); needData(s, 3); needData(d, 4); a = algOf(a, 'verify'); k = keyFor(k, a, 'verify'); return !!await (a.name === 'HMAC' ? work('hmac?', '', k.hash, [], k.b, d, s) : work('verify', ...signer(a, k), k.b, d, s)); },
  async generateKey(a, ext, uses) {
    a = algOf(a, 'generateKey'); uses = usesOf(uses); ext = !!ext; const { name } = a, k = { type: 'secret', name, ext, uses };
    if (oneKey(name)) {
      checkUses(uses, name); k.bits = keyLength(a); if (k.bits > 524288) throw failed('The key is too long'); someUse(uses);
      if (a.hash) k.hash = a.hash; k.b = trim(N.random(Math.ceil(k.bits / 8)), k.bits); return newKey(k);
    }
    const [mine, theirs] = keyUses[name].map(l => uses.filter(u => l.includes(u))); if (mine.length + theirs.length < uses.length) checkUses(uses, name); someUse(mine);
    if (isRsa(name)) { while (a.e[0] === 0) a.e.shift(); if (!/^(3|1,0,1)$/.test(a.e.join()) || a.len < 512 || a.len > 8192 || a.len % 8) throw failed('Keys have 512 to 8192 bits and the exponent 3 or 65537'); assignTo(k, { hash: a.hash, bits: a.len, e: Uint8Array.from(a.e) }); }
    if (a.curve) k.curve = a.curve; const kind = kindOf(k), b = worked(await work('make', kind, '', a.len ? [a.len, a.e.length] : [])), p = worked(await work('public', kind, '', [], b));
    return { publicKey: newKey({ ...k, type: 'public', ext: true, uses: theirs, b: p }), privateKey: newKey({ ...k, type: 'private', uses: mine, b }) };
  },
  async importKey(f, d, a, ext, uses) {
    f = keyFormat(f); if (f === 'jwk' && d == null) throw badData('The key is not a JSON Web Key'); if (f === 'jwk' ? isData(d) || typeof d !== 'object' || d === null : !isData(d)) throw new TypeError(f === 'jwk' ? 'Key data must be an object for JWK import' : 'Key data must be a BufferSource for non-JWK formats');
    a = algOf(a, 'importKey'); uses = usesOf(uses); return readKey(f, f === 'jwk' ? d : copyBuf(d), a, !!ext, uses);
  },
  async exportKey(f, k) { return writeKey(keyFormat(f), k); },
  async deriveBits(a, k, n = null) { needKey(k); n = n === null ? n : algInt({ length: n }, 'length', 0xffffffff); a = algOf(a, 'deriveBits'); return bitsOf(a, keyFor(k, a, 'deriveBits'), n); },
  async deriveKey(a, k, to, ext, uses) {
    needKey(k); a = algOf(a, 'deriveBits'); const t = algOf(to, 'importKey'), n = algOf(to, 'length'); uses = usesOf(uses); k = keyFor(k, a, 'deriveKey');
    return readKey('raw', await bitsOf(a, k, keyLength(n)), t, !!ext, uses);
  },
  async wrapKey(f, k, w, a) {
    f = keyFormat(f); needKey(k); needKey(w); a = wrapAlg(a, 'encrypt'); w = keyFor(w, a, 'wrapKey'); const d = await writeKey(f, k);
    return seal('encrypt', a, w, f === 'jwk' ? N.utf8(JSON.stringify(d)) : d);
  },
  async unwrapKey(f, d, w, a, to, ext, uses) {
    f = keyFormat(f); d = copyBuf(needData(d, 2)); needKey(w); a = wrapAlg(a, 'decrypt'); to = algOf(to, 'importKey'); uses = usesOf(uses); d = await seal('decrypt', a, keyFor(w, a, 'unwrapKey'), d);
    if (f === 'jwk') { try { d = JSON.parse(new TextDecoder().decode(d)); } catch { d = null; } if (typeof d !== 'object' || d === null) throw badData('The unwrapped key is not a JSON Web Key'); }
    return readKey(f, d, to, !!ext, uses);
  },
});
return { Crypto, SubtleCrypto, CryptoKey, crypto, uuid, cryptoKeyOf: keyOf, newCryptoKey: newKey, cryptoAnswer: answered };
})();
