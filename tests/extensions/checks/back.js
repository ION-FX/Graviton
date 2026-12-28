import { word } from './mod.js';

const say = (...l) => console.log('back', ...l);
chrome.runtime.onInstalled.addListener(d => chrome.storage.local.set({ installed: d.reason }));
chrome.runtime.onMessage.addListener((m, sender, answer) => {
  switch (m.do) {
    case 'who': answer({ url: sender.url, origin: sender.origin, tab: sender.tab?.id, frame: sender.frameId, id: sender.id }); return;
    case 'later': setTimeout(() => answer({ word, got: m.what }), 30); return true;
    case 'none': return;
    case 'own': own(sender.tab).then(answer, e => answer({ error: String(e) })); return true;
  }
});
// Everything that only the extension itself may do.
async function own(tab) {
  const out = {};
  const late = () => new Promise((_, no) => setTimeout(no, 2500, 'too late'));
  const is = async (name, f) => { try { out[name] = await Promise.race([f(), late()]); } catch (e) { out[name] = 'error: ' + (e && e.message || e); console.log(name, out[name]); } };
  const target = { tabId: tab.id };
  await is('query', async () => (await chrome.tabs.query({ active: true, currentWindow: true })).map(t => t.url === tab.url && t.id === tab.id).join());
  await is('back to tab', async () => (await chrome.tabs.sendMessage(tab.id, { ask: 'title' })).title);
  await is('to nobody', async () => { try { await chrome.tabs.sendMessage(99999, 1); } catch (e) { return /Receiving end does not exist/.test(e.message); } });
  await is('inject function', async () => (await chrome.scripting.executeScript({ target, func: (a, b) => [a + b, typeof mine, typeof secret], args: [40, 2] }))[0].result.join());
  await is('inject main', async () => (await chrome.scripting.executeScript({ target, world: 'MAIN', func: async () => [await Promise.resolve(secret), typeof mine] }))[0].result.join());
  await is('inject file', async () => (await chrome.scripting.executeScript({ target: { ...target, allFrames: true }, files: ['injected.js'] })).map(r => r.result).sort().join());
  await is('inject css', async () => { await chrome.scripting.insertCSS({ target, css: '#styled { height: 33px }' }); return (await chrome.tabs.sendMessage(tab.id, { ask: 'height' })).height; });
  await is('remove css', async () => { await chrome.scripting.removeCSS({ target, css: '#styled { height: 33px }' }); return (await chrome.tabs.sendMessage(tab.id, { ask: 'height' })).height !== 33; });
  await is('session', async () => { await chrome.storage.session.set({ a: [1] }); return JSON.stringify(await chrome.storage.session.get('a')); });
  await is('badge', async () => { await chrome.action.setBadgeText({ text: '7', tabId: tab.id }); return chrome.action.getBadgeText({ tabId: tab.id }); });
  await is('icon', async () => { const c = new OffscreenCanvas(16, 16), x = c.getContext('2d'); x.fillStyle = 'red'; x.fillRect(0, 0, 16, 16); await chrome.action.setIcon({ imageData: x.getImageData(0, 0, 16, 16) }); return 'set'; });
  await is('menu', () => new Promise(ok => chrome.contextMenus.removeAll(() => chrome.contextMenus.create({ id: 'm', title: 'Check %s', contexts: ['selection', 'page'] }, () => ok(chrome.runtime.lastError?.message ?? 'made')))));
  await is('alarm', async () => { await chrome.alarms.create('a', { when: Date.now() + 50 }); return new Promise(ok => chrome.alarms.onAlarm.addListener(a => ok(a.name))); });
  await is('own file', async () => (await fetch(chrome.runtime.getURL('seen.txt'))).text().then(t => t.trim()));
  // With `host_permissions` it may read what a page could not.
  await is('fetch', async () => { const u = new URL(tab.url); return (await fetch(u.origin + '/ext.html')).status; });
  await is('fetch others', async () => { const u = new URL(tab.url); try { await fetch(`http://localhost:${u.port}/ext.html`); return 'read'; } catch { return 'refused'; } });
  await is('new tab', async () => { const t = await chrome.tabs.create({ url: 'options.html', active: false }); await new Promise(ok => { const f = (id, d) => { if (id === t.id && d.status === 'complete') { chrome.tabs.onUpdated.removeListener(f); ok(); } }; chrome.tabs.onUpdated.addListener(f); }); const r = await chrome.runtime.sendMessage({ to: 'options' }); await chrome.tabs.remove(t.id); return r; });
  await is('ways', async () => {
    const l = [], n = chrome.webNavigation, add = (k, f) => n['on' + k].addListener(d => { if (d.tabId !== tab.id && d.frameId === 0) l.push(k); }, f), end = '/frame.html';
    add('Committed', { url: [{ pathSuffix: end, ports: [Number(new URL(tab.url).port)] }] }); add('Committed', { url: [{ hostSuffix: 'example.org' }] }); add('Completed');
    const done = new Promise(ok => n.onCompleted.addListener(d => { if (d.url.endsWith(end)) ok(); })), t = await chrome.tabs.create({ url: new URL(tab.url).origin + end, active: false });
    await done; const f = await n.getAllFrames({ tabId: tab.id }); await chrome.tabs.remove(t.id);
    return [...l, f.length > 1, f[0].url === tab.url, f[1].parentFrameId, (await n.getFrame({ tabId: tab.id, frameId: 0 })).frameId].join();
  });
  await is('cookies', async () => {
    const url = new URL(tab.url).origin + '/', c = chrome.cookies, seen = [], f = d => { if (d.cookie.name === 'made') seen.push(d.cause + d.removed); };
    c.onChanged.addListener(f); await c.set({ url, name: 'made', value: 'here', httpOnly: true });
    const r = [(await c.get({ url, name: 'made' })).httpOnly, (await c.getAll({ name: 'made' })).length, (await c.remove({ url, name: 'made' })).name, await c.get({ url, name: 'made' })];
    await new Promise(ok => setTimeout(ok, 100)); c.onChanged.removeListener(f);
    try { await c.get({ url: 'https://example.com/', name: 'x' }); } catch (e) { r.push(/No host permissions/.test(e.message)); }
    return [...r, ...seen].join();
  });
  await is('history', async () => { const l = await chrome.history.search({ text: 'frame.html' }); return [l.length, new URL(l[0].url).pathname, (await chrome.topSites.get())[0].url === new URL(tab.url).origin + '/'].join(); });
  await is('closed', async () => { const [s] = await chrome.sessions.getRecentlyClosed({ maxResults: 1 }); return new URL(s.tab.url).pathname; });
  await is('keys', async () => (await chrome.commands.getAll()).map(c => c.shortcut).join());
  await is('idle', () => chrome.idle.queryState(60));
  await is('aside', async () => {
    const o = chrome.offscreen; await o.createDocument({ url: 'aside.html', reasons: ['DOM_PARSER'], justification: 'Reads HTML' });
    const r = await chrome.runtime.sendMessage({ to: 'aside', html: '<p>a<b>bold</b>' }), l = await chrome.runtime.getContexts({ contextTypes: ['OFFSCREEN_DOCUMENT'] });
    const b = await chrome.runtime.sendMessage({ to: 'aside', box: '6 * 7' }), c = await chrome.runtime.sendMessage({ to: 'aside', copy: 'å copied' }); await o.closeDocument(); return [r, l.length, b, c, await o.hasDocument()].join();
  });
  await is('login', async () => {
    const end = chrome.identity.getRedirectURL('done'), url = `${new URL(tab.url).origin}/leave.html?${encodeURIComponent(end + '?code=5#x')}`;
    return (await chrome.identity.launchWebAuthFlow({ url, interactive: true })).replace(end, 'end ');
  });
  const ask = async l => (await chrome.scripting.executeScript({ target: { tabId: tab.id }, args: [l], func: async l => {
    const r = []; for (const u of l) try { const a = await fetch(u); r.push(a.headers.get('x-added') ?? (await a.text()).trim().slice(0, 20)); } catch { r.push('refused'); } return r.join();
  } }))[0].result;
  await is('rules', async () => {
    await chrome.declarativeNetRequest.updateDynamicRules({ removeRuleIds: [5], addRules: [{ id: 5, action: { type: 'modifyHeaders', responseHeaders: [{ header: 'x-added', operation: 'set', value: 'by rule' }] }, condition: { urlFilter: '/linked.css?h', resourceTypes: ['xmlhttprequest'] } }] });
    return ask(['blocked.txt', 'moved.txt', 'linked.css?h']);
  });
  await is('requests', async () => {
    const l = [], w = chrome.webRequest, all = ['onBeforeRequest', 'onSendHeaders', 'onHeadersReceived', 'onCompleted', 'onErrorOccurred'], f = {};
    for (const k of all) w[k].addListener(f[k] = d => l.push(`${k.slice(2)} ${d.statusCode ?? d.error ?? d.type}${d.tabId === tab.id ? '' : ' elsewhere'}`), { urls: ['*://*/*.txt?w'] }, k === 'onHeadersReceived' ? ['responseHeaders'] : []);
    await ask(['none.txt?w', 'blocked.txt?w', 'linked.css?w']); await new Promise(ok => setTimeout(ok, 100));
    for (const k of all) w[k].removeListener(f[k]); return l.join();
  });
  await is('user scripts', async () => {
    const u = chrome.userScripts, heard = new Promise(ok => chrome.runtime.onUserScriptMessage.addListener((m, from, answer) => { answer(m + '!'); ok(from.tab.id === tab.id); }));
    await u.configureWorld({ messaging: true });
    await u.register([{ id: 'one', matches: ['<all_urls>'], js: [{ code: 'var one = 1' }] }]);
    const run = async (code, more) => (await u.execute({ target: { tabId: tab.id }, js: [{ code }], ...more }))[0].result;
    const l = [(await u.getScripts()).length, await run('var kept = 5; eval("kept + 1")'), await run('[typeof kept, typeof chrome.tabs, typeof chrome.runtime.getURL].join()'), await run('typeof kept', { worldId: 'other' })];
    l.push(await run('typeof kept', { world: 'MAIN' }), await run('chrome.runtime.sendMessage("hi")'), await heard); await u.unregister(); l.push((await u.getScripts()).length); return l.join();
  });
  await is('downloads', async () => {
    // The file of a run before may still be there, and the new one is called “… (1).txt” then.
    const d = chrome.downloads, news = [], end = new Promise(ok => d.onChanged.addListener(function f(c) { if (c.state) { news.push(c.state.current); d.onChanged.removeListener(f); ok(); } })), made = new Promise(ok => d.onCreated.addListener(function f(x) { d.onCreated.removeListener(f); ok(x.byExtensionId === chrome.runtime.id); }));
    const id = await d.download({ url: URL.createObjectURL(new Blob(['from a blob'])), filename: 'checks/of extensions.txt' }); await end;
    const [x] = await d.search({ id }); news.push(await made, x.filename.split(/[/\\]/).pop().replace(/ \(\d+\)(?=\.txt$)/, ''), x.bytesReceived, x.exists);
    try { await d.download({ url: 'file:///etc/passwd' }); } catch (e) { news.push(e.message); }
    news.push((await d.erase({ id })).length, (await d.search({ id })).length); return news.join();
  });
  await is('notes', async () => { const n = chrome.notifications, id = await n.create({ type: 'basic', iconUrl: 'icon.png', title: 'Hello', message: 'there', buttons: [{ title: 'One' }] }), l = [Object.keys(await n.getAll()).length, await n.update(id, { message: 'here' }), await n.clear(id), await n.clear(id)]; return l.join(); });
  await is('shown on', async () => {
    const c = chrome.declarativeContent, [r] = await c.onPageChanged.addRules([{ conditions: [new c.PageStateMatcher({ pageUrl: { pathSuffix: '/ext.html' } })], actions: [new c.ShowAction()] }]);
    const l = [r.conditions[0].instanceType, (await c.onPageChanged.getRules()).length]; await c.onPageChanged.removeRules(); l.push((await c.onPageChanged.getRules()).length); return l.join();
  });
  await is('picture', async () => { const b = await createImageBitmap(await (await fetch(await chrome.tabs.captureVisibleTab())).blob()); return b.width > 300 && b.height > 300; });
  await is('icon of a site', async () => (await fetch(chrome.runtime.getURL('_favicon/?pageUrl=https%3A%2F%2Fexample.org&size=32'))).headers.get('content-type'));
  await is('computer', async () => { const s = chrome.system, [d] = await s.display.getInfo(); return [(await s.cpu.getInfo()).numOfProcessors > 0, (await s.memory.getInfo()).capacity > 1e8, d.bounds.width].join(); });
  await is('fixed', async () => { const s = chrome.privacy.websites.thirdPartyCookiesAllowed, l = [JSON.stringify(await s.get({}))]; try { await s.set({ value: true }); } catch (e) { l.push(e.message); } return l.join(); });
  await is('from a page', async () => {
    const r = chrome.runtime, heard = [], url = `${new URL(tab.url).origin}/talk.html#${r.id}`; let t;
    r.onMessageExternal.addListener((m, from, answer) => { heard.push(m.say, from.id, from.url === url.split('#')[0], from.tab.id === t.id); answer('hello yourself'); });
    const end = new Promise(ok => r.onConnectExternal.addListener(p => { p.onMessage.addListener(l => ok(l)); p.postMessage(p.name); }));
    t = await chrome.tabs.create({ url, active: false }); const l = await end; await chrome.tabs.remove(t.id); return [...heard, ...l].join();
  });
  await is('icon file', async () => { await chrome.action.setIcon({ path: { 48: './in/../icon.png' } }); try { await chrome.action.setIcon({ path: 'none.png' }); } catch (e) { return e.message; } });
  await is('contexts', async () => [typeof window, typeof document, typeof self.registration, chrome.runtime.getManifest().version].join());
  await is('ask for nothing', () => chrome.permissions.contains({ permissions: ['bookmarks'] }));
  await is('missing', async () => typeof chrome.bookmarks);
  return out;
}
chrome.omnibox.setDefaultSuggestion({ description: 'Look for <match>%s</match>' });
chrome.omnibox.onInputChanged.addListener((t, suggest) => suggest([{ content: t + ' one', description: `<match>${t}</match> &amp; one` }]));
chrome.omnibox.onInputEntered.addListener((t, how) => say('entered', t, how));
chrome.notifications.onClicked.addListener(id => say('clicked', id));
chrome.runtime.onConnect.addListener(p => {
  p.onMessage.addListener(m => p.postMessage({ name: p.name, back: m * 2 }));
  p.onDisconnect.addListener(() => chrome.storage.local.set({ left: p.name }));
});
chrome.commands.onCommand.addListener((name, t) => { say('pressed', name, t.title); if (name === 'side') chrome.sidePanel.open({ tabId: t.id }); });
say('started', word);
chrome.contextMenus.onClicked.addListener((i, t) => console.log('menu', i.menuItemId, i.selectionText ?? '-', i.pageUrl === t.url));
