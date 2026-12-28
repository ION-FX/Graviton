const says = document.querySelector('#says');

document.querySelector('#mark').addEventListener('click', async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const answer = await chrome.runtime.sendMessage({ type: 'mark', tab: { id: tab.id } });
  says.textContent = answer.error ?? `${answer.count} on this page, ${answer.total} so far.`;
});
