# Graviton

A small web browser for Linux with its own engine, written in Rust. It is not
based on Chromium, WebKit or Gecko: HTML, CSS, layout, painting, networking and
the DOM are implemented here. The interface comes from
[Neutrino](https://github.com/ION-FX/Neutrino) and is itself a web page that
the engine renders.

**Status: early.** Many sites work, many do not yet. Read
[Security](#security) before using it for anything that matters.

## Memory and speed

Graviton (as `tools/release.sh` makes it) and Chrome 159 with the same live pages on one machine: Linux,
4 cores, no graphics card, 1400×880 window, December 2026. The middle one of five runs, each with a new
profile. Memory is the proportional set size of all processes together, 8 seconds after the page was opened.
"Content" is when the first text or picture could be seen, "processor" the time that all cores together have
worked.

|                          | Memory   |          | Content  |         | Processor |         |
|--------------------------|---------:|---------:|---------:|--------:|----------:|--------:|
|                          | Graviton | Chrome   | Graviton | Chrome  | Graviton  | Chrome  |
| Started, one empty tab   |    25 MB |   462 MB |   0.16 s |  0.75 s |     0.3 s |   3.2 s |
| A Wikipedia article      |    55 MB |   568 MB |   0.36 s |  0.74 s |     1.5 s |   4.1 s |
| A DuckDuckGo search      |    66 MB |   606 MB |   1.15 s |  1.62 s |     4.1 s |   6.9 s |
| A GitHub repository      |    75 MB |   615 MB |   0.54 s |  0.90 s |     2.1 s |   5.9 s |
| theguardian.com          |   105 MB |   628 MB |   0.19 s |  0.84 s |     2.8 s |   6.8 s |
| g2g.com                  |   124 MB |   791 MB |   0.94 s |  1.71 s |     7.1 s |  15.5 s |
| All five in tabs         |   280 MB |  1123 MB |          |         |           |         |

What to know about these numbers: with a graphics card Chrome has less to do, and its memory without the
drawing in software is about 65 MB lower. Graviton blocks ads and Chrome does not, which only matters for
g2g.com here (161 MB and 10.2 s without the blocker). Chrome compiles scripts to machine code and Graviton
does not, so scripts that calculate a lot are slower here: 13 times for pure arithmetic, 2 to 3 times for
sorting and JSON. Building and laying out a large page is 1.6 to 2.6 times faster.

Heavy web apps remain the expensive case, as most of their memory belongs to the scripts of the site:
`https://www.g2g.com/login` takes about 215 MB, a YouTube page 175 to 190 MB before its video plays.

## Get it

From the [releases](https://github.com/ION-FX/Graviton/releases/latest):

- **Windows**, 10 (1903) or newer, 64-bit: `graviton-…-windows-x86_64-setup.exe` installs it for you alone, without
  administrator rights, and has Windows offer it as a browser. `graviton-…-windows-x86_64-portable.zip` only needs to be
  unpacked. Neither is signed with a certificate that Windows knows, so that it warns: "More info", then "Run anyway".
- **Linux**, 64-bit with X11 or XWayland, from about 2022 on (glibc 2.35: Ubuntu 22.04, Debian 12, Fedora 36).
  - Debian, Ubuntu, Mint: `sudo apt install ./graviton-…-linux-x86_64.deb`
  - Fedora, openSUSE: `sudo dnf install ./graviton-…-linux-x86_64.rpm` or `sudo zypper install ./graviton-…-linux-x86_64.rpm`
  - Any other, or without installing: `graviton-…-linux-x86_64.AppImage` is one file that runs as it is, once it is allowed
    to (`chmod +x`). `graviton-…-linux-x86_64.tar.gz` is for a folder of your own.

Videos play without anything else. Free decoders for VP8, VP9, AV1, Opus, Vorbis, FLAC and MP3 come with Graviton. H.264 and
AAC have patents, so that nobody may just give decoders for them away: those of Windows are used there, and on Linux those
of the FFmpeg that most systems have, or that the packages for Debian, Ubuntu, Fedora and openSUSE bring along. Only the
AppImage and the `tar.gz` on a system without FFmpeg, and Windows "N" without Microsoft's Media Feature Pack, cannot play
videos that there are in H.264 only. YouTube has nearly all of its videos in free formats as well.

If there is a folder `Graviton-Data` next to the program, everything that it saves is in there, and you can take both along.
The portable version for Windows comes with that folder; make one yourself anywhere else.

From then on it updates itself: twice a day it asks GitHub for the newest release, puts that in the place of the old
program, and tells you to start it again when you like. GitHub sees your address and nothing else. The switch is in
Settings → Updates. A Graviton that you have built yourself does not do that, and one that it may not write to, such as from
a `.deb`, an `.rpm` or an AppImage, only tells you.

## Build and run

You need a recent stable Rust (1.100 was used) and a C compiler for QuickJS and
ring. There are no system libraries to install.

```bash
cargo build --release
./target/release/graviton https://www.g2g.com/
```

On Windows 10 (1903) or newer, 64-bit, the compiler has to be Clang, as Microsoft's cannot read QuickJS.
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases) (the one with `ucrt` and `x86_64` in its name) has all
that is needed. Its `bin` folder belongs in `PATH`:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm
$env:RUSTFLAGS = "-Ctarget-feature=+crt-static"
cargo +stable-x86_64-pc-windows-gnullvm build --release
```

That is a single `graviton.exe` that needs nothing else; videos are decoded by Windows.

It opens an X11 window; on Wayland it runs through XWayland. Settings, tabs,
cookies, history and the cache are kept in `~/.local/share/graviton`.

`cargo build --profile fast` is quicker to rebuild while working on the code.

`tools/release.sh` makes the program for the download page. It lets a first build count what runs
while it works through the small site in `tests/train`, and builds again with these counts. The result
needs about 5 % less processor time. It takes about ten minutes, gcc and `rustup component add llvm-tools`.
`tools/build-windows.sh` does the same on Windows.
`tools/publish.sh NOTES.md` signs that program and puts it on GitHub as a release.

`tools/build-media.sh` builds the free decoders that come with the packages, on Linux and for Windows as well. A Graviton
that you have built yourself finds them if `graviton-media.so` or `graviton-media.dll` is next to the program.

## What is there

- Tabs in a sidebar on either side or in a strip along the top, sorted into
  folders by dragging; suspension of idle tabs, session restore, command
  palette, history, find in page, zoom, two themes
- Downloads of any size, which can pause and go on after a lost connection if the server allows it.
  Until they are complete their names end with `.part`; quitting deletes what is not
- Dark websites: those with a dark design show it, and on request all others are
  recoloured, except for sites you leave out
- Fills in logins and one-time codes from Proton Pass, through Proton's own command line program
  `pass-cli` (needs a paid Proton plan). Settings → Proton Pass fetches it and signs in. The vault
  stays there: Graviton keeps names, user names and addresses in memory, and asks for a password when
  its login is picked. Logins are only offered on the site they were saved for
- Files for websites: buttons and fields for uploads, files dropped on a page, and pictures pasted
  into one. The desktop's own dialog shows up where there is one (`xdg-desktop-portal`, or that of Windows), else one of
  ours. Files are sent straight from the disk, however large they are
- Extensions in the format that Chrome uses (Manifest V3), loaded from a folder or a `.zip`: scripts and styles in
  websites, a script in the background, a button with a popup, options, storage, messages, tabs, menus, rules that block
  requests, scripts of the user, cookies, history, bookmarks, downloads, keyboard shortcuts, a page at the side and more.
  Each may do what you have agreed to and no more. The settings make an example to begin with, load it again when you
  change something, and show its log. [What is supported and what is not](docs/extensions.md)
- Windows that a page opens (`window.open`, "sign in with …"): messages between them, `opener`, and
  a blocker for those that no click asked for. Page questions (`alert`, `confirm`, `prompt`,
  `beforeunload`) and server password prompts (`Basic`)
- Ad blocker with a built-in list. It fetches EasyList, EasyPrivacy and the uBlock filters from
  their authors (about 178,000 rules), updates them every four days, and keeps what it can use of
  them in a 4 MB file that is mapped instead of loaded. Removes the ads from YouTube videos and
  blocks pop-ups, hides what only its text gives away, gives players and pages something in place
  of the ad scripts that they wait for, takes tracking parameters out of addresses, and warns of
  pages that the lists call harmful. The shield in the address bar turns it off for the site you
  are on. It knows most of what is in uBlock's lists, but not the rules that could put any script
  into a page (`trusted-…`, `rpnt`)
- HTML parser; CSS with flexbox, grid, tables, multi-column, custom properties,
  layers, nesting, container queries, `:has()`, transitions, animations,
  filters and blend modes
- JavaScript with modules through a copy of QuickJS-ng that needs less memory
  per object and makes functions only when they are first called, shadow DOM,
  custom elements, observers, `fetch` with answers that can be read while they arrive, WebSocket, canvas 2D, Web Animations
- WebGL 1 and WebGL 2 on the system's OpenGL ES libraries (`libEGL` and `libGLESv2`, loaded at
  runtime, so a machine without them still runs pages), on Windows on the OpenGL ES in the graphics driver: shaders, textures, framebuffers, vertex
  array objects and instancing. Not inside Web Workers yet
- Web Audio for page and game sounds, heard (`AudioContext`) or worked out in the background
  (`OfflineAudioContext`): oscillators, buffers, filters, delays, convolution reverb, compressors,
  waveshapers, analysers and 3D panning, with parameters that move exactly in each sample, and
  `decodeAudioData` (WAV built in, the rest like videos)
- Pointer Lock for games: pages can capture the mouse after a user click (relative `movementX` and
  `movementY`, hidden cursor) and Escape always releases it
- Settings page with sections on the left and search over all settings; clicking the lock icon in
  the address bar shows the site's certificate and TLS details (and any session certificate
  permission); search suggestions in the address bar from your search engine plus history and open
  tabs (can be switched off in Settings). Links to other programs (`mailto:`, `roblox-player:`)
  ask first and open through `xdg-open`
- Frames: every `<iframe>` runs in its own thread with its own engine, from about 2 MB on.
  Same-origin frames — including `<iframe>` without `src` or `src="about:blank"`, which inherit
  the page's origin and base URL, and `<iframe srcdoc="…">` — open their documents to the page
  through `contentDocument` and `contentWindow.document` (`doc.open`/`write`/`close`, `innerHTML`,
  events and scripts all reach the frame's real page). Other frames only talk through
  `postMessage()` and give `null` for `contentDocument`. `sandbox`, `X-Frame-Options` and
  `frame-ancestors` are respected, and cookies and storage of foreign frames are kept apart for
  each site they are part of
- `Content-Security-Policy`, from the server and from `<meta>`: what a page rules out is neither
  fetched nor run, also after a redirect, in workers and in frames without a server of their own
  (`srcdoc`, `blob:`). Scripts hear of it through `securitypolicyviolation`. Reports are not sent to
  servers (`report-uri`, `report-to`). Trusted Types are there as well. Extensions and the ad
  blocker are not bound by the policy of a page
- Service workers: sites work without a network, answer their own requests and show notices. Each runs in a
  locked process of its site. `caches` and files of a site's own (`navigator.storage.getDirectory()`) stay on the disk
- Notices of websites (`Notification`), if you have allowed them, and reading aloud (`speechSynthesis`) with the voices
  of Windows or Speech Dispatcher
- Passkeys and security keys (WebAuthn), through the dialog of Windows
- Connections from page to page (WebRTC): data channels, sound both ways (G.711 is sent, Opus is heard as well) and
  receiving video in VP8, VP9 and AV1. All of it is written in Rust here, in `src/rtc`. Sites do not learn the
  addresses of your computer in its own network
- WebAssembly (version 2 with SIMD 1.0), checked and then turned into machine code on x86-64;
  other computers interpret it
- `crypto.subtle` with everything that is common: AES, HMAC, HKDF, PBKDF2, RSA, ECDSA, ECDH, Ed25519
  and X25519. `ring` does most of it; what it does not offer is in `src/crypto`, small and written so that
  the time it takes tells nothing about keys
- HTTP/2 and HTTP/1.1 with TLS 1.2/1.3, gzip, deflate, brotli and cookies; a
  cache on disk (at most 250 MB) for files and compiled scripts, separate for
  each site so that none can see what others have loaded
- IndexedDB, also in workers. What a site stores survives crashes, and a power cut takes at most the
  last seconds. A site gets a quarter of the free disk and at most 4 GB; "Clear cookies and site
  data" in the settings deletes it
- Video and sound in MP4 and WebM, from files and in pieces (Media Source
  Extensions). They are decoded by the FFmpeg libraries of the system (versions 4 to 9) if there are
  any, on Windows by its Media Foundation, and by the free decoders that come with the packages. Sound
  is played through ALSA (`libasound`) or WASAPI. All of that is loaded when a page first has a video
  or asks what can be played.
- Sites that stream are asked for VP9 or H.264, as they compress AV1 the most. Settings → Videos
  allows AV1 too, which saves data.
- Sound has a thread of its own that does nothing else, and it always fades in and out within 8 ms:
  pauses, jumps, missing data and changes of quality do not click.
- Videos are drawn by their player and do not wait for the scripts of the page.
  They can fill the screen, as can any page with F11; Esc leaves.
- Tabs that have not been used for a while go to sleep and give their memory
  back. They keep their history, their place on the page and their place in a
  video, also when the browser is closed. Tabs that can be heard and pages with
  something typed in stay awake. The times are in the settings.
- Tabs in the background are held back before that: after ten seconds without sound or a WebSocket
  their timers get about 1 % of a core. A page that asks its server for news again and again may
  show them later
- A memory limit. Close to it, the tabs that were not used for the longest time go to sleep. They
  can also sleep only then, and not after a time. The tab you look at always stays awake, so a
  single huge page can go over the limit
- "Copy a problem report" in the page's menu puts failed requests, script errors
  and the state of video support on the clipboard, without cookies, page texts
  or the values in addresses
- PNG, JPEG, WebP, AVIF, GIF, ICO, BMP, SVG, also those that move (GIF, WebP, APNG, SVG);
  TrueType, OpenType, WOFF and WOFF2 fonts
- Sites are told which languages the system is set to, so that they come in yours

Only what changed is painted, on all cores, and scrolling moves the pixels that
are already there. A tab with nothing to do uses next to no CPU.

## What is missing

- **Classes of nodes that move between frames.** A node that is put into the document of another frame
  gets the classes of that window. In other browsers it keeps those it had, which `instanceof` can tell.
- **Getting past bot checks.** Captchas (hCaptcha, reCAPTCHA, Turnstile) load and can be answered,
  but Graviton says honestly that it is Graviton, and a site can turn it away for that. What it calls
  itself has words of Firefox in it as well (`Gecko`, `Firefox/140.0`): without them Google, Spotify
  and others send pages made for phones or very old browsers.
- **Whole YouTube videos.** YouTube's pages work, but without signing in its bot
  check stops the video after about 40 to 60 seconds, or asks for a sign-in
  before it starts. Whether signing in helps has not been tested.
- Subtitles and picture-in-picture for videos, HEVC, decoding on the graphics
  card
- WebAssembly threads, shared workers, protected video (DRM)
- In calls (WebRTC): microphone, camera and sending video at all, Opus for what is sent, relays over TCP or TLS
- For service workers: push messages and background sync
- Passkeys on Linux and macOS
- Web Audio code of a page's own (`AudioWorklet`, `ScriptProcessorNode`), sound from media elements and
  streams in Web Audio, and panning by how heads hear (`HRTF`, which sounds like `equalpower`)
- Windows that a page opens are tabs: pages cannot reach into each other's document or call each
  other's functions, and cannot send a `MessagePort`.
- HTTP/3
- Input methods for Chinese, Japanese, Korean
- Complex scripts other than Arabic (Indic, Thai), AVIF that moves
- `Intl` is mostly English
- Logins of servers other than `Basic` (`Digest`, `Negotiate`)
- GPU rendering, developer tools
- Some of what extensions can use in Chrome, above all other programs, proxies and developer tools, and installing them from
  a store: see [the list](docs/extensions.md#what-is-not)
- macOS

## Security

Graviton locks itself in before it loads anything. With Landlock and a filter for system calls,
which Linux offers to every program, the browser can only use its own folder, the libraries and
fonts of the system, and sound. Even a bug that lets a page run native code does not let it read
your files or start programs, on Linux 5.13 or newer; with version 9 of Landlock it is also kept from the desktop's
other services. The settings say at the bottom whether the lock is on, and `GRAVITON_LOG=lock` why not.

On Windows, the browser itself is not locked in, but its tabs are, and those are what runs pages. More on that below.

On Linux, a second, very small process stays outside. It creates downloads (always new files, never over one
that is there), names and deletes only those that are not complete, opens folders, runs Proton's program, and opens the pages from your disk that you
started Graviton with: `graviton page.html`, also while it is running, or `--allow DIR` for a folder. On Windows, the
browser does that itself.

Every tab is a process of its own, locked in much further: it can read the libraries and fonts of the
system and nothing else, and has no network. All it has is a line to the browser, which fetches what
the page needs. Such a process belongs to one website and gets only the cookies, logins and stored data
of that one, whatever it asks for; when you go to another site, a new process takes over. So a page
that finds a bug in the engine gets what it could have had anyway. If a tab crashes, the others stay.
Pages that have opened each other can exchange messages. The browser passes them on: only between those
two, only with the sender's real site, and only to a page of the site that the message is meant for.

On Windows, a tab is in an app container of its own, without your name and groups, in a job that lets it start nothing, and
on a desktop that nobody sees. So it gets at none of your files and settings, no other program or tab, nothing on the screen
or in the clipboard, and no network, not even this computer. Tests start such a process and try all of that. If Windows
refuses the lock, tabs have processes without one, and the settings say so and why. What it does not cover there:

- What is open to every program from the store is open to a tab as well, like the names of installed programs and the
  settings that are the same for all users.
- Windows has no filter for system calls that the drivers of graphics cards could live with. A bug in Windows itself,
  or in the part of such a driver that belongs to it, can still open the lock. WebGL runs in the tab, and only with
  contexts that the driver itself keeps within their buffers. It has been tried with a card from NVIDIA; if a driver does
  not get along with the lock, there is no WebGL.
- The browser around the tabs reads what comes over the network, and does what you may do.

Websites get the files that you choose, drop or paste, and nothing else: their process receives each
as an open file that it can only read, with its name, never where it is. The dialog that lets you
choose belongs to the small process outside, or on Windows to the browser. If the desktop has none, the browser shows one of its own, and
so could look for files itself if somebody took it over; hidden files, where keys and passwords are, are
never given to it that way.

New versions of Graviton are signed with a key that is not on GitHub, and only a program with a good signature and
a higher version is taken. The browser itself has no part in it: a process of its own fetches, checks and installs
them, from an address that is written into the program.

An extension runs with what you have agreed to when it was added. Its own pages have processes of their own, locked like those
of tabs, and the browser looks at every call that comes from there. Its scripts in a website run in the process of that website,
in a world that the scripts of the website cannot reach. A page that finds a bug in the engine can get in there, though, and
then do what these scripts could: talk to the extension, and read what it keeps in `chrome.storage.local`.

What this does not cover: frames from other sites run in the process of the page around them (their
cookies are separate from those of the site itself, though), and `--unlocked` puts everything into one
process again. Nobody else has checked any of this yet, so better not use Graviton for banking.

## Dependencies

Kept few, and all under permissive licenses: `rustls`, `ring` and
`webpki-roots` (TLS, and `ring` also for `crypto.subtle`), `rquickjs` (JavaScript; its C code is in `third_party`,
with changes), `ttf-parser` (font outlines),
`miniz_oxide`, `brotli-decompressor`, `zune-jpeg` and `image-webp`
(decompression), `x11rb` (window).

## Code

| Path         |                                                          |
|--------------|----------------------------------------------------------|
| `src/net`    | URLs, HTTP/1.1 and HTTP/2, cookies, cache                |
| `src/html.rs`, `src/dom.rs` | HTML parser and document tree             |
| `src/css`    | parser, selectors, cascade, invalidation                 |
| `src/layout` | block, inline, flex, grid, table, positioned layout      |
| `src/gfx`, `src/paint.rs`, `src/svg.rs` | rasteriser, fonts, images, painting; `gfx/tone.rs` darkens pages |
| `src/media`  | MP4 and WebM files, buffers, player, bindings to FFmpeg, Media Foundation, ALSA and WASAPI |
| `src/wasm`   | WebAssembly: checker, interpreter, machine code for x86-64 |
| `src/crypto` | what `crypto.subtle` needs beyond `ring`: AES modes, RSA, curves |
| `src/idb`    | IndexedDB: files, trees, transactions                    |
| `src/page`   | a tab: scripts, DOM bindings, input, event loop          |
| `src/ext`    | extensions: manifests, patterns, rights, and the hub that answers their calls |
| `src/shell`  | the window, tabs, settings, ad blocker; `helper.rs` is the process outside of the lock |
| `src/lock.rs` | the lock on Linux: Landlock and the filter for system calls |
| `src/apart`  | tabs in processes of their own, and the line between them and the browser; `cage.rs` is the lock on Windows |
| `ui`         | the interface, plain HTML, CSS and JavaScript            |
| `examples/extension` | the extension that the settings make as an example |
| `third_party` | the JavaScript engine with our changes, see its README  |
| `tests/pages`, `tests/train` | pages that check the engine, and one that makes it work |

`tools/build-windows.sh` and `tools/package-windows.sh` make the installer and the portable version for Windows,
`tools/release.sh` and `tools/package-linux.sh` the packages for Linux. On GitHub, a workflow does all of that for every
change, and a tag like `v0.2.4` makes a release of it. `tools/sign-release.sh` then lets every Graviton update to that.

Tests:

```bash
cargo test --profile fast
python3 -m http.server 8000 --bind 127.0.0.1 --directory tests/pages &
./target/fast/graviton --headless http://127.0.0.1:8000/dom.html   # title: PASS
```

`tests/pages/login.html` has login fields of many kinds, and `tests/bin/pass-cli` stands in for Proton's
program if `tests/bin` comes first in `PATH`.

`tests/pages/ext.html` and the extension in `tests/extensions/checks` check what extensions can do, see
[docs/extensions.md](docs/extensions.md#for-the-engine).

`tests/pages/shield.html` and `shield_more.html` check what the ad blocker does inside pages. They need a web
server at 127.0.0.1, `shield.txt` from there as the only filter list in the settings, and the browser with its
interface (`--ui`), as `--headless` has no ad blocker.

`--headless URL --screenshot FILE.png` renders a page without a window, and
`--ui` drives the whole browser in memory; see `src/shell/test.rs`. Its `mem:`
action prints what the current page spends memory on. `verify:` computes styles and
layout of the page from scratch and lists where the step-by-step result was
different; `check:` does the same for the pixels. `GRAVITON_LOG=net` lists
every request, `GRAVITON_LOG=time` every step of 2 ms or more. With
`GRAVITON_STACKS=1` the stacks of errors show the functions of the browser's own scripts.

## Helping

[CONTRIBUTING.md](CONTRIBUTING.md) says how to build and test a change and how it gets in, and how a release is made. Please
report security holes as [SECURITY.md](SECURITY.md) says, and not in an issue.

## License

Apache-2.0, see [LICENSE](LICENSE). [NOTICE](NOTICE) covers the parts taken from
Neutrino (MIT), [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) the
libraries.
