// Fingerprint and its older versions, which recognize a browser again. Here it is a new one on every page.
{
  const id = [...crypto.getRandomValues(new Uint8Array(16))].map(b => b.toString(16).padStart(2, '0')).join('');
  const Old = class { get(...a) { late(a.find(f => typeof f === 'function'), id, []); } };
  Object.assign(Old, { get(...a) { late(a.find(f => typeof f === 'function'), []); }, getPromise: () => Promise.resolve([]), getV18(...a) { late(a.find(f => typeof f === 'function'), id, []); }, x64hash128: () => id, VERSION: '2.1.4' });
  W.Fingerprint2 = W.Fingerprint = Old; if (typeof W.fingerprintjs2loaded === 'function') late(W.fingerprintjs2loaded);
  W.FingerprintJS = { load: () => Promise.resolve({ get: () => Promise.resolve({ visitorId: id, version: '3.4.0', confidence: { score: 0 }, components: {} }) }), hashComponents: () => id, componentsToDebugString: () => '{}', isChromium: () => false, isWebKit: () => false, isGecko: () => false };
}
