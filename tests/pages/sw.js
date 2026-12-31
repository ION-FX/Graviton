// The service worker of dom.html, for what lies under `sw/`. Nothing does, so all of it comes from here.
const seen = [], html = (t, o) => new Response(t, { headers: { 'content-type': 'text/html' }, ...o });
addEventListener('install', e => { seen.push('install'); e.waitUntil(caches.open('sw').then(c => c.put('sw/kept', new Response('from the cache')))); });
addEventListener('activate', e => { seen.push('activate'); e.waitUntil(registration.navigationPreload.enable()); });
const answers = {
  page: async e => { const p = await e.preloadResponse; seen.push(`page ${p.status} ${e.request.mode} ${e.request.destination} ${e.request.redirect} ${e.resultingClientId !== ''}`); return html('<title>made</title><body><img src=picture><script src=code></script>'); },
  picture: e => { seen.push(`picture ${e.request.mode} ${e.request.destination}`); return new Response('<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"/>', { headers: { 'content-type': 'image/svg+xml' } }); },
  code: e => { seen.push(`code ${e.request.mode} ${e.request.destination}`); return new Response('window.ran = document.currentScript.src.split("/").pop()', { headers: { 'content-type': 'text/javascript' } }); },
  echo: async e => new Response(`${e.request.method} ${e.request.headers.get('x-a')} ${await e.request.text()}`, { status: 201, statusText: 'Made', headers: { 'x-b': '2' } }),
  kept: () => caches.match('sw/kept'),
  parts: () => new Response(new ReadableStream({ start(c) { c.enqueue(new Uint8Array([97])); setTimeout(() => { c.enqueue(new Uint8Array([98])); c.close(); }, 30); } })),
  sent: () => Response.redirect('there'),
  there: () => new Response('arrived'),
  none: () => Response.error(),
  wrong: () => 'no answer',
  refused: () => Promise.reject(new Error('no')),
};
addEventListener('fetch', e => { const f = answers[new URL(e.request.url).pathname.split('/').pop()]; if (f && !e.request.url.includes('past')) e.respondWith(f(e)); });
addEventListener('message', async e => {
  const [what, ...a] = e.data, say = (...m) => (e.ports[0] || e.source).postMessage([what, ...m]);
  if (what === 'skip') return e.waitUntil(skipWaiting()); if (what === 'claim') return e.waitUntil(clients.claim());
  if (what === 'seen') return say(seen); if (what === 'port') return a[0].postMessage('over the port');
  if (what === 'who') { const l = await clients.matchAll({ includeUncontrolled: true }), m = await clients.matchAll(); return say([e instanceof ExtendableMessageEvent, e.source instanceof WindowClient, e.source.frameType, e.source.type, e.source.url.split('/').pop(), e.source === l.find(c => c.id === e.source.id), l.length > m.length, m.length, (await clients.get(e.source.id)).id === e.source.id, await clients.get('x')]); }
  if (what === 'where') return say([self instanceof ServiceWorkerGlobalScope, registration.scope === new URL('sw/', location).href, serviceWorker.state, registration.active === serviceWorker, typeof XMLHttpRequest, typeof Worker, await Promise.resolve().then(() => { try { importScripts('worker_lib.js'); return 'late'; } catch (x) { return x.name; } })]);
});
