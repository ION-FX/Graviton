// The worker of dom.html.
importScripts('worker_lib.js');
const seen = [typeof window, typeof document, typeof HTMLElement, typeof importScripts, self === globalThis, self instanceof DedicatedWorkerGlobalScope, name, location.pathname.split('/').pop(), typeof lib];
const jobs = {
  scope: () => seen,
  echo: d => d,
  async fetch(u) { return (await (await fetch(u)).text()).slice(0, 15); },
  async digest() { return new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode('a')))[0]; },
  wait: () => new Promise(r => setTimeout(r, 20, 'later')),
  frame: () => new Promise(r => requestAnimationFrame(t => r(typeof t))),
  busy: () => { const t = performance.now(); while (performance.now() - t < 120); return 'done'; },
  draw: () => { const c = new OffscreenCanvas(4, 4), x = c.getContext('2d'); x.fillStyle = '#f00'; x.fillRect(0, 0, 4, 4); return x.getImageData(1, 1, 1, 1); },
  nested: () => new Promise(r => { const w = new Worker(URL.createObjectURL(new Blob(['postMessage(self.name + location.protocol)'])), { name: 'inner' }); w.onmessage = e => r(e.data); }),
  missing: () => { try { importScripts('gone.js'); } catch (e) { return e.name; } },
  stop: () => { close(); return 'closing'; },
};
onmessage = async e => {
  const [id, job, ...a] = e.data;
  if (job === 'fail') setTimeout(() => { throw new TypeError('on purpose'); });
  else postMessage([id, await jobs[job](...a)]);
};
