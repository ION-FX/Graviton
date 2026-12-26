'use strict';
// Settings drawer. Opens over the right side of the window; the page view is
// narrowed while it's open (see body.drawer in chrome.css).
(function () {
  const $ = (sel) => document.querySelector(sel);
  const { icon } = window.NTICONS;

  let openState = false;

  function switchRow(label, checked, onchange, sub) {
    const row = document.createElement('div');
    row.className = 'set-row';
    row.innerHTML = `
      <div class="grow">${label}${sub ? `<span class="sub">${sub}</span>` : ''}</div>
      <label class="switch"><input type="checkbox" ${checked ? 'checked' : ''}><span class="track"></span></label>`;
    row.querySelector('input').addEventListener('change', (e) => onchange(e.target.checked));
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

  function section(title, id) {
    const s = document.createElement('div');
    s.className = 'set-section';
    if (id) s.id = 'sec-' + id;
    s.innerHTML = `<h3>${title}</h3>`;
    return s;
  }

  function render() {
    const body = $('#settings-body');
    const st = NT.S.settings;
    body.innerHTML = '';

    // ---- Appearance ----
    const app = section('Appearance', 'appearance');
    const themes = document.createElement('div');
    themes.className = 'set-row';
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
    accent.innerHTML = `<div class="grow">Accent color</div><input type="color" value="${st.accent}">`;
    pickColor(accent.querySelector('input'), v => NT.saveSettings({ accent: v }));
    app.appendChild(accent);

    app.appendChild(selectRow('Websites',
      [['light', 'Light'], ['dark', 'Dark if they offer it'], ['force', 'Always dark']], st.webDark || 'dark',
      v => NT.saveSettings({ webDark: v }), 'Always dark also recolors pages that have no dark design. Right-click a page to leave a site out'));
    for (const h of st.webDark === 'force' ? st.webDarkOff || [] : []) {
      const r = document.createElement('div');
      r.className = 'set-row';
      r.innerHTML = '<div class="grow"></div><button class="btn sm">Darken again</button>';
      r.firstChild.textContent = h + ' keeps its own colors';
      r.lastChild.addEventListener('click', () => NT.darkSite(h, true));
      app.appendChild(r);
    }

    app.appendChild(switchRow('Show tab names', st.tabLabels, v => NT.saveSettings({ tabLabels: v }), 'Off = icon-only tabs'));
    app.appendChild(switchRow('Compact density', st.compact, v => NT.saveSettings({ compact: v })));
    app.appendChild(switchRow('Reduce motion', st.reduceMotion, v => NT.saveSettings({ reduceMotion: v })));

    const width = document.createElement('div');
    width.className = 'set-row';
    width.innerHTML = `<div class="grow">Sidebar width <span class="sub">${st.sidebarWidth}px — or drag the divider</span></div>
      <input type="range" min="210" max="460" step="2" value="${st.sidebarWidth}">`;
    width.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ sidebarWidth: +e.target.value }));
    if (!atTop) app.appendChild(width);


    const glassRow = document.createElement('div');
    glassRow.className = 'set-row';
    glassRow.innerHTML = `<div class="grow">Glass transparency <span class="sub">${st.glassOpacity ?? 52}% opacity</span></div>
      <input type="range" min="20" max="90" step="2" value="${st.glassOpacity ?? 52}">`;
    glassRow.querySelector('input').addEventListener('input', (e) => {
      document.body.style.setProperty('--glass-a', String(e.target.value / 100));
    });
    glassRow.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ glassOpacity: +e.target.value }));
    app.appendChild(glassRow);

    const radiusRow = document.createElement('div');
    radiusRow.className = 'set-row';
    radiusRow.innerHTML = `<div class="grow">Corner roundness <span class="sub">${st.cornerRadius ?? 14}px</span></div>
      <input type="range" min="4" max="22" step="1" value="${st.cornerRadius ?? 14}">`;
    radiusRow.querySelector('input').addEventListener('input', (e) => {
      document.documentElement.style.setProperty('--radius', e.target.value + 'px');
    });
    radiusRow.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ cornerRadius: +e.target.value }));
    app.appendChild(radiusRow);

    app.appendChild(selectRow('Interface size',
      [['0.9', '90%'], ['1', '100%'], ['1.1', '110%'], ['1.25', '125%']], String(st.uiScale || 1),
      v => NT.saveSettings({ uiScale: +v }), 'Sidebar and top bar'));
    app.appendChild(selectRow('Default page zoom',
      [['0.75', '75%'], ['0.9', '90%'], ['1', '100%'], ['1.1', '110%'], ['1.25', '125%'], ['1.5', '150%']],
      String(st.pageZoom || 1), v => NT.saveSettings({ pageZoom: +v }), 'Applies to every site'));
    app.appendChild(switchRow('Show clock on new-tab page', st.ntpShowClock !== false, v => NT.saveSettings({ ntpShowClock: v })));

    const ql = section('New-tab quick links');
    for (const [i, l] of st.quickLinks.entries()) {
      const row = document.createElement('div');
      row.className = 'list-row';
      row.innerHTML = `<span class="name">${NT.escapeHtml(l.title)}</span><span class="meta">${NT.escapeHtml(l.url.replace(/^https?:\/\//, ''))}</span>
        <button class="btn sm danger" data-i="${i}">Remove</button>`;
      row.querySelector('button').addEventListener('click', () => {
        const links = [...st.quickLinks]; links.splice(i, 1); NT.saveSettings({ quickLinks: links });
      });
      ql.appendChild(row);
    }
    const addForm = document.createElement('div');
    addForm.className = 'set-row';
    addForm.innerHTML = `
      <input type="text" placeholder="Name" style="width:90px">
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
    app.appendChild(ql);
    body.appendChild(app);

    // ---- Tabs & memory ----
    const mem = section('Tabs & memory', 'memory');
    // Tabs come back with their history, their place on the page and their place in a video.
    const sleepRow = (key, label, on, off) => {
      const row = document.createElement('div');
      row.className = 'set-row';
      const text = (v) => (v ? v + ' min ' + on : off);
      row.innerHTML = `<div class="grow">${label} <span class="sub">${text(st[key])}</span></div>
      <input type="range" min="0" max="60" step="1" value="${st[key]}">`;
      const input = row.querySelector('input');
      input.addEventListener('input', () => { row.querySelector('.sub').textContent = text(+input.value); });
      input.addEventListener('change', () => NT.saveSettings({ [key]: +input.value }));
      mem.appendChild(row);
    };
    const limit = document.createElement('div');
    limit.className = 'set-row';
    const most = Math.max(1024, Math.min(8192, Math.floor((NT.S.mem?.computerMB || 8192) / 256) * 256));
    const limitText = (v) => (v ? `${v} MB — near it, tabs go to sleep, the longest unused first` : 'none');
    limit.innerHTML = `<div class="grow">Memory limit <span class="sub">${limitText(st.memoryLimitMB)}</span></div>
      <input type="range" min="0" max="${most}" step="256" value="${st.memoryLimitMB}">`;
    limit.querySelector('input').addEventListener('input', (e) => { limit.querySelector('.sub').textContent = limitText(+e.target.value); });
    limit.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ memoryLimitMB: +e.target.value }));
    mem.appendChild(limit);
    const full = st.suspendWhen === 'full';
    mem.appendChild(selectRow('Put tabs to sleep', [['idle', 'After some time'], ['full', 'When memory is low']], st.suspendWhen, v => NT.saveSettings({ suspendWhen: v }),
      full ? `From 90% of ${st.memoryLimitMB ? 'the limit, or ' : ''}the computer's memory` : 'The times are below'));
    if (!full) {
      sleepRow('suspendAfterMin', 'Suspend background tabs after', 'idle — frees their memory', 'never');
      sleepRow('suspendVideoMin', 'Suspend video tabs after', 'idle — they keep their place', 'like the others');
      sleepRow('suspendFrontMin', 'Suspend the open tab after', 'idle, if nothing plays', 'never');
    }
    mem.appendChild(switchRow('Lazy session restore', st.lazyRestore, v => NT.saveSettings({ lazyRestore: v }), 'Tabs reload one by one as you click them'));
    mem.appendChild(switchRow('Notify me when tabs are put to sleep', st.suspendToasts !== false, v => NT.saveSettings({ suspendToasts: v })));

    const now = document.createElement('div');
    now.className = 'set-row';
    now.innerHTML = `<button class="btn primary">Suspend all background tabs now</button>`;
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
    body.appendChild(mem);

    // ---- Videos ----
    const vid = section('Videos', 'videos');
    vid.appendChild(switchRow('Prefer VP9 and H.264 to AV1', st.avoidAv1 !== false, v => NT.saveSettings({ avoidAv1: v }),
      'Sites like YouTube compress AV1 the most. Off saves data. Counts from the next time a page is loaded'));
    body.appendChild(vid);

    // ---- Downloads ----
    const dl = section('Downloads', 'downloads');
    dl.insertAdjacentHTML('beforeend', `<div class="set-row"><div class="grow">Files are saved to your Downloads folder</div></div>`);
    const dlRow = document.createElement('div');
    dlRow.className = 'set-row';
    dlRow.innerHTML = `<button class="btn">Open downloads folder</button>`;
    dlRow.querySelector('button').addEventListener('click', () => NT.invoke('app:openDownloads'));
    dl.appendChild(dlRow);
    body.appendChild(dl);

    // ---- Blocking & privacy ----
    const blk = section('Blocking & privacy', 'blocking');
    const ab = st.adblock;
    blk.appendChild(switchRow('Built-in ad & tracker blocker', ab.enabled, v => NT.saveSettings({ adblock: { enabled: v } })));
    blk.appendChild(switchRow('Cosmetic filtering (hide ad slots)', ab.cosmetic, v => NT.saveSettings({ adblock: { cosmetic: v } })));
    blk.appendChild(switchRow('Strict tracking protection', ab.strictTracking, v => NT.saveSettings({ adblock: { strictTracking: v } }), 'Blocks third-party cookies'));

    const counters = document.createElement('div');
    counters.className = 'set-row';
    counters.innerHTML = `<div class="grow">Blocked so far <span class="sub">${NT.S.blocked.toLocaleString()} requests</span></div><div class="sub" data-rules></div>`;
    blk.appendChild(counters);
    NT.invoke('adblock:stats').then(s => { counters.querySelector('[data-rules]').textContent = `${s.rules.toLocaleString()} rules in use`; });

    // These change the settings behind our back; saving nothing gets them.
    const change = async (chan, p) => { await NT.invoke(chan, p); await NT.saveSettings({}); };
    for (const l of ab.lists) {
      const row = document.createElement('div');
      row.className = 'list-row';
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
    addList.innerHTML = `
      <input type="text" placeholder="List name" style="width:100px">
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
    upd.innerHTML = `<button class="btn">Update all filter lists</button>`;
    upd.querySelector('button').addEventListener('click', async () => {
      await change('adblock:updateAll');
    });
    blk.appendChild(upd);
    body.appendChild(blk);

    // ---- Proton Pass ----
    const pp = section('Proton Pass', 'pass');
    pp.appendChild(document.createElement('div'));
    body.appendChild(pp);
    NT.invoke('pass:state').then(renderPass);

    // ---- Categories ----
    const catSec = section('Categories', 'categories');
    for (const c of st.categories) {
      const row = document.createElement('div');
      row.className = 'list-row';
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
    catSec.appendChild(selectRow('Default category for new tabs',
      st.categories.filter(c => !c.waste).map(c => [c.id, c.name]), st.defaultCategory,
      v => NT.saveSettings({ defaultCategory: v })));
    catSec.insertAdjacentHTML('beforeend',
      `<div class="set-row"><div class="grow" style="font-size:11.5px;color:var(--text-faint)">Tabs in <b>Waste</b> stay listed after a restart but never load — click one to wake it.</div></div>`);
    body.appendChild(catSec);

    // ---- Startup & search ----
    const start = section('Startup & search', 'startup');
    start.appendChild(switchRow('Reopen tabs on startup', st.restoreSession, v => NT.saveSettings({ restoreSession: v })));
    const restoreCats = document.createElement('div');
    restoreCats.className = 'set-row';
    restoreCats.innerHTML = `<div class="grow">Categories to restore <span class="sub">Waste is never restored</span></div>`;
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
        v => NT.saveSettings({ searchEngine: v })));
      const custom = document.createElement('div');
      custom.className = 'set-row';
      custom.innerHTML = `<div class="grow">Custom engine URL <span class="sub">use %s for the query</span></div>
        <input type="text" placeholder="https://example.com/search?q=%s" value="${NT.escapeHtml(st.customEngine)}" style="width:190px">`;
      custom.querySelector('input').addEventListener('change', (e) => NT.saveSettings({ customEngine: e.target.value }));
      start.appendChild(custom);
    });
    body.appendChild(start);

    // ---- Updates ----
    const up = section('Updates', 'updates');
    up.appendChild(document.createElement('div'));
    body.appendChild(up);
    NT.invoke('update:state').then(renderUpdate);

    // ---- Data ----
    const data = section('Data & privacy', 'data');
    const exitSec = document.createElement('div');
    exitSec.className = 'set-row';
    exitSec.innerHTML = `<div class="grow">Clear on exit <span class="sub">wipes the chosen data every time you quit</span></div>`;
    data.appendChild(exitSec);
    data.appendChild(switchRow('…cache on exit', st.clearOnExit.cache === true, v => NT.saveSettings({ clearOnExit: { cache: v } })));
    data.appendChild(switchRow('…cookies and site data on exit', st.clearOnExit.cookies === true, v => NT.saveSettings({ clearOnExit: { cookies: v } })));
    data.appendChild(switchRow('…history on exit', st.clearOnExit.history === true, v => NT.saveSettings({ clearOnExit: { history: v } })));
    const dataRow = document.createElement('div');
    dataRow.className = 'set-row';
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
    data.insertAdjacentHTML('beforeend',
      `<div class="stat-block">Graviton <span data-v></span> · own engine, written in Rust<br>All data lives in <b>~/.local/share/graviton</b><br><span data-lock></span></div>`);
    NT.invoke('app:version').then(v => { data.querySelector('[data-v]').textContent = v; });
    NT.invoke('app:lock').then(t => { data.querySelector('[data-lock]').textContent = t; });
    body.appendChild(data);
  }

  /** New versions of Graviton: what is there, and what is being done about it. */
  function renderUpdate(u) {
    const box = $('#sec-updates')?.lastElementChild;
    if (!box) return;
    const have = `This is Graviton ${u.version}`, t = NT.escapeHtml(u.text);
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
    if (!u.own) return;
    box.appendChild(switchRow('Update by itself', NT.S.settings.autoUpdate !== false, v => NT.saveSettings({ autoUpdate: v }),
      'Looks at Graviton\'s page on GitHub twice a day. Only versions signed by its makers are taken'));
    const btn = (what, label, cls = '') => `<button class="btn ${cls}" data-u="${what}">${label}</button>`;
    const row = document.createElement('div');
    row.className = 'set-row';
    row.innerHTML = { look: '', get: '', ready: btn('restart', 'Restart now', 'primary'), there: btn('get', 'Update now', 'primary') }[u.state] ?? btn('look', 'Look for a new version');
    row.insertAdjacentHTML('beforeend', '<button class="btn" data-news>What is new</button>');
    row.querySelector('[data-u]')?.addEventListener('click', (e) => NT.invoke('update:' + e.target.dataset.u));
    row.querySelector('[data-news]').addEventListener('click', () => { closeDrawer(); NT.invoke('tabs:create', { url: 'https://github.com/ION-FX/Graviton/releases' }); });
    box.appendChild(row);
  }

  /** Logins come from Proton's own program, `pass-cli`; this is about getting and connecting it. */
  function renderPass(p) {
    const box = $('#sec-pass')?.lastElementChild;
    if (!box) return;
    const sites = p.sites === 1 ? '1 login' : `${p.sites} logins`;
    const about = {
      missing: ['Fill in your logins from Proton Pass', 'Needs a paid Proton plan and Proton\'s own program, pass-cli. Graviton can fetch it from proton.me (55 MB) and checks that it is genuine.'],
      installing: ['Fetching pass-cli from proton.me…', '55 MB'],
      out: ['Fill in your logins from Proton Pass', 'Your vault stays with Proton. A password is fetched only when you pick its login.'],
      signing: p.ask ? ['Your vault has a second password', 'It goes to Proton\'s program and is not kept.']
        : p.link ? ['Sign in on Proton\'s page', 'Open it in another browser on this computer, or copy the link to any device: Proton\'s page does not work in Graviton yet. This page notices when you are done.']
        : ['Getting a sign-in link from Proton…', ''],
      in: [p.loading ? 'Reading your vault…' : p.listed ? `Connected: ${sites}` : 'Connected', 'Click into an empty login field to pick a login. Right-click a field if the list doesn\'t show up.' + (p.lasting ? '' : ' You will have to sign in again after a restart, because this desktop has no password store running.')],
    }[p.state];
    const btn = (what, label, cls = '') => `<button class="btn ${cls}" data-p="${what}">${label}</button>`;
    const buttons = {
      missing: btn('install', 'Get pass-cli', 'primary'),
      installing: btn('cancel', 'Cancel'),
      out: btn('login', 'Sign in', 'primary') + (p.own ? btn('install', 'Update pass-cli') : ''),
      signing: (p.ask ? '<input type="password" placeholder="Second password" style="flex:1;max-width:none">' + btn('extra', 'Continue', 'primary') : p.link ? btn('open', 'Open in another browser', 'primary') + btn('copy', 'Copy link') : '') + btn('cancel', 'Cancel'),
      in: btn('refresh', 'Read the vault again') + btn('logout', 'Sign out'),
    }[p.state];
    box.innerHTML = `
      <div class="set-row"><div class="grow">${about[0]}<span class="sub">${about[1]}</span></div></div>
      ${p.error ? `<div class="set-row"><div class="grow" style="color:var(--danger)">${NT.escapeHtml(p.error)}</div></div>` : ''}
      <div class="set-row" style="flex-wrap:wrap">${buttons}</div>`;
    const input = box.querySelector('input');
    const go = (what) => {
      NT.invoke('pass:' + what, { text: input?.value || '' });
      if (input) input.value = '';
      if (what === 'copy') NT.toast('check', 'Link copied');
    };
    box.querySelectorAll('[data-p]').forEach(b => b.addEventListener('click', () => go(b.dataset.p)));
    input?.addEventListener('keydown', (e) => { if (e.key === 'Enter') go('extra'); });
  }

  function updateMemStats(el) {
    const m = NT.S.mem || {};
    el.innerHTML = `
      Live tabs <b>${m.live ?? 0}</b> · asleep <b>${m.asleep ?? 0}</b> · parked <b>${m.parked ?? 0}</b><br>
      Browser memory <b>${m.totalMB ?? 0} MB</b><br>
      Reclaimed by suspension <b>${m.savedMB ?? 0} MB</b>`;
  }

  function openDrawer(sectionId) {
    openState = true;
    const d = $('#settings-drawer');
    d.hidden = false;
    $('#settings-close').innerHTML = icon('close');
    render();
    if (sectionId) setTimeout(() => $('#sec-' + sectionId)?.scrollIntoView({ behavior: 'smooth', block: 'start' }), 60);
    document.body.classList.add('drawer');
  }

  function closeDrawer() {
    openState = false;
    $('#settings-drawer').hidden = true;
    document.body.classList.remove('drawer');
  }

  document.addEventListener('DOMContentLoaded', () => {
    $('#settings-close').addEventListener('click', closeDrawer);
    document.addEventListener('mousedown', (e) => {
      if (!openState) return;
      if (e.target.closest('#settings-drawer') || e.target.closest('#btn-settings') || e.target.closest('#btn-menu')) return;
      if (e.target.closest('.mi') || e.target.closest('#ctx-menu')) return;
      closeDrawer();
    });
    // keep stats fresh while open
    setInterval(() => { if (openState) { const el = $('#mem-stats'); if (el) updateMemStats(el); } }, 2000);
  });

  window.NTSETTINGS = { open: openDrawer, close: closeDrawer, isOpen: () => openState, render, pass: renderPass, update: renderUpdate };
})();
