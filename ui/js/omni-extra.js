'use strict';
// Address bar extras: SSL/certificate details popover on the leading icon, and search suggestions.
(function () {
  const omni = document.getElementById('omnibox');
  const omniWrap = document.getElementById('omnibox-wrap');
  const lead = document.getElementById('omni-leading');
  if (!omni || !omniWrap || !lead || !window.graviton) return;

  const icons = window.NTICONS || { icon: () => '' };
  const rawInvoke = (ch, p) => (ch === 'search:suggest' && invokeHook ? invokeHook(ch, p) : window.graviton.invoke(ch, p));
  const on = (ch, fn) => window.graviton.on(ch, fn);
  const invoke = rawInvoke;

  let invokeHook = null;
  let curNav = { id: null, url: '' };
  let curTabs = [];

  function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  }
  function iconSpan(name, cls) {
    const s = el('span', cls || '');
    s.innerHTML = icons.icon(name);
    return s;
  }

  // ---------------------------------------------------------------- SSL popover

  const pop = el('div', 'ssl-pop');
  pop.id = 'ssl-pop';
  pop.setAttribute('data-over', '');
  pop.hidden = true;
  pop.setAttribute('role', 'dialog');
  pop.setAttribute('aria-label', 'Connection security');
  document.body.appendChild(pop);

  let sslOpen = false;
  let sslSeq = 0;
  let sslInfo = null;
  let revokedNotice = false;

  function currentUrl() {
    if (curNav.url) return curNav.url;
    return (window.NT && window.NT.S && window.NT.S.nav && window.NT.S.nav.url) || '';
  }

  function placeSsl() {
    if (!sslOpen) return;
    pop.style.left = '8px';
    pop.style.top = '8px';
    const r = lead.getBoundingClientRect();
    const w = pop.offsetWidth || 392;
    const h = pop.offsetHeight || 300;
    const left = Math.max(8, Math.min(r.left - 2, window.innerWidth - w - 8));
    const top = Math.max(8, Math.min(r.bottom + 8, window.innerHeight - h - 8));
    pop.style.left = left + 'px';
    pop.style.top = top + 'px';
  }

  function addRow(parent, label, build) {
    const row = el('div', 'ssl-row');
    row.appendChild(el('div', 'ssl-k', label));
    const v = el('div', 'ssl-v');
    build(v);
    row.appendChild(v);
    parent.appendChild(row);
  }

  function alpnLabel(alpn) {
    if (alpn === 'h2') return 'HTTP/2';
    if (alpn === 'http/1.1') return 'HTTP/1.1';
    return alpn || '';
  }

  function renderSsl(info) {
    sslInfo = info || null;
    pop.replaceChildren();
    // Without an answer nothing is known: only the browser says that a page is one of its own.
    const state = (info && info.state) || 'unknown';
    // Also when the popover is opened again: until the site is loaded anew, what is shown came with that certificate.
    const revoked = (revokedNotice || state === 'revoked-cert') && info && info.host;
    const head = el('div', 'ssl-head');
    let badgeCls = 'is-neutral', ic = 'shield', title = 'Internal or local page', sub = currentUrl();
    if (revoked) {
      badgeCls = 'is-warn'; ic = 'alert'; title = 'Certificate bypass removed';
      sub = 'This site will be checked normally on its next connection.';
    } else if (state === 'checking' || state === 'unknown') {
      title = state === 'checking' ? 'Checking connection…' : 'Connection details are not available';
    } else if (state === 'other') {
      title = 'No connection to a website';
    } else if (state === 'secure') {
      badgeCls = 'is-secure'; ic = 'lock'; title = 'Connection is secure';
      sub = (info && info.origin) || sub;
    } else if (state === 'bypassed-cert') {
      badgeCls = 'is-warn'; ic = 'alert'; title = 'Certificate warning bypassed';
      sub = (info && info.origin) || sub;
    } else if (state === 'insecure-http') {
      badgeCls = 'is-warn'; ic = 'alert'; title = 'Connection is not secure';
      sub = (info && info.origin) || sub;
    }
    head.appendChild(iconSpan(ic, 'ssl-badge ' + badgeCls));
    const ht = el('div', 'ssl-head-text');
    ht.appendChild(el('div', 'ssl-title', title));
    if (sub) ht.appendChild(el('div', 'ssl-sub', sub));
    head.appendChild(ht);
    pop.appendChild(head);

    if (revoked) {
      pop.appendChild(el('div', 'ssl-note', 'You stopped bypassing this site’s certificate warning. Reload to check its certificate again.'));
      const actions = el('div', 'ssl-actions');
      const reloadBtn = el('button', 'ssl-btn primary', 'Reload site');
      reloadBtn.type = 'button';
      reloadBtn.addEventListener('click', (e) => { e.stopPropagation(); closeSsl(); invoke('nav:action', { action: 'reload' }); });
      actions.appendChild(reloadBtn);
      pop.appendChild(actions);
      placeSsl();
      return;
    }

    if (state === 'bypassed-cert') {
      pop.appendChild(el('div', 'ssl-note', 'You chose to continue to this site despite its certificate warning for this browser session.'));
      const actions = el('div', 'ssl-actions');
      const stopBtn = el('button', 'ssl-btn primary', 'Stop bypassing for this site');
      stopBtn.type = 'button';
      stopBtn.id = 'ssl-revoke-btn';
      const reloadBtn = el('button', 'ssl-btn', 'Reload');
      reloadBtn.type = 'button';
      stopBtn.addEventListener('click', async (e) => {
        e.stopPropagation();
        if (stopBtn.disabled) return;
        stopBtn.disabled = true;
        stopBtn.textContent = 'Removing…';
        try {
          await window.graviton.invoke('security:revokeCert', { url: (sslInfo && sslInfo.url) || currentUrl() });
        } catch (_) { /* refresh either way */ }
        if (!sslOpen) return;
        revokedNotice = true;
        await refreshSsl();
      });
      reloadBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        closeSsl();
        invoke('nav:action', { action: 'reload' });
      });
      actions.appendChild(stopBtn);
      actions.appendChild(reloadBtn);
      pop.appendChild(actions);
    } else if (state === 'insecure-http') {
      pop.appendChild(el('div', 'ssl-note', 'Information you send or receive on this site is not encrypted.'));
    } else if (state === 'internal' || state === 'local') {
      pop.appendChild(el('div', 'ssl-note', state === 'local'
        ? 'This is a file on this computer. Its contents are not sent over an encrypted connection.'
        : 'This is a built-in page of Graviton, not a connection to a remote website.'));
    } else if (state === 'other') {
      pop.appendChild(el('div', 'ssl-note', 'This address is not a connection to a website. What it shows may have been put there by another page.'));
    }

    const tls = info && info.tls;
    const showCerts = (state === 'secure' || state === 'bypassed-cert') && !revokedNotice;
    if (showCerts && tls && typeof tls === 'object' && (tls.sha256 || tls.subjectCn || tls.version)) {
      const sec = el('div', 'ssl-sec');
      sec.appendChild(el('div', 'ssl-sec-head', 'Certificate details'));
      addRow(sec, 'Issued to', (v) => {
        v.appendChild(el('div', '', tls.subjectCn || '(no common name)'));
        if (tls.subjectOrg) v.appendChild(el('div', 'ssl-muted', tls.subjectOrg));
        const names = [...(Array.isArray(tls.dnsNames) ? tls.dnsNames : []), ...(Array.isArray(tls.ipAddrs) ? tls.ipAddrs : [])];
        if (names.length) {
          const preview = names.slice(0, 2).join(', ') + (names.length > 2 ? ` +${names.length - 2} more` : '');
          v.appendChild(el('div', 'ssl-muted', preview));
          const list = el('div', 'ssl-san-list');
          list.hidden = true;
          names.forEach((n) => list.appendChild(el('div', 'ssl-san', n)));
          const toggle = el('button', 'ssl-san-toggle', `Show all ${names.length} names`);
          toggle.type = 'button';
          toggle.setAttribute('aria-expanded', 'false');
          toggle.addEventListener('click', (e) => {
            e.stopPropagation();
            list.hidden = !list.hidden;
            toggle.textContent = list.hidden ? `Show all ${names.length} names` : 'Hide names';
            toggle.setAttribute('aria-expanded', String(!list.hidden));
            placeSsl();
          });
          v.appendChild(toggle);
          v.appendChild(list);
        }
      });
      addRow(sec, 'Issued by', (v) => {
        v.appendChild(el('div', '', tls.issuerCn || tls.issuerOrg || 'Unknown issuer'));
        if (tls.issuerOrg && tls.issuerOrg !== tls.issuerCn) v.appendChild(el('div', 'ssl-muted', tls.issuerOrg));
        if (Number(tls.chainLen) > 1 && tls.rootCn) v.appendChild(el('div', 'ssl-muted', `Root: ${tls.rootCn}`));
      });
      addRow(sec, 'Validity', (v) => {
        v.appendChild(el('div', '', `Valid until ${tls.notAfter || 'unknown'}`));
        v.appendChild(el('div', 'ssl-muted', `Valid from ${tls.notBefore || 'unknown'}`));
      });
      addRow(sec, 'Encryption', (v) => {
        const parts = [tls.version, tls.cipher, alpnLabel(tls.alpn)].filter(Boolean);
        v.appendChild(el('div', '', parts.join(' · ') || 'Encrypted connection'));
      });
      if (tls.sha256) {
        addRow(sec, 'Certificate fingerprint (SHA-256)', (v) => {
          v.classList.add('ssl-fp');
          v.textContent = tls.sha256;
        });
      }
      pop.appendChild(sec);
      if (Number(tls.chainLen) > 1) {
        const foot = el('div', 'ssl-foot');
        // Not all of them need to be part of what was verified.
        foot.appendChild(el('span', '', `${Number(tls.chainLen)} certificates sent by the site`));
        const copy = el('button', '', 'Copy fingerprint');
        copy.type = 'button';
        copy.addEventListener('click', (e) => {
          e.stopPropagation();
          invoke('clipboard:write', { text: tls.sha256 });
          copy.textContent = 'Copied';
        });
        foot.appendChild(copy);
        pop.appendChild(foot);
      }
    } else if (showCerts) {
      pop.appendChild(el('div', 'ssl-note', tls === null && info && info.state === 'bypassed-cert'
        ? 'Certificate details were not recorded for this connection yet.'
        : 'Certificate details will appear once a new secure connection is made in this session.'));
      if (tls && tls.version) {
        const sec = el('div', 'ssl-sec');
        addRow(sec, 'Encryption', (v) => v.appendChild(el('div', '', [tls.version, tls.cipher].filter(Boolean).join(' · '))));
        pop.appendChild(sec);
      }
    }
    placeSsl();
  }

  async function refreshSsl() {
    const my = ++sslSeq;
    const url = currentUrl();
    try {
      const info = await window.graviton.invoke('security:info', { url });
      if (!sslOpen || my !== sslSeq) return;
      if (currentUrl() !== url) { closeSsl(); return; }
      renderSsl(info);
    } catch (_) {
      if (!sslOpen || my !== sslSeq) return;
      renderSsl(null);
    }
  }

  function openSslPopover() {
    if (sslOpen) return;
    closeSuggest();
    sslOpen = true;
    revokedNotice = false;
    pop.hidden = false;
    // Immediate placeholder while backend reads its TLS cache. It claims nothing: the address alone does not say whether a connection is secure.
    renderSsl({ state: 'checking', origin: currentUrl(), tls: null });
    refreshSsl();
  }

  function closeSsl() {
    if (!sslOpen) return;
    sslOpen = false;
    sslSeq++;
    pop.hidden = true;
  }

  lead.addEventListener('mousedown', (e) => { e.stopPropagation(); });
  lead.addEventListener('click', (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (sslOpen) closeSsl(); else openSslPopover();
  });
  pop.addEventListener('mousedown', (e) => { e.stopPropagation(); });
  pop.addEventListener('click', (e) => { e.stopPropagation(); });

  // ---------------------------------------------------------------- Search suggestions

  const dd = el('div', 'omni-suggest');
  dd.id = 'omni-suggest';
  dd.setAttribute('data-over', '');
  dd.hidden = true;
  dd.setAttribute('role', 'listbox');
  dd.setAttribute('aria-label', 'Search suggestions');
  document.body.appendChild(dd);

  const ENGINE_NAMES = { duckduckgo: 'DuckDuckGo', google: 'Google', bing: 'Bing', brave: 'Brave', startpage: 'Startpage', ecosia: 'Ecosia', custom: 'Custom' };
  const FILE_TLDS = new Set(['js', 'ts', 'css', 'json', 'html', 'htm', 'py', 'rs', 'pdf', 'zip', 'png', 'jpg', 'jpeg', 'gif', 'mp3', 'mp4', 'txt', 'md', 'xml', 'csv']);
  let ddOpen = false;
  let ddItems = [];
  let activeIdx = 0;
  let origTyped = '';
  let arrowed = false;
  let seq = 0;
  let debounceTimer = null;
  let engineCur = 'duckduckgo';
  let engineMap = {};
  let lastMouse = [-1, -1];

  window.graviton.invoke('settings:engines', {}).then((d) => {
    if (d) {
      engineMap = d.engines || {};
      engineCur = d.current || engineCur;
    }
  }).catch(() => {});

  function curEngineId() {
    const s = window.NT && window.NT.S && window.NT.S.settings;
    return (s && s.searchEngine) || engineCur || 'duckduckgo';
  }
  function engineName() {
    const id = curEngineId();
    return (engineMap[id] && engineMap[id].name) || ENGINE_NAMES[id] || '';
  }
  function onlineAllowed() {
    const s = window.NT && window.NT.S && window.NT.S.settings;
    return !s || s.searchSuggestions !== false;
  }
  function inFindMode() {
    return omniWrap.classList.contains('findmode');
  }

  function looksLikeUrl(text) {
    const t = text.trim();
    if (!t || /\s/.test(t)) return false;
    if (/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) return true;
    if (/^(about|file|graviton|data|mailto):/i.test(t)) return true;
    if (/^(\d{1,3}\.){3}\d{1,3}(:\d+)?(\/\S*)?$/.test(t)) return true;
    if (/^localhost(:\d+)?(\/\S*)?$/i.test(t)) return true;
    if (/^\[[0-9a-f:]+\](:\d+)?(\/\S*)?$/i.test(t)) return true;
    const host = t.split(/[/?#]/)[0].split(':')[0];
    const tld = host.split('.').pop().toLowerCase();
    if (FILE_TLDS.has(tld)) return false;
    return /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+(:[0-9]{1,5})?(\/\S*)?$/i.test(t);
  }

  function topItem(q) {
    const raw = q;
    const urlish = looksLikeUrl(q);
    const en = engineName();
    const label = urlish ? `Open ${raw}` : en ? `Search ${en} for ${raw}` : `Search for ${raw}`;
    return { kind: urlish ? 'url' : 'search', label, sub: '', url: raw, rawText: raw, raw: true, iconName: urlish ? 'globe' : 'search' };
  }

  function tabsSource() {
    if (curTabs.length) return curTabs;
    return (window.NT && window.NT.S && window.NT.S.tabs) || [];
  }

  function instantLocalItems(q) {
    const ql = q.toLowerCase();
    const out = [];
    const list = tabsSource().slice();
    const score = (t) => {
      const title = (t.title || '').toLowerCase(), url = (t.url || '').toLowerCase();
      if (title.startsWith(ql)) return 3;
      if (url.startsWith(ql)) return 2;
      return 1;
    };
    list.sort((a, b) => score(b) - score(a));
    for (const t of list) {
      const url = t.url || '', title = t.title || '';
      if (!url || url.startsWith('graviton://')) continue;
      if (!url.toLowerCase().includes(ql) && !title.toLowerCase().includes(ql)) continue;
      if (url === curNav.url && q === curNav.url) continue;
      out.push({ kind: 'tab', label: title || url, sub: url, url, raw: false, iconName: 'tab' });
      if (out.length >= 5) break;
    }
    return out;
  }

  function placeSuggest() {
    if (!ddOpen) return;
    const rw = omniWrap.getBoundingClientRect();
    const r = omni.getBoundingClientRect();
    const width = Math.max(280, Math.max(rw.width, r.width));
    const maxW = Math.max(200, window.innerWidth - 16);
    const w = Math.min(width, maxW);
    const left = Math.max(8, Math.min(rw.left, window.innerWidth - w - 8));
    dd.style.width = w + 'px';
    dd.style.left = left + 'px';
    dd.style.top = '8px';
    const h = dd.offsetHeight || 200;
    const top = Math.max(8, Math.min(rw.bottom + 6, window.innerHeight - h - 8));
    dd.style.top = top + 'px';
  }

  // Highlight matched substring with real text nodes and <b> elements only — never innerHTML.
  function fillTitle(node, text, q) {
    const ql = q.trim().toLowerCase();
    const idx = ql ? text.toLowerCase().indexOf(ql) : -1;
    if (idx < 0 || idx > 60 || !ql) {
      node.textContent = text;
      return;
    }
    node.appendChild(document.createTextNode(text.slice(0, idx)));
    const b = el('b', '', text.slice(idx, idx + ql.length));
    node.appendChild(b);
    node.appendChild(document.createTextNode(text.slice(idx + ql.length)));
  }

  const TAGS = { search: 'Search', history: 'History', tab: 'Tab', url: 'Open', ext: 'Extension' };
  function renderItems(items, q) {
    ddItems = items;
    activeIdx = Math.max(0, Math.min(activeIdx, items.length - 1));
    dd.replaceChildren();
    items.forEach((it, i) => {
      const row = el('div', 'omni-item' + (i === activeIdx ? ' active' : ''));
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', String(i === activeIdx));
      row.dataset.idx = String(i);
      row.dataset.kind = it.kind;
      const icName = it.iconName || (it.kind === 'history' ? 'history' : it.kind === 'tab' ? 'tab' : it.kind === 'url' ? 'globe' : 'search');
      row.appendChild(iconSpan(icName, 'omni-ic'));
      const main = el('div', 'omni-main');
      const title = el('div', 'omni-title');
      if (it.kind === 'search' && !it.raw) fillTitle(title, it.label, q); else title.textContent = it.label;
      main.appendChild(title);
      if (it.sub && (it.kind === 'tab' || it.kind === 'history' || it.kind === 'ext')) main.appendChild(el('div', 'omni-sub', it.sub));
      row.appendChild(main);
      if (TAGS[it.kind]) row.appendChild(el('span', 'omni-tag', TAGS[it.kind]));

      row.addEventListener('mousedown', (e) => { e.preventDefault(); e.stopPropagation(); });
      row.addEventListener('click', (e) => { e.preventDefault(); e.stopPropagation(); activate(i); });
      row.addEventListener('mousemove', (e) => {
        if (lastMouse[0] === e.clientX && lastMouse[1] === e.clientY) return;
        lastMouse = [e.clientX, e.clientY];
        if (activeIdx !== i) { activeIdx = i; updateActiveClasses(); }
      });
      dd.appendChild(row);
    });
    if (!ddOpen) {
      ddOpen = true;
      dd.hidden = false;
    }
    placeSuggest();
  }

  function updateActiveClasses() {
    for (let i = 0; i < dd.children.length; i++) {
      const onNow = i === activeIdx;
      dd.children[i].classList.toggle('active', onNow);
      dd.children[i].setAttribute('aria-selected', String(onNow));
    }
    const activeEl = dd.children[activeIdx];
    if (activeEl && activeEl.scrollIntoView) activeEl.scrollIntoView({ block: 'nearest' });
  }

  function closeSuggest() {
    if (!ddOpen) return;
    if (told) { told = false; invoke('ext:typed', { text: '', no: 0 }); }
    ddOpen = false;
    seq++;
    clearTimeout(debounceTimer);
    dd.hidden = true;
  }

  function showFor(q, serverItems) {
    const top = topItem(q);
    let rest;
    if (serverItems) {
      const iconFor = { search: 'search', history: 'history', tab: 'tab' };
      rest = serverItems.slice(0, 7).map((it) => ({
        kind: it.kind || 'search',
        label: String(it.label || ''),
        sub: it.sub ? String(it.sub) : '',
        url: String(it.url || it.label || ''),
        raw: false,
        iconName: iconFor[it.kind] || 'search',
      })).filter((it) => it.label && it.url);
    } else {
      rest = instantLocalItems(q);
    }
    const keepLabel = arrowed && ddItems[activeIdx] ? ddItems[activeIdx].label : null;
    const next = [top, ...rest];
    if (keepLabel !== null) {
      const found = next.findIndex((x) => x.label === keepLabel);
      activeIdx = found >= 0 ? found : Math.min(activeIdx, next.length - 1);
    } else {
      activeIdx = 0;
    }
    renderItems(next, q);
  }

  function scheduleOnline(q) {
    clearTimeout(debounceTimer);
    if (!onlineAllowed()) return;
    if (q.length > 200) return;
    const mySeq = seq, rawAtSend = omni.value;
    debounceTimer = setTimeout(() => {
      if (!ddOpen || mySeq !== seq || omni.value !== rawAtSend || !onlineAllowed()) return;
      Promise.resolve(invoke('search:suggest', { q })).then((res) => {
        // Stale or superseded responses must never overwrite newer input or a closed dropdown.
        if (!ddOpen || mySeq !== seq || omni.value !== rawAtSend) return;
        const items = res && Array.isArray(res.items) ? res.items : [];
        showFor(q, items);
      }).catch(() => { /* offline or blocked: keep local items quietly */ });
    }, 180);
  }

  function beginFromInput() {
    if (inFindMode()) { closeSuggest(); return; }
    const q = omni.value.trim();
    if (!q) { closeSuggest(); return; }
    closeSsl();
    seq++;
    origTyped = omni.value;
    arrowed = false;
    activeIdx = 0;
    const w = wordOf(omni.value);
    if (w || told) invoke('ext:typed', { text: omni.value, no: seq });
    told = !!w;
    // What is meant for an extension does not go to a search engine.
    if (w) return showWord(w, []);
    showFor(omni.value, null);
    scheduleOnline(q);
  }

  // Some words hand what follows to an extension, which can say then what would fit.
  let words = [], told = false;
  const wordOf = (t) => { const m = /^\s*(\S+)\s/.exec(t); return m && words.find((w) => w.word.toLowerCase() === m[1].toLowerCase()); };
  const readWords = () => invoke('ext:words').then((l) => { words = l || []; });
  window.graviton.on('ui:exts', readWords);
  readWords();
  function showWord(w, items) {
    const q = arrowed ? origTyped : omni.value, text = q.trim().slice(w.word.length).trim();
    const top = { kind: 'ext', label: (w.hint || text || `Type something for ${w.name}`).replace(/%s/g, text), sub: w.name, url: q, rawText: q, raw: true, iconName: 'puzzle' };
    renderItems([top, ...items.map((i) => ({ kind: 'ext', label: i.label || i.text, sub: '', url: `${w.word} ${i.text}`, raw: false, iconName: 'puzzle' }))], q);
  }
  window.graviton.on('ui:omni', ({ no, items }) => {
    const w = wordOf(arrowed ? origTyped : omni.value);
    if (ddOpen && no === seq && w) readWords().then(() => { if (ddOpen && no === seq) showWord(w, items); });
  });

  function activate(i) {
    const it = ddItems[i];
    if (!it) return;
    const url = it.raw ? (it.rawText || origTyped) : it.url;
    // The extension hears of what was chosen, and not that nothing was.
    if (it.kind === 'ext') told = false;
    closeSuggest();
    if (!url) return;
    invoke('nav:goto', { url }).catch(() => {});
    omni.blur();
    // The page stays where it is, so nothing else would do this.
    if (it.kind === 'ext') window.NT.freshOmni();
  }

  omni.addEventListener('input', beginFromInput);
  omni.addEventListener('focus', () => {
    closeSsl();
    if (!inFindMode() && omni.value.trim()) beginFromInput();
  });
  omni.addEventListener('blur', () => {
    setTimeout(() => { if (document.activeElement !== omni) closeSuggest(); }, 120);
  });

  // Capture phase on the wrapper runs before renderer.js's target/bubble keydown handler.
  omniWrap.addEventListener('keydown', (e) => {
    if (inFindMode()) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      if (!ddOpen) {
        if (e.key === 'ArrowDown' && omni.value.trim()) {
          e.preventDefault(); e.stopPropagation();
          beginFromInput();
        }
        return;
      }
      if (!ddItems.length) return;
      e.preventDefault(); e.stopPropagation();
      if (!arrowed) { origTyped = omni.value; arrowed = true; }
      const dir = e.key === 'ArrowDown' ? 1 : -1;
      activeIdx = (activeIdx + dir + ddItems.length) % ddItems.length;
      const it = ddItems[activeIdx];
      omni.value = it.raw ? origTyped : (it.kind === 'tab' || it.kind === 'history' || it.kind === 'ext' ? it.url : it.label);
      updateActiveClasses();
    } else if (e.key === 'Enter') {
      if (ddOpen && ddItems.length) {
        e.preventDefault(); e.stopPropagation();
        activate(activeIdx);
      }
    } else if (e.key === 'Escape') {
      if (ddOpen) {
        e.preventDefault(); e.stopPropagation();
        const typedBefore = origTyped;
        const restore = arrowed;
        closeSuggest();
        if (restore && omni.value !== typedBefore) omni.value = typedBefore;
        arrowed = false;
      } else if (sslOpen) {
        e.preventDefault(); e.stopPropagation();
        closeSsl();
      }
    } else if (e.key === 'Tab' && ddOpen) {
      closeSuggest();
    }
  }, true);

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && sslOpen) {
      e.preventDefault(); e.stopPropagation();
      closeSsl();
    }
  }, true);

  document.addEventListener('mousedown', (e) => {
    if (sslOpen && !pop.contains(e.target) && !lead.contains(e.target)) closeSsl();
    if (ddOpen && !dd.contains(e.target) && !omniWrap.contains(e.target)) closeSuggest();
  });
  window.addEventListener('blur', () => { closeSuggest(); closeSsl(); });
  window.addEventListener('resize', () => { if (sslOpen) placeSsl(); if (ddOpen) placeSuggest(); });

  // Close on tab switch or URL navigation, not on loading progress of the same page.
  on('ui:nav', (d) => {
    if (!d) return;
    const changed = d.id !== curNav.id || d.url !== curNav.url;
    curNav = { id: d.id, url: d.url || '' };
    if (changed) { closeSsl(); closeSuggest(); }
  });
  on('ui:tabs', (d) => { if (d && Array.isArray(d.tabs)) curTabs = d.tabs; });

  window.NTOMNI = {
    closeAll() { closeSsl(); closeSuggest(); },
    closeSsl, closeSuggest, openSsl: openSslPopover,
    isSslOpen: () => sslOpen,
    isSuggestOpen: () => ddOpen,
    getItems: () => ddItems.map((it) => ({ kind: it.kind, label: it.label, url: it.url, sub: it.sub })),
    activeIndex: () => activeIdx,
    sslElement: () => pop,
    suggestElement: () => dd,
    setInvokeHook(fn) { invokeHook = typeof fn === 'function' ? fn : null; },
  };
})();
