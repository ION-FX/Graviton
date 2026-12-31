// ---------------------------------------------------------------- notices, and what a page is allowed
// Who may show notices is known outside of the page (`src/shell/notice.rs`), and asked for whenever a script wants to know.
// What comes back about one is a word, by its number.
const noteAsks = new Map(), noteStates = ['default', 'granted', 'denied']; let noteId = BASE;
const noteAsk = f => { noteAsks.set(noteId = after(noteId), f); return noteId; };
const noteMay = () => noteStates[N.mayNotice()];
const noteUrl = v => { try { return new URL(usv(v), bare ? location.href : document.baseURI).href; } catch { return ''; } };
const noteOne = (v, l, k, type) => { v = String(v); if (!l.includes(v)) throw new TypeError(`Failed to construct 'Notification': Failed to read the '${k}' property from 'NotificationOptions': The provided value '${v}' is not a valid enum value of type ${type}.`); return v; };
// The pattern of a buzzing device, as every other one of its times is a pause.
const noteBuzz = v => { let l = (typeof v === 'object' && v !== null ? [...v] : [v]).map(n => Math.min(10000, Math.trunc(+n) || 0) >>> 0).slice(0, 99); if (l.length % 2 === 0) l = l.slice(0, -1); return l; };
// What the options say, for one that a page shows by itself (`lasts` is false) and for those of a service worker.
const noteOf = (title, o, lasts) => {
  if (o !== undefined && o !== null && typeof o !== 'object' && typeof o !== 'function') throw new TypeError("Failed to construct 'Notification': The provided value is not of type 'NotificationOptions'."); o = o || {};
  const text = (k, d = '') => { const v = o[k]; return v === undefined ? d : usv(v); }, link = k => { const v = o[k]; return v === undefined ? '' : noteUrl(v); };
  const n = { title: usv(title), badge: link('badge'), body: text('body'), data: o.data === undefined ? null : structuredClone(o.data), dir: o.dir === undefined ? 'auto' : noteOne(o.dir, ['auto', 'ltr', 'rtl'], 'dir', 'NotificationDirection'), icon: link('icon'), image: link('image'), lang: text('lang'), renotify: !!o.renotify, requireInteraction: !!o.requireInteraction, silent: o.silent === undefined || o.silent === null ? null : !!o.silent, tag: text('tag'), timestamp: o.timestamp === undefined ? Date.now() : Math.trunc(+o.timestamp) || 0, vibrate: Object.freeze(o.vibrate === undefined ? [] : noteBuzz(o.vibrate)) };
  const l = o.actions === undefined ? [] : [...o.actions].map(a => { if (a === null || typeof a !== 'object' || a.action === undefined || a.title === undefined) throw new TypeError("Failed to construct 'Notification': Failed to read the 'actions' property from 'NotificationOptions': Required member is undefined."); return Object.freeze({ action: usv(a.action), title: usv(a.title), icon: a.icon === undefined ? undefined : noteUrl(a.icon) }); });
  if (l.length && !lasts) throw new TypeError("Failed to construct 'Notification': Actions are only supported for persistent notifications shown using ServiceWorkerRegistration.showNotification().");
  if (n.silent && o.vibrate !== undefined) throw new TypeError("Failed to construct 'Notification': Silent notifications must not specify vibration patterns.");
  if (n.renotify && !n.tag) throw new TypeError("Failed to construct 'Notification': Notifications which set the renotify flag must specify a non-empty tag.");
  n.actions = Object.freeze(l.slice(0, 2)); return n;
};
// The picture of a notice in the size that all of them have, as the number of a canvas; 0 if there is none soon.
const noteIcon = async u => {
  if (!u) return 0; const draw = (g, i, w, h) => { const k = 96 / Math.max(w, h); if (!w || !h) return 0; g.drawImage(i, (96 - w * k) / 2, (96 - h * k) / 2, w * k, h * k); return g; };
  if (bare) try { const i = await Promise.race([fetch(u).then(r => r.blob()).then(b => createImageBitmap(b)), new Promise((r, no) => setTimeout(no, 5000))]); return draw(new OffscreenCanvas(96, 96).getContext('2d'), i, i.width, i.height); } catch { return 0; }
  const i = document.createElement('img'); i.src = u;
  try { await Promise.race([i.decode(), new Promise((r, no) => setTimeout(no, 5000))]); } catch { return 0; }
  const c = document.createElement('canvas'); c.width = c.height = 96; return draw(c.getContext('2d'), i, i.naturalWidth, i.naturalHeight);
};
const noteFire = (n, t) => deliver(n, new Event(t, { cancelable: t === 'click' }));
class Notification extends EventTarget {
  constructor(title, o = undefined) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Notification': 1 argument required, but only 0 present.");
    if (N.srvRun()) throw new TypeError("Failed to construct 'Notification': A service worker shows them with ServiceWorkerRegistration.showNotification().");
    super(); hide(this, '_nt', { ...noteOf(title, o, false), no: 0, over: false }); noteShow(this);
  }
  get title() { return this._nt.title; } get dir() { return this._nt.dir; } get lang() { return this._nt.lang; } get body() { return this._nt.body; } get tag() { return this._nt.tag; } get icon() { return this._nt.icon; } get badge() { return this._nt.badge; } get vibrate() { return this._nt.vibrate; } get timestamp() { return this._nt.timestamp; } get renotify() { return this._nt.renotify; }
  get silent() { return this._nt.silent; } get requireInteraction() { return this._nt.requireInteraction; } get data() { return this._nt.data; } get actions() { return this._nt.actions; } get image() { return this._nt.image; }
  close() { const s = this._nt; if (s.over) return; s.over = true; if (s.no) N.endNotice(s.no); if (s.at) srvAsk('unnote', { reg: s.at[0], no: s.at[1] }); }
  static get permission() { return noteMay(); } static get maxActions() { return 2; }
}
const noteShow = async n => {
  const s = n._nt, g = await noteIcon(noteMay() === 'granted' ? s.icon : ''); if (s.over) return setTimeout(() => noteFire(n, 'close'), 0);
  if (noteMay() !== 'granted') { s.over = true; return setTimeout(() => noteFire(n, 'error'), 0); }
  const id = noteAsk(what => { if (what === 'shown') noteFire(n, 'show'); else if (what === 'clicked') noteFire(n, 'click'); else { noteAsks.delete(id); s.over = true; noteFire(n, what === 'closed' ? 'close' : 'error'); } });
  s.no = N.notice(id, s.title, s.body, s.tag, s.silent === true, s.requireInteraction, g ? g._i : 0);
};
if (!bare) hide(Notification, 'requestPermission', { requestPermission(f = undefined) {
  if (f !== undefined && f !== null && typeof f !== 'function') return Promise.reject(new TypeError("Failed to execute 'requestPermission' on 'Notification': parameter 1 is not of type 'Function'."));
  return new Promise(ok => {
    const now = noteMay(), done = () => { const v = noteMay(); if (v !== now) permChanged('notifications'); if (f) f(v); ok(v); };
    if (now !== 'default') { if (!isSecureContext) return done(); return queueMicrotask(done); }
    const id = noteAsk(() => { noteAsks.delete(id); done(); }); N.askNotice(id);
  });
} }.requestPermission);
addHandlers(Notification.prototype, ['click', 'show', 'error', 'close']);

// What else a page may be allowed: nothing here has a question for the user yet, so it is one or the other.
const permHeld = new Set(), permKnown = { geolocation: 0, notifications: null, push: null, midi: 0, camera: 0, microphone: 0, 'background-fetch': 0, 'background-sync': 0, 'persistent-storage': 1, 'ambient-light-sensor': 0, accelerometer: 0, gyroscope: 0, magnetometer: 0, 'screen-wake-lock': 0, nfc: 0, 'display-capture': 0, 'clipboard-read': 0, 'clipboard-write': 1, 'payment-handler': 0, 'idle-detection': 0, 'periodic-background-sync': 0, 'storage-access': 1, 'window-management': 0, 'local-fonts': 0 };
const permState = k => { const v = permKnown[k]; if (v !== null) return v ? 'granted' : 'denied'; const m = noteMay(); return m === 'default' ? 'prompt' : m; };
class PermissionStatus extends EventTarget { constructor() { throw new TypeError('Illegal constructor'); } get name() { return this._pn; } get state() { return permState(this._pn); } }
addHandlers(PermissionStatus.prototype, ['change']);
const permChanged = k => { for (const r of permHeld) { const p = r.deref(); if (!p) permHeld.delete(r); else if (p._pn === k || k === 'notifications' && p._pn === 'push') deliver(p, new Event('change')); } };
const permQuery = async function query(d) {
  need('Permissions', 'query', arguments, 1); const bad = t => new TypeError(`Failed to execute 'query' on 'Permissions': ${t}`);
  if (d === null || typeof d !== 'object' && typeof d !== 'function') throw bad("parameter 1 is not of type 'object'."); let k = d.name;
  if (k === undefined) throw bad("Failed to read the 'name' property from 'PermissionDescriptor': Required member is undefined."); k = String(k);
  if (!Object.hasOwn(permKnown, k)) throw bad(`Failed to read the 'name' property from 'PermissionDescriptor': The provided value '${k}' is not a valid enum value of type PermissionName.`);
  if (k === 'push' && d.userVisibleOnly !== true) throw new DOMException("Failed to execute 'query' on 'Permissions': Push Permission without userVisibleOnly:true isn't supported yet.", 'NotSupportedError');
  const p = Object.setPrototypeOf(new EventTarget(), PermissionStatus.prototype); hide(p, '_pn', k); permHeld.add(new WeakRef(p)); return p;
};
