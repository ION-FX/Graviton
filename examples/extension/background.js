// Runs in the background, without a page. It is started when something happens that it listens for, and stopped when
// it has had nothing to do for a while. So keep what has to last in chrome.storage and not in variables.

chrome.runtime.onInstalled.addListener(({ reason }) => {
  console.log('Hello from the background:', reason); // see Settings > Extensions > Log
  chrome.contextMenus.create({ id: 'mark', title: 'Mark the headings', contexts: ['page'] });
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === 'mark') mark(tab);
});

// The popup sends a message when its button is pressed.
chrome.runtime.onMessage.addListener((message, sender, answer) => {
  if (message.type !== 'mark') return;
  mark(message.tab).then(answer, (error) => answer({ error: error.message }));
  return true; // the answer comes later
});

/** Marks the headings in a tab, and returns how many there are. */
async function mark(tab) {
  const { color = 'gold' } = await chrome.storage.sync.get('color');
  // "activeTab" allows this in the tab in which the button or the menu of the extension was used.
  const [{ result: count }] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: markHeadings, args: [color] });
  await chrome.action.setBadgeText({ tabId: tab.id, text: String(count) });
  const { total = 0 } = await chrome.storage.local.get('total');
  await chrome.storage.local.set({ total: total + count });
  return { count, total: total + count };
}

/** This one runs in the page, so it cannot use anything from above. */
function markHeadings(color) {
  const headings = document.querySelectorAll('h1, h2, h3');
  for (const heading of headings) heading.style.background = color;
  return headings.length;
}
