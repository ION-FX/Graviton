chrome.runtime.onMessage.addListener((m, s, answer) => { if (m.to === 'options') answer([document.title, typeof chrome.tabs, s.id === chrome.runtime.id].join()); });
document.querySelector('#p').textContent = chrome.i18n.getMessage('press');
// For trying by hand: a question for the user, and another page of the extension.
document.querySelector('#more').addEventListener('click', async () => { const yes = await chrome.permissions.request({ origins: ['https://example.org/*'] }); document.querySelector('#p').textContent = `${yes} ${(await chrome.permissions.getAll()).origins}`; });
