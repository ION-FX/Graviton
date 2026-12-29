'use strict';
// Lets the user choose files for a page, on desktops that have no dialog for that. What is in the folders comes
// from the browser's helper, and only this page gets to see it.
(function () {
  const { icon, icons } = window.NTICONS;
  Object.assign(icons, {
    file: '<svg viewBox="0 0 24 24"><path d="M6 3h8l5 5v13H6zM14 3v5h5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/></svg>',
    home: '<svg viewBox="0 0 24 24"><path d="M3.5 11.5L12 4l8.5 7.5M6 10v10h12V10" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    disk: '<svg viewBox="0 0 24 24"><rect x="3" y="6" width="18" height="12" rx="2.5" fill="none" stroke="currentColor" stroke-width="2"/><path d="M6.5 14.5h5" stroke="currentColor" stroke-width="2" stroke-linecap="round"/><circle cx="17" cy="14.5" r="1.2" fill="currentColor"/></svg>',
  });
  const box = () => document.getElementById('file-picker'), $ = (s) => box().querySelector(s);
  const say = (o) => window.NT.invoke('files:say', o);
  // The folder; which of its entries are shown, chosen, and the one that the keys are at.
  let dir = null, shown = [], picked = new Set(), at = -1, from = -1, all = false, sort = ['name', 1], drawn = 0;
  const ROWS = 200;

  const size = (n) => n < 1000 ? `${n} B` : n < 999500 ? `${Math.round(n / 1000)} KB` : n < 999.5e6 ? `${(n / 1e6).toFixed(1)} MB` : `${(n / 1e9).toFixed(2)} GB`;
  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  function date(ms) {
    const d = new Date(ms), now = new Date(), two = (n) => String(n).padStart(2, '0'), day = `${d.getDate()} ${MONTHS[d.getMonth()]}`;
    return d.toDateString() === now.toDateString() ? `${two(d.getHours())}:${two(d.getMinutes())}` : d.getFullYear() === now.getFullYear() ? day : `${day} ${d.getFullYear()}`;
  }

  function show(d) {
    if (!d) return hide();
    if (d.kind === 'note') return void ($('.fp-note').textContent = d.text);
    const fresh = !dir;
    dir = d; picked = new Set(); at = from = -1;
    if (fresh) { all = false; build(); }
    $('.fp-filter').value = '';
    $('.fp-note').textContent = '';
    const esc = window.NT.escapeHtml;
    $('.fp-crumbs').innerHTML = d.crumbs.map((c, i) => `<button data-i="${i}">${esc(c)}</button>`).join('<span>/</span>');
    $('.fp-places').innerHTML = d.places.map((p, i) => `<button data-i="${i}" class="${p.here ? 'on' : ''}">${icon(p.icon)}<span>${esc(p.name)}</span></button>`).join('');
    list();
    $('.fp-filter').focus();
  }
  function hide() {
    if (!dir) return;
    dir = null; shown = [];
    box().hidden = true; box().innerHTML = '';
    window.NT.giveBack();
  }
  const cancel = () => window.NT.invoke('files:cancel');

  function build() {
    const what = dir.folder ? 'a folder' : dir.many ? 'files' : 'a file';
    const [head, sub] = {
      load: ['Choose the folder of an extension', 'It is the one with manifest.json in it.'],
      zip: ['Choose the .zip file of an extension', 'It has manifest.json in it.'],
      example: ['Choose a folder to put the example in', 'It gets a new folder in there, called my-extension.'],
    }[dir.ext] || [`Choose ${what} for <b>${window.NT.escapeHtml(dir.site)}</b>`, dir.folder ? 'The site gets all files that are in the folder, but not where it is.' : 'The site gets what you choose here, but not where it is.'];
    box().innerHTML = `<div class="fp-card" data-over role="dialog" aria-label="Choose ${what}">
      <h2>${head}</h2>
      <div class="fp-sub">${sub}</div>
      <div class="fp-top"><div class="fp-crumbs"></div><input class="fp-filter" spellcheck="false" placeholder="Filter, or a folder like ~/Pictures"></div>
      <div class="fp-mid"><div class="fp-places"></div><div class="fp-right">
        <div class="fp-head"><button data-by="name">Name</button><button data-by="size">Size</button><button data-by="date">Changed</button></div>
        <div class="fp-list"></div></div></div>
      <div class="fp-foot"><span class="fp-note"></span>${dir.all || dir.folder ? '' : '<label><input type="checkbox" class="fp-all"> All files</label>'}
        <button class="btn fp-no">Cancel</button><button class="btn primary fp-yes"></button></div></div>`;
    box().hidden = false;
    $('.fp-filter').addEventListener('input', () => list());
    $('.fp-filter').addEventListener('keydown', keys);
    $('.fp-all')?.addEventListener('change', (e) => { all = e.target.checked; list(); $('.fp-filter').focus(); });
    $('.fp-no').addEventListener('click', cancel);
    $('.fp-yes').addEventListener('click', yes);
    $('.fp-crumbs').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) say({ do: 'crumb', i: +b.dataset.i }); });
    $('.fp-places').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) say({ do: 'place', i: +b.dataset.i }); });
    $('.fp-head').addEventListener('click', (e) => {
      const by = e.target.closest('button')?.dataset.by;
      if (!by) return;
      // Newest and largest come first.
      sort = sort[0] === by ? [by, -sort[1]] : [by, by === 'name' ? 1 : -1];
      list(); $('.fp-filter').focus();
    });
    const l = $('.fp-list');
    // The keys stay with the field.
    l.addEventListener('mousedown', (e) => { e.preventDefault(); const i = row(e); if (i >= 0) pick(i, e.ctrlKey, e.shiftKey); });
    l.addEventListener('dblclick', (e) => { if (row(e) >= 0) go(row(e)); });
    l.addEventListener('scroll', () => { if (l.scrollTop + l.clientHeight > l.scrollHeight - 400) more(); });
  }
  const row = (e) => { const r = e.target.closest('.fp-row'); return r ? +r.dataset.i : -1; };

  /** Which entries are to be seen, in their order. */
  function list() {
    const f = $('.fp-filter').value.trim().toLowerCase(), path = /^[~/]/.test(f), was = shown[at];
    shown = dir.entries.map((e, i) => ({ ...e, i })).filter((e) => (dir.folder ? e.dir : e.fits || all) && (path || !f || e.name.toLowerCase().includes(f)));
    const [by, way] = sort;
    if (by !== 'name' || way < 0) shown.sort((a, b) => b.dir - a.dir || (by === 'name' || a.dir && by === 'size' ? (a.i - b.i) * (by === 'name' ? way : 1) : (a[by] - b[by]) * way || a.i - b.i));
    at = shown.findIndex((e) => e.i === was?.i);
    if (at < 0) at = f && !path && shown.length ? 0 : -1;
    from = at;
    const seen = new Set(shown.map((e) => e.i));
    picked = new Set([...picked].filter((i) => seen.has(i)));
    for (const b of box().querySelectorAll('.fp-head button')) b.classList.toggle('on', b.dataset.by === by), b.classList.toggle('down', way < 0);
    $('.fp-list').innerHTML = ''; $('.fp-list').scrollTop = 0; drawn = 0;
    more();
    if (!shown.length) $('.fp-list').innerHTML = `<div class="fp-empty">${f && !path ? 'Nothing here has that name.' : dir.folder ? 'There are no folders in here.' : dir.entries.length ? 'There are no files of the right kind in here.' : 'This folder is empty.'}</div>`;
    mark();
  }
  function more() {
    if (drawn >= shown.length) return;
    const l = shown.slice(drawn, drawn + ROWS), esc = window.NT.escapeHtml;
    $('.fp-list').insertAdjacentHTML('beforeend', l.map((e, k) => `<div class="fp-row" data-i="${drawn + k}" title="${esc(e.name)}">${icon(e.dir ? 'folder' : 'file')}<span class="fp-name">${esc(e.name)}</span><span class="fp-size">${e.dir ? '' : size(e.size)}</span><span class="fp-date">${date(e.date)}</span></div>`).join(''));
    drawn += l.length;
    if (drawn >= shown.length && dir.more) $('.fp-list').insertAdjacentHTML('beforeend', `<div class="fp-empty">${dir.more} more are not shown.</div>`);
  }
  function mark() {
    while (at >= drawn && drawn < shown.length) more();
    for (const r of box().querySelectorAll('.fp-row')) {
      const i = +r.dataset.i;
      r.classList.toggle('on', picked.has(shown[i].i)); r.classList.toggle('at', i === at);
    }
    const n = picked.size, b = $('.fp-yes'), first = shown.find((e) => picked.has(e.i));
    b.textContent = dir.folder ? (n ? 'Choose' : 'Choose this folder') : first?.dir ? 'Open' : n > 1 ? `Choose ${n} files` : 'Choose';
    b.disabled = !n && !dir.folder;
  }
  /** Chooses an entry. Folders are only opened, unless one is wanted. */
  function pick(i, add, range) {
    const e = shown[i], can = (e) => dir.folder ? e.dir : !e.dir;
    if (dir.many && !dir.folder && range && from >= 0) picked = new Set(shown.slice(Math.min(i, from), Math.max(i, from) + 1).filter(can).map((e) => e.i));
    else {
      if (dir.many && !dir.folder && add && can(e)) { for (const k of picked) if (dir.entries[k].dir) picked.delete(k); if (!picked.delete(e.i)) picked.add(e.i); }
      else picked = new Set([e.i]);
      from = i;
    }
    at = i;
    mark();
  }
  const go = (i) => { const e = shown[i]; if (e.dir) say({ do: 'entry', i: e.i }); else say({ do: 'take', list: picked.has(e.i) ? [...picked] : [e.i] }); };
  function yes() {
    const l = [...picked];
    if (!l.length) { if (dir.folder) say({ do: 'here' }); return; }
    if (!dir.folder && dir.entries[l[0]].dir) say({ do: 'entry', i: l[0] }); else say({ do: 'take', list: l });
  }

  function keys(e) {
    const v = e.target.value, to = { ArrowDown: at + 1, ArrowUp: at < 0 ? 0 : at - 1, PageDown: at + 12, PageUp: at - 12 }[e.key] ?? (v ? null : { Home: 0, End: shown.length - 1 }[e.key]);
    if (to != null) {
      e.preventDefault();
      if (!shown.length) return;
      pick(Math.max(0, Math.min(to, shown.length - 1)), false, e.shiftKey);
      box().querySelector('.fp-row.at')?.scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (/^[~/]/.test(v)) say({ do: 'path', path: v.trim() });
      else if (picked.size > 1) yes();
      else if (at >= 0) go(at);
      else if (dir.folder) yes();
    } else if (e.key === 'Backspace' && !v && dir.crumbs.length > 1) { e.preventDefault(); say({ do: 'crumb', i: dir.crumbs.length - 2 }); }
    else if (e.key === ' ' && !v && at >= 0) { e.preventDefault(); if (dir.many && !shown[at].dir) pick(at, true); }
    else if (e.key === 'a' && e.ctrlKey && !v && dir.many) { e.preventDefault(); picked = new Set(shown.filter((e) => !e.dir).map((e) => e.i)); mark(); }
  }
  /** Escape clears the filter first. */
  function escape() { const f = $('.fp-filter'); if (f.value) { f.value = ''; list(); f.focus(); } else cancel(); }

  window.NTFILES = { show, escape, isOpen: () => !!dir };
})();
