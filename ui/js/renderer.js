'use strict';
// Graviton chrome renderer. Talks to the main process exclusively through
// window.graviton, a bridge that only this page gets.
(function () {
  const { icon } = window.NTICONS;
  const $ = (sel) => document.querySelector(sel);
  const invoke = (ch, payload) => window.graviton.invoke(ch, payload);

  const S = {
    settings: null,
    tabs: [], order: [], activeId: null,
    nav: {},
    blocked: 0,
    rules: 0,
    mem: {},
    findMode: false,
    maximized: false,
    galaxyDestroy: null,
  };

  // ---------- appearance -------------------------------------------------------

  function applyAppearance() {
    const st = S.settings;
    document.body.dataset.theme = st.theme;
    document.documentElement.style.setProperty('--accent', st.accent);
    document.documentElement.style.setProperty('--sbw', (st.tabLabels ? st.sidebarWidth : 64) + 'px');
    document.body.classList.toggle('no-labels', !st.tabLabels);
    document.body.classList.toggle('compact', !!st.compact);
    document.body.classList.toggle('reduce-motion', !!st.reduceMotion);
    // With the tabs along the top, the address bar always gets a row of its own.
    const atTop = st.sidebarSide === 'top';
    document.body.classList.toggle('topbar', !!st.topBar || atTop);
    document.body.classList.toggle('sidebar-right', st.sidebarSide === 'right');
    document.body.classList.toggle('tabs-top', atTop);
    layoutTopBar(!!st.topBar || atTop);
    // UI scale: zoom the sidebar + top bar. The page area follows #content.
    const scale = st.uiScale || 1;
    document.documentElement.style.setProperty('--ui-zoom', String(scale));
    // glass transparency + corner radius
    document.body.style.setProperty('--glass-a', String(Math.max(0.15, Math.min(0.95, (st.glassOpacity ?? 52) / 100))));
    document.documentElement.style.setProperty('--radius', (st.cornerRadius ?? 14) + 'px');

    if (st.theme === 'galaxy') {
      if (!S.galaxyDestroy) S.galaxyDestroy = window.NTGALAXY.init($('#galaxy-canvas'));
    } else if (S.galaxyDestroy) {
      S.galaxyDestroy(); S.galaxyDestroy = null;
    }
  }

  // The omnibox + nav row live in the sidebar by default; with the top bar on
  // they are MOVED (same DOM nodes, listeners intact) into the bar above the
  // page area.
  function layoutTopBar(on) {
    const topbar = $('#topbar');
    const omniWrap = $('#omnibox-wrap');
    const navRow = $('#nav-row'), extRow = $('#ext-row');
    topbar.hidden = !on;
    // Moving it would take the keyboard away from it.
    if (omniWrap.parentElement === (on ? topbar : $('#sidebar'))) return;
    if (on) {
      topbar.replaceChildren(omniWrap, navRow, extRow);
    } else {
      const sidebar = $('#sidebar');
      sidebar.insertBefore(extRow, $('#sidebar-main'));
      sidebar.insertBefore(navRow, extRow);
      sidebar.insertBefore(omniWrap, navRow);
    }
  }

  async function saveSettings(patch) {
    S.settings = await invoke('settings:set', patch);
    applyAppearance();
    showShield();
    renderTabs();
    if (window.NTSETTINGS && window.NTSETTINGS.isOpen()) window.NTSETTINGS.render();
  }

  // The browser has changed something in there by itself.
  window.graviton.on('ui:settings', v => { S.settings = v; if (window.NTSETTINGS && window.NTSETTINGS.isOpen()) window.NTSETTINGS.render(); });

  let dragId = null; // the tab that is being dragged
  let drawn = { cats: new Map(), tabs: new Map() }; // what the tab strip shows

  // ---------- tab strip ----------------------------------------------------------

  function tabById(id) { return S.tabs.find(t => t.id === id); }

  function hostOf(url) {
    try { return new URL(url).hostname.replace(/^www\./, ''); } catch { return ''; }
  }

  function nameOf(tab) {
    if (tab.title) return tab.title;
    const file = /^file:.*\/([^\/?#]+)/.exec(tab.url || '');
    try { return hostOf(tab.url) || (file ? decodeURIComponent(file[1]) : 'New tab'); } catch { return file[1]; }
  }

  function favHTML(tab) {
    if (tab.crashed) return icon('alert', 'badge-alert');
    if (tab.loading && tab.id === S.activeId) return '<span class="spin"></span>';
    if (tab.favicon) return `<img src="${tab.favicon.replace(/"/g, '&quot;')}" data-letter="${letterFor(tab)}">`;
    return `<span class="letter" style="color:${letterColor(tab)}">${letterFor(tab)}</span>`;
  }

  function letterFor(tab) {
    const host = hostOf(tab.url);
    return (host || 'N')[0].toUpperCase();
  }
  function letterColor(tab) {
    const host = hostOf(tab.url) || 'graviton';
    const hue = [...host].reduce((a, c) => a + c.charCodeAt(0), 0) % 360;
    return `hsl(${hue} 60% 72%)`;
  }
  // CSP forbids inline onerror= handlers; attach the favicon fallback here.
  function wireFaviconFavallbacks(root) {
    root.querySelectorAll('.fav img[data-letter]').forEach(img => {
      img.addEventListener('error', () => {
        const span = document.createElement('span');
        span.className = 'letter';
        span.textContent = img.dataset.letter;
        span.style.color = letterColor({ url: img.src });
        img.replaceWith(span);
      }, { once: true });
    });
  }

  function badgesHTML(tab) {
    if (tab.crashed) return icon('alert', 'badge-alert');
    if (tab.asks) return icon('ask', 'badge-ask');
    if (tab.audible) return icon('volume', 'badge-audio');
    if (tab.parked || !tab.live) return icon('moon', 'badge-moon');
    return '';
  }

  function renderTabs() {
    if (!S.settings) return; // ui:tabs can arrive before settings:get resolves
    const scroll = $('#tabs-scroll');
    const cats = S.settings.categories.filter(c => !c.waste).concat(S.settings.categories.filter(c => c.waste));
    const collapsed = new Set(S.settings.collapsedCategories || []);
    const old = drawn;
    drawn = { cats: new Map(), tabs: new Map() };
    // Makes an element only if there is none that would look the same.
    const keep = (kind, id, look, make, pic) => {
      let d = old[kind].get(id);
      if (!d || d.look !== look || d.pic !== pic) d = { look, pic, el: make() };
      drawn[kind].set(id, d);
      return d.el;
    };
    const fill = (to, list) => {
      if (list.length !== to.children.length || list.some((el, i) => to.children[i] !== el)) to.replaceChildren(...list);
    };
    let used = 0;

    const secs = cats.map(cat => {
      const ids = S.order.filter(id => (tabById(id)?.category || 'main') === cat.id);
      if (ids.length) used++;
      const cls = 'category' + (collapsed.has(cat.id) ? ' collapsed' : '') + (ids.length ? '' : ' empty');
      const sec = keep('cats', cat.id, [cls, cat.color, cat.name, ids.length, cat.waste].join('\n'), () => {
        const sec = document.createElement('section');
        sec.className = cls;
        sec.style.setProperty('--c', cat.color);
        sec.dataset.cat = cat.id;
        sec.innerHTML = `
        <header class="cat-head" draggable="false">
          <span class="cat-dot" style="--c:${cat.color}"></span>
          <span class="cat-name">${escapeHtml(cat.name)}</span>
          <span class="cat-count">${ids.length}</span>
          ${cat.waste && ids.length ? '<button class="cat-extra" data-act="clear-waste" title="Clear parked tabs">' + icon('trash') + '</button>' : ''}
          <span class="ic-chev">${icon('chevD')}</span>
        </header>
        <div class="cat-body"></div>`;
        sec.querySelector('.cat-head').addEventListener('click', (e) => {
          if (e.target.closest('.cat-extra')) return;
          toggleCategory(cat.id);
        });
        sec.querySelector('[data-act="clear-waste"]')?.addEventListener('click', async (e) => {
          e.stopPropagation();
          await invoke('tabs:clearParked');
          toast('trash', 'Parked tabs cleared');
        });
        return sec;
      });
      fill(sec.querySelector('.cat-body'), ids.map(tabById).filter(Boolean).map(t => {
        const cls = 'tab' + (t.id === S.activeId ? ' active' : '') + (t.parked ? ' parked' : '');
        const title = (t.title || t.url) + (t.parked ? ' — parked (won’t reopen on restart)' : !t.live ? ' — asleep' : t.asks ? ' — asks something' : '');
        const html = (t) => `
          <span class="fav">${favHTML(t)}</span>
          <span class="t-title">${escapeHtml(nameOf(t))}</span>
          <span class="t-badges">${badgesHTML(t)}</span>
          <button class="t-close" title="Close tab">${icon('close')}</button>`;
        return keep('tabs', t.id, [cls, title, html({ ...t, favicon: t.favicon && '-' })].join('\n'), () => {
          const el = document.createElement('div');
          el.className = cls;
          el.dataset.id = t.id;
          el.draggable = true;
          el.title = title;
          el.innerHTML = html(t);
          wireFaviconFavallbacks(el);
          return el;
        }, t.favicon);
      }));
      return sec;
    });
    document.body.classList.toggle('one-folder', used < 2);
    // Keeps its place while tabs along the top are drawn anew.
    const x = scroll.scrollLeft;
    fill(scroll, secs);
    scroll.scrollLeft = x;
    if (!dragId) scroll.querySelector('.tab.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function toggleCategory(id) {
    const col = new Set(S.settings.collapsedCategories || []);
    col.has(id) ? col.delete(id) : col.add(id);
    saveSettings({ collapsedCategories: [...col] });
  }

  function escapeHtml(s) {
    return String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }

  // ---------- tab interactions -----------------------------------------------------

  $('#tabs-scroll').addEventListener('click', async (e) => {
    const tabEl = e.target.closest('.tab');
    if (!tabEl) return;
    if (e.target.closest('.t-close')) { invoke('tabs:close', { id: tabEl.dataset.id }); return; }
    invoke('tabs:activate', { id: tabEl.dataset.id });
  });

  $('#tabs-scroll').addEventListener('auxclick', (e) => {
    if (e.button !== 1) return;
    const tabEl = e.target.closest('.tab');
    if (tabEl) { e.preventDefault(); invoke('tabs:close', { id: tabEl.dataset.id }); }
  });

  $('#tabs-scroll').addEventListener('contextmenu', (e) => {
    const tabEl = e.target.closest('.tab');
    const catEl = e.target.closest('.category');
    if (tabEl) { e.preventDefault(); tabContextMenu(e, tabEl.dataset.id); }
    else if (catEl) { e.preventDefault(); catContextMenu(e, catEl.dataset.cat); }
  });

  function tabContextMenu(e, id) {
    const t = tabById(id);
    const cats = S.settings.categories.filter(c => c.id !== t.category);
    const items = [
      { ic: 'reload', label: 'Reload', fn: () => { invoke('tabs:activate', { id }); invoke('nav:action', { action: 'reloadHard' }); } },
      { ic: 'tab', label: 'Duplicate', fn: () => invoke('tabs:duplicate', { id }) },
      { ic: 'zap', label: t.live ? 'Suspend now' : 'Wake up', fn: () => invoke(t.live ? 'tabs:suspend' : 'tabs:activate', { id }) },
      ...(cats.length ? [{ sep: true }, ...cats.map(c => ({
        ic: 'folder', label: 'Move to ' + c.name, dot: c.color, fn: () => invoke('tabs:move', { id, category: c.id }),
      }))] : []),
      { sep: true },
      { ic: 'close', label: 'Close', danger: true, fn: () => invoke('tabs:close', { id }) },
      { ic: 'trash', label: 'Close others in category', danger: true, fn: () => invoke('tabs:closeOthers', { id }) },
    ];
    showMenu(e.clientX, e.clientY, items);
  }

  function catContextMenu(e, catId) {
    const cat = S.settings.categories.find(c => c.id === catId);
    const items = [
      { ic: 'plus', label: 'New tab here', fn: () => invoke('tabs:create', { category: catId }) },
      ...(cat.waste
        ? [{ ic: 'history', label: 'Wake all parked tabs', fn: async () => { for (const t of S.tabs.filter(x => x.category === catId && x.parked)) await invoke('tabs:activate', { id: t.id }); } }]
        : []),
      { ic: 'gear', label: 'Rename / recolor…', fn: () => { openSettings('categories'); } },
      ...(cat.waste ? [{ ic: 'trash', label: 'Clear parked tabs', danger: true, fn: () => invoke('tabs:clearParked') }] : []),
    ];
    showMenu(e.clientX, e.clientY, items);
  }

  // drag & drop: reorder within/between categories
  const strip = $('#tabs-scroll'), ghost = $('#drag-ghost');
  const atTop = () => document.body.classList.contains('tabs-top');
  function unmark() {
    strip.querySelectorAll('.drop-before, .drop-after, .droptarget').forEach(el => el.classList.remove('drop-before', 'drop-after', 'droptarget'));
  }
  strip.addEventListener('dragstart', (e) => {
    const tabEl = e.target.closest('.tab');
    if (!tabEl) return;
    dragId = tabEl.dataset.id;
    e.dataTransfer.effectAllowed = 'move';
    const t = tabById(dragId);
    if (t?.url) e.dataTransfer.setData('text/uri-list', t.url);
    ghost.innerHTML = `<span class="fav">${favHTML(t)}</span><span class="t-title">${escapeHtml(nameOf(t))}</span>`;
    wireFaviconFavallbacks(ghost);
    setTimeout(() => { if (dragId) { tabEl.classList.add('dragging'); document.body.classList.add('dragging-tab'); } });
  });
  strip.addEventListener('drag', (e) => {
    if (!dragId) return;
    ghost.hidden = false;
    ghost.style.left = Math.max(4, Math.min(innerWidth - 214, e.clientX + 12)) + 'px';
    ghost.style.top = Math.max(4, Math.min(innerHeight - 34, e.clientY + 10)) + 'px';
  });
  strip.addEventListener('dragend', () => {
    dragId = null;
    ghost.hidden = true;
    unmark();
    document.body.classList.remove('dragging-tab');
    strip.querySelectorAll('.dragging').forEach(el => el.classList.remove('dragging'));
    giveBack();
  });
  strip.addEventListener('dragover', (e) => {
    if (!dragId) return;
    const tabEl = e.target.closest('.tab'), catEl = e.target.closest('.category');
    unmark();
    if (!catEl) return;
    e.preventDefault();
    if (tabEl && tabEl.dataset.id !== dragId) {
      const r = tabEl.getBoundingClientRect();
      const before = atTop() ? e.clientX < r.left + r.width / 2 : e.clientY < r.top + r.height / 2;
      tabEl.classList.add(before ? 'drop-before' : 'drop-after');
    } else if (!tabEl) catEl.classList.add('droptarget');
  });
  strip.addEventListener('dragleave', (e) => { if (!strip.contains(e.relatedTarget)) unmark(); });
  strip.addEventListener('drop', async (e) => {
    e.preventDefault();
    const id = dragId, tabEl = e.target.closest('.tab'), catEl = e.target.closest('.category');
    if (!id || !catEl) return;
    const category = catEl.dataset.cat;
    if (tabEl && tabEl.dataset.id !== id) {
      const next = tabEl.classList.contains('drop-before') ? tabEl : tabEl.nextElementSibling;
      const after = next?.dataset.id === id ? next.nextElementSibling : next;
      await invoke('tabs:move', { id, category, beforeId: after?.dataset.id || null });
    } else if (!tabEl) {
      // The label comes before the tabs: within its own folder, a tab dropped there goes first.
      const own = catEl.querySelector(`.tab[data-id="${id}"]`) && e.target.closest('.cat-head');
      await invoke('tabs:move', { id, category, beforeId: own && catEl.querySelector(`.tab:not([data-id="${id}"])`)?.dataset.id || null });
    }
  });

  // Along the top the wheel moves sideways, and free space moves the window.
  strip.addEventListener('wheel', (e) => { if (atTop() && !e.deltaX) { e.preventDefault(); strip.scrollLeft += e.deltaY; } });
  $('#sidebar').addEventListener('dblclick', (e) => {
    if (atTop() && !e.target.closest('.tab, .cat-head, button, #palette')) invoke('win:toggleMax');
  });

  // ---------- omnibox ----------------------------------------------------------------

  const omni = $('#omnibox'), omniWrap = $('#omnibox-wrap');

  let shown = {};    // the tab and the address that it shows
  let typed = false; // whether somebody has changed that

  function setOmniFromNav() {
    const { id, url } = S.nav;
    // Nobody searches in this tab yet.
    if (S.findMode && id !== S.findIn) return exitFindMode();
    const editing = typed && document.activeElement === omni && document.hasFocus();
    if (!S.findMode && (id !== shown.id || !typed || url !== shown.url && !editing)) {
      const text = S.nav.isNtp ? '' : url || '';
      if (omni.value !== text) {
        omni.value = text;
        if (document.activeElement === omni) omni.select();
      }
      typed = false;
      shown = { id, url };
    }
    omni.placeholder = S.findMode ? 'Find in page' : 'Search or enter address';
    omniWrap.classList.toggle('findmode', S.findMode);
    omniWrap.classList.toggle('secure', !!S.nav.secure && !S.findMode);
    $('#omni-leading').innerHTML = icon(S.findMode ? 'search' : (S.nav.isNtp ? 'search' : S.nav.secure ? 'lock' : 'globe'));
    $('#find-count').hidden = !S.findMode;
    if (!S.findMode) $('#find-count').textContent = '';
    $('#nav-back').disabled = !S.nav.canBack;
    $('#nav-fwd').disabled = !S.nav.canFwd;
    $('#nav-reload').innerHTML = icon(S.nav.loading ? 'stop' : 'reload');
    document.title = (S.nav.title ? S.nav.title + ' — ' : '') + 'Graviton';
  }

  const freshOmni = () => { typed = false; setOmniFromNav(); };
  omni.addEventListener('focus', () => {
    omniWrap.classList.add('expanded');
    omni.select();
  });
  // A click into it selects everything, as nearly always another address follows. Dragging does not.
  let entered = false;
  omni.addEventListener('mousedown', () => { entered = document.activeElement !== omni; });
  omni.addEventListener('click', () => {
    if (entered && omni.selectionStart === omni.selectionEnd) omni.select();
    entered = false;
  });
  omni.addEventListener('blur', () => setTimeout(() => omniWrap.classList.remove('expanded'), 120));
  omni.addEventListener('keydown', async (e) => {
    if (e.key === 'Enter') {
      if (S.findMode) {
        invoke('find:query', { text: omni.value, forward: !e.shiftKey, next: true });
      } else if (omni.value.trim()) {
        typed = false;
        await invoke('nav:goto', { url: omni.value });
        omni.blur();
      }
    } else if (e.key === 'Escape') {
      if (S.findMode) exitFindMode();
      else { typed = false; setOmniFromNav(); omni.blur(); }
    }
  });
  omni.addEventListener('input', () => {
    typed = true;
    if (S.findMode) invoke('find:query', { text: omni.value, forward: true, next: false });
  });

  function enterFindMode() {
    if (!S.findMode) {
      S.findMode = true;
      S.findIn = S.nav.id;
      omni.value = '';
      setOmniFromNav();
    }
    omni.focus();
    omni.select();
  }
  function exitFindMode(stay) {
    S.findMode = typed = false;
    invoke('find:stop');
    setOmniFromNav();
    if (!stay) omni.blur();
  }

  // ---------- nav buttons -----------------------------------------------------------

  $('#nav-back').addEventListener('click', () => invoke('nav:action', { action: 'back' }));
  $('#nav-fwd').addEventListener('click', () => invoke('nav:action', { action: 'forward' }));
  $('#nav-reload').addEventListener('click', () => invoke('nav:action', { action: S.nav.loading ? 'stop' : 'reload' }));
  $('#btn-palette').addEventListener('click', () => window.NTPALETTE.open());
  // The document's own click handler would close the menu again.
  $('#btn-menu').addEventListener('click', (e) => { e.stopPropagation(); openMenuPopover(e.currentTarget); });
  $('#omni-shield').addEventListener('click', (e) => {
    const site = webSite(S.nav.url);
    if (!site) return openSettings('blocking');
    e.stopPropagation();
    const r = e.currentTarget.getBoundingClientRect();
    showMenu(r.right - 200, r.bottom + 6, [blockItem(site), { ic: 'gear', label: 'Ad blocker settings', fn: () => openSettings('blocking') }]);
  });

  function openMenuPopover(btn) {
    const r = btn.getBoundingClientRect();
    showMenu(r.right - 200, r.bottom + 6, [
      { ic: 'plus', label: 'New tab', fn: () => invoke('tabs:create', {}) },
      { ic: 'zap', label: 'Suspend background tabs', fn: async () => { const n = await invoke('tabs:suspendAll'); toast('zap', `${n} tab${n === 1 ? '' : 's'} put to sleep`); } },
      { ic: 'sparkle', label: 'Toggle theme', fn: () => toggleTheme() },
      { sep: true },
      { ic: 'keyboard', label: 'Keyboard & mouse (F1)', fn: () => openShortcuts() },
      { ic: 'gear', label: 'Settings', fn: () => openSettings() },
      { ic: 'shield', label: `About Graviton`, fn: () => openSettings('updates') },
    ]);
  }

  function toggleTheme() {
    saveSettings({ theme: S.settings.theme === 'galaxy' ? 'liquid' : 'galaxy' });
  }
  $('#btn-theme').addEventListener('click', toggleTheme);
  $('#btn-settings').addEventListener('click', () => openSettings());
  $('#new-tab').addEventListener('click', () => invoke('tabs:create', {}));
  $('#nt-icon').innerHTML = icon('plus');
  $('#topbar').addEventListener('dblclick', (e) => { if (!e.target.closest('#omnibox-wrap, button')) invoke('win:toggleMax'); });

  // ---------- keyboard shortcuts overlay (F1) ---------------------------------

  const SHORTCUT_LIST = [
    ['Tabs', [
      ['Ctrl+T / Ctrl+W', 'new tab / close tab'],
      ['Ctrl+Shift+T', 'duplicate tab'],
      ['Ctrl+Tab / Ctrl+Shift+Tab', 'next / previous tab'],
      ['Alt+↓ / Alt+↑', 'next / previous tab'],
      ['Ctrl+1 … Ctrl+9', 'jump to tab 1–9'],
      ['Middle-click / hover ✕', 'close tab with mouse'],
    ]],
    ['Navigation', [
      ['Ctrl+L', 'focus address bar'],
      ['Ctrl+K', 'palette — tabs, history, commands, "go to"'],
      ['Ctrl+F', 'find in page (Enter / Shift+Enter to jump)'],
      ['Alt+← / Alt+→ or mouse buttons', 'back / forward'],
      ['Ctrl+R / Ctrl+Shift+R', 'reload / hard reload'],
      ['Ctrl+0 / Ctrl+= / Ctrl+-', 'reset / zoom in / zoom out'],
      ['F11', 'fullscreen on / off (Esc leaves a video)'],
      ['Right-click page', 'context menu (back, reload, links…)'],
    ]],
    ['Browser', [
      ['Ctrl+,', 'settings'],
      ['Ctrl+Shift+D', 'toggle Liquid Glass / Galaxy theme'],
      ['F1', 'this cheat sheet'],
      ['Esc', 'close overlay / palette / find'],
    ]],
  ];

  function buildShortcutsOverlay() {
    const el = $('#shortcuts-overlay');
    el.innerHTML = `<div class="sc-card" data-over>
      <h2>Keyboard &amp; mouse</h2>
      <div class="sc-sub">Everything in Graviton works with either device alone.</div>
      <div class="sc-grid">${SHORTCUT_LIST.map(([sec, rows]) => `
        <div class="sc-sec">${sec}</div>
        ${rows.map(([k, d]) => `<div class="sc-row"><span>${escapeHtml(d)}</span><kbd>${escapeHtml(k)}</kbd></div>`).join('')}
      `).join('')}</div>
    </div>`;
  }

  function openShortcuts() {
    buildShortcutsOverlay();
    $('#shortcuts-overlay').hidden = false;
  }
  function closeShortcuts() { $('#shortcuts-overlay').hidden = true; }
  $('#shortcuts-overlay').addEventListener('click', (e) => {
    if (!e.target.closest('.sc-card')) closeShortcuts();
  });

  // ---------- page context menu (mouse-only navigation) -------------------------

  function siteOf(url) {
    try { return new URL(url).host.replace(/:\d+$/, '').replace(/^www\./, ''); } catch { return ''; }
  }
  /** Takes a site off the list of those that are never darkened, or puts it there. */
  function darkSite(site, on) {
    const l = (S.settings.webDarkOff || []).filter(h => h !== site);
    saveSettings({ webDarkOff: on ? l : [...l, site] });
  }
  const webSite = url => /^https?:/.test(url || '') ? siteOf(url) : '';
  /** The entries that switch the ad blocker off for a site: its own, or that of one it belongs to. */
  const sparedBy = site => (S.settings.adblock.spared || []).filter(h => h === site || site.endsWith('.' + h));
  /** Blocks ads on a site again, or stops that. */
  function blockSite(site, on) {
    const by = sparedBy(site), l = (S.settings.adblock.spared || []).filter(h => !by.includes(h));
    return saveSettings({ adblock: { spared: on ? l : [...l, site] } });
  }
  /** The entry of a menu for that. What is on the page already only changes when it loads again. */
  function blockItem(site) {
    const item = (ic, label, change) => ({ ic, label, fn: async () => { await change(); invoke('nav:action', { action: 'reload' }); } });
    if (!S.settings.adblock.enabled) return item('shield', 'Turn on the ad blocker', () => saveSettings({ adblock: { enabled: true } }));
    const off = sparedBy(site).length > 0;
    return item(off ? 'shield' : 'unshield', off ? `Block ads on ${site}` : `Don't block ads on ${site}`, () => blockSite(site, off));
  }
  function showShield() {
    if (!S.settings) return;
    const el = $('#omni-shield'), site = webSite(S.nav.url), all = !S.settings.adblock.enabled, off = all || site && sparedBy(site).length > 0;
    el.innerHTML = icon(off ? 'unshield' : 'shield') + `<span>${off ? 'off' : fmt(S.blocked)}</span>`;
    el.classList.toggle('on', !off && S.blocked > 0);
    el.classList.toggle('spared', !!off);
    el.title = all ? 'The ad blocker is off' : off ? `The ad blocker is off on ${site}` : `${S.blocked.toLocaleString()} requests blocked · ${S.rules.toLocaleString()} rules`;
  }
  function nextWebDark() {
    const all = ['light', 'dark', 'force'], v = all[(all.indexOf(S.settings.webDark) + 1) % 3];
    saveSettings({ webDark: v });
    toast('moon', { light: 'Websites: light', dark: 'Websites: dark if they offer it', force: 'Websites: always dark' }[v]);
  }

  function pageContextMenu(p) {
    const items = [
      { ic: 'back', label: 'Back', fn: () => invoke('nav:action', { action: 'back' }) },
      { ic: 'fwd', label: 'Forward', fn: () => invoke('nav:action', { action: 'forward' }) },
      { ic: 'reload', label: 'Reload', fn: () => invoke('nav:action', { action: 'reload' }) },
    ];
    if (p.linkURL) {
      items.push({ sep: true });
      // Where a link leads is what the page says, and a new tab opens it like an address that the user typed. So files
      // of this computer and the browser's own pages are only offered on pages of the same kind.
      const scheme = (u) => (u || '').match(/^([a-z-]+):/)?.[1] || '';
      const to = scheme(p.linkURL);
      if (/^https?$/.test(to) || /^(file|data|blob|about|graviton)$/.test(to) && to === scheme(S.tabs.find(t => t.id === p.tabId)?.url)) items.push({ ic: 'plus', label: 'Open link in new tab', fn: () => invoke('tabs:create', { url: p.linkURL }) },
        { ic: 'moon', label: 'Open link in Waste', fn: () => invoke('tabs:create', { url: p.linkURL, category: 'waste' }) });
      items.push({ ic: 'folder', label: 'Copy link address', fn: () => invoke('clipboard:write', { text: p.linkURL }) });
    }
    if (/^https?:/.test(p.imageURL || '')) {
      items.push({ sep: true });
      items.push({ ic: 'plus', label: 'Open image in new tab', fn: () => invoke('tabs:create', { url: p.imageURL }) });
      items.push({ ic: 'folder', label: 'Copy image address', fn: () => invoke('clipboard:write', { text: p.imageURL }) });
    }
    const act = (ic, label, action) => items.push({ ic, label, fn: () => invoke('nav:action', { action }) });
    if (p.hasSelection || p.editable) items.push({ sep: true });
    if (p.hasSelection && p.editable) act('close', 'Cut', 'cut');
    if (p.hasSelection) act('folder', 'Copy selection', 'copySelection');
    if (p.editable) { act('plus', 'Paste', 'paste'); act('tab', 'Select all', 'selectAll'); }
    if (p.logins) items.push({ ic: 'shield', label: 'Log in with Proton Pass…', fn: () => invoke('pass:ask') });
    const site = siteOf(S.tabs.find(t => t.id === p.tabId)?.url);
    const dark = S.settings.webDark, off = (S.settings.webDarkOff || []).includes(site);
    items.push({ sep: true });
    if (dark === 'force' && site) items.push({ ic: 'moon', label: off ? `Darken ${site}` : `Don't darken ${site}`, fn: () => darkSite(site, off) });
    else items.push({ ic: 'moon', label: 'Always dark websites', fn: () => saveSettings({ webDark: 'force' }) });
    const web = webSite(S.tabs.find(t => t.id === p.tabId)?.url);
    if (web) items.push(blockItem(web));
    items.push(...window.NTEXTS.menu(p.exts));
    items.push(
      { sep: true },
      { ic: 'zoom', label: 'Zoom in', fn: () => invoke('nav:action', { action: 'zoomIn' }) },
      { ic: 'zoom', label: 'Reset zoom', fn: () => invoke('nav:action', { action: 'zoomReset' }) },
      { sep: true },
      { ic: 'folder', label: 'Copy a problem report', fn: () => invoke('page:report') },
      { ic: 'tab', label: 'Duplicate tab', fn: () => invoke('tabs:duplicate', { id: p.tabId }) },
      { ic: 'zap', label: 'Suspend this tab', fn: () => invoke('tabs:suspend', { id: p.tabId }) },
      { ic: 'close', label: 'Close tab', danger: true, fn: () => invoke('tabs:close', { id: p.tabId }) },
    );
    showMenu(p.x, p.y, items);
  }

  // ---------- menus / toasts ---------------------------------------------------------

  function showMenu(x, y, items) {
    const menu = $('#ctx-menu');
    menu.innerHTML = items.map((it, i) => it.sep
      ? '<div class="mi-sep"></div>'
      : `<div class="mi${it.danger ? ' danger' : ''}${it.off ? ' off' : ''}" data-i="${i}">${it.dot ? `<span class="cat-dot" style="--c:${it.dot};width:8px;height:8px"></span>` : icon(it.ic)}<span>${escapeHtml(it.label)}</span>${it.items ? `<span class="mi-more">${icon('fwd')}</span>` : ''}</div>`
    ).join('');
    menu.hidden = false;
    const mw = menu.offsetWidth, mh = menu.offsetHeight;
    menu.style.left = Math.max(8, Math.min(x, innerWidth - mw - 8)) + 'px';
    menu.style.top = Math.max(8, Math.min(y, innerHeight - mh - 8)) + 'px';
    menu.scrollTop = 0;
    menu.querySelectorAll('.mi').forEach(el => el.addEventListener('click', (e) => {
      const it = items[+el.dataset.i];
      if (it.off || it.items) {
        // The menu stays, or shows what is behind this.
        e.stopPropagation();
        if (it.items) showMenu(x, y, it.items);
        return;
      }
      hideMenu();
      it.fn?.();
    }));
  }
  function hideMenu() { $('#ctx-menu').hidden = true; }
  document.addEventListener('click', (e) => { if (!e.target.closest('#ctx-menu')) hideMenu(); giveBack(); });
  document.addEventListener('auxclick', giveBack);
  window.addEventListener('blur', () => { if (!$('#ctx-menu').hidden) { hideMenu(); giveBack(); } });

  /** Lets the page have the keyboard again, unless something here needs it. */
  function giveBack() {
    const a = document.activeElement;
    if (window.NTASK.isOpen() && !a?.matches('#ask *, input:not([type=checkbox])')) return window.NTASK.focus();
    if (a?.matches('input:not([type=checkbox]), select') && !a.closest('[hidden]')) return;
    if (!$('#ctx-menu').hidden || !$('#shortcuts-overlay').hidden || window.NTPALETTE.isOpen() || window.NTSETTINGS.isOpen() || window.NTLOADS.isOpen() || window.NTFILES.isOpen()) return;
    invoke('page:focus');
  }

  /** Advice stays until it is closed, everything else goes away by itself. */
  function toast(ic, msg, stay, act, more) {
    const el = document.createElement('div');
    el.className = 'toast';
    el.innerHTML = `${icon(ic)}<span>${escapeHtml(msg)}</span><button class="x">${icon('close')}</button>`;
    if (act) {
      const b = document.createElement('button');
      b.className = 'btn sm';
      b.textContent = act[0];
      b.addEventListener('click', () => { el.remove(); act[1](); });
      el.querySelector('.x').before(b);
    }
    el.querySelector('.x').addEventListener('click', () => el.remove());
    $('#toasts').appendChild(el);
    if (!stay) setTimeout(() => { el.style.transition = 'opacity .3s'; el.style.opacity = '0'; setTimeout(() => { if (el.isConnected) more?.gone(); el.remove(); }, 320); }, more?.lasts ?? 4200);
    return el;
  }
  // What an extension has to say. It hears what becomes of it.
  const notes = new Map();
  function extNote(n) {
    const key = n.ext + ' ' + n.no, say = (what, button) => { if (n.ext) invoke('ext:note', { id: n.ext, no: n.no, what, button }); };
    notes.get(key)?.remove();
    const el = toast('puzzle', n.msg, n.stays, null, { lasts: 9000, gone: () => { notes.delete(key); say('gone'); } });
    el.classList.add('ext-note');
    el.querySelector('span').addEventListener('click', () => say('click'));
    el.querySelector('.x').addEventListener('click', () => { notes.delete(key); say('close'); });
    const row = document.createElement('div');
    if (n.buttons.length) el.append(row);
    n.buttons.forEach((t, i) => {
      const b = document.createElement('button');
      b.className = 'btn sm';
      b.textContent = t;
      b.addEventListener('click', () => say('button', i));
      row.append(b);
    });
    if (n.ext) notes.set(key, el);
  }

  // ---------- window controls / resize ------------------------------------------------

  $('#wc-min').innerHTML = icon('min');
  $('#wc-max').innerHTML = icon('max');
  $('#wc-close').innerHTML = icon('close');
  $('#logo').innerHTML = window.NTICONS.logo;
  $('#wc-min').addEventListener('click', () => invoke('win:minimize'));
  $('#wc-max').addEventListener('click', () => invoke('win:maximize'));
  $('#wc-close').addEventListener('click', () => invoke('win:close'));
  $('#titlebar').addEventListener('dblclick', () => invoke('win:toggleMax'));
  $('#win-chip').addEventListener('dblclick', (e) => {
    if (!e.target.closest('button')) invoke('win:toggleMax');
  });

  const resizeBar = $('#sidebar-resize');
  resizeBar.addEventListener('mousedown', (e) => {
    e.preventDefault();
    const startX = e.clientX, startW = S.settings.sidebarWidth;
    const zoom = S.settings.uiScale || 1;
    const rightSide = S.settings.sidebarSide === 'right';
    const move = (ev) => {
      // left rail grows to the right; right rail grows to the left
      const dx = rightSide ? startX - ev.clientX : ev.clientX - startX;
      const w = Math.max(210, Math.min(460, Math.round(startW + dx / zoom)));
      S.settings.sidebarWidth = w;
      document.documentElement.style.setProperty('--sbw', w + 'px');
    };
    const up = () => {
      removeEventListener('mousemove', move); removeEventListener('mouseup', up);
      saveSettings({ sidebarWidth: S.settings.sidebarWidth });
    };
    addEventListener('mousemove', move); addEventListener('mouseup', up);
  });

  // ---------- keyboard: escape priorities ---------------------------------------------

  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    escape();
    giveBack();
  });
  function escape() {
    if (window.NTFILES.isOpen()) return window.NTFILES.escape();
    if (!$('#shortcuts-overlay').hidden) return closeShortcuts();
    if (!$('#ctx-menu').hidden) return hideMenu();
    if (window.NTLOADS.isOpen()) return window.NTLOADS.close();
    if (window.NTPALETTE.isOpen()) return window.NTPALETTE.close();
    if (S.findMode) return exitFindMode();
    if (window.NTSETTINGS?.isOpen()) return window.NTSETTINGS.close();
    if (document.activeElement === omni) { typed = false; setOmniFromNav(); omni.blur(); }
  }

  // ---------- push subscriptions ------------------------------------------------------

  const sub = (ch, fn) => window.graviton.on(ch, fn);

  sub('ui:tabs', (data) => {
    // Icons are only sent when they are new.
    for (const t of data.tabs) t.favicon ??= tabById(t.id)?.favicon;
    S.tabs = data.tabs; S.order = data.order; S.activeId = data.activeId;
    if (!window.NTPALETTE.isOpen()) renderTabs();
  });
  sub('ui:nav', (data) => { S.nav = data; setOmniFromNav(); showShield(); });
  sub('ui:newPage', () => { if (S.findMode) exitFindMode(); });
  sub('ui:adblock', (stats) => {
    [S.blocked, S.rules] = [stats.blocked, stats.rules];
    showShield();
  });
  sub('ui:mem', (m) => {
    S.mem = m;
    const bits = [];
    if (m.asleep) bits.push(`${m.asleep} asleep`);
    if (m.parked) bits.push(`${m.parked} parked`);
    bits.push(m.limitMB ? `${m.totalMB} of ${m.limitMB} MB` : `${m.totalMB} MB`);
    if (m.savedMB) bits.push(`${m.savedMB} MB saved`);
    $('#stat-mem').textContent = bits.join(' · ');
    $('#stat-mem').classList.toggle('tight', !!m.tight);
  });
  // The page has the keyboard now.
  sub('ui:left', () => {
    document.activeElement?.blur();
    window.NTPALETTE.close();
  });
  sub('ui:maximized', (v) => {
    S.maximized = v;
    $('#wc-max').innerHTML = icon(v ? 'restore' : 'max');
  });
  // Only the page can be seen: a video fills the screen, or F11.
  sub('ui:bare', (v) => {
    document.body.classList.toggle('bare', v);
    if (!v) for (const t of document.querySelectorAll('.toast')) if (t.textContent.includes('Esc')) t.remove();
  });
  sub('ui:find', (r) => {
    $('#find-count').textContent = r ? `${r.active}/${r.total}` : '';
  });
  sub('ui:notice', (n) => {
    if (n.kind === 'suspend') toast('zap', `${n.count} background tab${n.count > 1 ? 's' : ''} put to sleep — memory released`);
    else if (n.kind === 'download') toast('check', n.msg);
    else if (n.kind === 'failed') toast('alert', n.msg);
    else if (n.kind === 'ext') extNote(n);
    else if (n.kind === 'ext-gone') { notes.get(n.ext + ' ' + n.no)?.remove(); notes.delete(n.ext + ' ' + n.no); }
    else {
      // Some of these are a tab's words: never long, and what only tabs say does not look like news of the browser.
      const msg = String(n.msg || '');
      toast(n.kind === 'advice' ? 'globe' : 'sparkle', msg.length > 300 ? msg.slice(0, 300) + '…' : msg, n.kind === 'advice');
    }
  });
  sub('ui:pass', (p) => window.NTSETTINGS?.pass(p));
  sub('ui:update', (u) => {
    window.NTSETTINGS?.update(u);
    if (u.state === 'ready') toast('sparkle', `Graviton ${u.text} is ready`, true, ['Restart', () => invoke('update:restart')]);
    if (u.state === 'elsewhere') toast('sparkle', `Graviton ${u.text} is out`, true, ['Show', () => openSettings('updates')]);
  });
  sub('ui:files', (d) => window.NTFILES.show(d));
  sub('ui:omniboxFocus', (opts) => {
    if (opts?.palette) window.NTPALETTE.open();
    else if (opts?.find) enterFindMode();
    else {
      if (S.findMode) exitFindMode(true);
      omni.focus();
      omni.select();
    }
  });
  sub('ui:openSettings', (section) => openSettings(section));
  sub('ui:openPalette', () => window.NTPALETTE.open());
  sub('ui:openShortcuts', () => openShortcuts());
  sub('ui:ctxmenu', pageContextMenu);
  sub('ui:themeChanged', (theme) => {
    // Ctrl+Shift+D is handled in the main process (it fires even while a page
    // view has focus), so the renderer has to pull the new theme into its own
    // state and re-apply it here.
    if (!theme || !S.settings) return;
    S.settings.theme = theme;
    applyAppearance();
    if (window.NTSETTINGS && window.NTSETTINGS.isOpen()) window.NTSETTINGS.render();
  });

  function fmt(n) {
    if (n >= 1e6) return (n / 1e6).toFixed(1) + 'M';
    if (n >= 1e3) return (n / 1e3).toFixed(n >= 1e4 ? 0 : 1) + 'k';
    return String(n);
  }

  // ---------- boot ---------------------------------------------------------------------

  function openSettings(section) {
    if (window.NTSETTINGS) window.NTSETTINGS.open(section);
  }

  (async function boot() {
    S.settings = await invoke('settings:get');
    applyAppearance();
    $('#nav-back').innerHTML = icon('back');
    $('#nav-fwd').innerHTML = icon('fwd');
    $('#nav-reload').innerHTML = icon('reload');
    $('#btn-palette').innerHTML = icon('cmd');
    $('#btn-menu').innerHTML = icon('dots');
    $('#btn-theme').innerHTML = icon('sparkle');
    $('#btn-settings').innerHTML = icon('gear');
    renderTabs();
    setOmniFromNav();
    showShield();
    window.NT = { S, enterFindMode, saveSettings, invoke, toast, toggleTheme, darkSite, blockSite, nextWebDark, openSettings, escapeHtml, giveBack, renderTabs, showMenu, freshOmni };
    window.NTSHORTCUTS = { open: openShortcuts };
    invoke('app:ready');
  })();
})();
