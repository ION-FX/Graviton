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
  await is('module', async () => (await import(chrome.runtime.getURL('mod.js'))).word);
  // This has many checks of its own.
  try { const r = await chrome.runtime.sendMessage({ do: 'own' }); for (const k in r) out['back: ' + k] = r[k]; out.own = Object.keys(r).length > 10; } catch (e) { out.own = String(e); }
  // The page reads it from here.
  document.documentElement.dataset.results = JSON.stringify(out);
  document.dispatchEvent(new CustomEvent('checked', { detail: 'not seen' }));
})();
