const color = document.querySelector('#color');
chrome.storage.sync.get({ color: 'gold' }).then((stored) => { color.value = stored.color; });
color.addEventListener('change', () => chrome.storage.sync.set({ color: color.value }));
