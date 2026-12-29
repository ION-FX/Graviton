'use strict';
// Questions that wait for the user: those of pages, logins that servers want, and whether something may
// be lost. They are shown over the page, never over the address, and always say who is asking.
(function () {
  const $ = (s) => document.querySelector(s);
  const invoke = (ch, p) => window.graviton.invoke(ch, p);
  // Keys pressed so soon were meant for something else.
  const SOON = 250;
  // A click may be the second of two that were meant for the page, and these do something outside of it.
  const SURE = { external: 500, save: 500, login: 500 };
  // The element that saw the space bar go down, since the question is there.
  let now = null, since = 0, down = null;
  /** Whether the question has been there long enough to be meant. */
  const meant = () => performance.now() - since >= (SURE[now?.kind] || SOON);

  const some = (n, what) => `${n} ${what}${n === 1 ? '' : 's'}`;
  /** Title, text, small print, buttons. */
  function words(a) {
    const site = a.who || 'this page';
    switch (a.kind) {
      case 'leave': return ['Leave this page?', 'Changes you made may not be saved.', '', 'Stay', 'Leave'];
      case 'save': return ['Save more files?', `${a.who || 'This page'} wants to save one file after the other.`, '', 'Don’t save', 'Save'];
      // Who asked is not known for certain: it may be a frame of another site.
      case 'external': return ['Open this link in another app?', a.text, `${a.who || 'This page'}, or something embedded in it, wants to open another program on this computer. Only open it if you expected this link.`, 'Cancel', 'Open'];
      case 'quit': return ['Quit Graviton?', [
        a.loads && `${some(a.loads, 'download')} ${a.loads === 1 ? 'is' : 'are'} ${a.runs ? 'still running' : 'not finished'}.`,
        a.pages && `Changes on ${some(a.pages, 'page')} may not be saved.`,
      ].filter(Boolean).join('\n') + ' Quit anyway?', '', 'Stay', 'Quit'];
      case 'login': return [`Log in to ${site}`, [a.again && 'That name or password was not right.', a.text && `The server calls this “${a.text}”.`].filter(Boolean).join('\n'),
        a.safe ? '' : 'The connection is not encrypted. Others in the network could read the password.', 'Cancel', 'Log in'];
      default: {
        const who = a.framed ? `Something embedded in ${site}` : a.who || 'This page';
        return [`${who} says`, a.text, '', a.kind === 'alert' ? '' : 'Cancel', 'OK'];
      }
    }
  }

  function make(tag, cls, text) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    if (text) el.textContent = text;
    return el;
  }
  function field(id, label, type, value) {
    const row = make('label', 'ask-field', '');
    if (label) row.append(make('span', '', label));
    const i = make('input');
    Object.assign(i, { id, type, value, spellcheck: false, autocomplete: 'off' });
    row.append(i);
    return row;
  }

  function show(a) {
    if (a && now && a.no === now.no) return focus();
    const box = $('#ask'), had = box.contains(document.activeElement);
    now = a;
    since = performance.now();
    down = null;
    box.hidden = !a;
    if (!a) {
      box.replaceChildren();
      if (had || document.activeElement === document.body) window.NT?.giveBack();
      return;
    }
    const [title, text, small, no, yes] = words(a);
    const card = make('form', 'ask-card ' + a.kind);
    card.dataset.over = '';
    card.append(make('h2', '', title));
    if (text) card.append(make('div', 'ask-text', text));
    if (a.kind === 'prompt') card.append(field('ask-value', '', 'text', a.value));
    if (a.kind === 'login') card.append(field('ask-user', 'Name', 'text', ''), field('ask-pass', 'Password', 'password', ''));
    if (small) card.append(make('div', 'ask-small', small));
    if (a.more) {
      const l = make('label', 'ask-more');
      const c = make('input');
      Object.assign(c, { id: 'ask-hush', type: 'checkbox' });
      l.append(c, make('span', '', 'Don’t show more from this page'));
      card.append(l);
    }
    const row = make('div', 'ask-buttons');
    if (no) {
      const b = make('button', 'btn', no);
      Object.assign(b, { type: 'button', id: 'ask-no' });
      b.addEventListener('click', () => answer(false));
      row.append(b);
    }
    const b = make('button', 'btn primary', yes);
    Object.assign(b, { type: 'submit', id: 'ask-yes' });
    row.append(b);
    card.append(row);
    card.addEventListener('submit', (e) => { e.preventDefault(); if (meant()) answer(true); });
    box.replaceChildren(card);
    const t = card.querySelector('.ask-text');
    if (t && t.scrollHeight > t.clientHeight + 1) t.tabIndex = 0;
    focus(true);
  }

  function focus(anew) {
    const box = $('#ask');
    if (!now || !anew && box.contains(document.activeElement)) return;
    const el = box.querySelector('#ask-value, #ask-user') || box.querySelector('#ask-yes');
    el.focus();
    if (el.select) el.select();
  }

  function answer(ok) {
    if (!now) return;
    const v = (id) => $(id)?.value ?? '';
    const a = { no: now.no, ok, text: v('#ask-value'), hush: !!$('#ask-hush')?.checked };
    if (now.kind === 'login') Object.assign(a, { user: v('#ask-user'), pass: v('#ask-pass') });
    show(null);
    invoke('ask:answer', a);
  }

  $('#ask').addEventListener('keydown', (e) => {
    const go = e.key === 'Enter' || e.key === ' ' || e.key === 'Escape';
    if (go && !(e.key === ' ' && e.target.matches('input[type=text], input[type=password]')) && (e.repeat || performance.now() - since < SOON)) {
      e.preventDefault();
      e.stopPropagation();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      // There is nothing to refuse about a message.
      answer(now?.kind === 'alert');
    } else if (e.key === 'Tab') {
      const l = [...$('#ask').querySelectorAll('input, button, [tabindex]')], i = l.indexOf(document.activeElement);
      e.preventDefault();
      l[(i + (e.shiftKey ? l.length - 1 : 1)) % l.length].focus();
    } else if (e.key === ' ') {
      down = e.target;
    }
  });
  // Letting go of the space bar presses a button. Not if it went down in the page, before the question was there.
  $('#ask').addEventListener('keyup', (e) => {
    if (e.key !== ' ') return;
    if (down !== e.target) e.preventDefault();
    down = null;
  });

  window.graviton.on('ui:ask', show);
  window.NTASK = { isOpen: () => !!now, focus };
})();
