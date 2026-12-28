chrome.runtime.onMessage.addListener((m, s, answer) => { if (m.to === 'options') answer([document.title, typeof chrome.tabs, s.id === chrome.runtime.id].join()); });
document.querySelector('#p').textContent = chrome.i18n.getMessage('press');
