'use strict';
// Full-page Settings view inside the browser chrome (covers #content with data-over,
// so the browser's own tabs, sidebar and address bar stay visible and clickable).
(function () {
  const $ = (sel, root) => (root || document).querySelector(sel);
  const { icon } = window.NTICONS;

  let openState = false;
  let chromeReady = false;
  let currentCat = 'general';
  let searchIndex = [];
  let results = [];
  let activeResult = 0;
  let lastQuery = '';
  let indexTimer = null;
  let flashTimer = null;
  let secFlashTimer = null;

  const CATS = [
    { id: 'general', label: 'General', ic: 'gear', desc: 'Appearance, startup, search engine and new-tab customization' },
    { id: 'privacy', label: 'Privacy & security', ic: 'shield', desc: 'Ads and trackers, cookies and site data, and password manager integration' },
    { id: 'extensions', label: 'Extensions', ic: 'puzzle', desc: 'Small programs that add something to Graviton or to websites, made like those for Chrome' },
    { id: 'performance', label: 'Performance', ic: 'zap', desc: 'Sleeping background tabs and memory limits' },
    { id: 'downloads', label: 'Downloads', ic: 'download', desc: 'Where downloaded files are saved' },
    { id: 'videos', label: 'Videos & sound', ic: 'volume', desc: 'Video decoding and playback preferences' },
    { id: 'updates', label: 'Updates & About', ic: 'sparkle', desc: 'Browser updates, version details and diagnostics' },
  ];
  const GROUPS = {
    general: ['appearance', 'startup', 'quicklinks', 'categories'],
    privacy: ['blocking', 'data', 'pass'],
    extensions: ['extensions', 'build'],
    performance: ['memory'],
    downloads: ['downloads'],
    videos: ['videos'],
    updates: ['updates', 'about'],
  };
  const ALIASES = { 'quick-links': 'quicklinks', 'newtab': 'quicklinks', 'tabs': 'memory', 'security': 'privacy' };

  // Synonyms add extra needles for a query token; rows themselves only ever come from the DOM.
  const SYNONYMS = {
    extension: ['extensions', 'chrome', 'developer'],
    extensions: ['extension', 'chrome', 'developer'],
    addon: ['extensions'],
    addons: ['extensions'],
    plugin: ['extensions'],
    plugins: ['extensions'],
    developer: ['extensions', 'folder', 'example'],
    password: ['pass', 'login', 'proton', 'vault'],
    passwords: ['pass', 'login', 'proton', 'vault'],
    pass: ['password', 'login', 'proton', 'vault'],
    login: ['pass', 'password', 'sign in', 'proton'],
    logins: ['pass', 'password', 'sign in', 'proton'],
    vault: ['pass', 'proton', 'password'],
    ram: ['memory', 'suspend', 'sleep'],
    memory: ['ram', 'suspend', 'sleep'],
    sleep: ['suspend', 'sleeping', 'idle', 'tabs'],
    sleeping: ['sleep', 'suspend', 'idle'],
    suspend: ['sleep', 'sleeping', 'memory', 'idle'],
    hibernate: ['suspend', 'sleep', 'tabs'],
    cookie: ['cookies', 'site data', 'tracking'],
    cookies: ['cookie', 'site data', 'tracking'],
    cache: ['clear on exit', 'clear cache'],
    history: ['clear on exit', 'clear history'],
    update: ['updates', 'version', 'restart'],
    updates: ['update', 'version', 'restart'],
    version: ['update', 'about', 'graviton'],
    restart: ['update', 'ready'],
    engine: ['search engine', 'duckduckgo', 'custom engine'],
    google: ['search engine', 'engine'],
    search: ['search engine', 'custom engine', 'suggestions'],
    suggestion: ['search suggestions', 'autocomplete'],
    suggestions: ['search suggestions', 'autocomplete'],
    autocomplete: ['suggestions', 'search'],
    dark: ['theme', 'websites', 'appearance'],
    theme: ['liquid', 'galaxy', 'appearance'],
    light: ['theme', 'websites', 'appearance'],
    color: ['accent color', 'theme'],
    download: ['downloads', 'folder'],
    downloads: ['download', 'folder'],
    folder: ['downloads', 'files', 'data folder'],
    filter: ['filter list', 'adblock', 'blocker'],
    filters: ['filter list', 'adblock', 'blocker'],
    ad: ['adblock', 'ads', 'blocker'],
    ads: ['adblock', 'ad', 'blocker'],
    blocker: ['adblock', 'filter list', 'ads'],
    adblock: ['blocker', 'filter list', 'ads'],
    video: ['videos', 'vp9', 'av1', 'codec'],
    videos: ['video', 'vp9', 'av1'],
    ffmpeg: ['video', 'av1', 'vp9', 'h.264', 'codec'],
    av1: ['vp9', 'h.264', 'video', 'codec'],
    codec: ['vp9', 'av1', 'video'],
    startup: ['reopen', 'restore', 'session'],
    session: ['restore', 'reopen', 'startup'],
    restore: ['startup', 'reopen', 'session'],
    shortcut: ['quick link', 'new-tab'],
    shortcuts: ['quick link', 'new-tab'],
    link: ['quick link', 'new-tab'],
    links: ['quick link', 'new-tab'],
    category: ['categories', 'waste'],
    categories: ['category', 'waste'],
    privacy: ['blocking', 'tracking', 'cookies', 'adblock'],
    zoom: ['interface size', 'page zoom'],
    scale: ['interface size', 'zoom'],
  };

  function switchRow(label, checked, onchange, sub) {
    const row = document.createElement('div');
    row.className = 'set-row';
    row.innerHTML = `
      <div class="grow">${label}${sub ? `<span class="sub">${sub}</span>` : ''}</div>
      <label class="switch"><input type="checkbox" ${checked ? 'checked' : ''}><span class="track"></span></label>`;
    row.querySelector('input').addEventListener('change', (e) => onchange(e.target.checked));
    return row;
  }

  /** A site that is an exception to something, and a button to make it none. */
  function siteRow(text, button, onclick) {
    const row = document.createElement('div');
    row.className = 'set-row';
    row.innerHTML = '<div class="grow"></div><button class="btn sm"></button>';
    [row.firstChild.textContent, row.lastChild.textContent] = [text, button];
    row.lastChild.addEventListener('click', onclick);
    return row;
  }

  function selectRow(label, options, value, onchange, sub) {
    const row = document.createElement('div');
    row.className = 'set-row';
    row.innerHTML = `
      <div class="grow">${label}${sub ? `<span class="sub">${sub}</span>` : ''}</div>
      <select>${options.map(o => `<option value="${o[0]}" ${o[0] === value ? 'selected' : ''}>${o[1]}</option>`).join('')}</select>`;
    row.querySelector('select').addEventListener('change', (e) => onchange(e.target.value));
    return row;
  }

  // The engine only shows a color input, and has nothing to choose another color with.
  const COLORS = [['Blue', '#7aa2ff'], ['Sky', '#7fd1e8'], ['Green', '#4fd1a5'], ['Lime', '#a8d672'], ['Yellow', '#e8b45a'],
    ['Orange', '#f0935a'], ['Red', '#f07178'], ['Pink', '#e88ab5'], ['Violet', '#b7a5ff'], ['Gray', '#8b93a5']];
  function pickColor(input, onpick) {
    input.addEventListener('click', (e) => {
      e.stopPropagation();
      const r = input.getBoundingClientRect();
      NT.showMenu(r.left, r.bottom + 4, COLORS.map(([label, dot]) => ({ label, dot, fn: () => onpick(dot) })));
    });
  }

  function section(title, id, keywords) {
    const s = document.createElement('div');
    s.className = 'set-section';
    if (id) {
      s.id = 'sec-' + id;
      s.setAttribute('data-sec', id);
    }
    if (keywords) s.setAttribute('data-search', keywords);
    s.innerHTML = `<h3>${title}</h3>`;
    return s;
  }

  function ensureChrome() {
    if (chromeReady) return;
    const drawer = $('#settings-drawer');
    if (!drawer) return;
    drawer.classList.add('settings-page');
    $('#settings-close').innerHTML = icon('close');
    $('#settings-close').setAttribute('title', 'Close settings (Esc)');
    drawer.setAttribute('role', 'region');
    drawer.setAttribute('aria-label', 'Settings');

    // Search box in the top bar, between the heading and the close button.
    const header = drawer.querySelector('header');
    const closeBtn = $('#settings-close');
    const searchWrap = document.createElement('div');
    searchWrap.className = 'set-search';
    searchWrap.innerHTML = `
      <span class="set-search-ic">${icon('search')}</span>
      <input id="settings-search" type="text" placeholder="Search settings" autocomplete="off" spellcheck="false"
        role="combobox" aria-label="Search settings" aria-controls="settings-results" aria-expanded="false" aria-autocomplete="none">
      <button id="settings-search-clear" type="button" title="Clear search" aria-label="Clear search" hidden>×</button>`;
    header.insertBefore(searchWrap, closeBtn);

    const layout = document.createElement('div');
    layout.className = 'set-layout';
    drawer.insertBefore(layout, $('#settings-body'));

    const nav = document.createElement('nav');
    nav.id = 'settings-nav';
    nav.className = 'set-nav';
    nav.setAttribute('aria-label', 'Settings categories');
    for (const c of CATS) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'set-nav-item';
      b.setAttribute('data-cat', c.id);
      b.innerHTML = `${icon(c.ic)}<span>${c.label}</span>`;
      b.addEventListener('click', () => {
        selectCategory(c.id);
        $('#settings-search')?.focus();
      });
      nav.appendChild(b);
    }
    const foot = document.createElement('div');
    foot.className = 'set-nav-foot';
    foot.textContent = 'Ctrl+, to toggle · Esc to close';
    nav.appendChild(foot);

    layout.appendChild(nav);
    const body = $('#settings-body');
    layout.appendChild(body);

    $('#settings-search-clear').addEventListener('click', () => clearSearch(true));

    const input = $('#settings-search');
    input.addEventListener('input', () => {
      activeResult = 0;
      applyView(true);
    });
    input.addEventListener('keydown', (e) => {
      const q = input.value.trim();
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        if (input.value) {
          clearSearch(false);
          input.focus();
        } else {
          closeDrawer();
        }
        return;
      }
      if (!q || !results.length) return;
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        activeResult = Math.min(results.length - 1, activeResult + 1);
        updateActiveResult(true);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        activeResult = Math.max(0, activeResult - 1);
        updateActiveResult(true);
      } else if (e.key === 'Enter') {
        e.preventDefault();
        e.stopPropagation();
        if (results[activeResult]) openResult(results[activeResult]);
      }
    });

    // First Esc with text in the search box clears only the search, before renderer's Esc handler runs.
    document.addEventListener('keydown', (e) => {
      if (!openState || e.key !== 'Escape') return;
      const box = $('#settings-search');
      if (box && box.value) {
        e.preventDefault();
        e.stopPropagation();
        clearSearch(false);
        box.focus();
      }
    }, true);

    window.addEventListener('resize', () => { if (openState) syncBounds(); });
    chromeReady = true;
  }

  function render() {
    ensureChrome();
    const body = $('#settings-body');
    const st = NT.S.settings;
    body.innerHTML = '';

    const resultsEl = document.createElement('div');
    resultsEl.id = 'settings-results';
    resultsEl.className = 'set-results';
    resultsEl.hidden = true;
    body.appendChild(resultsEl);

    const panels = {};
    for (const c of CATS) {
      const p = document.createElement('div');
      p.className = 'set-cat-panel';
      p.setAttribute('data-cat', c.id);
      p.innerHTML = `<div class="set-pane-head"><h2>${c.label}</h2><p>${c.desc}</p></div>`;
      panels[c.id] = p;
    }
    const secs = {};

    // ---- Appearance ----
    const app = section('Appearance', 'appearance', 'theme appearance dark light color glass');
    const themes = document.createElement('div');
    themes.className = 'set-row';
    themes.setAttribute('data-search-title', 'Theme');
    themes.setAttribute('data-search', 'theme liquid glass galaxy dark light appearance skin');
    themes.setAttribute('data-search-sub', 'Choose Liquid Glass or Galaxy for the browser interface');
    themes.innerHTML = `
      <div class="grow" style="display:flex;flex-direction:column;gap:8px;width:100%">
        <div class="theme-cards">
          <button class="theme-card ${st.theme === 'liquid' ? 'selected' : ''}" data-t="liquid">
            <span class="swatch liquid"></span><span class="t-name">Liquid Glass</span>
          </button>
          <button class="theme-card ${st.theme === 'galaxy' ? 'selected' : ''}" data-t="galaxy">
            <span class="swatch galaxy"></span><span class="t-name">Galaxy</span>
          </button>
        </div>
      </div>`;
    themes.querySelectorAll('.theme-card').forEach(b => b.addEventListener('click', () => NT.saveSettings({ theme: b.dataset.t })));
    app.appendChild(themes);

    const atTop = st.sidebarSide === 'top';
    app.appendChild(selectRow('Tab position',
      [['left', 'Left'], ['right', 'Right'], ['top', 'Top']], st.sidebarSide || 'left',
      v => NT.saveSettings({ sidebarSide: v }), 'A sidebar, or a strip along the top'));
    if (!atTop) app.appendChild(switchRow('Show top bar', st.topBar, v => NT.saveSettings({ topBar: v }), 'Address bar & buttons above the page'));

    const accent = document.createElement('div');
    accent.className = 'set-row';
    accent.setAttribute('data-search', 'accent color highlight theme');
    accent.innerHTML = `<div class="grow">Accent color<span class="sub">Color used for selected controls and highlights</span></div><input type="color" value="${st.accent}">`;
    pickColor(accent.querySelector('input'), v => NT.saveSettings({ accent: v }));
    app.appendChild(accent);

    app.appendChild(selectRow('Websites',
      [['light', 'Light'], ['dark', 'Dark if they offer it'], ['force', 'Always dark']], st.webDark || 'dark',
      v => NT.saveSettings({ webDark: v }), 'Website colors: light, dark when offered, or always dark. Always dark also recolors pages that have no dark design'));
    for (const h of st.webDark === 'force' ? st.webDarkOff || [] : []) app.appendChild(siteRow(h + ' keeps its own colors', 'Darken again', () => NT.darkSite(h, true)));

    app.appendChild(switchRow('Show tab names', st.tabLabels, v => NT.saveSettings({ tabLabels: v }), 'Off = icon-only tabs'));
    app.appendChild(switchRow('Compact density', st.compact, v => NT.saveSettings({ compact: v }), 'Use tighter spacing for tabs and lists'));
    app.appendChild(switchRow('Reduce motion', st.reduceMotion, v => NT.saveSettings({ reduceMotion: v }), 'Turn off most interface animations and transitions'));

    const width = document.createElement('div');
    width.className = 'set-row';
    width.setAttribute('data-search', 'sidebar width rail size');
    width.innerHTML = `<div class="grow">Sidebar width <span class="sub">${st.sidebarWidth}px — or drag the divider</span></div>
      <input type="range" min="210" max="460" step="2" value="${st.sidebarWidth}">`;
    width.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ sidebarWidth: +e.target.value }));
    if (!atTop) app.appendChild(width);

    const glassRow = document.createElement('div');
    glassRow.className = 'set-row';
    glassRow.setAttribute('data-search', 'glass blur opacity transparency background');
    glassRow.innerHTML = `<div class="grow">Glass transparency <span class="sub">${st.glassOpacity ?? 52}% opacity</span></div>
      <input type="range" min="20" max="90" step="2" value="${st.glassOpacity ?? 52}">`;
    glassRow.querySelector('input').addEventListener('input', (e) => {
      document.body.style.setProperty('--glass-a', String(e.target.value / 100));
    });
    glassRow.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ glassOpacity: +e.target.value }));
    app.appendChild(glassRow);

    const radiusRow = document.createElement('div');
    radiusRow.className = 'set-row';
    radiusRow.setAttribute('data-search', 'corner roundness radius rounded border');
    radiusRow.innerHTML = `<div class="grow">Corner roundness <span class="sub">${st.cornerRadius ?? 14}px</span></div>
      <input type="range" min="4" max="22" step="1" value="${st.cornerRadius ?? 14}">`;
    radiusRow.querySelector('input').addEventListener('input', (e) => {
      document.documentElement.style.setProperty('--radius', e.target.value + 'px');
    });
    radiusRow.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ cornerRadius: +e.target.value }));
    app.appendChild(radiusRow);

    app.appendChild(selectRow('Interface size',
      [['0.9', '90%'], ['1', '100%'], ['1.1', '110%'], ['1.25', '125%']], String(st.uiScale || 1),
      v => NT.saveSettings({ uiScale: +v }), 'Scale the sidebar and top bar'));
    app.appendChild(selectRow('Default page zoom',
      [['0.75', '75%'], ['0.9', '90%'], ['1', '100%'], ['1.1', '110%'], ['1.25', '125%'], ['1.5', '150%']],
      String(st.pageZoom || 1), v => NT.saveSettings({ pageZoom: +v }), 'Applies to every site'));
    app.appendChild(switchRow('Show clock on new-tab page', st.ntpShowClock !== false, v => NT.saveSettings({ ntpShowClock: v }), 'Show the time and date on the new-tab page'));
    secs.appearance = app;

    // ---- Startup & search ----
    const start = section('Startup & search', 'startup', 'startup search engine address bar session');
    start.appendChild(switchRow('Reopen tabs on startup', st.restoreSession, v => NT.saveSettings({ restoreSession: v }), 'Restore your previous session when Graviton starts'));
    const sug = switchRow('Show search suggestions', st.searchSuggestions !== false, v => NT.saveSettings({ searchSuggestions: v }),
      'Offer search terms while you type in the address bar (sends what you type to your search engine)');
    sug.setAttribute('data-search', 'search suggestions autocomplete predictions address bar omnibox terms');
    start.appendChild(sug);

    const restoreCats = document.createElement('div');
    restoreCats.className = 'set-row';
    restoreCats.setAttribute('data-search-title', 'Categories to restore');
    restoreCats.innerHTML = `<div class="grow">Categories to restore <span class="sub">Choose which tab categories reopen at startup. Waste is never restored</span></div>`;
    const rcWrap = document.createElement('div');
    rcWrap.style.display = 'flex'; rcWrap.style.gap = '4px'; rcWrap.style.flexWrap = 'wrap';
    for (const c of st.categories.filter(x => !x.waste)) {
      const sel = st.restoreCategories === null || st.restoreCategories.includes(c.id);
      const b = document.createElement('button');
      b.className = 'btn sm' + (sel ? ' primary' : '');
      b.textContent = c.name;
      b.addEventListener('click', () => {
        const cur = st.restoreCategories === null ? st.categories.filter(x => !x.waste).map(x => x.id) : [...st.restoreCategories];
        const i = cur.indexOf(c.id);
        if (i >= 0) cur.splice(i, 1); else cur.push(c.id);
        NT.saveSettings({ restoreCategories: cur });
      });
      rcWrap.appendChild(b);
    }
    restoreCats.appendChild(rcWrap);
    start.appendChild(restoreCats);

    NT.invoke('settings:engines').then(({ engines }) => {
      start.appendChild(selectRow('Search engine',
        Object.entries(engines).map(([k, v]) => [k, v.name]), st.searchEngine,
        v => NT.saveSettings({ searchEngine: v }), 'Default search engine for the address bar'));
      const custom = document.createElement('div');
      custom.className = 'set-row';
      custom.innerHTML = `<div class="grow">Custom engine URL <span class="sub">Search address for a custom engine — use %s for the query</span></div>
        <input type="text" placeholder="https://example.com/search?q=%s" value="${NT.escapeHtml(st.customEngine)}" style="width:230px">`;
      custom.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ customEngine: e.target.value }));
      start.appendChild(custom);
      scheduleIndex();
    });
    secs.startup = start;

    // ---- New-tab quick links ----
    const ql = section('New-tab quick links', 'quicklinks', 'quick links shortcut new tab shortcut link');
    for (const [i, l] of st.quickLinks.entries()) {
      const row = document.createElement('div');
      row.className = 'list-row';
      row.setAttribute('data-search', 'quick link shortcut new tab');
      row.innerHTML = `<span class="name">${NT.escapeHtml(l.title)}</span><span class="meta">${NT.escapeHtml(l.url.replace(/^https?:\/\//, ''))}</span>
        <button class="btn sm danger" data-i="${i}">Remove</button>`;
      row.querySelector('button').addEventListener('click', () => {
        const links = [...st.quickLinks]; links.splice(i, 1); NT.saveSettings({ quickLinks: links });
      });
      ql.appendChild(row);
    }
    const addForm = document.createElement('div');
    addForm.className = 'set-row';
    addForm.setAttribute('data-search-title', 'Add a quick link');
    addForm.setAttribute('data-search', 'add new quick link shortcut new tab url');
    addForm.setAttribute('data-search-sub', 'Pin a site shortcut to the new-tab page');
    addForm.innerHTML = `
      <input type="text" placeholder="Name" style="width:100px">
      <input type="text" placeholder="https://…" style="flex:1;max-width:none">
      <button class="btn sm">Add</button>`;
    addForm.querySelector('button').addEventListener('click', async () => {
      const t = addForm.querySelectorAll('input')[0].value.trim() || 'Link';
      const u = addForm.querySelectorAll('input')[1].value.trim();
      if (!u) return;
      // `example.com` alone would be a place on the new-tab page.
      const url = await NT.invoke('nav:normalize', { text: u });
      NT.saveSettings({ quickLinks: [...st.quickLinks, { title: t, url }] });
    });
    ql.appendChild(addForm);
    secs.quicklinks = ql;

    // ---- Categories ----
    const catSec = section('Categories', 'categories', 'categories groups tab groups waste');
    for (const c of st.categories) {
      const row = document.createElement('div');
      row.className = 'list-row';
      row.setAttribute('data-search-title', `Category: ${c.name}`);
      row.setAttribute('data-search-sub', c.waste ? 'Waste category — never loaded at startup' : 'Tab category name and color');
      row.setAttribute('data-search', `category categories color ${c.name}`);
      row.innerHTML = `
        <input type="color" value="${c.color}" title="Color" style="width:30px;height:24px">
        <input type="text" value="${NT.escapeHtml(c.name)}" style="flex:1;max-width:none;padding:4px 8px;border-radius:6px;border:1px solid var(--border);background:var(--glass-input)">
        <span class="meta">${c.waste ? 'waste' : ''}</span>
        <button class="btn sm danger" data-del>✕</button>`;
      pickColor(row.querySelector('input[type=color]'), (color) => {
        const cats = st.categories.map(x => x.id === c.id ? { ...x, color } : x);
        NT.saveSettings({ categories: cats });
      });
      row.querySelector('input[type=text]').addEventListener('change', (e) => {
        const cats = st.categories.map(x => x.id === c.id ? { ...x, name: e.target.value } : x);
        NT.saveSettings({ categories: cats });
      });
      row.querySelector('[data-del]').addEventListener('click', () => {
        if (c.waste) { NT.toast('trash', 'The Waste category cannot be deleted'); return; }
        const cats = st.categories.filter(x => x.id !== c.id);
        NT.saveSettings({ categories: cats });
      });
      catSec.appendChild(row);
    }
    const addCat = document.createElement('div');
    addCat.className = 'set-row';
    addCat.setAttribute('data-search-title', 'Add a new category');
    addCat.setAttribute('data-search', 'new category add group tabs');
    addCat.setAttribute('data-search-sub', 'Create a tab category with its own name and color');
    addCat.innerHTML = `
      <input type="text" placeholder="New category name" style="flex:1;max-width:none">
      <button class="btn sm">Add</button>`;
    addCat.querySelector('button').addEventListener('click', () => {
      const name = addCat.querySelector('input').value.trim();
      if (!name) return;
      const palette = ['#7aa2ff', '#4fd1a5', '#e8b45a', '#e88ab5', '#b7a5ff', '#7fd1e8'];
      const id = 'c' + Date.now().toString(36);
      NT.saveSettings({ categories: [...st.categories, { id, name, color: palette[st.categories.length % palette.length] }] });
    });
    catSec.appendChild(addCat);
    catSec.appendChild(selectRow('Default category',
      st.categories.filter(c => !c.waste).map(c => [c.id, c.name]), st.defaultCategory,
      v => NT.saveSettings({ defaultCategory: v }), 'For links from other programs. Other new tabs go where the active tab is'));
    catSec.insertAdjacentHTML('beforeend',
      `<div class="set-row" data-search-title="Waste category"><div class="grow">Waste category<span class="sub">Tabs in <b>Waste</b> stay listed after a restart but never load — click one to wake it.</span></div></div>`);
    secs.categories = catSec;

    // ---- Tabs & memory ----
    const mem = section('Tabs & memory', 'memory', 'tabs memory ram performance sleep suspend');
    const limit = document.createElement('div');
    limit.className = 'set-row';
    const most = Math.max(1024, Math.min(8192, Math.floor((NT.S.mem?.computerMB || 8192) / 256) * 256));
    const limitText = (v) => (v ? `${v} MB — near it, tabs go to sleep, the longest unused first` : 'No memory limit — tabs sleep only by timer');
    limit.setAttribute('data-search', 'memory limit ram usage maximum');
    limit.innerHTML = `<div class="grow">Memory limit <span class="sub">${limitText(st.memoryLimitMB)}</span></div>
      <input type="range" min="0" max="${most}" step="256" value="${st.memoryLimitMB}">`;
    limit.querySelector('input').addEventListener('input', (e) => { limit.querySelector('.sub').textContent = limitText(+e.target.value); });
    limit.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ memoryLimitMB: +e.target.value }));
    mem.appendChild(limit);

    const full = st.suspendWhen === 'full';
    mem.appendChild(selectRow('Put tabs to sleep', [['idle', 'After some time'], ['full', 'When memory is low']], st.suspendWhen, v => NT.saveSettings({ suspendWhen: v }),
      full ? `From 90% of ${st.memoryLimitMB ? 'the limit, or ' : ''}the computer's memory` : 'Choose whether tabs sleep after a timer or when RAM runs low'));
    const sleepRow = (key, label, on, off) => {
      const row = document.createElement('div');
      row.className = 'set-row';
      const text = (v) => (v ? v + ' min ' + on : off);
      row.setAttribute('data-search', 'sleep suspend timer idle minutes');
      row.innerHTML = `<div class="grow">${label} <span class="sub">${text(st[key])}</span></div>
      <input type="range" min="0" max="60" step="1" value="${st[key]}">`;
      const input = row.querySelector('input');
      input.addEventListener('input', () => { row.querySelector('.sub').textContent = text(+input.value); });
      input.addEventListener('change', () => NT.saveSettings({ [key]: +input.value }));
      mem.appendChild(row);
    };
    if (!full) {
      sleepRow('suspendAfterMin', 'Suspend background tabs after', 'idle — frees their memory', 'never');
      sleepRow('suspendVideoMin', 'Suspend video tabs after', 'idle — they keep their place', 'like the others');
      sleepRow('suspendFrontMin', 'Suspend the open tab after', 'idle, if nothing plays', 'never');
    }
    mem.appendChild(switchRow('Lazy session restore', st.lazyRestore, v => NT.saveSettings({ lazyRestore: v }), 'Tabs reload one by one as you click them instead of all at once'));
    mem.appendChild(switchRow('Notify me when tabs are put to sleep', st.suspendToasts !== false, v => NT.saveSettings({ suspendToasts: v }), 'Show a notification when background tabs are suspended'));

    const now = document.createElement('div');
    now.className = 'set-row';
    now.innerHTML = `<div class="grow">Suspend tabs now<span class="sub">Immediately free memory used by background tabs</span></div><button class="btn primary">Suspend all background tabs now</button>`;
    now.querySelector('button').addEventListener('click', async () => {
      const n = await NT.invoke('tabs:suspendAll');
      NT.toast('zap', `${n} tabs suspended`);
    });
    mem.appendChild(now);

    const stats = document.createElement('div');
    stats.className = 'stat-block';
    stats.id = 'mem-stats';
    mem.appendChild(stats);
    updateMemStats(stats);
    secs.memory = mem;

    // ---- Blocking & privacy ----
    const blk = section('Blocking & privacy', 'blocking', 'privacy adblock ads tracker blocking filter');
    const ab = st.adblock;
    blk.appendChild(switchRow('Built-in ad & tracker blocker', ab.enabled, v => NT.saveSettings({ adblock: { enabled: v } }), 'Block ads and tracking requests before pages load. The shield in the address bar turns it off for one site'));
    for (const h of ab.spared || []) blk.appendChild(siteRow('Not on ' + h, 'Block again', () => NT.blockSite(h, true)));
    const other = (k, o) => NT.saveSettings({ [k]: (st[k] || []).filter(x => x !== o) });
    for (const o of st.noticesOn || []) blk.appendChild(siteRow(o.replace('https://', '') + ' may show notifications', 'Stop that', () => NT.saveSettings({ noticesOn: st.noticesOn.filter(x => x !== o), noticesOff: [...st.noticesOff || [], o] })));
    for (const o of st.noticesOff || []) blk.appendChild(siteRow(o.replace('https://', '') + ' must not show notifications', 'Let it ask again', () => other('noticesOff', o)));
    blk.appendChild(switchRow('Cosmetic filtering (hide ad slots)', ab.cosmetic, v => NT.saveSettings({ adblock: { cosmetic: v } }), 'Hide leftover empty ad boxes on pages'));
    blk.appendChild(switchRow('Strict tracking protection', ab.strictTracking, v => NT.saveSettings({ adblock: { strictTracking: v } }), 'Blocks third-party cookies and known trackers'));

    const counters = document.createElement('div');
    counters.className = 'set-row';
    counters.setAttribute('data-search-title', 'Blocked requests counter');
    counters.setAttribute('data-search', 'blocked rules statistics count');
    counters.innerHTML = `<div class="grow">Blocked so far <span class="sub">${NT.S.blocked.toLocaleString()} requests</span></div><div class="sub" data-rules></div>`;
    blk.appendChild(counters);
    NT.invoke('adblock:stats').then(s => {
      const el = counters.querySelector('[data-rules]');
      if (el) el.textContent = `${s.rules.toLocaleString()} rules in use`;
    });

    // These change the settings behind our back; saving nothing gets them.
    const change = async (chan, p) => { await NT.invoke(chan, p); await NT.saveSettings({}); };
    for (const l of ab.lists) {
      const row = document.createElement('div');
      row.className = 'list-row';
      row.setAttribute('data-search', `filter list adblock subscription ${l.name}`);
      row.setAttribute('data-search-sub', 'Filter list used by the ad and tracker blocker');
      row.innerHTML = `
        <label class="switch"><input type="checkbox" ${l.enabled ? 'checked' : ''}><span class="track"></span></label>
        <span class="name">${NT.escapeHtml(l.name)}</span>
        ${l.updatedAt ? `<span class="meta">upd ${new Date(l.updatedAt).toLocaleDateString()}</span>` : ''}
        ${l.builtin ? '' : `<button class="btn sm danger" data-x>✕</button>`}`;
      row.querySelector('input').addEventListener('change', (e) => change('adblock:setList', { id: l.id, enabled: e.target.checked }));
      row.querySelector('[data-x]')?.addEventListener('click', () => change('adblock:removeList', { id: l.id }));
      blk.appendChild(row);
    }
    const addList = document.createElement('div');
    addList.className = 'set-row';
    addList.setAttribute('data-search-title', 'Add a custom filter list');
    addList.setAttribute('data-search', 'filter list easylist subscription custom url adblock');
    addList.setAttribute('data-search-sub', 'Subscribe to an EasyList-format filter list URL');
    addList.innerHTML = `
      <input type="text" placeholder="List name" style="width:120px">
      <input type="text" placeholder="https://easylist.to/… (EasyList URL)" style="flex:1;max-width:none">
      <button class="btn sm">Add</button>`;
    addList.querySelector('button').addEventListener('click', async () => {
      const name = addList.querySelectorAll('input')[0].value.trim();
      const url = addList.querySelectorAll('input')[1].value.trim();
      if (!/^https?:\/\//.test(url)) return;
      await change('adblock:addList', { name, url });
      NT.toast('shield', 'Filter list added');
    });
    blk.appendChild(addList);
    const upd = document.createElement('div');
    upd.className = 'set-row';
    upd.innerHTML = `<div class="grow">Filter list updates<span class="sub">Download fresh rules for every enabled list</span></div><button class="btn">Update all filter lists</button>`;
    upd.querySelector('button').addEventListener('click', async () => {
      await change('adblock:updateAll');
    });
    blk.appendChild(upd);
    secs.blocking = blk;

    // ---- Extensions ----
    const ex = section('Extensions', 'extensions', 'extensions chrome addons plugins installed');
    ex.appendChild(document.createElement('div'));
    secs.extensions = ex;
    const build = section('Load or build one', 'build', 'extensions developer mode unpacked folder build example guide');
    const buildRow = (title, sub, label, fn, cls = '') => {
      const row = document.createElement('div');
      row.className = 'set-row';
      row.innerHTML = `<div class="grow">${title}<span class="sub">${sub}</span></div><button class="btn ${cls}">${label}</button>`;
      row.querySelector('button').addEventListener('click', fn);
      build.appendChild(row);
    };
    buildRow('Load an extension from a folder', 'The one with manifest.json in it. Graviton keeps a copy, and takes the new files whenever something changes there', 'Choose the folder', () => NT.invoke('ext:load'), 'primary');
    buildRow('Load an extension from a .zip file', 'As many who make extensions offer it, for example with their releases on GitHub. Graviton keeps a copy', 'Choose the file', () => NT.invoke('ext:zip'));
    buildRow('Begin with an example', 'Puts a small extension into a new folder, for you to change', 'Make an example', () => NT.invoke('ext:example'));
    buildRow('How it is done', 'What extensions can do in Graviton, and what they cannot do yet', 'Open the guide', () => { closeDrawer(); NT.invoke('tabs:create', { url: 'https://github.com/ION-FX/Graviton/blob/main/docs/extensions.md' }); });
    secs.build = build;
    renderExts();

    // ---- Data & privacy ----
    const data = section('Data & privacy', 'data', 'cookies cache history site data clear privacy exit');
    const exitSec = document.createElement('div');
    exitSec.className = 'set-row';
    exitSec.innerHTML = `<div class="grow">Clear on exit <span class="sub">Wipes the chosen browsing data every time you quit Graviton</span></div>`;
    data.appendChild(exitSec);
    data.appendChild(switchRow('…cache on exit', st.clearOnExit.cache === true, v => NT.saveSettings({ clearOnExit: { cache: v } }), 'Clear cached page files on exit'));
    data.appendChild(switchRow('…cookies and site data on exit', st.clearOnExit.cookies === true, v => NT.saveSettings({ clearOnExit: { cookies: v } }), 'Clear cookies and stored site data on exit'));
    data.appendChild(switchRow('…history on exit', st.clearOnExit.history === true, v => NT.saveSettings({ clearOnExit: { history: v } }), 'Clear browsing history on exit'));
    const dataRow = document.createElement('div');
    dataRow.className = 'set-row';
    dataRow.setAttribute('data-search-title', 'Clear browsing data now');
    dataRow.setAttribute('data-search', 'clear cache cookies site data history browsing data delete wipe');
    dataRow.setAttribute('data-search-sub', 'Immediately delete cache, cookies and site data, or browsing history');
    dataRow.innerHTML = `
      <button class="btn sm" data-c>Clear cache</button>
      <button class="btn sm" data-k>Clear cookies and site data</button>
      <button class="btn sm" data-h>Clear history</button>
      <button class="btn sm" data-d>Open data folder</button>`;
    dataRow.querySelector('[data-c]').addEventListener('click', () => { NT.invoke('data:clear', { cache: true }); NT.toast('trash', 'Cache cleared'); });
    dataRow.querySelector('[data-k]').addEventListener('click', () => { NT.invoke('data:clear', { cookies: true }); NT.toast('trash', 'Cookies and site data cleared'); });
    dataRow.querySelector('[data-h]').addEventListener('click', () => { NT.invoke('data:clear', { history: true }); NT.toast('trash', 'History cleared'); });
    dataRow.querySelector('[data-d]').addEventListener('click', () => NT.invoke('app:openDataDir'));
    data.appendChild(dataRow);
    const dataInfo = document.createElement('div');
    dataInfo.className = 'stat-block';
    dataInfo.innerHTML = `Graviton <span data-v></span> · own engine, written in Rust<br>All data lives in <b>~/.local/share/graviton</b><br><span data-lock></span>`;
    data.appendChild(dataInfo);
    NT.invoke('app:version').then(v => { data.querySelector('[data-v]').textContent = v; });
    NT.invoke('app:lock').then(t => { data.querySelector('[data-lock]').textContent = t; });
    secs.data = data;

    // ---- Proton Pass ----
    const pp = section('Proton Pass', 'pass', 'proton pass password passwords login logins vault pass-cli');
    pp.appendChild(document.createElement('div'));
    secs.pass = pp;
    NT.invoke('pass:state').then(renderPass);

    // ---- Videos ----
    const vid = section('Videos', 'videos', 'videos sound media playback codecs ffmpeg');
    vid.appendChild(switchRow('Prefer VP9 and H.264 to AV1', st.avoidAv1 !== false, v => NT.saveSettings({ avoidAv1: v }),
      'Sites like YouTube compress AV1 the most. Off saves data. Counts from the next time a page is loaded'));
    secs.videos = vid;

    // ---- Downloads ----
    const dl = section('Downloads', 'downloads', 'download downloads folder files');
    dl.insertAdjacentHTML('beforeend', `<div class="set-row"><div class="grow">Download location<span class="sub">Files are saved to your Downloads folder</span></div></div>`);
    const dlRow = document.createElement('div');
    dlRow.className = 'set-row';
    dlRow.setAttribute('data-search-title', 'Open downloads folder');
    dlRow.setAttribute('data-search', 'downloads folder directory location files');
    dlRow.setAttribute('data-search-sub', 'Open the folder where Graviton saves downloaded files');
    dlRow.innerHTML = `<button class="btn">Open downloads folder</button>`;
    dlRow.querySelector('button').addEventListener('click', () => NT.invoke('app:openDownloads'));
    dl.appendChild(dlRow);
    secs.downloads = dl;

    // ---- Updates ----
    const up = section('Updates', 'updates', 'updates version restart release changelog');
    up.appendChild(document.createElement('div'));
    secs.updates = up;
    NT.invoke('update:state').then(renderUpdate);

    // ---- About ----
    const about = section('About', 'about', 'about version user agent lock report diagnostics graviton');
    const verRow = document.createElement('div');
    verRow.className = 'set-row';
    verRow.setAttribute('data-search-title', 'Graviton version');
    verRow.setAttribute('data-search', 'version about build release graviton');
    verRow.innerHTML = `<div class="grow">Graviton <span data-av></span><span class="sub">Own engine, written in Rust</span></div>`;
    about.appendChild(verRow);
    NT.invoke('app:version').then(v => {
      const el = verRow.querySelector('[data-av]');
      if (el) el.textContent = v;
    });

    const uaRow = document.createElement('div');
    uaRow.className = 'set-row';
    uaRow.setAttribute('data-search', 'user agent browser string');
    const ua = (typeof navigator !== 'undefined' && navigator.userAgent) ? navigator.userAgent : 'Graviton';
    uaRow.innerHTML = `<div class="grow">User agent<span class="sub">${NT.escapeHtml(ua)}</span></div>`;
    about.appendChild(uaRow);

    const lockRow = document.createElement('div');
    lockRow.className = 'set-row';
    lockRow.setAttribute('data-search', 'lock encryption keyring status profile');
    lockRow.innerHTML = `<div class="grow">Lock & storage<span class="sub" data-alock>Checking…</span></div>`;
    about.appendChild(lockRow);
    NT.invoke('app:lock').then(t => { lockRow.querySelector('[data-alock]').textContent = t || 'No lock status reported'; });

    const repRow = document.createElement('div');
    repRow.className = 'set-row';
    repRow.setAttribute('data-search', 'report bug problem diagnostics debug copy support');
    repRow.innerHTML = `<div class="grow">Having a problem?<span class="sub">Copy diagnostic details about the active tab to paste into a bug report</span></div><button class="btn" data-rep>Copy a problem report</button>`;
    repRow.querySelector('[data-rep]').addEventListener('click', () => NT.invoke('page:report'));
    about.appendChild(repRow);
    secs.about = about;

    for (const c of CATS) {
      for (const id of GROUPS[c.id]) {
        if (secs[id]) panels[c.id].appendChild(secs[id]);
      }
      body.appendChild(panels[c.id]);
    }

    buildIndex();
    applyView(false);
    scheduleIndex();
  }

  /** New versions of Graviton: what is there, and what is being done about it. */
  function renderUpdate(u) {
    const box = $('#sec-updates')?.lastElementChild;
    if (!box) return;
    const have = `This is Graviton ${NT.escapeHtml(u.version)}`, t = NT.escapeHtml(u.text);
    const says = !u.own ? [have, 'You have built it from the source, so it is not updated by itself.'] : {
      look: [have, 'Looking for a new version…'],
      get: [have, 'Getting the new version if there is one…'],
      none: [have, 'It is the newest version.'],
      there: [`Graviton ${t} is out`, have],
      elsewhere: [`Graviton ${t} is out`, `${have}, in a folder that you may not write to. Update it the way you have installed it.`],
      ready: [`Graviton ${t} is ready`, 'It is used from the next start on.' + (NT.S.settings.restoreSession !== false ? ' Your tabs come back.' : '')],
      failed: [have, `That did not work: ${t}`],
    }[u.state] || [have, ''];
    box.innerHTML = `<div class="set-row"><div class="grow">${says[0]}<span class="sub">${says[1]}</span></div></div>`;
    if (u.own) {
      box.appendChild(switchRow('Update by itself', NT.S.settings.autoUpdate !== false, v => NT.saveSettings({ autoUpdate: v }),
        'Looks at Graviton\'s page on GitHub twice a day. Only versions signed by its makers are taken'));
      const btn = (what, label, cls = '') => `<button class="btn ${cls}" data-u="${what}">${label}</button>`;
      const row = document.createElement('div');
      row.className = 'set-row';
      row.setAttribute('data-search-title', 'Check for updates');
      row.innerHTML = { look: '', get: '', ready: btn('restart', 'Restart now', 'primary'), there: btn('get', 'Update now', 'primary') }[u.state] ?? btn('look', 'Look for a new version');
      row.insertAdjacentHTML('beforeend', '<button class="btn" data-news>What is new</button>');
      row.querySelector('[data-u]')?.addEventListener('click', (e) => NT.invoke('update:' + e.target.dataset.u));
      box.appendChild(row);
    } else {
      box.insertAdjacentHTML('beforeend', '<div class="set-row"><button class="btn" data-news>What is new</button></div>');
    }
    box.querySelectorAll('[data-news]').forEach(b => b.addEventListener('click', () => { closeDrawer(); NT.invoke('tabs:create', { url: 'https://github.com/ION-FX/Graviton/releases' }); }));
    scheduleIndex();
  }

  /** The extensions that are there. What they have logged is shown for one of them at a time. */
  let extLog = null;
  let extSure = null;
  const extRows = new Map();
  function extRow(x) {
    const esc = NT.escapeHtml;
    const note = (cls, t) => t ? `<span class="sub ${cls}">${t}</span>` : '';
    const btn = (what, label, cls = '') => `<button class="btn sm ${cls}" data-x="${what}">${label}</button>`;
    const el = document.createElement('div');
    el.className = 'ext';
    el.innerHTML = `
      <div class="set-row" data-search="extension ${esc(x.name)}">
        ${x.icon ? `<img class="ext-pic" src="${esc(x.icon)}" alt="">` : `<span class="ext-pic">${icon('puzzle')}</span>`}
        <div class="grow">${esc(x.name)} <span class="ext-v">${esc(x.version || '')}</span>
          ${note('', esc(x.about || ''))}
          ${note('bad', esc(x.trouble))}
          ${note('bad', x.asks ? 'It needs your permission before it can be used' : '')}
          ${note('', x.wants?.length ? 'Can: ' + esc(x.wants.join(' · ')) : '')}
          ${note('warn', esc((x.missing || []).join('. ')))}
          ${note('mono', esc(x.from) + (x.guest ? ' (only this time, from the command line)' : ''))}
        </div>
        <label class="switch"><input type="checkbox"><span class="track"></span></label>
      </div>
      <div class="ext-do">
        ${x.options ? btn('options', 'Options') : ''}${btn('reload', 'Load again')}${btn('folder', 'Open folder')}${btn('log', '')}
        ${btn('remove', extSure === x.id ? 'Remove it and its data?' : 'Remove', 'danger')}
      </div>
      <div class="ext-log" hidden></div>`;
    el.querySelector('input').addEventListener('change', async (e) => { await NT.invoke('ext:on', { id: x.id, on: e.target.checked }); renderExts(); });
    el.querySelector('.ext-do').addEventListener('click', (e) => {
      const what = e.target.closest('button')?.dataset.x;
      if (!what) return;
      if (what === 'options') closeDrawer();
      if (what === 'log') extLog = extLog === x.id ? null : x.id;
      const sure = extSure === x.id;
      extSure = what === 'remove' && !sure ? x.id : null;
      if (what !== 'log' && (what !== 'remove' || sure)) NT.invoke('ext:' + what, { id: x.id });
      renderExts();
    });
    return el;
  }
  async function renderExts() {
    const box = () => $('#sec-extensions')?.lastElementChild;
    const { list, failed } = await NT.invoke('ext:list');
    const lines = extLog && list.some(x => x.id === extLog) ? await NT.invoke('ext:log', { id: extLog }) : [];
    if (!box()) return;
    const esc = NT.escapeHtml;
    const known = failed && list.find(x => x.from === failed.from);
    if (known) known.trouble ||= `The files in its folder cannot be used, so it goes on with those from before. ${failed.why}`;
    const rows = list.map(x => {
      // What is the same stays where it is, or nobody could press a button while an extension logs something.
      const key = JSON.stringify([{ ...x, lines: 0, errors: 0, runs: 0, on: 0 }, extSure === x.id]);
      if (extRows.get(x.id)?.key !== key) extRows.set(x.id, { key, el: extRow(x) });
      const el = extRows.get(x.id).el;
      el.querySelector('input').checked = x.on;
      const b = el.querySelector('[data-x="log"]'), log = el.querySelector('.ext-log');
      b.textContent = `Log${x.lines ? ` (${x.lines})` : ''}`;
      b.classList.toggle('danger', !!x.errors);
      log.hidden = extLog !== x.id;
      const at = (t) => new Date(t).toLocaleTimeString([], { hour12: false });
      const text = log.hidden ? '' : lines.map(l => `<div class="${esc(l.level)}"><time>${at(l.at)}</time><span>${esc(l.text)}${l.from ? `<small>${esc(l.from)}</small>` : ''}</span></div>`).join('');
      if (!log.hidden && log.shown !== text) {
        // The newest is at the end, and stays in sight.
        const end = log.scrollTop + log.clientHeight > log.scrollHeight - 20;
        log.innerHTML = text ? text + '<button class="btn sm">Clear</button>' : '<div>Nothing yet. What the extension writes with console.log and every error are shown here.</div>';
        log.querySelector('button')?.addEventListener('click', () => NT.invoke('ext:clear', { id: x.id }));
        if (end) log.scrollTop = log.scrollHeight;
      }
      log.shown = text;
      return el;
    });
    const plain = (html) => {
      const el = document.createElement('div');
      el.className = 'set-row';
      el.innerHTML = `<div class="grow">${html}</div>`;
      rows.push(el);
    };
    if (failed && !known) plain(`An extension could not be loaded<span class="sub bad">${esc(failed.why)}</span><span class="sub mono">${esc(failed.from)}</span>`);
    if (!rows.length) plain('There are none yet<span class="sub">Load one from a folder, or make your own</span>');
    const now = [...box().children];
    if (!list.length || now.length !== rows.length || rows.some((r, i) => r !== now[i])) box().replaceChildren(...rows);
    scheduleIndex();
  }

  /** Logins come from Proton's own program, `pass-cli`; this is about getting and connecting it. */
  function renderPass(p) {
    const box = $('#sec-pass')?.lastElementChild;
    if (!box || !p) return;
    const sites = p.sites === 1 ? '1 login' : `${p.sites} logins`;
    const about = {
      missing: ['Fill in your logins from Proton Pass', 'Needs a paid Proton plan and Proton\'s own program, pass-cli. Graviton can fetch it from proton.me (55 MB) and checks that it is genuine.'],
      installing: ['Fetching pass-cli from proton.me…', '55 MB'],
      out: ['Fill in your logins from Proton Pass', 'Your vault stays with Proton. A password is fetched only when you pick its login.'],
      signing: p.ask ? ['Your vault has a second password', 'It goes to Proton\'s program and is not kept.']
        : p.link ? ['Sign in on Proton\'s page', 'Open it in another browser on this computer, or copy the link to any device: Proton\'s page does not work in Graviton yet. This page notices when you are done.']
        : ['Getting a sign-in link from Proton…', ''],
      in: [p.loading ? 'Reading your vault…' : p.listed ? `Connected: ${sites}` : 'Connected', 'Click into an empty login field to pick a login. Right-click a field if the list doesn\'t show up.' + (p.lasting ? '' : ' You will have to sign in again after a restart, because this desktop has no password store running.')],
    }[p.state] || ['Proton Pass', 'Password manager status'];
    const btn = (what, label, cls = '') => `<button class="btn ${cls}" data-p="${what}">${label}</button>`;
    const buttons = {
      missing: btn('install', 'Get pass-cli', 'primary'),
      installing: btn('cancel', 'Cancel'),
      out: btn('login', 'Sign in', 'primary') + (p.own ? btn('install', 'Update pass-cli') : ''),
      signing: (p.ask ? '<input type="password" placeholder="Second password" style="flex:1;max-width:none">' + btn('extra', 'Continue', 'primary') : p.link ? btn('open', 'Open in another browser', 'primary') + btn('copy', 'Copy link') : '') + btn('cancel', 'Cancel'),
      in: btn('refresh', 'Read the vault again') + btn('logout', 'Sign out'),
    }[p.state] || '';
    box.innerHTML = `
      <div class="set-row"><div class="grow">${about[0]}<span class="sub">${about[1]}</span></div></div>
      ${p.error ? `<div class="set-row"><div class="grow" style="color:var(--danger)">${NT.escapeHtml(p.error)}</div></div>` : ''}
      ${buttons ? `<div class="set-row" style="flex-wrap:wrap">${buttons}</div>` : ''}`;
    const input = box.querySelector('input');
    const go = (what) => {
      NT.invoke('pass:' + what, { text: input?.value || '' });
      if (input) input.value = '';
      if (what === 'copy') NT.toast('check', 'Link copied');
    };
    box.querySelectorAll('[data-p]').forEach(b => b.addEventListener('click', () => go(b.dataset.p)));
    input?.addEventListener('keydown', (e) => { if (e.key === 'Enter') go('extra'); });
    scheduleIndex();
  }

  function updateMemStats(el) {
    const m = NT.S.mem || {};
    el.innerHTML = `
      Live tabs <b>${m.live ?? 0}</b> · asleep <b>${m.asleep ?? 0}</b> · parked <b>${m.parked ?? 0}</b><br>
      Browser memory <b>${m.totalMB ?? 0} MB</b><br>
      Reclaimed by suspension <b>${m.savedMB ?? 0} MB</b>`;
  }

  // ---------------------------------------------------------------- search index & results

  function growTitle(grow) {
    if (!grow) return '';
    let s = '';
    const kids = grow.childNodes;
    for (let i = 0; i < kids.length; i++) {
      const n = kids[i];
      if (n.nodeType === 3) s += n.nodeValue;
      else if (n.classList && (n.classList.contains('sub') || n.tagName === 'BUTTON')) continue;
      else s += (n.textContent || '') + ' ';
    }
    return s.replace(/\s+/g, ' ').trim();
  }

  function extraKeywords(title, secId) {
    const l = (title + ' ' + secId).toLowerCase();
    let out = '';
    if (secId === 'pass' || /pass|login|vault/.test(l)) out += ' password passwords login logins signin proton vault pass-cli';
    if (secId === 'memory' || /sleep|suspend|memory/.test(l)) out += ' ram memory sleep sleeping suspend performance';
    if (/cookie|site data|exit|cache|history/.test(l)) out += ' cookies cookie site data clear browsing exit privacy';
    if (secId === 'updates' || secId === 'about' || /update|version/.test(l)) out += ' update updates version release restart about';
    if (/search engine|custom engine|suggestions/.test(l)) out += ' engine google duckduckgo search query address bar';
    if (/theme|glass|dark|accent|websites|color/.test(l)) out += ' dark light theme appearance color liquid galaxy';
    if (/download/.test(l)) out += ' download folder file location';
    if (secId === 'blocking' || /block|filter|tracker|cosmetic/.test(l)) out += ' ad blocker adblock ads filter filters tracking privacy';
    if (secId === 'videos' || /vp9|av1|h\.264|video/.test(l)) out += ' video ffmpeg av1 vp9 h264 codec playback';
    return out;
  }

  function buildIndex() {
    const body = $('#settings-body');
    if (!body) return [];
    const list = [];
    let ord = 0;
    for (const c of CATS) {
      const panel = body.querySelector(`.set-cat-panel[data-cat="${c.id}"]`);
      if (!panel) continue;
      panel.querySelectorAll('.set-section').forEach(sec => {
        const secTitle = sec.querySelector('h3')?.textContent || '';
        const secKw = sec.getAttribute('data-search') || '';
        const secId = sec.getAttribute('data-sec') || '';
        sec.querySelectorAll('.set-row, .list-row').forEach(row => {
          if (row.closest('.set-section') !== sec) return;
          const grow = row.querySelector('.grow');
          const nameEl = row.querySelector('.name');
          const btn = row.querySelector('button');
          let title = row.getAttribute('data-search-title') || growTitle(grow) || (nameEl ? nameEl.textContent.trim() : '');
          if (!title && btn) title = btn.textContent.trim();
          if (!title) return;

          let sub = row.getAttribute('data-search-sub') || (grow && grow.querySelector('.sub')?.textContent.trim()) || '';
          if (!sub && nameEl && row.querySelector('.meta')) sub = row.querySelector('.meta').textContent.trim();
          if (!sub && grow) sub = grow.textContent.replace(/\s+/g, ' ').trim();
          if (!sub) {
            const sel = row.querySelector('select');
            const opts = sel ? sel.querySelectorAll('option') : [];
            const labels = [];
            for (let i = 0; i < opts.length; i++) labels.push(opts[i].textContent);
            if (labels.length) sub = 'Options: ' + labels.slice(0, 4).join(', ');
          }
          if (!sub) sub = `In ${secTitle} settings`;

          const controls = [];
          row.querySelectorAll('button, input[placeholder]').forEach(el => {
            const v = el.tagName === 'BUTTON' ? el.textContent : el.getAttribute('placeholder');
            if (v && v.trim()) controls.push(v.trim());
          });
          const crumb = `${c.label} › ${secTitle}`;
          const keywords = `${row.getAttribute('data-search') || ''} ${secKw} ${extraKeywords(title, secId)}`;
          const haystack = `${title} ${sub} ${crumb} ${controls.join(' ')} ${keywords}`.toLowerCase();
          const padded = ' ' + haystack.replace(/[^a-z0-9]+/g, ' ').replace(/\s+/g, ' ').trim() + ' ';
          list.push({ row, catId: c.id, catLabel: c.label, secTitle, crumb, title, sub, padded, ord: ord++ });
        });
      });
    }
    searchIndex = list;
    return list;
  }

  function scheduleIndex() {
    if (!openState && !$('#settings-body .set-section')) return;
    clearTimeout(indexTimer);
    indexTimer = setTimeout(() => {
      buildIndex();
      if (isSearching()) renderResults(false);
    }, 40);
  }

  function isSearching() {
    return !!($('#settings-search')?.value || '').trim();
  }

  function needlesFor(tok) {
    const t = tok.toLowerCase();
    const out = [t];
    let extra = SYNONYMS[t];
    if (!extra && t.length >= 3) {
      for (const k of Object.keys(SYNONYMS)) {
        if (k.startsWith(t)) { extra = SYNONYMS[k]; break; }
      }
    }
    if (extra) for (const e of extra) if (!out.includes(e)) out.push(e);
    return out;
  }

  function computeResults(qRaw) {
    const q = qRaw.toLowerCase().replace(/\s+/g, ' ').trim();
    if (!q) return [];
    const tokens = q.split(' ').filter(Boolean);
    const sets = tokens.map(needlesFor);
    const fullPhrase = q;
    const matched = [];

    for (const e of searchIndex) {
      const titleLow = e.title.toLowerCase();
      const subLow = e.sub.toLowerCase();
      const crumbLow = e.crumb.toLowerCase();
      let score = 0;
      let ok = true;
      const marks = [];

      for (const group of sets) {
        let best = -1, bestTerm = null;
        for (let gi = 0; gi < group.length; gi++) {
          const term = group[gi].toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim();
          if (!term) continue;
          // Exact word/phrase boundaries stop short synonyms like "ram" from matching "program".
          // The user's own longer token also matches prefixes of words while they are still typing.
          const needle = ' ' + term + ' ';
          const inHay = e.padded.includes(needle) ||
            (gi === 0 && term.length >= 4 && e.padded.includes(' ' + term));
          if (!inHay) continue;
          const titlePadded = ' ' + titleLow.replace(/[^a-z0-9]+/g, ' ') + ' ';
          const subPadded = ' ' + subLow.replace(/[^a-z0-9]+/g, ' ') + ' ';
          const crumbPadded = ' ' + crumbLow.replace(/[^a-z0-9]+/g, ' ') + ' ';
          const tInTitle = titlePadded.includes(needle) || (gi === 0 && term.length >= 4 && titlePadded.includes(' ' + term));
          const tInSub = subPadded.includes(needle) || (gi === 0 && term.length >= 4 && subPadded.includes(' ' + term));
          const tInCrumb = crumbPadded.includes(needle);
          let s = 0;
          if (tInTitle) s = gi === 0 ? 55 : 26;
          else if (tInSub) s = gi === 0 ? 24 : 14;
          else if (tInCrumb) s = gi === 0 ? 12 : 7;
          else s = gi === 0 ? 18 : 9;
          if (titleLow.startsWith(group[0])) s += 10;
          if (s > best) { best = s; bestTerm = term; }
        }
        if (best < 0) { ok = false; break; }
        score += best;
        if (bestTerm && bestTerm.length >= 2) marks.push(bestTerm);
      }
      if (!ok) continue;
      if (e.title.toLowerCase().includes(fullPhrase)) score += 45;
      if (e.title.toLowerCase() === fullPhrase) score += 40;
      matched.push({ e, score, marks });
    }
    matched.sort((a, b) => b.score - a.score || a.e.ord - b.e.ord);
    return matched.map(m => ({ ...m.e, marks: m.marks }));
  }

  function appendHighlighted(el, text, terms) {
    const low = text.toLowerCase();
    const cleanTerms = [];
    for (const t of terms) {
      const lt = t.toLowerCase();
      if (lt.length >= 2 && !cleanTerms.includes(lt)) cleanTerms.push(lt);
    }
    cleanTerms.sort((a, b) => b.length - a.length);
    let plainStart = 0, i = 0;
    while (i < text.length) {
      let hit = null;
      for (const t of cleanTerms) {
        if (low.startsWith(t, i)) {
          const beforeOk = i === 0 || !/[a-z0-9]/.test(low[i - 1]);
          const end = i + t.length;
          const afterOk = end >= low.length || !/[a-z0-9]/.test(low[end]);
          if (beforeOk && afterOk) { hit = t; break; }
        }
      }
      if (hit) {
        if (i > plainStart) el.appendChild(document.createTextNode(text.slice(plainStart, i)));
        const mk = document.createElement('mark');
        mk.textContent = text.slice(i, i + hit.length);
        el.appendChild(mk);
        i += hit.length;
        plainStart = i;
      } else i++;
    }
    if (plainStart < text.length) el.appendChild(document.createTextNode(text.slice(plainStart)));
  }

  function snippetAround(text, terms) {
    const maxLen = 165;
    if (text.length <= maxLen) return text;
    const low = text.toLowerCase();
    let first = -1;
    for (const t of terms) {
      const at = low.indexOf(t.toLowerCase());
      if (at >= 0 && (first < 0 || at < first)) first = at;
    }
    let start = first >= 0 ? Math.max(0, first - 45) : 0;
    const end = Math.min(text.length, start + maxLen);
    start = Math.max(0, end - maxLen);
    return (start > 0 ? '…' : '') + text.slice(start, end) + (end < text.length ? '…' : '');
  }

  function renderResults(scrollTop) {
    const box = $('#settings-results');
    const input = $('#settings-search');
    if (!box || !input) return;
    const q = input.value.trim();
    results = q ? computeResults(q) : [];
    if (activeResult >= results.length) activeResult = Math.max(0, results.length - 1);
    box.innerHTML = '';

    const head = document.createElement('div');
    head.className = 'set-results-head';
    const h2 = document.createElement('h2');
    h2.textContent = q ? `Search results for “${q}”` : 'Search results';
    const count = document.createElement('span');
    count.className = 'set-results-count';
    count.textContent = `${results.length} result${results.length === 1 ? '' : 's'}`;
    head.appendChild(h2);
    head.appendChild(count);
    box.appendChild(head);

    if (!results.length) {
      const empty = document.createElement('div');
      empty.className = 'set-empty';
      const t = document.createElement('div');
      t.className = 'set-empty-title';
      t.textContent = `No results for “${input.value.trim()}”`;
      const s = document.createElement('div');
      s.className = 'set-empty-sub';
      s.textContent = 'Try a broader word like “memory”, “password”, “theme” or “cookies”.';
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'btn';
      b.textContent = 'Clear search';
      b.addEventListener('click', () => clearSearch(true));
      empty.appendChild(t);
      empty.appendChild(s);
      empty.appendChild(b);
      box.appendChild(empty);
      return;
    }

    const listEl = document.createElement('div');
    listEl.className = 'set-result-list';
    listEl.setAttribute('role', 'listbox');
    listEl.setAttribute('aria-label', 'Settings search results');
    results.forEach((r, i) => {
      const item = document.createElement('div');
      item.className = 'set-result' + (i === activeResult ? ' on' : '');
      item.id = 'settings-result-' + i;
      item.setAttribute('role', 'option');
      item.setAttribute('tabindex', '-1');
      item.setAttribute('aria-selected', i === activeResult ? 'true' : 'false');

      const crumb = document.createElement('div');
      crumb.className = 'set-result-crumb';
      appendHighlighted(crumb, r.crumb, r.marks);
      const title = document.createElement('div');
      title.className = 'set-result-title';
      appendHighlighted(title, r.title, r.marks);
      const sub = document.createElement('div');
      sub.className = 'set-result-sub';
      appendHighlighted(sub, snippetAround(r.sub, r.marks), r.marks);

      item.appendChild(crumb);
      item.appendChild(title);
      item.appendChild(sub);
      item.addEventListener('click', () => openResult(r));
      listEl.appendChild(item);
    });
    box.appendChild(listEl);
    if (scrollTop) $('#settings-body').scrollTop = 0;
  }

  function updateActiveResult(scroll) {
    const items = document.querySelectorAll('#settings-results .set-result');
    items.forEach((el, i) => {
      const on = i === activeResult;
      el.classList.toggle('on', on);
      el.setAttribute('aria-selected', on ? 'true' : 'false');
    });
    const cur = items[activeResult];
    if (cur) {
      if (scroll) cur.scrollIntoView({ block: 'nearest' });
      $('#settings-search')?.setAttribute('aria-activedescendant', cur.id);
    }
  }

  function applyView(fromInput) {
    if (!chromeReady) return;
    const q = ($('#settings-search')?.value || '').trim();
    const navItems = document.querySelectorAll('#settings-nav .set-nav-item');
    navItems.forEach(b => {
      const on = !q && b.getAttribute('data-cat') === currentCat;
      b.classList.toggle('on', on);
      if (on) b.setAttribute('aria-current', 'true');
      else b.removeAttribute('aria-current');
    });

    const resBox = $('#settings-results');
    const panels = document.querySelectorAll('#settings-body .set-cat-panel');
    const clearBtn = $('#settings-search-clear');
    if (clearBtn) clearBtn.hidden = !q;

    if (q) {
      panels.forEach(p => { p.hidden = true; });
      if (resBox) resBox.hidden = false;
      $('#settings-search')?.setAttribute('aria-expanded', 'true');
      if (fromInput && q !== lastQuery) activeResult = 0;
      lastQuery = q;
      renderResults(!!fromInput);
    } else {
      lastQuery = '';
      activeResult = 0;
      results = [];
      if (resBox) resBox.hidden = true;
      $('#settings-search')?.setAttribute('aria-expanded', 'false');
      $('#settings-search')?.removeAttribute('aria-activedescendant');
      panels.forEach(p => { p.hidden = p.getAttribute('data-cat') !== currentCat; });
    }
  }

  function clearSearch(focusInput) {
    const input = $('#settings-search');
    if (!input) return;
    input.value = '';
    activeResult = 0;
    applyView(false);
    if (focusInput) input.focus();
  }

  function selectCategory(catId, opts) {
    if (!GROUPS[catId]) catId = 'general';
    currentCat = catId;
    if (!(opts && opts.keepQuery)) {
      const input = $('#settings-search');
      if (input) input.value = '';
    }
    applyView(false);
    const body = $('#settings-body');
    if (body) body.scrollTop = 0;
  }

  function flashRow(row) {
    if (!row) return;
    document.querySelectorAll('#settings-body .flash').forEach(el => { if (el !== row) el.classList.remove('flash'); });
    clearTimeout(flashTimer);
    row.classList.add('flash');
    flashTimer = setTimeout(() => row.classList.remove('flash'), 1600);
  }

  function openResult(r) {
    if (!r) return;
    clearSearch(false);
    selectCategory(r.catId, { keepQuery: true });
    const row = r.row;
    if (!row || !row.isConnected) return;
    row.scrollIntoView({ block: 'center' });
    flashRow(row);
    $('#settings-search')?.blur();
  }

  function resolveTarget(sectionId) {
    let id = String(sectionId || '').trim().replace(/^#?sec-/, '');
    if (ALIASES[id]) id = ALIASES[id];
    for (const c of Object.keys(GROUPS)) {
      if (GROUPS[c].includes(id)) return { catId: c, secId: id };
    }
    if (GROUPS[id]) return { catId: id };
    return { catId: currentCat || 'general' };
  }

  function jumpToSection(secId) {
    const sec = $('#sec-' + secId);
    if (!sec || !sec.isConnected) return;
    sec.scrollIntoView({ block: 'start' });
    clearTimeout(secFlashTimer);
    sec.classList.add('flash-sec');
    secFlashTimer = setTimeout(() => sec.classList.remove('flash-sec'), 1300);
  }

  function syncBounds() {
    const d = $('#settings-drawer');
    const content = $('#content');
    if (!d || !content || d.hidden) return;
    const r = content.getBoundingClientRect();
    const left = Math.round(r.left), top = Math.round(r.top);
    const width = Math.round(r.width), height = Math.round(r.height);
    if (width <= 0 || height <= 0) return;
    const key = `${left},${top},${width},${height}`;
    if (d.getAttribute('data-bounds') === key) return;
    d.setAttribute('data-bounds', key);
    d.style.left = left + 'px';
    d.style.top = top + 'px';
    d.style.right = 'auto';
    d.style.bottom = 'auto';
    d.style.width = width + 'px';
    d.style.height = height + 'px';
  }

  function openDrawer(sectionId) {
    // Plain re-open (Ctrl+, or the Settings button) toggles a settings view that's already open.
    if (openState && (sectionId === undefined || sectionId === null || sectionId === '')) {
      closeDrawer();
      return;
    }
    ensureChrome();
    openState = true;
    const d = $('#settings-drawer');
    d.hidden = false;
    window.NTASK?.settle();
    $('#settings-close').innerHTML = icon('close');
    document.body.classList.remove('drawer');
    if (sectionId !== undefined && sectionId !== null && sectionId !== '') {
      const target = resolveTarget(sectionId);
      currentCat = target.catId;
    }
    render();
    syncBounds();
    applyView(false);
    if (sectionId !== undefined && sectionId !== null && sectionId !== '') {
      const target = resolveTarget(sectionId);
      if (target.secId) setTimeout(() => { if (openState) jumpToSection(target.secId); }, 60);
    } else {
      setTimeout(() => { if (openState) $('#settings-search')?.focus(); }, 30);
    }
  }

  function closeDrawer() {
    openState = false;
    const d = $('#settings-drawer');
    if (d) d.hidden = true;
    window.NTASK?.settle();
    document.body.classList.remove('drawer');
    const a = document.activeElement;
    if (a && d && d.contains(a)) a.blur();
    if (window.NT && window.NT.giveBack) window.NT.giveBack();
  }

  document.addEventListener('DOMContentLoaded', () => {
    ensureChrome();
    $('#settings-close').addEventListener('click', closeDrawer);
    document.addEventListener('mousedown', (e) => {
      if (!openState) return;
      if (e.target.closest('#settings-drawer') || e.target.closest('#btn-settings') || e.target.closest('#btn-menu')) return;
      if (e.target.closest('.mi') || e.target.closest('#ctx-menu') || e.target.closest('#popover')) return;
      closeDrawer();
    });
    // Keep geometry (sidebar drags, top bar moves) and memory stats fresh while open.
    setInterval(() => {
      if (!openState) return;
      syncBounds();
      const el = $('#mem-stats');
      if (el) updateMemStats(el);
    }, 500);
  });

  window.NTSETTINGS = { open: openDrawer, close: closeDrawer, isOpen: () => openState, render, pass: renderPass, update: renderUpdate, exts: () => { if (openState) renderExts(); } };
})();
