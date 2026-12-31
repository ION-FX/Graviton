// ---------------------------------------------------------------- passkeys
// What the page says is checked here, and put into the words of `src/page/passkey.rs`. Who has asked is not for this
// script to say: the browser puts that into what gets signed.
const pkChars = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
const pkText = b => { b = new Uint8Array(b); let o = ''; for (let i = 0; i < b.length; i += 3) { const v = b[i] << 16 | (b[i + 1] ?? 0) << 8 | (b[i + 2] ?? 0); for (let k = 0; k < Math.min(4, b.length - i + 1); k++) o += pkChars[v >> 18 - 6 * k & 63]; } return o; };
const pkBytes = t => { const o = new Uint8Array(t.length * 3 >> 2); let v = 0, n = 0, k = 0; for (let i = 0; i < t.length; i++) { const c = pkChars.indexOf(t[i]); if (c < 0) return null; v = v << 6 | c; if ((n += 6) >= 8) o[k++] = v >> (n -= 8) & 255; } return t.length % 4 === 1 ? null : o.buffer; };
const pkFrom = t => t === '-' ? new ArrayBuffer(0) : pkBytes(t);
const pkBad = (m, t) => new TypeError(`Failed to execute '${m}' on 'CredentialsContainer': ${t}`);
const pkDict = (o, m, n) => { if (o === undefined || o === null) return {}; if (typeof o !== 'object' && typeof o !== 'function') throw pkBad(m, `The provided value is not of type '${n}'.`); return o; };
const pkNeed = (o, k, m, n) => { const v = o[k]; if (v === undefined) throw pkBad(m, `Failed to read the '${k}' property from '${n}': Required member is undefined.`); return v; };
const pkData = (o, k, m, n) => { const v = pkNeed(o, k, m, n); if (!(v instanceof ArrayBuffer) && !ArrayBuffer.isView(v)) throw pkBad(m, `Failed to read the '${k}' property from '${n}': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.`); return pkText(v.slice ? v.slice(0) : new Uint8Array(v.buffer, v.byteOffset, v.byteLength)); };
// What somebody has called for in a word that nobody knows is as if they had said nothing.
const pkWord = (v, l, d) => { const i = v === undefined ? -1 : l.indexOf(String(v)); return i < 0 ? d : i; };
const pkList = (v, m, k) => { if (v === undefined) return []; if (v === null || typeof v !== 'object') throw pkBad(m, `Failed to read the '${k}' property: The provided value cannot be converted to a sequence.`); return [...v].map(c => { c = pkDict(c, m, 'PublicKeyCredentialDescriptor'); const by = c.transports, type = String(pkNeed(c, 'type', m, 'PublicKeyCredentialDescriptor')), id = pkData(c, 'id', m, 'PublicKeyCredentialDescriptor'); return { type, id, by: by === undefined ? [] : [...by].map(String) }; }).filter(c => c.type === 'public-key'); };
const pkTime = v => v === undefined ? 300000 : Math.min(600000, Math.max(15000, Math.trunc(+v) || 0));
// Whose passkeys these are to be. Only what is the page's own does.
const pkSite = v => {
  const host = location.hostname; if (N.mayKey('') === 0) throw new DOMException(G.top === G ? 'This page cannot have passkeys.' : "The 'publickey-credentials' feature is not enabled in this document.", 'NotAllowedError');
  const rp = v === undefined ? host : usv(v); if (N.mayKey(rp) !== 2) throw new DOMException(N.mayKey(host) !== 2 ? 'This is an invalid domain.' : 'The relying party ID is not a registrable domain suffix of, nor equal to the current domain.', 'SecurityError'); return rp;
};
const pkMake = o => {
  const m = 'create', D = 'PublicKeyCredentialCreationOptions'; o = pkDict(o, m, D); const rp = pkDict(pkNeed(o, 'rp', m, D), m, 'PublicKeyCredentialRpEntity'), user = pkDict(pkNeed(o, 'user', m, D), m, 'PublicKeyCredentialUserEntity');
  const w = { make: true, rpName: usv(pkNeed(rp, 'name', m, 'PublicKeyCredentialRpEntity')), user: pkData(user, 'id', m, 'PublicKeyCredentialUserEntity'), userName: usv(pkNeed(user, 'name', m, 'PublicKeyCredentialUserEntity')), userShown: usv(pkNeed(user, 'displayName', m, 'PublicKeyCredentialUserEntity')), challenge: pkData(o, 'challenge', m, D) };
  const algs = pkNeed(o, 'pubKeyCredParams', m, D); if (algs === null || typeof algs !== 'object') throw pkBad(m, `Failed to read the 'pubKeyCredParams' property from '${D}': The provided value cannot be converted to a sequence.`);
  const all = [...algs].map(a => { a = pkDict(a, m, 'PublicKeyCredentialParameters'); const alg = pkNeed(a, 'alg', m, 'PublicKeyCredentialParameters') | 0; return [String(pkNeed(a, 'type', m, 'PublicKeyCredentialParameters')), alg]; }), good = all.filter(a => a[0] === 'public-key');
  const s = pkDict(o.authenticatorSelection, m, 'AuthenticatorSelectionCriteria'), n = pkBytes(w.user).byteLength; w.list = pkList(o.excludeCredentials, m, 'excludeCredentials'); w.timeout = pkTime(o.timeout);
  w.attach = pkWord(s.authenticatorAttachment, ['', 'platform', 'cross-platform'], 0); w.resident = pkWord(s.residentKey, ['discouraged', 'preferred', 'required'], s.requireResidentKey ? 2 : 0); w.verify = pkWord(s.userVerification, ['', 'required', 'preferred', 'discouraged'], 2); w.attest = pkWord(o.attestation, ['', 'none', 'indirect', 'direct', 'enterprise'], 1);
  if (n < 1 || n > 64) throw new TypeError('User handle must be between 1 and 64 bytes.'); w.rp = pkSite(rp.id); if (all.length && !good.length) throw new DOMException("None of the credential types specified in 'pubKeyCredParams' are supported by this browser.", 'NotSupportedError');
  w.algs = all.length ? good.map(a => a[1]) : [-7, -257]; return [w, !!pkDict(o.extensions, m, 'AuthenticationExtensionsClientInputs').credProps];
};
const pkUse = o => { const m = 'get', D = 'PublicKeyCredentialRequestOptions'; o = pkDict(o, m, D); const w = { make: false, challenge: pkData(o, 'challenge', m, D), algs: [], list: pkList(o.allowCredentials, m, 'allowCredentials'), timeout: pkTime(o.timeout), verify: pkWord(o.userVerification, ['', 'required', 'preferred', 'discouraged'], 2) }; w.rp = pkSite(o.rpId); return [w, false]; };
// A bit of the way in which keys write things down (CBOR): numbers, bytes, texts, lists and maps.
const pkRead = (b, at = 0) => {
  const a = b[at++], k = a >> 5; let n = a & 31; if (n > 23) { if (n > 26) throw new RangeError(); let c = 1 << n - 24; for (n = 0; c--;) n = n * 256 + b[at++]; }
  if (k === 0) return [n, at]; if (k === 1) return [-1 - n, at]; if (k === 2 || k === 3) { const v = b.slice(at, at + n); if (v.length !== n) throw new RangeError(); return [k === 2 ? v : new TextDecoder().decode(v), at + n]; }
  if (k === 4) { const l = []; for (let v; n--; l.push(v)) [v, at] = pkRead(b, at); return [l, at]; } if (k === 5) { const l = new Map(); for (let v, w; n--; l.set(v, w)) { [v, at] = pkRead(b, at); [w, at] = pkRead(b, at); } return [l, at]; } if (k === 7) return [n === 21, at]; throw new RangeError();
};
const pkDer = (tag, ...l) => { const b = l.flatMap(x => [...x]), n = b.length; return [tag, ...n < 128 ? [n] : n < 256 ? [129, n] : [130, n >> 8, n & 255], ...b]; };
// The public key as others read it (SPKI), or null if nobody here knows that kind.
const pkSpki = k => {
  const alg = k.get(3), num = v => { let i = 0; while (i < v.length - 1 && !v[i]) i++; v = v.slice(i); return pkDer(2, v[0] & 128 ? [0, ...v] : v); }; let o = null;
  if (alg === -7 && k.get(-1) === 1) o = pkDer(48, [48, 19, 6, 7, 42, 134, 72, 206, 61, 2, 1, 6, 8, 42, 134, 72, 206, 61, 3, 1, 7], pkDer(3, [0, 4], k.get(-2), k.get(-3))); else if (alg === -8 && k.get(-1) === 6) o = pkDer(48, [48, 5, 6, 3, 43, 101, 112], pkDer(3, [0], k.get(-2)));
  else if (alg === -257) o = pkDer(48, [48, 13, 6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 1, 5, 0], pkDer(3, [0], pkDer(48, num(k.get(-1)), num(k.get(-2))))); return o && new Uint8Array(o).buffer;
};
const pkWays = [['ble', 4], ['hybrid', 32], ['internal', 16], ['nfc', 2], ['smart-card', 64], ['usb', 1]];
class AuthenticatorResponse { constructor() { throw new TypeError('Illegal constructor'); } get clientDataJSON() { return this._pr.client; } }
class AuthenticatorAttestationResponse extends AuthenticatorResponse { get attestationObject() { return this._pr.object; } getAuthenticatorData() { return this._pr.auth.slice(0); } getPublicKey() { return this._pr.key && this._pr.key.slice(0); } getPublicKeyAlgorithm() { return this._pr.alg; } getTransports() { return this._pr.ways.slice(); } }
class AuthenticatorAssertionResponse extends AuthenticatorResponse { get authenticatorData() { return this._pr.auth; } get signature() { return this._pr.sign; } get userHandle() { return this._pr.user; } }
class Credential { constructor() { throw new TypeError('Illegal constructor'); } get id() { return this._pk.id; } get type() { return 'public-key'; } static async isConditionalMediationAvailable() { return false; } }
let pkAble; const pkKnow = () => pkAble ||= new Promise(ok => { const id = noteAsk(got => { noteAsks.delete(id); const [, own, how] = got.split(' '); ok([own === '1', +how || 0]); }); N.askKeys(id); });
const pkOwn = c => { if (!(c instanceof PublicKeyCredential) || !c._pk) throw new TypeError('Illegal invocation'); return c._pk; };
const pkJson = (v, k, may) => { if (v === undefined) { if (may) return undefined; throw new TypeError(`Failed to read the '${k}' property: Required member is undefined.`); } const b = pkBytes(String(v)); if (!b) throw new DOMException(`'${k}' contains invalid base64url data`, 'EncodingError'); return b; };
const pkJsonList = l => l === undefined ? undefined : [...l].map(c => ({ ...c, id: pkJson(c.id, 'id') }));
class PublicKeyCredential extends Credential {
  get rawId() { return pkOwn(this).raw; } get response() { return pkOwn(this).response; } get authenticatorAttachment() { return pkOwn(this).attach; } getClientExtensionResults() { const p = pkOwn(this).props; return p ? { credProps: { ...p } } : {}; }
  toJSON() {
    const s = pkOwn(this), r = s.response, response = r instanceof AuthenticatorAttestationResponse ? { attestationObject: pkText(r.attestationObject), authenticatorData: pkText(r._pr.auth), clientDataJSON: pkText(r.clientDataJSON), ...r._pr.key ? { publicKey: pkText(r._pr.key) } : null, publicKeyAlgorithm: r._pr.alg, transports: r._pr.ways.slice() } : { authenticatorData: pkText(r.authenticatorData), clientDataJSON: pkText(r.clientDataJSON), signature: pkText(r.signature), ...r.userHandle ? { userHandle: pkText(r.userHandle) } : null };
    return { ...s.attach ? { authenticatorAttachment: s.attach } : null, clientExtensionResults: this.getClientExtensionResults(), id: s.id, rawId: s.id, response, type: 'public-key' };
  }
  static async isUserVerifyingPlatformAuthenticatorAvailable() { return (await pkKnow())[0]; } static async isConditionalMediationAvailable() { return false; }
  static async getClientCapabilities() { const [own, how] = await pkKnow(); return { conditionalCreate: false, conditionalGet: false, 'extension:credProps': true, hybridTransport: how >= 6, passkeyPlatformAuthenticator: own, relatedOrigins: false, signalAllAcceptedCredentials: false, signalCurrentUserDetails: false, signalUnknownCredential: false, userVerifyingPlatformAuthenticator: own }; }
  static parseCreationOptionsFromJSON(o) { need('PublicKeyCredential', 'parseCreationOptionsFromJSON', arguments, 1); return { ...o, challenge: pkJson(o.challenge, 'challenge'), user: { ...o.user, id: pkJson(o.user?.id, 'user.id') }, ...o.excludeCredentials === undefined ? null : { excludeCredentials: pkJsonList(o.excludeCredentials) } }; }
  static parseRequestOptionsFromJSON(o) { need('PublicKeyCredential', 'parseRequestOptionsFromJSON', arguments, 1); return { ...o, challenge: pkJson(o.challenge, 'challenge'), ...o.allowCredentials === undefined ? null : { allowCredentials: pkJsonList(o.allowCredentials) } }; }
  // Nobody here could pass these on, which is nothing that a site needs to know: they are only told to be tidy.
  static async signalUnknownCredential(o) { need('PublicKeyCredential', 'signalUnknownCredential', arguments, 1); pkSite(o.rpId); if (!pkBytes(String(o.credentialId))) throw new TypeError('Invalid base64url string for credentialId.'); }
  static async signalAllAcceptedCredentials(o) { need('PublicKeyCredential', 'signalAllAcceptedCredentials', arguments, 1); pkSite(o.rpId); for (const k of [o.userId, ...o.allAcceptedCredentialIds]) if (!pkBytes(String(k))) throw new TypeError('Invalid base64url string.'); }
  static async signalCurrentUserDetails(o) { need('PublicKeyCredential', 'signalCurrentUserDetails', arguments, 1); pkSite(o.rpId); if (!pkBytes(String(o.userId))) throw new TypeError('Invalid base64url string for userId.'); }
}
const pkCred = (id, response, by, props) => { const c = Object.create(PublicKeyCredential.prototype); hide(c, '_pk', { id: pkText(id), raw: id, response, attach: by === 16 ? 'platform' : by ? 'cross-platform' : null, props }); return c; };
const pkDone = (got, props) => {
  const [what, ...l] = got.split(' '), make = (P, o) => { const r = Object.create(P.prototype); hide(r, '_pr', o); return r; };
  if (what === 'made') {
    const object = pkFrom(l[1]), auth = pkRead(new Uint8Array(object))[0].get('authData'), n = auth[53] << 8 | auth[54], id = auth.slice(55, 55 + n), key = pkRead(auth, 55 + n)[0], by = +l[2];
    return pkCred(id.buffer, make(AuthenticatorAttestationResponse, { client: pkFrom(l[0]), object, auth: auth.slice().buffer, key: pkSpki(key), alg: key.get(3), ways: pkWays.filter(w => by & w[1]).map(w => w[0]) }), by, props ? l[3] === '0' ? {} : { rk: l[3] === '2' } : null);
  }
  return pkCred(pkFrom(l[1]), make(AuthenticatorAssertionResponse, { client: pkFrom(l[0]), auth: pkFrom(l[2]), sign: pkFrom(l[3]), user: l[4] === '-' ? null : pkFrom(l[4]) }), +l[5], null);
};
const pkAsk = ([w, props], sig) => new Promise((ok, no) => {
  const id = noteAsk(got => { noteAsks.delete(id); if (sig) sig.removeEventListener('abort', stop); if (!got.startsWith('error')) { try { ok(pkDone(got, props)); } catch { no(new DOMException('The authenticator has said something that nobody understands.', 'UnknownError')); } } else no(got === 'error InvalidStateError' ? new DOMException('The user attempted to register an authenticator that contains one of the credentials already registered with the relying party.', 'InvalidStateError') : new DOMException('The operation either timed out or was not allowed. See: https://www.w3.org/TR/webauthn-2/#sctn-privacy-considerations-client.', 'NotAllowedError')); });
  const no1 = N.passkey(id, JSON.stringify(w)), stop = () => { noteAsks.delete(id); N.endNotice(no1); no(sig.reason); }; if (sig) sig.addEventListener('abort', stop, { once: true });
});
const pkCall = async (m, D, o, f) => { o = pkDict(o, m, D); const sig = o.signal; if (sig !== undefined && !(sig instanceof AbortSignal)) throw pkBad(m, `Failed to read the 'signal' property from '${D}': Failed to convert value to 'AbortSignal'.`); if (sig?.aborted) throw sig.reason; return o.publicKey === undefined ? f(o) : pkAsk((m === 'create' ? pkMake : pkUse)(o.publicKey), sig); };
class CredentialsContainer {
  constructor() { throw new TypeError('Illegal constructor'); }
  // Passwords are the browser's own matter, which fills them in, and no page gets a list of them.
  async get(o = undefined) { return pkCall('get', 'CredentialRequestOptions', o, o => { if (o.password) return null; throw new DOMException("Only 'password' and 'publicKey' credential types are currently supported.", 'NotSupportedError'); }); }
  async create(o = undefined) { return pkCall('create', 'CredentialCreationOptions', o, () => { throw new DOMException("Only exactly one of 'password', 'federated', and 'publicKey' credential types are currently supported.", 'NotSupportedError'); }); }
  async store(c) { need('CredentialsContainer', 'store', arguments, 1); if (!(c instanceof Credential)) throw pkBad('store', "parameter 1 is not of type 'Credential'."); throw new DOMException("Store operation not permitted for PublicKey credentials.", 'NotSupportedError'); }
  async preventSilentAccess() {}
}
