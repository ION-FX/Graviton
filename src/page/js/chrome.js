// What extensions know as `chrome`. The browser decides what they get: here is only what makes calls,
// answers and events out of texts that go there and come back.
// `kind`: 'user' for scripts of the user, 'content' for those of the extension in a web page, 'page' for a page of the extension and 'worker' for its background script.
(function (N, G, about, kind) {
'use strict';
about = JSON.parse(about);
const { id, manifest, texts, language } = about, base = 'chrome-extension://' + id + '/', inside = kind === 'page' || kind === 'worker';
const parse = JSON.parse, write = JSON.stringify, source = Function.prototype.toString;
const copy = v => v === undefined ? undefined : parse(write(v));
// What a message can be made of.
const MOST = 64 * 1024 * 1024;
let dead = false;
const say = o => { const t = write(o); if (t.length > MOST) throw new Error('Message exceeded maximum allowed size of 64MiB.'); N.say(t); };
const later = f => G.setTimeout(f, 0);
// An error in a listener must not keep the others from hearing.
const run = (f, l) => { try { return f(...l); } catch (e) { later(() => { throw e; }); } };
const lost = () => new Error('Extension context invalidated.');

// ---- calls

let calls = 0, error;
const open = new Map();
const runtime = {};
Object.defineProperty(runtime, 'lastError', { configurable: true, enumerable: true, get() { if (error) error.seen = true; return error && error.e; } });
// Runs a callback the old way, where it finds the error of its call in `lastError`.
const back = (f, e, l) => {
  const was = error, x = error = e ? { e: { message: e.message }, seen: false } : undefined;
  run(f, l); error = was;
  if (x && !x.seen) N.log('error', 'Unchecked runtime.lastError: ' + e.message);
};
const settle = (p, cb) => { if (!cb) return p; p.then(v => back(cb, null, v === undefined ? [] : [v]), e => back(cb, e, [])); };
const ask = (what, args, back) => new Promise((ok, no) => { if (dead) throw lost(); const n = ++calls; say({ id: n, do: what, args }); open.set(n, [ok, no, back]); });
const split = l => { const f = l.length && typeof l[l.length - 1] === 'function' ? l.pop() : null; while (l.length && l[l.length - 1] === undefined) l.pop(); return f; };
// `make` turns the arguments into those that the browser wants, and what comes back into what the caller wants.
const call = (what, make, then) => (...l) => {
  const cb = split(l); let p;
  try { const a = make ? make(...l) : l; p = ask(what, a, !!cb); } catch (e) { if (e instanceof TypeError) throw e; p = Promise.reject(e); }
  return settle(then ? p.then(then) : p, cb);
};
const own = (f, args) => (...l) => { const cb = split(l); return settle(new Promise(ok => ok(f(...l))), cb); };
const group = (name, l) => { const o = {}; for (const k of l.split(' ')) o[k] = call(name + '.' + k); return o; };

// ---- events

const events = new Map();
class Event {
  #l = new Map(); #name;
  constructor(name) { this.#name = name; if (name) events.set(name, this); }
  addListener(f, ...how) {
    if (typeof f !== 'function') throw new TypeError('The listener has to be a function');
    if (this.#l.has(f)) return; const first = !this.#l.size; this.#l.set(f, how);
    if (first && this.#name && !dead) say({ on: this.#name, yes: true });
  }
  removeListener(f) { if (this.#l.delete(f) && !this.#l.size && this.#name && !dead) say({ on: this.#name, yes: false }); }
  hasListener(f) { return this.#l.has(f); }
  hasListeners() { return this.#l.size > 0; }
  static list(e) { return [...e.#l]; }
  static fire(e, l) { return [...e.#l.keys()].map(f => run(f, l)); }
}
const some = (o, name, l) => { for (const k of l.split(' ')) o[k] = new Event(name + '.' + k); return o; };

// ---- ports and messages

let ports = 0;
const live = new Map();
class Port {
  #no; #open = true;
  constructor(no, name, sender) {
    this.#no = no; this.name = name; if (sender) this.sender = sender;
    this.onMessage = new Event(); this.onDisconnect = new Event(); live.set(no, this);
  }
  postMessage(v) { if (dead) throw lost(); if (!this.#open) throw new Error('Attempting to use a disconnected port object'); say({ port: this.#no, msg: v === undefined ? null : v }); }
  disconnect() { if (!this.#open) return; this.#open = false; live.delete(this.#no); if (!dead) say({ port: this.#no, shut: true }); }
  static got(p, v) { Event.fire(p.onMessage, [v, p]); }
  static shut(p, e) { if (!p.#open) return; p.#open = false; live.delete(p.#no); const l = Event.list(p.onDisconnect); if (l.length) for (const [f] of l) back(() => f(p), e && { message: e }, []); else if (e) N.log('error', 'Unchecked runtime.lastError: ' + e); }
}
const connect = (what, to, how) => { if (dead) throw lost(); const no = ++ports, name = String(how && how.name || ''); const p = new Port(no, name); say({ port: no, do: what, args: [to, { ...copy(how || {}), name }] }); return p; };
// The first one that answers wins. `true` or a promise means that the answer is still to come.
const message = (e, l, n) => {
  let done = false, waits = 0;
  const answer = v => { if (done) return; done = true; if (!dead) say({ answer: n, ok: v === undefined ? null : v }); };
  const fail = e => { if (done) return; done = true; if (!dead) say({ answer: n, err: String(e && e.message || e) }); };
  for (const f of Event.list(e).map(x => x[0])) {
    const r = run(f, [...l, answer]);
    if (r === true) waits++; else if (r && typeof r.then === 'function') { waits++; r.then(answer, fail); }
  }
  if (!done && !waits) say({ answer: n, none: true });
};
const isId = v => typeof v === 'string' || v === null || v === undefined;
// The address of another extension may come first.
const toWhom = l => l.length > 2 || l.length === 2 && isId(l[0]) ? l : [undefined, ...l];

// What the browser says.
const news = t => {
  const m = parse(t);
  if (m.dead) {
    dead = true; delete runtime.id;
    for (const [, no] of open.values()) no(lost()); open.clear();
    for (const p of [...live.values()]) Port.shut(p); return;
  }
  if (m.id) {
    const w = open.get(m.id); open.delete(m.id); if (!w) return;
    // Nobody has answered. With a callback that is an error, as in Chrome.
    if (m.none) return w[2] ? w[1](new Error('The message port closed before a response was received.')) : w[0]();
    return 'err' in m ? w[1](new Error(m.err)) : w[0](m.ok);
  }
  if (m.rights) { rights = new Set(m.rights); grow(); return; }
  if (m.started) return started();
  if (m.port && !m.event) { const p = live.get(m.port); if (p) 'msg' in m ? Port.got(p, m.msg) : Port.shut(p, m.err); return; }
  const e = events.get(m.event); if (!e) { if (m.ask) say({ answer: m.ask, none: true }); return; }
  if (m.port) return void Event.fire(e, [new Port(m.port, m.name, m.sender)]);
  if (m.ask) return message(e, m.args, m.ask);
  if (m.event === 'omnibox.onInputChanged') { const n = m.args[1]; m.args[1] = l => { if (!dead) say({ do: 'omnibox.suggest', args: [n, l ?? []] }); }; }
  for (const [f, how] of Event.list(e)) if (!m.filter || wanted(m.event, how[0], m.args)) run(f, m.args);
};
// `tabs.onUpdated` can be told which news are of interest.
const wanted = (name, f, l) => !f || (name === 'tabs.onUpdated' ? changed(f, l) : !Array.isArray(f.url) || f.url.some(u => leads(u, l[0].url)));
// Whether an address is as an `UrlFilter` says.
const leads = (f, url) => {
  const u = new G.URL(url), q = u.search.slice(1), path = u.pathname, whole = u.href.split('#')[0], port = Number(u.port || { 'http:': 80, 'https:': 443 }[u.protocol]);
  const test = { Contains: (a, b) => a.includes(b), Equals: (a, b) => a === b, Prefix: (a, b) => a.startsWith(b), Suffix: (a, b) => a.endsWith(b) };
  for (const [part, value] of [['host', u.hostname], ['path', path], ['query', q], ['url', whole]]) for (const k in test) {
    // With the dot in front `.example.com` finds `example.com` as well.
    if (f[part + k] !== undefined && !test[k](part === 'host' && k === 'Contains' ? '.' + value : value, String(f[part + k]))) return false;
  }
  return !(f.urlMatches !== undefined && !new RegExp(f.urlMatches).test(whole) || f.originAndPathMatches !== undefined && !new RegExp(f.originAndPathMatches).test(whole.split('?')[0])
    || f.schemes && !f.schemes.includes(u.protocol.slice(0, -1)) || f.ports && !f.ports.some(p => Array.isArray(p) ? port >= p[0] && port <= p[1] : port === p));
};
const changed = (f, [tab, info]) => !(f.tabId !== undefined && f.tabId !== tab || f.properties && !f.properties.some(p => p in info));

// ---- what is there everywhere

const text = (name, put) => {
  const l = put === undefined || put === null ? [] : Array.isArray(put) ? put : [put]; if (l.length > 9) return undefined;
  name = String(name).toLowerCase();
  const own = { '@@extension_id': id, '@@ui_locale': language.replace('-', '_'), '@@bidi_dir': 'ltr', '@@bidi_reversed_dir': 'rtl', '@@bidi_start_edge': 'left', '@@bidi_end_edge': 'right' };
  if (Object.hasOwn(own, name)) return own[name]; if (!Object.hasOwn(texts, name)) return '';
  return texts[name].replace(/\$(\$|[1-9])/g, (_, c) => c === '$' ? '$' : l[c - 1] === undefined ? '' : String(l[c - 1]));
};
const i18n = {
  getMessage: text, getUILanguage: () => language,
  getAcceptLanguages: own(() => [...G.navigator.languages]),
  detectLanguage: own(() => { throw new Error('Graviton cannot tell languages apart.'); }),
};
Object.assign(runtime, {
  id, getManifest: () => copy(manifest), getURL: p => base + String(p).replace(/^\/+/, ''),
  sendMessage(...l) { const cb = split(l), [to, m, how] = toWhom(l); if (m === undefined && !l.length) throw new TypeError('There is no message'); return settle(ask('runtime.sendMessage', [to ?? null, m === undefined ? null : m, how ?? null], !!cb), cb); },
  connect(a, b) { return isId(a) ? connect('runtime.connect', a ?? null, b) : connect('runtime.connect', null, a); },
});
some(runtime, 'runtime', 'onMessage onConnect');
const area = name => {
  const o = group('storage.' + name, 'set remove clear getBytesInUse getKeys setAccessLevel');
  // Values that are missing are those that stand there as an object.
  o.get = call('storage.' + name + '.get', k => [k === undefined ? null : k]);
  o.onChanged = new Event('storage.' + name + '.onChanged');
  return o;
};
// Scripts of the user can send messages, if the extension wants that, and nothing else.
if (kind === 'user') {
  if (about.messages) { const { sendMessage, connect } = runtime, o = { id, sendMessage, connect }; Object.defineProperty(o, 'lastError', Object.getOwnPropertyDescriptor(runtime, 'lastError')); Object.defineProperty(G, 'chrome', { value: { runtime: o }, writable: true, enumerable: true, configurable: true }); }
  return news;
}
// A page may talk to the extensions that want to hear from it, each of which adds itself to those before it.
if (kind === 'outer') {
  const at = G.chrome?.runtime ?? {}, had = { ...at, e: Object.getOwnPropertyDescriptor(at, 'lastError')?.get }, lastly = Object.getOwnPropertyDescriptor(runtime, 'lastError').get;
  for (const k of ['sendMessage', 'connect']) at[k] = (...l) => {
    if (typeof l[0] !== 'string') throw new TypeError(`chrome.runtime.${k}() called from a webpage must specify an Extension ID (string) for its first argument.`);
    if (l[0] !== id && had[k]) return had[k](...l); if (k === 'connect') return runtime.connect(l[0], l[1]);
    const cb = split(l); if (l.length < 2) l.push(undefined, undefined); else if (l.length < 3) l.push(undefined); return cb ? runtime.sendMessage(...l, cb) : runtime.sendMessage(...l);
  };
  Object.defineProperty(at, 'lastError', { configurable: true, enumerable: true, get: () => lastly() ?? had.e?.() });
  if (!G.chrome) Object.defineProperty(G, 'chrome', { value: { runtime: at }, writable: true, enumerable: true, configurable: true });
  return news;
}
const storage = { local: area('local'), sync: area('sync'), session: area('session'), managed: area('managed') };
some(storage, 'storage', 'onChanged');
storage.local.QUOTA_BYTES = storage.session.QUOTA_BYTES = 10485760;
Object.assign(storage.sync, { QUOTA_BYTES: 102400, QUOTA_BYTES_PER_ITEM: 8192, MAX_ITEMS: 512, MAX_WRITE_OPERATIONS_PER_HOUR: 1800, MAX_WRITE_OPERATIONS_PER_MINUTE: 120 });
storage.AccessLevel = { TRUSTED_CONTEXTS: 'TRUSTED_CONTEXTS', TRUSTED_AND_UNTRUSTED_CONTEXTS: 'TRUSTED_AND_UNTRUSTED_CONTEXTS' };
const extension = { inIncognitoContext: false };
const chrome = { runtime, i18n, extension };
// Parts that need a right can be granted later, too.
let rights = new Set(about.rights);
const parts = [], there = new Set();
if (kind === 'content' || kind === 'page') chrome.dom = { openOrClosedShadowRoot: e => N.shade(e) };
// Only in the pages of the extension: scripts in web pages have to send a message.
if (kind === 'page') G.navigator.clipboard.readText = () => ask('clipboard.read', []).then(t => t || '', e => { throw new G.DOMException(e.message, 'NotAllowedError'); });
// `as`: what it is called, if not like the right.
const part = (name, make, as = name) => parts.push([name, make, as]);
const grow = () => { for (const [right, make, k] of parts) if (rights.has(right) && !there.has(k === 'system' ? right : k)) { there.add(k === 'system' ? right : k); Object.defineProperty(chrome, k, { value: make(), writable: true, enumerable: true, configurable: true }); } };
let started = () => { };
part('storage', () => storage);

// ---- what only the extension's own pages and its background script have

if (inside) {
  Object.assign(runtime, group('runtime', 'getPlatformInfo openOptionsPage setUninstallURL getContexts requestUpdateCheck'), {
    reload() { say({ do: 'runtime.reload', args: [] }); },
    OnInstalledReason: { INSTALL: 'install', UPDATE: 'update', CHROME_UPDATE: 'chrome_update', SHARED_MODULE_UPDATE: 'shared_module_update' },
    ContextType: { TAB: 'TAB', POPUP: 'POPUP', BACKGROUND: 'BACKGROUND', OFFSCREEN_DOCUMENT: 'OFFSCREEN_DOCUMENT', SIDE_PANEL: 'SIDE_PANEL', DEVELOPER_TOOLS: 'DEVELOPER_TOOLS' },
    PlatformOs: { MAC: 'mac', WIN: 'win', ANDROID: 'android', CROS: 'cros', LINUX: 'linux', OPENBSD: 'openbsd' },
  });
  some(runtime, 'runtime', 'onInstalled onStartup onSuspend onSuspendCanceled onUpdateAvailable onMessageExternal onConnectExternal onUserScriptMessage onUserScriptConnect');
  Object.assign(extension, { getViews: () => [], getBackgroundPage: () => null, isAllowedIncognitoAccess: own(() => false), isAllowedFileSchemeAccess: own(() => false) });

  const tabs = chrome.tabs = some(group('tabs', 'query get getCurrent create update remove reload duplicate goBack goForward highlight move group ungroup setZoom getZoom captureVisibleTab detectLanguage discard'), 'tabs', 'onCreated onUpdated onActivated onRemoved onHighlighted onMoved onReplaced onAttached onDetached onZoomChange');
  tabs.TAB_ID_NONE = -1; tabs.TabStatus = { UNLOADED: 'unloaded', LOADING: 'loading', COMPLETE: 'complete' };
  tabs.sendMessage = call('tabs.sendMessage', (tab, m, how) => [tab, m === undefined ? null : m, how ?? null]);
  tabs.connect = (tab, how) => connect('tabs.connect', tab, how);
  chrome.windows = some(group('windows', 'get getCurrent getLastFocused getAll create update remove'), 'windows', 'onCreated onRemoved onFocusChanged onBoundsChanged');
  Object.assign(chrome.windows, { WINDOW_ID_NONE: -1, WINDOW_ID_CURRENT: -2 });

  part('scripting', () => {
    // A function goes there as its text, and what it gets as JSON.
    const script = d => {
      if (!d || typeof d !== 'object') throw new TypeError('What to run is missing');
      const { func, args, ...o } = d;
      if (func !== undefined) { if (typeof func !== 'function') throw new TypeError('func has to be a function'); o.code = '(' + source.call(func) + ')(...' + write(args ?? []) + ')'; }
      return [o];
    };
    const o = group('scripting', 'insertCSS removeCSS registerContentScripts getRegisteredContentScripts unregisterContentScripts updateContentScripts');
    o.executeScript = call('scripting.executeScript', script);
    o.ExecutionWorld = { ISOLATED: 'ISOLATED', MAIN: 'MAIN' }; o.StyleOrigin = { AUTHOR: 'AUTHOR', USER: 'USER' };
    return o;
  });
  if (manifest.action) {
    const action = chrome.action = some(group('action', 'setTitle getTitle setBadgeText getBadgeText setBadgeBackgroundColor getBadgeBackgroundColor setBadgeTextColor getBadgeTextColor setPopup getPopup enable disable isEnabled openPopup getUserSettings'), 'action', 'onClicked onUserSettingsChanged');
    // Pictures are files of the extension, or what a canvas has given.
    const pixels = d => ({ width: d.width, height: d.height, data: G.btoa(Array.from(d.data, b => String.fromCharCode(b)).join('')) });
    const file = p => { const u = new G.URL(String(p), G.document ? G.document.baseURI : G.location.href).href; return u.startsWith(base) ? decodeURIComponent(u.slice(base.length)) : p; };
    // An address is seen from the script or page that says it.
    action.setIcon = call('action.setIcon', d => { const o = { ...d }, i = o.imageData, p = o.path; if (p) o.path = typeof p === 'object' ? Object.fromEntries(Object.entries(p).map(([k, v]) => [k, file(v)])) : file(p); if (i) o.imageData = 'data' in i ? { [i.width]: pixels(i) } : Object.fromEntries(Object.entries(i).map(([k, v]) => [k, pixels(v)])); return [o]; });
  }
  part('alarms', () => some(group('alarms', 'create get getAll clear clearAll'), 'alarms', 'onAlarm'));
  part('contextMenus', () => {
    const m = some(group('contextMenus', 'update remove removeAll'), 'contextMenus', 'onClicked'); let made = 0;
    m.create = (o, cb) => { const p = { ...o }; p.id ??= ++made; if (typeof p.onclick === 'function') throw new Error('Extensions using event pages or Service Workers cannot pass an onclick parameter to chrome.contextMenus.create. Instead, use the chrome.contextMenus.onClicked event.'); const r = ask('contextMenus.create', [p]); settle(r, cb || (() => { })); return p.id; };
    Object.assign(m, { ACTION_MENU_TOP_LEVEL_LIMIT: 6, ItemType: { NORMAL: 'normal', CHECKBOX: 'checkbox', RADIO: 'radio', SEPARATOR: 'separator' }, ContextType: Object.fromEntries('all page frame selection link editable image video audio launcher browser_action page_action action'.split(' ').map(c => [c.toUpperCase(), c])) });
    return m;
  });
  part('webNavigation', () => some(group('webNavigation', 'getFrame getAllFrames'), 'webNavigation', 'onBeforeNavigate onCommitted onDOMContentLoaded onCompleted onErrorOccurred onHistoryStateUpdated onReferenceFragmentUpdated onCreatedNavigationTarget onTabReplaced'));
  const net = () => {
    const o = some(group('declarativeNetRequest', 'updateDynamicRules getDynamicRules updateSessionRules getSessionRules updateEnabledRulesets getEnabledRulesets updateStaticRules getDisabledRuleIds getAvailableStaticRuleCount getMatchedRules setExtensionActionOptions isRegexSupported testMatchOutcome'), 'declarativeNetRequest', 'onRuleMatchedDebug');
    const words = l => Object.fromEntries(l.split(' ').map(t => [t.replace(/([a-z])([A-Z])/g, '$1_$2').toUpperCase(), t]));
    return Object.assign(o, {
      DYNAMIC_RULESET_ID: '_dynamic', SESSION_RULESET_ID: '_session', GUARANTEED_MINIMUM_STATIC_RULES: 30000, MAX_NUMBER_OF_DYNAMIC_RULES: 30000, MAX_NUMBER_OF_SESSION_RULES: 5000, MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES: 30000,
      MAX_NUMBER_OF_UNSAFE_SESSION_RULES: 5000, MAX_NUMBER_OF_DYNAMIC_AND_SESSION_RULES: 30000, MAX_NUMBER_OF_REGEX_RULES: 1000, MAX_NUMBER_OF_STATIC_RULESETS: 100, MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: 50, MAX_GETMATCHEDRULES_CALLS_PER_INTERVAL: 20, GETMATCHEDRULES_QUOTA_INTERVAL: 10,
      RuleActionType: words('block redirect allow upgradeScheme modifyHeaders allowAllRequests'), HeaderOperation: words('append set remove'), DomainType: words('firstParty thirdParty'),
      RequestMethod: words('connect delete get head options patch post put other'), UnsupportedRegexReason: words('syntaxError memoryLimitExceeded'), ResourceType: kinds,
    });
  };
  const kinds = Object.fromEntries('main_frame sub_frame stylesheet script image font object xmlhttprequest ping csp_report media websocket webtransport webbundle other'.split(' ').map(t => [t.toUpperCase(), t]));
  part('declarativeNetRequest', net); part('declarativeNetRequestWithHostAccess', net, 'declarativeNetRequest');
  part('webRequest', () => {
    // The browser hears of the filter as a part of the name, so that it says only what somebody wants to know.
    class Watch {
      #name; #l = new Map();
      constructor(name) { this.#name = name; }
      addListener(f, filter, extra = []) {
        if (typeof f !== 'function') throw new TypeError('The listener has to be a function');
        if (!filter || !Array.isArray(filter.urls)) throw new TypeError('webRequest needs a filter with "urls"');
        if (this.#l.has(f)) return;
        if (extra.includes('blocking')) throw new Error("You do not have permission to use blocking webRequest listeners. Be sure to declare the webRequestBlocking permission in your manifest. Note that webRequestBlocking is only allowed for ExtensionInstallForcelist.");
        const { urls, types, tabId } = filter, name = 'webRequest.' + this.#name + '#' + write({ urls, types, tabId, extra });
        const e = events.get(name) || new Event(name), run = d => f(bytes(d)); this.#l.set(f, [e, run]); e.addListener(run);
      }
      removeListener(f) { const l = this.#l.get(f); if (l) { this.#l.delete(f); l[0].removeListener(l[1]); } }
      hasListener(f) { return this.#l.has(f); }
      hasListeners() { return this.#l.size > 0; }
    }
    const bytes = d => { for (const p of d.requestBody?.raw ?? []) if ('base64' in p) { p.bytes = Uint8Array.from(G.atob(p.base64), c => c.charCodeAt(0)).buffer; delete p.base64; } return d; };
    const o = { handlerBehaviorChanged: own(() => undefined), MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20, ResourceType: kinds };
    for (const k of 'onBeforeRequest onBeforeSendHeaders onSendHeaders onHeadersReceived onAuthRequired onBeforeRedirect onResponseStarted onCompleted onErrorOccurred'.split(' ')) o[k] = new Watch(k);
    return o;
  });
  part('userScripts', () => Object.assign(group('userScripts', 'register update unregister getScripts configureWorld getWorldConfigurations resetWorldConfiguration execute'), { ExecutionWorld: { MAIN: 'MAIN', USER_SCRIPT: 'USER_SCRIPT' } }));
  part('cookies', () => Object.assign(some(group('cookies', 'get getAll set remove getAllCookieStores'), 'cookies', 'onChanged'), {
    SameSiteStatus: { NO_RESTRICTION: 'no_restriction', LAX: 'lax', STRICT: 'strict', UNSPECIFIED: 'unspecified' },
    OnChangedCause: { EVICTED: 'evicted', EXPIRED: 'expired', EXPLICIT: 'explicit', EXPIRED_OVERWRITE: 'expired_overwrite', OVERWRITE: 'overwrite' },
  }));
  part('history', () => some(group('history', 'search getVisits addUrl deleteUrl deleteRange deleteAll'), 'history', 'onVisited onVisitRemoved'));
  part('topSites', () => group('topSites', 'get'));
  part('sessions', () => Object.assign(some(group('sessions', 'getRecentlyClosed getDevices restore'), 'sessions', 'onChanged'), { MAX_SESSION_RESULTS: 25 }));
  part('search', () => Object.assign(group('search', 'query'), { Disposition: { CURRENT_TAB: 'CURRENT_TAB', NEW_TAB: 'NEW_TAB', NEW_WINDOW: 'NEW_WINDOW' } }));
  part('bookmarks', () => some(group('bookmarks', 'get getChildren getRecent getTree getSubTree search create move update remove removeTree'), 'bookmarks', 'onCreated onRemoved onChanged onMoved onChildrenReordered onImportBegan onImportEnded'));
  part('idle', () => Object.assign(some(group('idle', 'queryState setDetectionInterval getAutoLockDelay'), 'idle', 'onStateChanged'), { IdleState: { ACTIVE: 'active', IDLE: 'idle', LOCKED: 'locked' } }));
  part('browsingData', () => group('browsingData', 'remove removeCache removeCookies removeHistory'));
  part('identity', () => Object.assign(some(group('identity', 'launchWebAuthFlow getAuthToken getProfileUserInfo getAccounts removeCachedAuthToken clearAllCachedAuthTokens'), 'identity', 'onSignInChanged'), {
    getRedirectURL: p => `https://${id}.chromiumapp.org/${String(p ?? '').replace(/^\/+/, '')}`,
  }));
  part('offscreen', () => Object.assign(group('offscreen', 'createDocument closeDocument hasDocument'), {
    Reason: Object.fromEntries('TESTING AUDIO_PLAYBACK IFRAME_SCRIPTING DOM_SCRAPING BLOBS DOM_PARSER USER_MEDIA DISPLAY_MEDIA WEB_RTC CLIPBOARD LOCAL_STORAGE WORKERS BATTERY_STATUS MATCH_MEDIA GEOLOCATION'.split(' ').map(r => [r, r])),
  }));
  part('sidePanel', () => some(group('sidePanel', 'open close setOptions getOptions setPanelBehavior getPanelBehavior'), 'sidePanel', 'onOpened onClosed'));
  // Everybody may ask about themselves.
  chrome.management = some(group('management', 'getSelf getAll get getPermissionWarningsById setEnabled uninstall uninstallSelf'), 'management', 'onInstalled onUninstalled onEnabled onDisabled');
  if (manifest.commands) chrome.commands = some(group('commands', 'getAll'), 'commands', 'onCommand');
  part('downloads', () => {
    const o = some(group('downloads', 'search pause resume cancel erase show showDefaultFolder open removeFile acceptDanger getFileIcon setUiOptions setShelfEnabled'), 'downloads', 'onCreated onChanged onErased onDeterminingFilename');
    const ask = call('downloads.download');
    // What only this page knows goes along as a whole.
    const whole = async d => {
      if (!String(d.url).startsWith('blob:')) return ask(d);
      const b = await (await G.fetch(d.url)).blob(), t = await new Promise((ok, no) => { const r = new G.FileReader(); r.onload = () => ok(r.result); r.onerror = () => no(r.error); r.readAsDataURL(b); });
      return ask({ ...d, url: t });
    };
    o.download = (...l) => { const cb = split(l), d = l[0]; if (!d || typeof d !== 'object') throw new TypeError('What to save is missing: { url: … }'); return settle(whole({ ...d }), cb); };
    return Object.assign(o, { State: { IN_PROGRESS: 'in_progress', INTERRUPTED: 'interrupted', COMPLETE: 'complete' }, FilenameConflictAction: { UNIQUIFY: 'uniquify', OVERWRITE: 'overwrite', PROMPT: 'prompt' } });
  });
  if (manifest.omnibox) {
    const o = chrome.omnibox = some(group('omnibox', 'setDefaultSuggestion'), 'omnibox', 'onInputStarted onInputChanged onInputEntered onInputCancelled onDeleteSuggestion');
    o.OnInputEnteredDisposition = { CURRENT_TAB: 'currentTab', NEW_FOREGROUND_TAB: 'newForegroundTab', NEW_BACKGROUND_TAB: 'newBackgroundTab' };
  }
  part('declarativeContent', () => {
    const make = (name, kind) => ({ [name]: class { constructor(o) { Object.assign(this, copy(o ?? {}), { instanceType: kind }); } } })[name];
    const pages = group('declarativeContent', 'addRules removeRules getRules');
    pages.removeRules = call('declarativeContent.removeRules', ids => [ids ?? null]); pages.getRules = call('declarativeContent.getRules', ids => [ids ?? null]);
    return { onPageChanged: pages, PageStateMatcher: make('PageStateMatcher', 'declarativeContent.PageStateMatcher'), ShowAction: make('ShowAction', 'declarativeContent.ShowAction'), ShowPageAction: make('ShowPageAction', 'declarativeContent.ShowPageAction'), SetIcon: make('SetIcon', 'declarativeContent.SetIcon'), RequestContentScript: make('RequestContentScript', 'declarativeContent.RequestContentScript') };
  });
  part('power', () => { const o = group('power', 'requestKeepAwake releaseKeepAwake reportActivity'), quiet = k => l => { o[k](l).catch(e => N.log('warn', e.message)); }; return { requestKeepAwake: quiet('requestKeepAwake'), releaseKeepAwake: quiet('releaseKeepAwake'), reportActivity: o.reportActivity, Level: { DISPLAY: 'display', SYSTEM: 'system' } }; });
  // Each part of `chrome.system` has a right of its own.
  for (const k of ['cpu', 'memory', 'display']) part('system.' + k, () => {
    const o = group('system.' + k, 'getInfo'), s = chrome.system ?? {}; if (k === 'display') some(o, 'system.display', 'onDisplayChanged');
    return Object.defineProperty(s, k, { value: o, enumerable: true, configurable: true });
  }, 'system');
  // What cannot be changed here says so in the way that Chrome does when somebody else decides about it.
  const fixed = value => ({ get: own(() => ({ value, levelOfControl: 'not_controllable' })), set: own(() => { throw new Error('Graviton does not let extensions change this setting.'); }), clear: own(() => undefined), onChange: new Event() });
  const settings = o => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, fixed(v)])), wants = k => [...manifest.permissions ?? [], ...manifest.optional_permissions ?? []].includes(k), none = async () => [];
  if (wants('privacy')) chrome.privacy = {
    network: settings({ networkPredictionEnabled: false, webRTCIPHandlingPolicy: 'default_public_interface_only' }), websites: settings({ thirdPartyCookiesAllowed: false, hyperlinkAuditingEnabled: false, referrersEnabled: true, doNotTrackEnabled: false, protectedContentEnabled: false, topicsEnabled: false, fledgeEnabled: false, adMeasurementEnabled: false, relatedWebsiteSetsEnabled: false }),
    services: settings({ alternateErrorPagesEnabled: false, autofillAddressEnabled: false, autofillCreditCardEnabled: false, autofillEnabled: false, passwordSavingEnabled: true, safeBrowsingEnabled: false, safeBrowsingExtendedReportingEnabled: false, searchSuggestEnabled: true, spellingServiceEnabled: false, translationServiceEnabled: false }),
    IPHandlingPolicy: { DEFAULT: 'default', DEFAULT_PUBLIC_AND_PRIVATE_INTERFACES: 'default_public_and_private_interfaces', DEFAULT_PUBLIC_INTERFACE_ONLY: 'default_public_interface_only', DISABLE_NON_PROXIED_UDP: 'disable_non_proxied_udp' },
  };
  if (wants('contentSettings')) {
    const one = v => ({ get: own(() => ({ setting: v })), set: own(() => { throw new Error('Graviton does not let extensions change this setting.'); }), clear: own(() => undefined), getResourceIdentifiers: own(() => []) });
    chrome.contentSettings = Object.fromEntries(Object.entries({ automaticDownloads: 'ask', autoVerify: 'allow', camera: 'block', clipboard: 'block', cookies: 'allow', images: 'allow', javascript: 'allow', location: 'block', microphone: 'block', notifications: 'block', popups: 'ask' }).map(([k, v]) => [k, one(v)]));
  }
  if (wants('fontSettings')) {
    const o = chrome.fontSettings = some({}, 'fontSettings', 'onFontChanged onDefaultFontSizeChanged onDefaultFixedFontSizeChanged onMinimumFontSizeChanged'), level = { levelOfControl: 'not_controllable' };
    const no = own(() => { throw new Error('Graviton does not let extensions change this setting.'); });
    Object.assign(o, { getFontList: own(() => []), getFont: own(() => ({ fontId: '', ...level })), getDefaultFontSize: own(() => ({ pixelSize: 16, ...level })), getDefaultFixedFontSize: own(() => ({ pixelSize: 13, ...level })), getMinimumFontSize: own(() => ({ pixelSize: 0, ...level })) });
    for (const k of ['Font', 'DefaultFontSize', 'DefaultFixedFontSize', 'MinimumFontSize']) { o['set' + k] = no; o['clear' + k] = own(() => undefined); }
  }
  // There are none here, so there are none to be found.
  if (wants('tabGroups')) chrome.tabGroups = Object.assign(some({ query: own(() => []) }, 'tabGroups', 'onCreated onMoved onRemoved onUpdated'), Object.fromEntries(['get', 'move', 'update'].map(k => [k, own(() => { throw new Error('Graviton has no groups of tabs.'); })])), { TAB_GROUP_ID_NONE: -1, Color: Object.fromEntries('grey blue red yellow green pink purple cyan orange'.split(' ').map(c => [c.toUpperCase(), c])) });
  if (wants('readingList')) chrome.readingList = Object.assign(some({ query: own(() => []) }, 'readingList', 'onEntryAdded onEntryRemoved onEntryUpdated'), Object.fromEntries(['addEntry', 'removeEntry', 'updateEntry'].map(k => [k, own(() => { throw new Error('Graviton has no reading list.'); })])));
  part('notifications', () => {
    const o = some(group('notifications', 'clear getAll getPermissionLevel'), 'notifications', 'onClicked onClosed onButtonClicked onPermissionLevelChanged onShowSettings');
    const named = l => typeof l[0] === 'string' ? l : [null, ...l];
    o.create = call('notifications.create', (...l) => named(l)); o.update = call('notifications.update');
    return o;
  });
  chrome.permissions = some(group('permissions', 'contains getAll request remove'), 'permissions', 'onAdded onRemoved');
}
if (kind === 'worker') {
  // It is a worker like any other here. What only service workers have is there as far as extensions use it.
  const none = async () => { };
  Object.assign(G, {
    skipWaiting: none, ServiceWorkerGlobalScope: G.WorkerGlobalScope || class { },
    clients: { claim: none, matchAll: async () => [], get: none, openWindow: async url => { await chrome.tabs.create({ url: String(url) }); return null; } },
    registration: { scope: base, active: { state: 'activated', scriptURL: String(G.location) }, installing: null, waiting: null, update: none, unregister: async () => false, addEventListener() { }, removeEventListener() { } },
  });
  // The browser may start it at any time, and always as if for the first.
  started = () => {
    for (const t of ['install', 'activate']) {
      const e = new G.Event(t); e.waitUntil = p => { Promise.resolve(p).catch(e => N.log('error', String(e && e.stack || e))); };
      G.dispatchEvent(e); if (typeof G['on' + t] === 'function') run(G['on' + t], [e]);
    }
    say({ ready: true });
  };
}
grow();
// Whoever builds an extension learns why something is not there. Asking whether it is does no harm.
const told = new Set();
const missing = (names, why) => { for (const k of names.split(' ')) if (!(k in chrome)) Object.defineProperty(chrome, k, { configurable: true, enumerable: false, get() { if (!told.has(k)) { told.add(k); N.log('warn', why(k)); } return undefined; }, set(value) { Object.defineProperty(chrome, k, { value, writable: true, enumerable: true, configurable: true }); } }); };
missing('storage alarms notifications contextMenus scripting webNavigation cookies history topSites sessions search bookmarks idle browsingData identity offscreen sidePanel declarativeNetRequest webRequest userScripts downloads declarativeContent power system', k => inside ? `chrome.${k} needs "${k}" in "permissions" of manifest.json.` : `chrome.${k} ${k === 'storage' ? 'needs "storage" in "permissions" of manifest.json.' : 'is not there for content scripts. Send a message to the background script, which can use it.'}`);
missing('commands', () => inside ? 'chrome.commands needs "commands" in manifest.json.' : 'chrome.commands is not there for content scripts. Send a message to the background script, which can use it.');
missing('action', () => inside ? 'chrome.action needs "action" in manifest.json.' : 'chrome.action is not there for content scripts. Send a message to the background script, which can use it.');
if (!inside) missing('tabs windows permissions management', k => `chrome.${k} is not there for content scripts. Send a message to the background script, which can use it.`);
missing('accessibilityFeatures audio browserAction certificateProvider contentSettings debugger desktopCapture devtools dns enterprise favicon fontSettings gcm input instanceID mdns_responder omnibox pageAction pageCapture printerProvider privacy processes proxy readingList tabCapture tabGroups tts ttsEngine types vpnProvider wallpaper webAuthenticationProxy webRequest', k => `chrome.${k} does not exist in Graviton.`);

Object.defineProperty(G, 'chrome', { value: chrome, writable: true, enumerable: true, configurable: true });
// What Chrome's own rules for extensions say as well: only files of the extension are run, no texts.
const no = () => { throw new EvalError("Refused to evaluate a string as JavaScript because 'unsafe-eval' is not allowed in extensions."); };
for (const f of [function () { }, async function () { }, function* () { }, async function* () { }]) {
  const p = Object.getPrototypeOf(f), C = p.constructor, value = new Proxy(C, { apply: no, construct: no });
  Object.defineProperty(p, 'constructor', { value, writable: false, configurable: false }); if (C === G.Function) G.Function = value;
}
G.eval = { eval() { no(); } }.eval;
N.noTexts();
return news;
})
