'use strict';
// Questions that wait for the user: those of pages, logins that servers want, and whether something may
// be lost. They are shown over the page, never over the address, and always say who is asking.
(function () {
  const $ = (s) => document.querySelector(s);
  const invoke = (ch, p) => window.graviton.invoke(ch, p);
  // Keys pressed so soon were meant for something else.
  const SOON = 250;
  // What an extension may do is worth more than a key that somebody was about to press anyway: an extension can
  // choose the moment. Nothing but a click on the button says yes, or going there with Tab.
  const grave = () => ['extension', 'grant', 'notices'].includes(now?.kind);
  // A click may be the second of two that were meant for the page, and these do something outside of it.
  const SURE = { external: 500, save: 500, login: 500, extension: 500, grant: 500, notices: 500 };
  // The element that saw the space bar go down, since the question is there.
  let now = null, since = 0, down = null;
  /** Whether the question has been there long enough to be meant. */
  const meant = () => performance.now() - since >= (SURE[now?.kind] || SOON);

  const some = (n, what) => `${n} ${what}${n === 1 ? '' : 's'}`;
  const list = (l) => (l || []).map(t => `• ${t}`).join('\n');
  /** Title, text, small print, buttons. */
  function words(a) {
    const site = a.who || 'this page';
    switch (a.kind) {
      case 'leave': return ['Leave this page?', 'Changes you made may not be saved.', '', 'Stay', 'Leave'];
      case 'save': return ['Save more files?', `${a.who || 'This page'} wants to save one file after the other.`, '', 'Don’t save', 'Save'];
      case 'notices': return ['Show notifications?', `${site} wants to show notifications outside of the browser window. You can change this in the settings, under “Blocking & privacy”.`, '', 'Don’t allow', 'Allow'];
      // Who asked is not known for certain: it may be a frame of another site.
      case 'external': return ['Open this link in another app?', a.text, `${a.who || 'This page'}, or something embedded in it, wants to open another program on this computer. Only open it if you expected this link.`, 'Cancel', 'Open'];
      case 'extension': return [a.known ? `Turn on “${site}” again?` : `Add “${site}”?`,
        a.wants?.length ? `It can:\n${list(a.wants)}` : 'It does not need any special rights.',
        a.missing?.length ? `Graviton does not have everything that it uses, so parts of it may not work:\n${list(a.missing)}` : '',
        a.known ? 'Leave it off' : 'Don’t add', a.known ? 'Turn on' : 'Add'];
      case 'grant': return [`“${site}” wants to do more`, `From now on it could also:\n${list(a.wants)}`, '', 'Don’t allow', 'Allow'];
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
    settle();
    const [title, text, small, no, yes] = words(a);
    const card = make('form', 'ask-card ' + a.kind);
    card.dataset.over = '';
    if (grave()) card.tabIndex = -1;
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
    // The question can come up right where somebody is clicking.
    card.addEventListener('submit', (e) => { e.preventDefault(); if (meant()) answer(true); });
    box.replaceChildren(card);
    const t = card.querySelector('.ask-text');
    if (t && t.scrollHeight > t.clientHeight + 1) t.tabIndex = 0;
    focus(true);
  }

  /** What somebody does in the settings can lead to a question. That is asked right there, as they cover the page. */
  function settle() {
    const there = window.NTSETTINGS?.isOpen() && grave() ? $('#settings-drawer') : $('#content');
    if ($('#ask').parentNode !== there) there.append($('#ask'));
  }

  function focus(anew) {
    const box = $('#ask');
    if (!now || !anew && box.contains(document.activeElement)) return;
    const el = box.querySelector('#ask-value, #ask-user') || box.querySelector(grave() ? '.ask-card' : '#ask-yes');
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
    if (go && !(e.key === ' ' && e.target.matches('input[type=text], input[type=password]')) && (e.repeat || performance.now() - since < (grave() ? 4 * SOON : SOON))) {
      e.preventDefault();
      e.stopPropagation();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      // There is nothing to refuse about a message.
      answer(now?.kind === 'alert');
    } else if (e.key === 'Tab') {
      const l = [...$('#ask').querySelectorAll('input, button, [tabindex="0"]')], i = l.indexOf(document.activeElement);
      e.preventDefault();
      l[(Math.max(i, e.shiftKey ? 0 : -1) + (e.shiftKey ? l.length - 1 : 1)) % l.length].focus();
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
  window.NTASK = { isOpen: () => !!now, focus, settle };
})();
