// A page that nobody sees has a document, which the background script has not.
chrome.runtime.onMessage.addListener((m, s, answer) => {
  if (m.to !== 'aside') return;
  if (!m.box) return answer(new DOMParser().parseFromString(m.html, 'text/html').querySelector('b').textContent);
  const f = document.createElement('iframe'); f.src = 'boxed.html';
  f.onload = () => f.contentWindow.postMessage(m.box, '*'); addEventListener('message', e => answer(`${e.data} from ${e.origin}`), { once: true });
  document.body.append(f); return true;
});
