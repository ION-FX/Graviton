// A page of the extension within a web page: it is told apart from the extension's own ones, as it is in the
// process of that web page. So the browser says which website that is.
// The content script wants to talk to one of them alone.
if (location.hash === '#port') addEventListener('message', e => e.ports[0].postMessage(`${e.data} ${e.source === parent}`));
const say = r => location.hash ||  parent.postMessage({ seen: r }, '*');
chrome.runtime.sendMessage({ do: 'who' }).then(r => say([r.url, r.origin, typeof chrome.tabs, typeof chrome.storage?.local]), e => say(String(e)));
