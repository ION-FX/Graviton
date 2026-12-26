'use strict';
// Files that are being saved, or have been: a button that is only there when there are some, and a list.
(function () {
  const $ = (s) => document.querySelector(s);
  const invoke = (ch, p) => window.graviton.invoke(ch, p);
  const { icon } = window.NTICONS;
  const btn = $('#btn-loads'), panel = $('#loads-panel'), list = $('#loads-list');
  const rows = new Map();
  let loads = [], told = new Set();

  function size(n) {
    const u = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0;
    while (n >= 1000 && i < 4) { n /= 1024; i++; }
    return `${i && n < 100 ? n.toFixed(1) : Math.round(n)} ${u[i]}`;
  }
  function time(s) {
    if (s < 60) return `${Math.max(1, Math.round(s))} s left`;
    if (s < 3600) return `${Math.round(s / 60)} min left`;
    return s < 360000 ? `${Math.floor(s / 3600)} h ${Math.round(s % 3600 / 60)} min left` : '';
  }
  const part = (l) => l.size ? Math.min(1, l.got / l.size) : 0;
  function words(l) {
    const far = l.size && l.got < l.size ? `${size(l.got)} of ${size(l.size)}` : size(l.got);
    switch (l.state) {
      case 'new': return 'Waits for the others';
      case 'held': return 'Waits for your answer';
      case 'runs': return [far, l.speed >= 1 ? `${size(l.speed)}/s` : '', l.size && l.speed >= 1 ? time((l.size - l.got) / l.speed) : ''].filter(Boolean).join(' · ');
      case 'paused': return `Paused · ${far}`;
      case 'waits': return `Connection lost, trying again · ${far}`;
      case 'failed': return l.text;
      default: return `Saved · ${size(l.got)}`;
    }
  }

  function row(l) {
    let r = rows.get(l.id);
    if (!r) {
      r = document.createElement('div');
      r.className = 'load';
      r.innerHTML = '<div class="l-main"><div class="l-name"></div><div class="l-bar"><i></i></div><div class="l-text"></div></div>';
      for (const [what, ic, title] of [['pause', 'pause', 'Pause'], ['go', 'play', 'Go on'], ['again', 'reload', 'Try again'], ['open', 'folder', 'Open the folder'], ['cancel', 'close', 'Cancel']]) {
        const b = document.createElement('button');
        b.className = 'l-' + what;
        b.title = title;
        b.innerHTML = icon(ic);
        b.addEventListener('click', () => what === 'open' ? invoke('app:openDownloads') : invoke('load:' + (what === 'again' ? 'go' : what), { id: l.id }));
        r.append(b);
      }
      rows.set(l.id, r);
    }
    const busy = ['new', 'held', 'runs', 'waits'].includes(l.state), q = (s) => r.querySelector(s);
    const put = (el, t) => { if (el.textContent !== t) el.textContent = t; };
    r.dataset.state = l.state;
    put(q('.l-name'), l.name);
    q('.l-name').title = l.host ? `${l.name} from ${l.host}` : l.name;
    put(q('.l-text'), words(l));
    q('.l-bar').hidden = l.state === 'done' || l.state === 'failed' || !l.size;
    q('.l-bar i').style.width = part(l) * 100 + '%';
    q('.l-pause').hidden = !(l.lasts && ['runs', 'waits'].includes(l.state));
    q('.l-go').hidden = l.state !== 'paused';
    q('.l-again').hidden = !(l.state === 'failed' && l.again);
    q('.l-open').hidden = l.state !== 'done';
    q('.l-cancel').title = busy || l.state === 'paused' ? 'Cancel' : 'Remove from the list';
    return r;
  }

  function draw() {
    const open = loads.filter(l => !['done', 'failed'].includes(l.state)), sized = open.filter(l => l.size);
    btn.hidden = !loads.length;
    if (!loads.length) panel.hidden = true;
    btn.classList.toggle('busy', open.length > 0);
    btn.title = open.length ? `Downloads (${open.length} running)` : 'Downloads';
    const sum = (k) => sized.reduce((n, l) => n + l[k], 0);
    btn.style.setProperty('--part', sized.length ? sum('got') / sum('size') * 100 + '%' : '0%');
    if (panel.hidden) return;
    const want = loads.map(row);
    want.forEach((r, i) => { if (list.children[i] !== r) list.insertBefore(r, list.children[i] || null); });
    while (list.children.length > want.length) list.lastElementChild.remove();
    $('#loads-clear').hidden = !loads.some(l => ['done', 'failed'].includes(l.state));
  }
  function place() {
    const b = btn.getBoundingClientRect(), low = b.top > innerHeight / 2;
    panel.style.left = Math.max(8, Math.min(b.left - 20, innerWidth - panel.offsetWidth - 8)) + 'px';
    panel.style.top = low ? '' : b.bottom + 8 + 'px';
    panel.style.bottom = low ? innerHeight - b.top + 8 + 'px' : '';
  }
  function toggle(on = panel.hidden) {
    if (on === !panel.hidden) return;
    panel.hidden = !on;
    draw();
    if (on) place();
    else window.NT.giveBack();
  }

  btn.innerHTML = icon('download') + '<i></i>';
  btn.addEventListener('click', () => toggle());
  $('#loads-folder').addEventListener('click', () => invoke('app:openDownloads'));
  $('#loads-clear').addEventListener('click', () => invoke('load:clear'));
  document.addEventListener('mousedown', (e) => { if (!e.target.closest('#loads-panel, #btn-loads')) toggle(false); });
  // A click in the page.
  window.addEventListener('blur', () => toggle(false));
  window.addEventListener('resize', () => { if (!panel.hidden) place(); });

  window.graviton.on('ui:loads', (l) => {
    // Long ones say that they have begun. All others are there almost at once.
    for (const x of l) if (x.state === 'runs' && !told.has(x.id) && (x.size ? x.size > 4 << 20 : x.got > 4 << 20)) {
      told.add(x.id);
      if (panel.hidden) window.NT.toast('download', `Downloading ${x.name}…`);
    }
    loads = l;
    const ids = new Set(l.map(x => x.id));
    for (const id of rows.keys()) if (!ids.has(id)) rows.delete(id);
    told = new Set([...told].filter(id => ids.has(id)));
    draw();
  });
  window.NTLOADS = { isOpen: () => !panel.hidden, close: () => toggle(false) };
})();
