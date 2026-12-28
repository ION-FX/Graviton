chrome.tabs.query({ active: true }).then(([t]) => { document.querySelector('#p').textContent = t.title; });
