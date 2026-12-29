document.querySelector('#b').addEventListener('click', () => close());
document.querySelector('#i').addEventListener('input', e => chrome.storage.local.set({ typed: e.target.value }));
chrome.tabs.query({ active: true }).then(async ([t]) => { document.querySelector('#n').textContent = `${t.title} ${(await chrome.storage.local.get('typed')).typed ?? ''}`; });
