// ---- The shape that Web IDL gives to all of this. What a class has is listed, its constants stay what they are, and what is
// not a method is read through a getter: libraries copy objects by such lists, and look at them to tell a browser's own
// things from what a page has put there.
const getter = (k, get, who) => Object.getOwnPropertyDescriptor({ get [k]() { if (who && this !== who) throw new TypeError('Illegal invocation'); return get(); } }, k).get;
// Moves what there is only one of to its class: `navigator` has nothing itself, `Navigator.prototype` has it all.
const lift = (o, P, who = o) => {
  for (const k of Object.getOwnPropertyNames(o)) {
    if (k === 'constructor') continue;
    const d = Object.getOwnPropertyDescriptor(o, k); if (!d.configurable) continue;
    if (o !== P) delete o[k];
    if (typeof d.value === 'function') hide(P, k, d.value); else prop(P, k, getter(k, d.get ? () => d.get.call(who) : () => d.value, who), d.set && (v => { d.set.call(o, v); }));
  }
};
const only = (name, base) => {
  const C = named[name] || iface(name, base);
  if (base && Object.getPrototypeOf(C.prototype) !== base.prototype) { Object.setPrototypeOf(C, base); Object.setPrototypeOf(C.prototype, base.prototype); }
  return C;
};
lift(Navigator.prototype, Navigator.prototype, navigator); lift(Screen.prototype, Screen.prototype, screen);
for (const [n, o, base] of singles) lift(o, only(n, base).prototype);
Object.setPrototypeOf(Screen, EventTarget); Object.setPrototypeOf(Screen.prototype, EventTarget.prototype);
addHandlers(Screen.prototype, ['change']); addHandlers(named.ScreenOrientation.prototype, ['change']); addHandlers(named.MediaDevices.prototype, ['devicechange']); addHandlers(named.VisualViewport.prototype, ['resize', 'scroll', 'scrollend']); addHandlers(named.Performance.prototype, ['resourcetimingbufferfull']);
{
  const C = named.PerformanceNavigation; ['NAVIGATE', 'RELOAD', 'BACK_FORWARD'].forEach((k, i) => { hide(C, 'TYPE_' + k, i); hide(C.prototype, 'TYPE_' + k, i); }); hide(C, 'TYPE_RESERVED', 255); hide(C.prototype, 'TYPE_RESERVED', 255);
  for (const n of ['PerformanceTiming', 'PerformanceNavigation']) { const P = named[n].prototype, l = Object.getOwnPropertyNames(P).filter(k => Object.getOwnPropertyDescriptor(P, k).get); hide(P, 'toJSON', function toJSON() { return Object.fromEntries(l.map(k => [k, this[k]])); }); }
}
// What a sheet has whatever its language is.
for (const k of 'type href ownerNode parentStyleSheet title media disabled'.split(' ')) { Object.defineProperty(StyleSheet.prototype, k, Object.getOwnPropertyDescriptor(CSSStyleSheet.prototype, k)); delete CSSStyleSheet.prototype[k]; }
Object.setPrototypeOf(CSSStyleSheet, StyleSheet); Object.setPrototypeOf(CSSStyleSheet.prototype, StyleSheet.prototype);
// What a window has is its own, as nothing can be made from its class. What a page may put something else in place of
// (1) goes away when it does; what must not change (2) cannot be replaced at all, except by a worker, which has no page.
const replaced = k => Object.getOwnPropertyDescriptor({ set [k](v) { Object.defineProperty(G, k, { value: v, writable: true, enumerable: true, configurable: true }); } }, k).set;
const ofGlobal = (k, how, get, set) => Object.defineProperty(G, k, { get: getter(k, get), set: set || (how === 1 ? replaced(k) : undefined), enumerable: true, configurable: how !== 2 || !!bare });
for (const [how, l] of [[0, 'customElements history navigator crypto localStorage sessionStorage caches trustedTypes frameElement closed crossOriginIsolated isSecureContext'], [1, 'self frames parent external screen clientInformation scheduler performance origin locationbar menubar personalbar scrollbars statusbar toolbar'], [2, 'window top']])
  for (const k of l.split(' ')) { const d = Object.getOwnPropertyDescriptor(G, k); if (d && !d.get) ofGlobal(k, how, () => d.value); }
for (const k of ['name', 'status']) { let v = G[k]; ofGlobal(k, 0, () => v, Object.getOwnPropertyDescriptor({ set [k](x) { v = String(x); } }, k).set); }
ofGlobal('event', 1, () => current);
// Whoever looks for it may only listen for the voices.
if (!bare) ofGlobal('speechSynthesis', 0, () => { spkAsk(); return speechSynthesis; });
{ const { subtle } = crypto; prop(Crypto.prototype, 'subtle', getter('subtle', () => subtle, crypto)); }
// All that is not the language's own, which the engine brings some parts of along. Nodes are known by their numbers, and
// attributes, which have none, by their names.
F.brands(I, AN, TO, farCall);
F.listed(G, atFirst.filter(k => k !== 'queueMicrotask' && k !== 'atob' && k !== 'btoa' && k !== 'DOMException'), Node, EventTarget);
// What pages only have if nobody on the way can have changed them.
if (!N.secure()) {
  const gone = (o, l) => { for (const k of l.split(' ')) delete o[k]; };
  gone(G, 'Cache CacheStorage caches Clipboard SubtleCrypto CryptoKey Lock LockManager MediaDevices StorageManager FileSystemHandle FileSystemFileHandle FileSystemDirectoryHandle FileSystemWritableFileStream FileSystemSyncAccessHandle Credential CredentialsContainer PublicKeyCredential AuthenticatorResponse AuthenticatorAttestationResponse AuthenticatorAssertionResponse');
  gone(Crypto.prototype, 'randomUUID subtle');
  gone(Object.getPrototypeOf(navigator), 'clipboard credentials deviceMemory getUserMedia locks login mediaDevices registerProtocolHandler unregisterProtocolHandler share canShare storage');
}
