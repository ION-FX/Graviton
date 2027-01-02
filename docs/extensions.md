# Extensions

Graviton runs extensions in the format that Chrome, Edge and Firefox share: Manifest V3. An extension is a folder with a
`manifest.json` and some HTML, CSS and JavaScript. You can load one that somebody has written, or make your own.

This is new, and not everything that Chrome has is there. [What is supported](#what-is-supported) and
[what is not](#what-is-not) are below. An extension that wants something that Graviton does not have says so in the settings,
and in its log.

- [Your first extension](#your-first-extension)
- [Loading one that exists](#loading-one-that-exists)
- [What an extension may do](#what-an-extension-may-do)
- [Finding mistakes](#finding-mistakes)
- [What is supported](#what-is-supported)
- [What is not](#what-is-not)
- [How it is kept apart](#how-it-is-kept-apart)

## Your first extension

1. Open the settings (`Ctrl+,`), choose **Extensions**, and press **Make an example**. Choose the folder in which it should be
   made. Graviton puts a new folder `my-extension` in there and loads it.
2. Graviton asks whether it may do what it wants to. Press **Allow**. Its button is now at the top.
3. Open any website, press the button, and then **Mark the headings**.
4. Open `content.js`, `popup.html` or any other file of the folder in an editor, change something, and save. Graviton loads the
   extension again by itself. Reload the page to see what its scripts do now.

The files are short and say what they are for:

| File                         | What it does                                                             |
|------------------------------|--------------------------------------------------------------------------|
| `manifest.json`              | says what the extension is called, what belongs to it and what it may do |
| `background.js`              | runs in the background and answers when something happens                |
| `content.js`, `content.css`  | run in the websites that the manifest names, here `example.com`          |
| `popup.html`, `popup.js`     | what opens when you press the button                                     |
| `options.html`, `options.js` | its own settings, opened with **Options**                                |

The smallest extension that does something needs two files. `manifest.json`:

```json
{
  "manifest_version": 3,
  "name": "Red headings",
  "version": "1.0",
  "content_scripts": [{ "matches": ["https://*.wikipedia.org/*"], "css": ["red.css"] }]
}
```

and `red.css`:

```css
h1, h2, h3 { color: crimson !important; }
```

[Chrome's documentation](https://developer.chrome.com/docs/extensions/get-started) explains the format from the beginning, and
nearly all of it goes for Graviton as well.

## Loading one that exists

**Load an extension from a folder** in the settings takes the folder with `manifest.json` in it. If the project has to be built
first, that is usually a folder called `dist` or `build`.

**Load an extension from a .zip file** takes what many authors offer with their releases, so there is nothing to unpack. If all
files are in one folder in there, as GitHub does it, that makes no difference.

Graviton keeps a copy of the files and runs that. When something changes in the folder, it takes the new files. If they have a
mistake, it goes on with the old ones and says what is wrong. **Load again** does the same by hand.

Links in the folder are left out, and so is what begins with a dot, like `.git`. An extension can have up to 10,000 files and
256 MB.

`graviton --extension DIR` runs one until Graviton ends, without adding it. As you have named it yourself, there is no
question about what it may do.

### Which ones you may use

There is no way to install from the Chrome Web Store. Its
[terms](https://ssl.gstatic.com/chrome/webstore/intl/en/gallery_tos.html) allow access only through what Google provides for
that, and offer what is in there for use with Google Chrome. So Graviton neither fetches anything from there nor takes the
`.crx` files that it hands out.

That is about the store, not about the extensions themselves. Their authors decide what else may be done with them:

- **Your own** you can use as you like.
- **Those with an open license** (MIT, Apache, GPL, MPL, …) can be loaded here. Take them from where the author publishes them,
  mostly GitHub.
- **All others** only if their author allows it, for example by offering a `.zip` for other browsers.

This is how the terms read in December 2026, and no legal advice.

## What an extension may do

Before an extension runs for the first time, Graviton shows what it wants and asks. The same happens when a new version wants
more than you have agreed to: until you answer, it is off.

What it may do comes from `manifest.json`:

- `host_permissions` and the `matches` of its content scripts say which websites it can read and change. Everywhere else its
  scripts do not run, `fetch` gets no more than a website would, and it sees neither the address nor the title of a tab.
- `activeTab` opens the page that you are on, once you press the button of the extension or use its entry in the menu. That
  ends when the tab goes to another website.
- `optional_permissions` and `optional_host_permissions` are only asked for when the extension wants them, with
  `chrome.permissions.request`. That works within ten seconds after you have used the extension: its button, its entry in a
  menu, or something in its popup or its pages. If you say no, it can only ask again after the next time.

The switch in the settings turns an extension off, and **Remove** deletes it with what it has stored in `chrome.storage`. Your
own folder stays as it is.

## Finding mistakes

**Log** in the settings shows what the extension writes with `console.log`, and its errors: from the background, the popup, the
options and its scripts in websites. The number on the button says how many lines there are, and it is red if there are errors.
Calls that Graviton does not have are noted there as well.

If the manifest has a mistake, the settings say which one, for example:

> “content_scripts[0].matches” is missing: it says on which pages the script runs, like ["https://*.example.com/*"]

`GRAVITON_LOG=console graviton` prints everything on the command line, too.

## What is supported

**In `manifest.json`:** `name`, `version`, `description`, `icons`, `default_locale` with `_locales`, `key`, `background`
(`service_worker`, also with `"type": "module"`), `content_scripts` (`matches`, `exclude_matches`, `include_globs`,
`exclude_globs`, `js`, `css`, `run_at`, `all_frames`, `match_about_blank`, `match_origin_as_fallback`, `world`), `action`,
`options_ui`, `options_page`, `permissions`, `host_permissions`, `optional_permissions`, `optional_host_permissions`,
`web_accessible_resources`, `declarative_net_request`, `commands`, `omnibox`, `side_panel`, `chrome_url_overrides` (`newtab`),
`externally_connectable` (`ids`, `matches`) and `sandbox`.

**Permissions:** those of the parts below, and `activeTab`, `clipboardRead`, `clipboardWrite`, `favicon`, `tabs` and
`unlimitedStorage`.

All calls return promises, or take a callback with `chrome.runtime.lastError`.

| Part                   | What is there                                                                                    |
|------------------------|--------------------------------------------------------------------------------------------------|
| `chrome.runtime`       | messages and ports, also between extensions, `getURL`, `getManifest`, `openOptionsPage`, `reload`, `getContexts`, `getPlatformInfo`, `onInstalled`, `onStartup` |
| `chrome.storage`       | `local`, `sync` and `session` with `onChanged`. `sync` stays on this computer. `managed` is always empty |
| `chrome.i18n`          | everything but `detectLanguage`                                                                  |
| `chrome.tabs`          | `query`, `get`, `getCurrent`, `create`, `update`, `remove`, `reload`, `duplicate`, `move`, `highlight`, `discard`, `goBack`, `goForward`, `getZoom`, `setZoom`, `sendMessage`, `connect`, and the events for all of that |
| `chrome.windows`       | the one window that there is. `create` opens tabs in it                                          |
| `chrome.scripting`     | `executeScript` (also with `world: 'MAIN'`), `insertCSS`, `removeCSS`, and content scripts that are registered later |
| `chrome.action`        | popup, icon, title, badge, `enable`, `disable`, `openPopup`, `onClicked`                         |
| `chrome.contextMenus`  | all kinds of entries, also below each other                                                      |
| `chrome.alarms`        | everything. They are kept when Graviton ends                                                     |
| `chrome.notifications` | a message in the window of Graviton, with buttons and all events                                 |
| `chrome.permissions`   | `contains`, `getAll`, `request`, `remove` and both events                                        |
| `chrome.webNavigation` | `getFrame`, `getAllFrames`, and the events for the page itself                                   |
| `chrome.declarativeNetRequest` | rules from files, dynamic ones and those of a session: `block`, `allow`, `allowAllRequests`, `redirect`, `upgradeScheme`, `modifyHeaders` |
| `chrome.webRequest`    | all events, to watch. Blocking with them is only for companies in Chrome, too: use rules instead |
| `chrome.userScripts`   | everything, in worlds of their own or in that of the page                                        |
| `chrome.cookies`       | everything, for the websites in `host_permissions`                                               |
| `chrome.history`, `chrome.topSites`, `chrome.sessions` | visited pages, and closed tabs, also to open them again          |
| `chrome.bookmarks`     | everything, with the pages that are marked in Graviton                                           |
| `chrome.downloads`     | everything but `getFileIcon`, `open` and `removeFile`: only the user opens and deletes files     |
| `chrome.commands`      | keyboard shortcuts, also for the button and the side panel                                       |
| `chrome.omnibox`       | a word in the address bar after which the extension makes the suggestions. The question names it  |
| `chrome.sidePanel`     | a page at the side, for all tabs or for some. `open` needs a click, as in Chrome                 |
| `chrome.offscreen`     | a page that nobody sees, for what a background script cannot do                                  |
| `chrome.identity`      | `launchWebAuthFlow` and `getRedirectURL`. There is no Google account that `getAuthToken` could use |
| `chrome.declarativeContent` | on which pages the button is of use                                                         |
| `chrome.browsingData`, `chrome.idle`, `chrome.management`, `chrome.power`, `chrome.search` | everything that there is in Graviton |
| `chrome.system`        | `cpu`, `memory` and `display`                                                                    |
| `chrome.dom`           | `openOrClosedShadowRoot`                                                                         |

As in Chrome, the background script ends after 30 seconds without anything to do, and is started again when something happens
that it listens for. Content scripts have `runtime`, `i18n`, `storage` and `dom`. Extensions can `fetch` from the websites in their
`host_permissions` without the usual limits between websites.

## What is not

Asking for one of these does not stop an extension from loading. The settings name what is missing, `chrome.…` is `undefined`
there, and the log says so once somebody looks for it.

- **What needs Google:** signing in with the Google account of the browser (`identity.getAuthToken`), and messages by `gcm`.
- **What needs other programs or the whole computer:** `nativeMessaging`, `debugger`, `desktopCapture`, `tabCapture`,
  `pageCapture`, `tts`, `system.storage`, `printing`.
- `proxy`: Graviton connects directly, so extensions for a VPN do not work.
- Pages for the developer tools (`devtools_page`). Graviton has no developer tools.
- Changing the search engine or the start page (`chrome_settings_overrides`), and replacing the pages with the history or the
  bookmarks. A page for new tabs is possible.
- **Manifest V2.** Chrome does not run those extensions any more either.
- Files that end with `.crx`
- Updates by themselves, and `chrome.storage.sync` between computers

What is there, but not as in Chrome:

- `privacy`, `contentSettings` and `fontSettings` only tell what is set. Changing it answers with an error.
- `tabGroups` and `readingList` are always empty, as Graviton has neither.
- `webNavigation` has no events for frames, and `getAllFrames` only knows those in which the extension has a script.
- Rules cannot look at the headers of an answer (`responseHeaders`), and `webRequest` cannot answer `onAuthRequired`.
- Neither rules nor `webRequest` see what Graviton loads for itself, such as its updates and filter lists.
- `browsingData` deletes everything of a kind, or nothing: it cannot be done for single websites.
- The clipboard can be read with `navigator.clipboard.readText()` in the pages of an extension, not in its content scripts, and
  not with `document.execCommand('paste')`.
- `alert`, `confirm`, `prompt` and choosing files do not work in a popup. The options page can do all of them.
- `tabs.detectLanguage` and `tabs.group` answer with an error. `runtime.setUninstallURL` does nothing.
- Scripts written into an HTML file (`<script>…</script>`, `onclick="…"`), `eval` and `new Function` do not run in the pages of
  an extension, and scripts from the network neither, nor `javascript:` addresses. That is as in Chrome.
  `content_security_policy` cannot loosen it, and stricter rules in there are not applied either.
- Workers that a page of the extension starts have no `chrome`, and content scripts have no `caches`.
- A file from `web_accessible_resources` that is shown as a frame in a website runs in the process of that website. It has no
  more rights there than a content script, and `chrome.storage` only where the extension also has content scripts or a right
  to the website. For whoever gets a message from there, `sender.origin` is that of the website.
- Extensions do not reach pages from your disk (`file:`), those of Graviton itself, or those of other extensions.
- What a removed extension has kept in `localStorage` or IndexedDB is not deleted with it. `chrome.storage` is.
- The engine is not Chrome's either. What [is missing](../README.md#what-is-missing) for websites is missing for extensions.

Graviton does not pretend to be Chrome. An extension that looks for the name of the browser finds Graviton, and the words of Firefox that many sites ask for.

## Extensions of others

Two well-known ones were tried, as their authors publish them on GitHub. Both have the MIT license.

- **[Dark Reader](https://github.com/darkreader/darkreader)** 4.9.138 makes websites dark, and its popup changes how. A page with
  thousands of CSS rules takes a second or so until it is dark.
- **[Vimium](https://github.com/philc/vimium)** 2.4.2 scrolls, marks links with letters, finds text (`/`), searches the open tabs,
  the history and the bookmarks, and brings back closed tabs.

Take the folder or the `.zip` with `manifest.json` in it. Some projects have to be built first; their description says how.

Others that keep to the parts above should run as well, but nobody has tried them all. If one does not, its log says what it has
looked for in vain.

## How it is kept apart

- The scripts of an extension in a website have a world of their own. They see the same page, but the scripts of the website
  see neither their variables nor `chrome`, and cannot change the functions that they use.
- The background script, the popup and the options run in locked processes of their own, like every tab: without your files,
  and without a network but through the browser.
- The browser decides about every call, by what you have agreed to. It does not believe a page that says it is an extension,
  or another one than it is.
- In a content script, `isTrusted` is only true for what you have really done. Of keys and the pointer, the event says what the
  browser has seen, whatever the website makes of it.
- Websites can only load the files of an extension that `web_accessible_resources` names for them. They cannot open any
  other page of it.
- Ordinary websites have no `chrome`. Only those that an extension names in `externally_connectable` can send it messages, and
  nothing else.
- Pages in `sandbox` have an origin of their own and no `chrome`. They may use `eval`, and talk with `postMessage`.
- Cookies, requests, pictures of a tab and its address are only there for the websites that the extension may read. What counts
  is the page that is there, not the one that is still on its way.

What you should know: **an extension that may read a website can read everything there**, also what you type, and can send it
elsewhere. That is what the question is for. Nobody has checked an extension that you load from a folder. And a website that
takes over its own process, by a bug in the engine, can do there what the content scripts of your extensions can: send
messages to the extension, and read what it has in `chrome.storage.local`. So background scripts should not believe everything
that comes from content scripts, and secrets are better in `chrome.storage.session`. The frames of a page are in its process,
too: with `all_frames`, a script in a frame is no safer than the page around it.

## For the engine

`src/ext` has the manifests, patterns, rights and the hub that answers all calls, `src/page/ext.rs` and `src/page/worlds.rs` what
is in the pages, `src/page/js/chrome.js` what extensions know as `chrome`, and `src/shell/exts.rs` the connection with the window.

`tests/extensions/checks` is an extension that checks itself, together with `tests/pages/ext.html`:

```bash
python3 -m http.server 8000 --bind 127.0.0.1 --directory tests/pages &
./target/fast/graviton --ui --profile /tmp/try --extension tests/extensions/checks --open http://127.0.0.1:8000/ext.html \
  --do wait:8000 --do 'page:document.getElementById("out").textContent' --do exts:x   # … checks, 0 failed
```
