// In a world of its own: the page and this script see the same document, but not each other.
(async () => {
  const out = {};
  const late = () => new Promise((_, no) => setTimeout(no, 2500, 'too late'));
  const is = async (name, f) => { try { out[name] = await Promise.race([f(), late()]); } catch (e) { out[name] = 'error: ' + (e && e.message || e); console.log(name, out[name]); } };
  chrome.runtime.onMessage.addListener((m, s, answer) => {
    if (m.ask === 'title') answer({ title: document.title });
    if (m.ask === 'height') answer({ height: document.querySelector('#styled').offsetHeight });
  });
  await is('world', () => [typeof secret, mine, libraries(), JSON.stringify({ a: 1 }), document.querySelector('#styled').tagName].join());
  await is('no texts as code', () => [() => setTimeout('self.textRan = 1'), () => setInterval('self.textRan = 1'), () => eval('1'), () => new Function('1')].map(f => { try { f(); return 'ran'; } catch (e) { return e.name; } }).join());
  await is('expando', () => typeof document.querySelector('#styled').fromPage);
  await is('id', () => chrome.runtime.getURL('x').startsWith(`chrome-extension://${chrome.runtime.id}/`));
  await is('text', () => chrome.i18n.getMessage('hi', ['you', 'there']));
  await is('manifest', () => chrome.runtime.getManifest().name);
  await is('who', async () => { const r = await chrome.runtime.sendMessage({ do: 'who' }); return [r.url === location.href, r.frame, r.id === chrome.runtime.id, r.tab > 0].join(); });
  await is('later', async () => JSON.stringify(await chrome.runtime.sendMessage({ do: 'later', what: [1, null, 'å'] })));
  await is('callback', () => new Promise(ok => chrome.runtime.sendMessage({ do: 'none' }, r => ok(`${r} ${chrome.runtime.lastError?.message}`))));
  await is('port', () => new Promise(ok => { const p = chrome.runtime.connect({ name: 'pipe' }); p.onMessage.addListener(m => { p.disconnect(); ok(JSON.stringify(m)); }); p.postMessage(21); }));
  await is('storage', async () => { await chrome.storage.local.set({ k: { deep: [1] } }); return JSON.stringify(await chrome.storage.local.get({ k: 0, other: 'default' })); });
  await is('changed', () => new Promise(ok => { chrome.storage.onChanged.addListener((c, area) => c.n && ok(area + JSON.stringify(c.n))); chrome.storage.sync.set({ n: 1 }); }));
  await is('installed', async () => (await chrome.storage.local.get('installed')).installed);
  await is('not here', () => [typeof chrome.tabs, typeof chrome.scripting, typeof chrome.action, typeof chrome.permissions].join());
  await is('closed tree', () => { const e = document.createElement('p'); document.body.append(e); e.attachShadow({ mode: 'closed' }).innerHTML = '<b>in</b>'; const r = [e.shadowRoot, chrome.dom.openOrClosedShadowRoot(e).firstChild.textContent, chrome.dom.openOrClosedShadowRoot(document.body)].map(String).join(); e.remove(); return r; });
  await is('module', async () => (await import(chrome.runtime.getURL('mod.js'))).word);
  // What comes later has to find its way back into this world.
  await is('own frame', () => new Promise(ok => {
    const f = document.createElement('iframe'), { port1, port2 } = new MessageChannel(); port1.onmessage = e => ok(e.data);
    f.addEventListener('load', () => f.contentWindow.postMessage('hello', chrome.runtime.getURL(''), [port2]));
    f.src = chrome.runtime.getURL('seen.html#port'); document.body.append(f);
  }));
  await is('channel', () => new Promise(ok => { const b = new BroadcastChannel('both'); b.onmessage = e => { b.close(); ok(e.data); }; b.postMessage('news'); }));
  await is('worker', () => new Promise(ok => { const w = new Worker(URL.createObjectURL(new Blob(['onmessage = e => postMessage(e.data * 2)']))); w.onmessage = e => { w.terminate(); ok(e.data); }; w.postMessage(21); }));
  await is('database', async () => {
    const till = q => new Promise((ok, no) => { q.onsuccess = () => ok(q.result); q.onerror = () => no(q.error); });
    const o = indexedDB.open('of content'); o.onupgradeneeded = () => o.result.createObjectStore('s'); const d = await till(o), t = d.transaction('s', 'readwrite').objectStore('s');
    await till(t.put({ deep: [1] }, 'k')); return JSON.stringify(await till(t.get('k')));
  });
  // This has many checks of its own.
  try { const r = await chrome.runtime.sendMessage({ do: 'own' }); for (const k in r) out['back: ' + k] = r[k]; out.own = Object.keys(r).length > 10; } catch (e) { out.own = String(e); }
  // The page reads it from here.
  document.documentElement.dataset.results = JSON.stringify(out);
  document.dispatchEvent(new CustomEvent('checked', { detail: 'not seen' }));
})();
