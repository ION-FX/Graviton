// A page that nobody sees has a document, which the background script has not.
chrome.runtime.onMessage.addListener((m, s, answer) => { if (m.to === 'aside') answer(new DOMParser().parseFromString(m.html, 'text/html').querySelector('b').textContent); });
