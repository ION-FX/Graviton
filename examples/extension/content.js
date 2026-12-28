// Runs in every page that "matches" in manifest.json names. It shares the page with the page's own scripts, but not
// their variables: they cannot see what is in here.
const note = document.createElement('p');
note.className = 'my-extension-note';
note.textContent = `“${chrome.runtime.getManifest().name}” is running here. Change this text in content.js.`;
document.body.prepend(note);
