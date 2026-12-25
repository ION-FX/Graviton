// Fills the page the way frameworks do, then keeps changing it while tools/release.sh scrolls and clicks.
(() => {
  'use strict';
  const $ = (s, e = document) => e.querySelector(s), $$ = (s, e = document) => [...e.querySelectorAll(s)], { text, h, store } = Work, wait = ms => new Promise(r => setTimeout(r, ms)), SVG = 'http://www.w3.org/2000/svg';
  document.body.classList.replace('no-js', 'js');

  // A small framework: makes elements from a tree, and later changes only what is different.
  const make = v => {
    if (v == null || typeof v == 'boolean') return document.createTextNode('');
    if (typeof v != 'object') return document.createTextNode(v);
    if (typeof v.type == 'function') { const r = make(v.sub = v.type(v.props)); return v.el = r; }
    const el = v.el = v.type === 'svg' || v.type === 'path' ? document.createElementNS(SVG, v.type) : document.createElement(v.type);
    for (const k in v.props) prop(el, k, v.props[k]);
    kids(v).forEach(c => el.appendChild(c.el = make(c))); return el;
  };
  const kids = v => v.list ||= [v.props.children].flat(3).map(c => c && typeof c == 'object' ? c : { type: '#', props: { t: c } }).map(c => c.type === '#' ? Object.assign(c, { type: ({ t }) => t == null || t === false ? '' : '' + t }) : c);
  const prop = (el, k, v, old) => {
    if (k === 'children' || k === 'key') return;
    if (k.startsWith('on')) { const n = k.slice(2).toLowerCase(); if (old) el.removeEventListener(n, old); el.addEventListener(n, v); }
    else if (k === 'style') for (const p in v) p.startsWith('--') ? el.style.setProperty(p, v[p]) : el.style[p] = v[p];
    else if (k === 'className') el.setAttribute('class', v); else if (k in el && el.namespaceURI !== SVG) el[k] = v; else v == null || v === false ? el.removeAttribute(k) : el.setAttribute(k, v === true ? '' : v);
  };
  const patch = (a, b) => {
    if (typeof a != 'object' || typeof b != 'object' || (a.type.name ?? a.type) !== (b.type.name ?? b.type)) { const el = make(b); a.el.replaceWith(el); b.el = el; return; }
    if (typeof b.type == 'function') { const s = b.type(b.props); if (typeof s == 'object') { b.sub = s; patch(a.sub, s); b.el = s.el; } else { b.sub = s; b.el = a.el; if (s !== a.sub) a.el.data = s; } return; }
    const el = b.el = a.el, p = a.props, q = b.props;
    for (const k in q) if (p[k] !== q[k]) prop(el, k, q[k], p[k]); for (const k in p) if (!(k in q)) el.removeAttribute(k);
    const old = new Map(kids(a).map((c, i) => [c.key ?? i, c])); let at = el.firstChild;
    kids(b).forEach((c, i) => { const k = c.key ?? i, o = old.get(k); if (o) { patch(o, c); old.delete(k); } else make(c); if (c.el !== at) el.insertBefore(c.el, at); else at = at.nextSibling; });
    old.forEach(c => c.el.remove());
  };

  const pics = ['photo.jpg', 'photo.webp', 'draw.webp', 'draw.png'];
  const Card = ({ item: t, on }) => h('div', { className: 'card' + (t.done ? ' new' : ''), 'data-id': t.id, onClick: () => on(t.id) }, h('img', { src: pics[t.id % 4] + '?' + t.id % 8, alt: t.title, loading: 'lazy' }), h('h3', null, h('a', { href: '/item/' + t.id }, t.title)), h('p', null, t.tags.join(', ')), h('div', { className: 'meta' }, h('time', null, new Date(t.at).toLocaleDateString('en-US')), h('span', { style: { color: t.done ? 'green' : 'gray' } }, t.done ? '\u2713 done' : 'open')));
  const st = store.create(store.reduce); let tree;
  const draw = () => { const n = h('div', { className: 'grid', style: { '--n': st.get().items.length } }, store.visible(st.get()).map(t => h(Card, { key: t.id, item: t, on: id => st.dispatch({ type: 'items/toggle', id }) }))); if (tree) patch(tree, n); else $('#cards').append(make(n)); tree = n; };

  customElements.define('x-post', class extends HTMLElement {
    static observedAttributes = ['likes']; #n = 0;
    constructor() { super(); this.attachShadow({ mode: 'open' }).innerHTML = '<style>:host{display:block}button{border:0;border-radius:6px;padding:2px 8px}::slotted(b){color:teal}</style><slot></slot><button part=like>\u2665 <span>0</span></button>'; }
    connectedCallback() { $('button', this.shadowRoot).onclick = () => this.setAttribute('likes', ++this.#n); } attributeChangedCallback(k, a, b) { $('span', this.shadowRoot).textContent = b; }
  });
  const post = i => `<div class="post ${i % 9 ? '' : 'odd'}" id="post-${i}"><div class="face"></div><div class="body"><b>${text(2)}</b> <time datetime="2024-01-0${i % 9 + 1}">${i} min</time><p>${text(30)}\n<a href="/tag/${i}">#${text(1)}</a> &amp; ${text(5)}</p><x-post><b>${i}</b> replies</x-post><div class="bar"><button class="btn" data-act="like"><svg viewBox="0 0 24 24" width="14" height="14"><path d="M12 21C5 15 3 12 3 8a5 5 0 019-3 5 5 0 019 3c0 4-2 7-9 13z" fill="none" stroke="currentColor"/></svg>Like</button><button class="btn" data-act="hide">Hide</button></div></div></div>`;

  // As many rules as a big site has.
  const css = n => { let s = ''; for (let i = 0; i < n; i++) { const c = 'u' + i.toString(36); s += `.${c}{margin:${i % 9}px ${i % 5}px;color:#${(i * 4099 & 0xfff).toString(16).padStart(3, '0')}}.${c}:hover>a,.${c}[data-act="like"] .body b{padding-left:${i % 7}em;background:rgba(${i % 255},10,20,.${i % 9 + 1})}`; if (i % 20 === 0) s += `@media (min-width:${i}px){.post .${c},.btn.${c}::after{display:inline-block;width:calc(100% - ${i}px);transform:translate(${i}px,0) scale(1.1)}}`; } return s; };

  async function main() {
    const style = document.createElement('style'); style.textContent = css(2500); document.head.append(style);
    for (let i = 0; i < 40; i++) st.dispatch({ type: 'items/add', title: text(6), tags: [text(1), text(1)] }); draw(); st.on(draw);
    $('#story').innerHTML = Array.from({ length: 14 }, () => `<p>${text(90)}. <a href="#">${text(3)}</a>, <em>${text(4)}</em>.</p>`).join(''); $('#most').append(...Array.from({ length: 9 }, (_, i) => { const l = document.createElement('li'); l.innerHTML = `<a href="/${i}" class="${i % 3 ? '' : 'up'}">${text(7)}</a>`; return l; }));
    const data = await (await fetch('data.json')).json(), body = $('#table tbody');
    for (const { name, value, change } of data.rows.slice(0, 40)) { const r = body.insertRow(); r.insertCell().textContent = name; r.insertCell().textContent = value.toLocaleString(); const c = r.insertCell(); c.textContent = change.toFixed(2) + '%'; c.className = change < 0 ? 'neg' : 'pos'; }
    const feed = $('#feed'), seen = new IntersectionObserver(es => es.forEach(e => { if (e.isIntersecting) e.target.dataset.seen = 1; })); let made = 0; new MutationObserver(l => l.forEach(m => m.addedNodes.forEach(n => n.nodeType === 1 && n.matches('.post') && (made++, seen.observe(n))))).observe(document.body, { childList: true, subtree: true }); new ResizeObserver(() => made++).observe(feed);
    feed.addEventListener('click', e => { const b = e.target.closest('[data-act]'); if (!b) return; const p = b.closest('.post'); b.dataset.act === 'hide' ? p.classList.toggle('gone') : p.querySelector('x-post').shadowRoot.querySelector('button').click(); e.stopPropagation(); });
    for (let i = 0; i < 6; i++) { feed.insertAdjacentHTML('beforeend', Array.from({ length: 15 }, (_, k) => post(i * 15 + k)).join('')); await wait(20); }

    const g = $('#c').getContext('2d'); for (let i = 0; i < 40; i++) { g.fillStyle = `hsl(${i * 9} 70% 50% / .5)`; g.beginPath(); g.arc(i * 10, 100 + 60 * Math.sin(i / 5), 20, 0, 7); g.fill(); g.strokeRect(i * 9, i * 4, 30, 20); g.fillText('text ' + i, i * 9, 190 - i * 3); } $('#c').toDataURL();
    // Big bundles, parsed and then kept.
    const src = await (await fetch('work.js')).text(); for (let i = 0; i < 4; i++) { const s = document.createElement('script'); s.textContent = Work.bundle(src, 12); document.head.append(s); await wait(10); if (i % 2) self.chunks.length = 0; else self.chunks[i][1](); }
    const w = new Worker('worker.js'); w.postMessage({ times: 3, list: [1, 2, 3] }); await new Promise(r => { w.onmessage = r; w.onerror = r; }); w.terminate();

    for (let i = 0; i < 24; i++) {
      Work.run(2); await Work.later(2); st.dispatch({ type: 'items/toggle', id: i * 7 % 40 }); if (i % 5 === 0) st.dispatch({ type: 'items/add', title: text(5), tags: [text(1)] }); if (i % 8 === 7) st.dispatch({ type: 'filter/set', filter: i % 16 === 15 ? 'all' : 'done' });
      let sum = 0; for (const e of $$('.post')) { const r = e.getBoundingClientRect(); sum += r.top + e.offsetHeight; if (i % 6 === 0) sum += parseFloat(getComputedStyle(e).paddingTop) + $$('.btn', e).length; }
      $$('.post .btn').forEach((b, k) => { if (k % 12 === i % 12) b.click(); if (k % 7 === i % 7) b.classList.toggle('u' + (k % 99).toString(36)); }); $$('.post b').slice(0, 30).forEach((b, k) => { b.textContent = text(2); b.style.color = k & 1 ? 'red' : ''; b.closest('.post').style.setProperty('--k', k); });
      if (i % 6 === 2) document.body.classList.toggle('theme-dark'); if (i % 4 === 0) feed.firstElementChild.before(feed.lastElementChild); if (i === 12) feed.insertAdjacentHTML('beforeend', `<div class="spin"></div>`); localStorage.setItem('k' + i % 3, JSON.stringify({ sum })); history.replaceState({ i }, '', '?i=' + i); dispatchEvent(new CustomEvent('step', { detail: i })); document.cookie = 'step=' + i;
      await new Promise(r => requestAnimationFrame(r)); await wait(15);
    }
    document.title = 'Trained'; console.log('trained', Math.round(performance.now() - t0), made, $$('*').length, document.documentElement.dataset.words);
  }
  main().catch(e => console.error('training failed', e.message, e.stack));
})();
