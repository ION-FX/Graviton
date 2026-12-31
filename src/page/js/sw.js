// ---------------------------------------------------------------- service workers
// The browser looks after them, outside of the page (`src/serve/mod.rs`). What scripts have here are pictures of what is
// there: registrations and workers by their numbers, which change as news of them comes. In a service worker itself,
// what there is to do comes the same way.
const srvAsks = new Map(), srvRegs = new Map(), srvVers = new Map(); let srvNo = 0;
const srvAsk = (what, o) => new Promise((ok, no) => { srvAsks.set(++srvNo, [ok, no]); N.srvAsk(JSON.stringify({ ...o, do: what, ask: srvNo })); });
// Nobody hears what a frame asks that has been taken out of its page.
const srvAlone = () => N.inWorker === null && !N.winAlive(N.win);
const srvError = (name, text) => name === 'TypeError' ? new TypeError(text) : new DOMException(text, name);
const srvMade = (C, k, v) => { const o = C.prototype instanceof EventTarget ? Object.setPrototypeOf(new EventTarget(), C.prototype) : Object.create(C.prototype); hide(o, k, v); return o; };
const srvOther = (C, m, k, v, type) => { throw new TypeError(`Failed to ${m ? `execute '${m}' on` : 'construct'} '${C}': ${k === '' ? '' : `Failed to read the '${k}' property from '${type[0]}': `}The provided value '${v}' is not a valid enum value of type ${type[1]}.`); };
const srvOne = (o, k, l, C, m, type) => { const v = o[k]; if (v === undefined) return l[0]; const s = String(v); return l.includes(s) ? s : srvOther(C, m, k, s, type); };
const srvBag = (o, C, m, n, type) => { if (o === undefined || o === null) return {}; if (typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`Failed to execute '${m}' on '${C}': The provided value is not of type '${type}'.`); return o; };

class ServiceWorker extends EventTarget {
  constructor() { throw new TypeError('Illegal constructor'); }
  get scriptURL() { return this._sw.url; } get state() { return this._sw.state; }
  postMessage(d, o = undefined) { need('ServiceWorker', 'postMessage', arguments, 1); if (srvAlone()) throw new DOMException("Failed to execute 'postMessage' on 'ServiceWorker': The frame of this object is gone.", 'InvalidStateError'); srvPost({ do: 'post', to: this._sw.no }, d, o); }
}
addHandlers(ServiceWorker.prototype, ['statechange', 'error']);
const srvPost = (j, d, o) => { const [p, done] = packed(d, o); N.srvPost(JSON.stringify(j), p); done(); };
// The worker with this number. Only news of it changes its state, as other news can be older.
const srvWorker = v => {
  if (!v) return null; let w = srvVers.get(v.no); if (!w) { w = srvMade(ServiceWorker, '_sw', { no: v.no, url: v.url, state: v.state }); if (v.state !== 'redundant') srvVers.set(v.no, w); } return w;
};
const srvReg = j => {
  if (!j) return undefined; let r = srvRegs.get(j.reg); if (!r) { r = srvMade(ServiceWorkerRegistration, '_sr', { no: j.reg, scope: j.scope, early: null }); srvRegs.set(j.reg, r); }
  const s = r._sr; s.via = j.via; for (const k of ['installing', 'waiting', 'active']) s[k] = srvWorker(j[k]); return r;
};
class NavigationPreloadManager {
  constructor() { throw new TypeError('Illegal constructor'); }
  async enable() { await srvAsk('preload', { reg: this._sr.no, on: true }); } async disable() { await srvAsk('preload', { reg: this._sr.no, on: false }); }
  async setHeaderValue(v) {
    need('NavigationPreloadManager', 'setHeaderValue', arguments, 1); v = String(v);
    if (/[\0\r\n\u0100-\uffff]/.test(v)) throw new TypeError("Failed to execute 'setHeaderValue' on 'NavigationPreloadManager': The string provided to setHeaderValue ('...') is not a valid HTTP header field value."); await srvAsk('preload', { reg: this._sr.no, header: v });
  }
  getState() { return srvAsk('preload', { reg: this._sr.no, see: true }); }
}
const srvStill = m => { if (srvAlone()) throw new DOMException(`Failed to execute '${m}' on 'ServiceWorkerRegistration': The frame of this object is gone.`, 'InvalidStateError'); };
class ServiceWorkerRegistration extends EventTarget {
  constructor() { throw new TypeError('Illegal constructor'); }
  get installing() { return this._sr.installing; } get waiting() { return this._sr.waiting; } get active() { return this._sr.active; } get scope() { return this._sr.scope; } get updateViaCache() { return this._sr.via; }
  get navigationPreload() { return this._sr.early ||= srvMade(NavigationPreloadManager, '_sr', this._sr); }
  async showNotification(title, o = undefined) {
    need('ServiceWorkerRegistration', 'showNotification', arguments, 1); srvStill('showNotification'); const { data, ...s } = noteOf(title, o, true), no = t => { throw new TypeError("Failed to execute 'showNotification' on 'ServiceWorkerRegistration': " + t); };
    if (!this.active) no('The registration has no active service worker.'); if (noteMay() !== 'granted') no('The user has not allowed this origin to show notifications.');
    const [d, done] = packed(data), g = await noteIcon(s.icon); await new Promise((ok, no) => { srvAsks.set(++srvNo, [ok, no]); N.srvNote(JSON.stringify({ reg: this._sr.no, ask: srvNo, what: s }), g ? g._i : 0, d); done(); });
  }
  async getNotifications(o = undefined) {
    o = srvBag(o, 'ServiceWorkerRegistration', 'getNotifications', 1, 'GetNotificationOptions'); srvStill('getNotifications'); const tag = o.tag === undefined ? '' : String(o.tag);
    return Promise.all((await srvAsk('notes', { reg: this._sr.no, tag })).map(async j => srvNotice(j, await srvAsk('noteData', { reg: j.reg, no: j.no }))));
  }
  async update() { srvStill('update'); const j = await srvAsk('update', { reg: this._sr.no }); return j ? srvReg(j) : this; } async unregister() { srvStill('unregister'); return srvAsk('unregister', { reg: this._sr.no }); }
}
addHandlers(ServiceWorkerRegistration.prototype, ['updatefound']);
// A notice that is there without a page, as the browser tells of it.
const srvNotice = (j, data) => {
  const { what } = j; let d = null; try { if (data) d = received(data).data; } catch { } for (const k of ['actions', 'vibrate']) Object.freeze(what[k]); what.actions.forEach(Object.freeze);
  return srvMade(Notification, '_nt', { ...what, data: d, no: 0, over: false, at: [j.reg, j.no] });
};

// ---- for documents
// Messages wait until the document has been read, or until somebody wants them.
let srvBox = null, srvMail = [], srvReady = null, srvSeat = ['', null];
class ServiceWorkerContainer extends EventTarget {
  constructor() { throw new TypeError('Illegal constructor'); }
  get controller() {
    const t = N.srvSeat(); if (t !== srvSeat[0]) { const j = t ? JSON.parse(t) : null; srvSeat = [t, j && srvWorker(j.reg.active)]; } return srvSeat[1];
  }
  get ready() { return srvReady ||= N.srvMay() ? srvAsk('ready').then(srvReg) : new Promise(noop); }
  async register(u, o = undefined) {
    need('ServiceWorkerContainer', 'register', arguments, 1); u = ttText(2, u, 'ServiceWorkerContainer register'); o = srvBag(o, 'ServiceWorkerContainer', 'register', 2, 'RegistrationOptions');
    const name = 'RegistrationOptions', type = srvOne(o, 'type', ['classic', 'module'], 'ServiceWorkerContainer', 'register', [name, 'WorkerType']), via = srvOne(o, 'updateViaCache', ['imports', 'all', 'none'], 'ServiceWorkerContainer', 'register', [name, 'ServiceWorkerUpdateViaCache']);
    const at = (v, base, what) => { try { return new URL(v, base).href; } catch { throw new TypeError(`Failed to register a ServiceWorker: The provided ${what} is invalid.`); } }, url = at(u, document.baseURI, 'script URL'), scope = o.scope === undefined ? at('./', url, 'scope') : at(String(o.scope), document.baseURI, 'scope');
    if (!N.srvMay()) throw new DOMException(`Failed to register a ServiceWorker: ${N.origin() === 'null' ? 'The origin of this document is opaque.' : 'The document is in a page of another site.'}`, 'SecurityError');
    if (/^https?:/.test(url) && !N.srvMayRun(url)) throw new DOMException(`Failed to register a ServiceWorker: The provided scriptURL ('${url}') violates the Content Security Policy.`, 'SecurityError');
    try { return srvReg(await srvAsk('register', { url, scope, type, via })); } catch (e) { throw srvError(e.name, `Failed to register a ServiceWorker for scope ('${scope}') with script ('${url}'): ${e.message}`); }
  }
  async getRegistration(u = '') {
    let url; try { url = new URL(String(u), document.baseURI).href; } catch { throw new TypeError("Failed to execute 'getRegistration' on 'ServiceWorkerContainer': The provided URL is invalid."); }
    if (new URL(url).origin !== N.origin()) throw new DOMException(`Failed to get a ServiceWorkerRegistration: The origin of the provided documentURL ('${new URL(url).origin}') does not match the current origin ('${N.origin()}').`, 'SecurityError'); return N.srvMay() ? srvReg(await srvAsk('get', { url })) : undefined;
  }
  async getRegistrations() { return N.srvMay() ? Object.freeze((await srvAsk('all')).map(srvReg)) : Object.freeze([]); }
  startMessages() { srvOpen(); }
}
addHandlers(ServiceWorkerContainer.prototype, ['controllerchange', 'message', 'messageerror']);
{ const { get, set } = Object.getOwnPropertyDescriptor(ServiceWorkerContainer.prototype, 'onmessage'); Object.defineProperty(ServiceWorkerContainer.prototype, 'onmessage', { get, set(f) { set.call(this, f); srvOpen(); }, enumerable: true, configurable: true }); }
const srvOpen = () => { const l = srvMail; srvMail = null; if (l) for (const m of l) soon(() => deliver(srvBox, m)); };
if (!bare && N.secure()) { srvBox = srvMade(ServiceWorkerContainer, '_sb', null); def(Navigator.prototype, { get serviceWorker() {
  if (N.origin() === 'null') throw new DOMException("Failed to read the 'serviceWorker' property from 'Navigator': Service worker is disabled because the context is sandboxed and lacks the 'allow-same-origin' flag.", 'SecurityError'); return srvBox;
} }); }

// ---- for the workers themselves
// How long an event has something to do: `n` promises are left, `open` as long as it is being told, and `own` are things
// that the page does not know of. Then `done` hears of it.
const srvLast = (e, done) => { hide(e, '_xt', { n: 0, own: 1, open: true, bad: false, done }); return e; };
const srvLess = (x, k) => { if (--x[k] === 0 && !x.own && !x.n) x.done(x.bad); };
const srvWait = (e, m, p) => {
  const x = e._xt; if (!x || !x.open && x.n === 0) throw new DOMException(`Failed to execute '${m}' on '${e[Symbol.toStringTag]}': ${x ? 'The event handler is already finished and no extend lifetime promises are outstanding.' : 'Can not call waitUntil on a script constructed ExtendableEvent.'}`, 'InvalidStateError');
  x.n++; const end = () => queueMicrotask(() => srvLess(x, 'n')); Promise.resolve(p).then(end, () => { x.bad = true; end(); });
};
class ExtendableEvent extends Event { waitUntil(p) { need('ExtendableEvent', 'waitUntil', arguments, 1); srvWait(this, 'waitUntil', p); } }
class InstallEvent extends ExtendableEvent { }
class ExtendableMessageEvent extends ExtendableEvent {
  constructor(t, o) { super(t, o); o = o || {}; const { data = null, origin = '', lastEventId = '', source = null, ports = [] } = o, bad = (k, t) => { throw new TypeError(`Failed to construct 'ExtendableMessageEvent': Failed to read the '${k}' property from 'ExtendableMessageEventInit': ${t}`); };
    if (source !== null && !(source instanceof Client || source instanceof ServiceWorker || source instanceof MessagePort)) bad('source', "The provided value is not of type '(Client or MessagePort or ServiceWorker)'.");
    if (ports === null || typeof ports !== 'object' || typeof ports[Symbol.iterator] !== 'function') bad('ports', 'The object must have a callable @@iterator property.'); for (const p of ports) if (!(p instanceof MessagePort)) bad('ports', "Failed to convert value to 'MessagePort'.");
    hide(this, '_xm', { data, origin: usv(origin), lastEventId: String(lastEventId), source, ports: Object.freeze([...ports]) }); }
  get data() { return this._xm.data; } get origin() { return this._xm.origin; } get lastEventId() { return this._xm.lastEventId; } get source() { return this._xm.source; } get ports() { return this._xm.ports; }
}
class FetchEvent extends ExtendableEvent {
  constructor(t, o) {
    need2('FetchEvent', arguments, 2); super(t, o); if (!(o && o.request instanceof Request)) throw new TypeError("Failed to construct 'FetchEvent': Failed to read the 'request' property from 'FetchEventInit': Required member is undefined.");
    const { request, clientId = '', resultingClientId = '', replacesClientId = '', preloadResponse, handled } = o;
    hide(this, '_xf', { request, clientId: String(clientId), resultingClientId: String(resultingClientId), replacesClientId: String(replacesClientId), preloadResponse: Promise.resolve(preloadResponse), handled: handled === undefined ? new Promise(noop) : Promise.resolve(handled), ev: 0, res: null });
  }
  get request() { return this._xf.request; } get clientId() { return this._xf.clientId; } get resultingClientId() { return this._xf.resultingClientId; } get replacesClientId() { return this._xf.replacesClientId; } get preloadResponse() { return this._xf.preloadResponse; } get handled() { return this._xf.handled; }
  respondWith(r) {
    need('FetchEvent', 'respondWith', arguments, 1); const x = this._xt, f = this._xf, no = t => { throw new DOMException(`Failed to execute 'respondWith' on 'FetchEvent': ${t}`, 'InvalidStateError'); };
    if (!x || !x.open) no('The event handler is already finished.'); if (f.res) no('respondWith() was already called.');
    this.stopImmediatePropagation(); f.res = Promise.resolve(r); srvWait(this, 'respondWith', f.res);
  }
}
const need2 = (C, a, n) => { if (a.length < n) throw new TypeError(`Failed to construct '${C}': ${n} arguments required, but only ${a.length} present.`); };
class Client {
  constructor() { throw new TypeError('Illegal constructor'); }
  get url() { return this._cl.url; } get frameType() { return this._cl.frame; } get id() { return this._cl.id; } get type() { return this._cl.type; }
  postMessage(d, o = undefined) { need('Client', 'postMessage', arguments, 1); srvPost({ do: 'tell', to: this._cl.id }, d, o); }
}
const srvTo = (u, m, C) => { let url; try { url = new URL(usv(u), location.href).href; } catch { } if (!url || !/^https?:/.test(url)) throw new TypeError(`Failed to execute '${m}' on '${C}': '${u}' is not a URL that can be opened.`); return url; };
class WindowClient extends Client {
  get visibilityState() { return this._cl.visible ? 'visible' : 'hidden'; } get focused() { return this._cl.focused; }
  async focus() { return srvClient(await srvAsk('focus', { id: this._cl.id })); }
  async navigate(u) { need('WindowClient', 'navigate', arguments, 1); return srvClient(await srvAsk('go', { id: this._cl.id, url: srvTo(u, 'navigate', 'WindowClient') })); }
}
const srvClient = j => j ? srvMade(j.type === 'window' ? WindowClient : Client, '_cl', j) : null;
class Clients {
  constructor() { throw new TypeError('Illegal constructor'); }
  async get(id) { need('Clients', 'get', arguments, 1); return srvClient(await srvAsk('client', { id: String(id) })) ?? undefined; }
  async matchAll(o = undefined) { o = srvBag(o, 'Clients', 'matchAll', 1, 'ClientQueryOptions'); const type = srvOne(o, 'type', ['window', 'worker', 'sharedworker', 'all'], 'Clients', 'matchAll', ['ClientQueryOptions', 'ClientType']); return Object.freeze((await srvAsk('clients', { all: !!o.includeUncontrolled, type })).map(srvClient)); }
  async claim() { await srvAsk('claim'); }
  async openWindow(u) { need('Clients', 'openWindow', arguments, 1); return srvClient(await srvAsk('open', { url: srvTo(u, 'openWindow', 'Clients') })); }
}
class NotificationEvent extends ExtendableEvent {
  constructor(t, o) {
    need2('NotificationEvent', arguments, 2); super(t, o); if (!(o && o.notification instanceof Notification)) throw new TypeError("Failed to construct 'NotificationEvent': The 'notification' of the options is not a Notification.");
    hide(this, '_xo', { notification: o.notification, action: o.action === undefined ? '' : String(o.action), reply: o.reply === undefined || o.reply === null ? null : String(o.reply) });
  }
  get notification() { return this._xo.notification; } get action() { return this._xo.action; } get reply() { return this._xo.reply; }
}
class ServiceWorkerGlobalScope { constructor() { throw new TypeError('Illegal constructor'); } }
const srvTypes = { ServiceWorker, ServiceWorkerRegistration, NavigationPreloadManager, ExtendableEvent, ExtendableMessageEvent, InstallEvent, FetchEvent, NotificationEvent, Client, WindowClient, Clients };
// What a service worker has as its window.
const srvScope = (Base, ours) => {
  const me = JSON.parse(N.srvAbout()), clients = Object.create(Clients.prototype), registration = srvReg(me.reg), serviceWorker = srvWorker(me.me); Object.setPrototypeOf(ServiceWorkerGlobalScope, Base); Object.setPrototypeOf(ServiceWorkerGlobalScope.prototype, Base.prototype);
  Object.setPrototypeOf(G, ServiceWorkerGlobalScope.prototype); hide(ServiceWorkerGlobalScope.prototype, Symbol.toStringTag, 'ServiceWorkerGlobalScope'); F.shaped(ServiceWorkerGlobalScope);
  // Nothing that waits for something else, and nothing of a page.
  for (const k of ['DedicatedWorkerGlobalScope', 'FileReaderSync', 'FileSystemSyncAccessHandle', 'XMLHttpRequest', 'XMLHttpRequestUpload', 'XMLHttpRequestEventTarget', 'Worker', 'requestAnimationFrame', 'cancelAnimationFrame']) delete G[k]; delete URL.createObjectURL; delete URL.revokeObjectURL;
  def(G, { ServiceWorkerGlobalScope }); ours(G, { async skipWaiting() { await srvAsk('skip'); } });
  for (const [k, v] of Object.entries({ clients, registration, serviceWorker })) Object.defineProperty(G, k, { ...Object.getOwnPropertyDescriptor({ get [k]() { return v; } }, k), enumerable: true });
  addHandlers(G, ['activate', 'fetch', 'install', 'message', 'messageerror', 'notificationclick', 'notificationclose']);
};
// Its script has run through. Whether there is anybody for requests is only looked at now.
const srvUp = () => { if (!N.srvRun()) return; const l = G[L] && G[L].fetch; N.srvAsk(JSON.stringify({ do: 'up', ok: true, fetch: !!(l && l.length) })); };

const srvJobs = new Map(), srvSorts = ['', 'default', 'basic', 'cors', 'opaque', 'opaqueredirect'];
// A request as the browser tells of it.
const srvRequest = (j, data) => {
  const q = new Request('about:blank'), r = q._r; r.url = j.url; r.method = j.method; r.headers = headsOf(j.headers.flat().map((v, i) => i % 2 ? v : v.toLowerCase())); r.destination = j.dest; r.keepalive = j.keep;
  for (const k of ['mode', 'credentials', 'cache', 'redirect', 'referrer', 'integrity']) r[k] = j[k]; if (data) q._bd = new Uint8Array(data); return q;
};
// Sends what a script has answered with. The event lasts until all of it is there.
const srvGive = async (ev, q, r) => {
  const bad = t => { N.srvFail(ev, t); throw new TypeError(t); };
  if (!(r instanceof Response)) bad('an object that was not a Response was passed to respondWith()'); if (r.type === 'error') bad('the promise was resolved with an error response object'); if (shut(r)) bad("a Response whose \"bodyUsed\" is \"true\" cannot be used to respond to a request");
  const sort = srvSorts.indexOf(r._type), lead = r._lead; if (r._sec) { hide(r, '_used', true); return N.srvSecret(ev, r._sec.no, sort); }
  const b = r._bd; hide(r, '_used', b != null); N.srvHead(ev, lead ? lead.status : r._status, lead ? lead.text : r._statusText, lead ? lead.headers.flat() : [...r._headers].flat(), r._url || q.url, sort, r._redirected);
  if (!(b instanceof ReadableStream)) return N.srvPart(ev, b == null ? new ArrayBuffer(0) : copyBuf(b instanceof Blob ? await blobAll(b) : b), true);
  try {
    const rd = b.getReader(); for (; ;) { const { value, done } = await rd.read(); if (done) break; if (!(value instanceof Uint8Array)) throw new TypeError('The stream of a body consists of Uint8Arrays'); N.srvPart(ev, copyBuf(value), false); }
    N.srvPart(ev, new ArrayBuffer(0), true);
  } catch (e) { N.srvFail(ev, String(e && e.message)); }
};
const srvDone = (ev, x) => bad => { srvJobs.delete(ev); N.srvAsk(JSON.stringify({ do: 'done', ev, ok: !bad })); };
// Something to do. `after` is called once all that listens has been told, with what that has started at once.
const srvDo = (j, data) => {
  let e, after = noop; const { ev } = j;
  if (j.type === 'fetch') {
    const early = j.preload ? pledge() : null, given = pledge(), q = srvRequest(j.req, data);
    e = srvLast(new FetchEvent('fetch', { request: q, clientId: j.client, resultingClientId: j.result, replacesClientId: j.replaces, preloadResponse: early ? early.p : undefined, handled: given.p, cancelable: true }), srvDone(ev));
    const x = e._xt, f = e._xf; if (early) f.preloadResponse = early.p; f.handled = given.p; srvJobs.set(ev, { early, q });
    after = () => {
      if (!f.res) { if (e.defaultPrevented) { N.srvFail(ev, 'the event was cancelled'); given.no(new TypeError('Failed to fetch')); } else { N.srvPass(ev); given.ok(); } return; }
      x.own++; f.res.then(r => srvGive(ev, q, r), e => { N.srvFail(ev, 'the promise was rejected'); throw e; }).then(() => given.ok(), e => { N.log('error', 'The FetchEvent for "' + q.url + '" resulted in a network error response: ' + (e && e.message || e)); given.no(new TypeError('Failed to fetch')); }).then(() => srvLess(x, 'own'));
    };
  } else if (j.type === 'message') {
    const o = { origin: N.origin(), source: j.from ? srvClient(j.from) : j.no ? srvWorker([j.reg.active, j.reg.waiting, j.reg.installing].find(v => v && v.no === j.no)) : null }; let m = null; try { m = received(data); } catch { }
    e = srvLast(new ExtendableMessageEvent(m ? 'message' : 'messageerror', { ...m, ...o }), srvDone(ev)); if (m) e._xm.data = m.data;
  } else if (j.note) e = srvLast(new NotificationEvent(j.type, { notification: srvNotice(j.note, data) }), srvDone(ev));
  else e = srvLast(new (j.type === 'install' ? InstallEvent : ExtendableEvent)(j.type), srvDone(ev));
  if (!srvJobs.has(ev)) srvJobs.set(ev, {}); srvJobs.get(ev).end = () => { after(); e._xt.open = false; srvLess(e._xt, 'own'); }; deliver(G, e);
};
// What scripts have done right after an event still counts as a part of it.
const srvEnd = ev => { const s = srvJobs.get(ev); if (s && s.end) { const f = s.end; s.end = null; f(); } };

// News from the browser. A document gets them one by one, and only an answer at once if nothing older is left: whoever
// waits for one, maybe in another window, still finds everything as it was then.
const srvQueue = [];
const srvNews = (text, data) => {
  const j = JSON.parse(text); if (bare || j.is === 'did' && !srvQueue.length) return srvTold(j, data);
  srvQueue.push([j, data]); soon(() => srvTold(...srvQueue.shift()));
};
const srvTold = (j, data) => {
  switch (j.is) {
    case 'did': { const a = srvAsks.get(j.ask); srvAsks.delete(j.ask); if (a) if (j.name === undefined) a[0](j.raw ? data : j.ok); else a[1](srvError(j.name, j.text)); return; }
    case 'reg': if (srvRegs.has(j.reg.reg)) srvReg(j.reg); return;
    case 'state': { const w = srvVers.get(j.no); if (j.state === 'redundant') srvVers.delete(j.no); if (w && w._sw.state !== j.state) { w._sw.state = j.state; deliver(w, new Event('statechange')); } return; }
    case 'found': { const r = srvRegs.get(j.reg); if (r) deliver(r, new Event('updatefound')); return; }
    case 'front': N.srvFront(); G.focus(); return;
    case 'go': location.href = j.url; return;
    case 'held': if (srvBox) deliver(srvBox, new Event('controllerchange')); return;
    case 'msg': {
      if (!srvBox) return; const l = [j.reg.active, j.reg.waiting, j.reg.installing].find(v => v && v.no === j.no), o = { origin: N.origin(), source: srvWorker(l) }, m = data === null ? new MessageEvent('messageerror', o) : arrival(data, o);
      if (srvMail && document.readyState === 'loading') { if (srvMail.push(m) === 1) document.addEventListener('DOMContentLoaded', srvOpen, { once: true }); } else { if (srvMail) srvOpen(); deliver(srvBox, m); } return;
    }
    case 'event': srvDo(j, data); return j.ev;
    case 'preload': {
      const s = srvJobs.get(j.ev); if (!s || !s.early) return; if (j.err !== undefined) { s.early.no(new DOMException('The service worker navigation preload request failed: ' + j.err, 'NetworkError')); return; }
      const lead = [301, 302, 303, 307, 308].includes(j.status), r = made(lead ? 0 : j.status, lead ? '' : j.text, headsOf(lead ? [] : j.headers.filter(h => !/^set-cookie/i.test(h[0])).flat().map((v, i) => i % 2 ? v : v.toLowerCase())));
      r._type = lead ? 'opaqueredirect' : 'basic'; r._url = j.url; if (lead) hide(r, '_lead', j); else if (![204, 304].includes(j.status)) r._bd = new Uint8Array(data || 0); s.early.ok(r); return;
    }
    case 'abort': { const s = srvJobs.get(j.ev); if (s && s.q) abortSig(s.q.signal); }
  }
};
