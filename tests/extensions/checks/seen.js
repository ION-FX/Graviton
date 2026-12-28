// A page of the extension within a web page: it is told apart from the extension's own ones, as it is in the
// process of that web page.
const say = r => parent.postMessage({ seen: r }, '*');
chrome.runtime.sendMessage({ do: 'who' }).then(r => say([r.origin, typeof chrome.tabs, typeof chrome.storage?.local]), e => say(String(e)));
