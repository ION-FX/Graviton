'use strict';
// Extensions in the interface: their buttons, the card behind the page that such a button opens, and what they
// add to the menu of a page. The pages themselves are drawn by the window.
(function () {
  const $ = (s) => document.querySelector(s);
  const invoke = (ch, p) => window.graviton.invoke(ch, p);

  function draw(list) {
    const row = $('#ext-row');
    row.hidden = !list.length;
    row.replaceChildren(...list.map(x => {
      const b = document.createElement('button');
      b.dataset.id = x.id;
      b.className = x.on ? '' : 'off';
      b.title = x.title;
      const pic = document.createElement(x.icon ? 'img' : 'span');
      if (x.icon) pic.src = x.icon;
      else { pic.className = 'letter'; pic.textContent = (x.name[0] || '?').toUpperCase(); }
      b.append(pic);
      if (x.badge) {
        const t = document.createElement('span');
        t.className = 'badge';
        t.textContent = x.badge;
        Object.assign(t.style, { background: x.color, color: x.ink });
        b.append(t);
      }
      b.addEventListener('click', () => {
        const r = b.getBoundingClientRect();
        invoke('ext:click', { id: x.id, x: r.left + r.width / 2, y: r.bottom + 6 });
      });
      b.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        const items = [{ ic: 'gear', label: 'Extensions', fn: () => window.NT.openSettings('extensions') }];
        if (x.options) items.unshift({ ic: 'sparkle', label: 'Options', fn: () => invoke('ext:options', { id: x.id }) });
        items.push({ sep: true }, { ic: 'close', label: `Turn off ${x.name}`, fn: () => invoke('ext:on', { id: x.id, on: false }) });
        window.NT.showMenu(e.clientX, e.clientY, items);
      });
      return b;
    }));
  }

  /** What extensions add to the menu of a page. Those with more than one item get a menu of their own. */
  function menu(list) {
    const of = (id, l) => l.map(m => {
      if (m.kind === 'separator') return { sep: true };
      const it = { ic: m.checked ? 'check' : 'sparkle', label: m.title, off: !m.on };
      if (m.items.length) it.items = of(id, m.items);
      else it.fn = () => invoke('ext:menu', { id, item: m.id });
      return it;
    });
    const items = (list || []).map(x => x.items.length === 1 ? of(x.id, x.items)[0] : { ic: 'sparkle', label: x.name, items: of(x.id, x.items) });
    return items.length ? [{ sep: true }, ...items] : [];
  }

  window.NTEXTS = { menu };
  // Without a list something else is new about them.
  window.graviton.on('ui:exts', (l) => { if (l) draw(l); window.NTSETTINGS?.exts?.(); });
  window.graviton.on('ui:pop', (p) => {
    const card = $('#ext-pop');
    card.hidden = !p;
    // Its line is around the page.
    if (p) Object.assign(card.style, { left: p.x - 1 + 'px', top: p.y - 1 + 'px', width: p.w + 2 + 'px', height: p.h + 2 + 'px' });
  });
  invoke('ext:buttons').then(draw);
})();
