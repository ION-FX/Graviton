// The page of new tabs is a page of the extension like all the others.
chrome.storage.local.get('left').then(() => { document.title = 'New and ready'; });
