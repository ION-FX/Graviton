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

Graviton keeps a copy of the files and runs that. When something changes in the folder, it takes the new files. If they have a
mistake, it goes on with the old ones and says what is wrong. **Load again** does the same by hand.

Links in the folder are left out, and so is what begins with a dot, like `.git`. An extension can have up to 10,000 files and
256 MB.

`graviton --extension DIR` runs one until Graviton ends, without adding it. As you have named it yourself, there is no
question about what it may do.

There is no way to install from the Chrome Web Store. Its
[terms](https://ssl.gstatic.com/chrome/webstore/intl/en/gallery_tos.html) allow access only through what Google provides for
that, and offer what is in there for use with Google Chrome. Many extensions have their source on GitHub or elsewhere, under a
license that lets you load them here.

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
`options_ui`, `options_page`, `permissions`, `host_permissions`, `optional_permissions`, `optional_host_permissions` and
`web_accessible_resources`. Of `externally_connectable`, only `ids` is looked at.

**Permissions:** `activeTab`, `alarms`, `clipboardWrite`, `contextMenus`, `notifications`, `scripting`, `storage`, `tabs`,
`unlimitedStorage`, `webNavigation`.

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
| `chrome.alarms`        | everything, for as long as Graviton runs                                                         |
| `chrome.notifications` | `create`, `update`, `clear`, `getAll`: a short message in the window of Graviton                 |
| `chrome.permissions`   | `contains`, `getAll`, `request`, `remove` and both events                                        |
| `chrome.webNavigation` | `getFrame`, `getAllFrames`, and the events for the page itself                                   |

As in Chrome, the background script ends after 30 seconds without anything to do, and is started again when something happens
that it listens for. Content scripts have `runtime`, `i18n` and `storage`. Extensions can `fetch` from the websites in their
`host_permissions` without the usual limits between websites.

## What is not

Asking for one of these does not stop an extension from loading. The settings name what is missing, `chrome.…` is `undefined`
there, and the log says so once somebody looks for it.

- **Blocking or watching requests:** `declarativeNetRequest`, `webRequest`. So ad blockers do little here; Graviton has one
  [of its own](../README.md#what-is-there).
- `bookmarks`, `browsingData`, `commands` (keyboard shortcuts), `contentSettings`, `cookies`, `debugger`, `declarativeContent`,
  `downloads`, `history`, `identity`, `idle`, `management`, `nativeMessaging`, `offscreen`, `omnibox`, `privacy`, `proxy`,
  `sessions`, `sidePanel`, `tabGroups`, `topSites`, `userScripts`, `clipboardRead`, developer tools, a new-tab
  page of its own, sandboxed pages
- **Manifest V2.** Chrome does not run those extensions any more either.
- Files that end with `.crx` or `.zip`: unpack them, and load the folder
- Updates by themselves, and `chrome.storage.sync` between computers

What is there, but not as in Chrome:

- Alarms are gone when Graviton ends. Set them again in `runtime.onStartup`.
- `webNavigation` has no events for frames, and `getAllFrames` only knows those in which the extension has a script.
- Notifications cannot be clicked, and `onClicked`, `onClosed` and `onButtonClicked` never come.
- `alert`, `confirm`, `prompt` and choosing files do not work in a popup. The options page can do all of them.
- `tabs.captureVisibleTab`, `tabs.detectLanguage` and `tabs.group` answer with an error. `runtime.setUninstallURL` does nothing.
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

Graviton does not pretend to be Chrome. An extension that looks for the name of the browser finds Graviton.

## Extensions of others

Two well-known ones were tried, as their authors publish them on GitHub. Both have the MIT license.

- **[Dark Reader](https://github.com/darkreader/darkreader)** 4.9.138 makes websites dark, and its popup changes how. Its keyboard
  shortcuts are missing. A page with thousands of CSS rules takes a second or so until it is dark.
- **[Vimium](https://github.com/philc/vimium)** 2.4.2 scrolls, marks links with letters, searches the open tabs, and shows its help.
  `o` opens the address that is typed, but suggests none, as there are no `bookmarks` and no `history`. Its search within a page
  (`/`) shows nothing, as it needs `CSS.highlights`; Ctrl+F does. It cannot bring back closed tabs.

Take the folder with `manifest.json` in it. Some projects have to be built first; their description says how.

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
