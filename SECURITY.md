# Security

## Which versions get fixes

Only the [latest release](https://github.com/ION-FX/Graviton/releases/latest). Older ones get none, and most copies of
Graviton update themselves. Those from a `.deb`, an `.rpm` or an AppImage only tell you that there is a new version.

## How to report a hole

Please do not write about it in an issue or a pull request: everybody can read those, also before there is a fix.

**[Report it privately](https://github.com/ION-FX/Graviton/security/advisories/new)** on GitHub, where you need an account.
Only you and those who look after Graviton can read it. It is the same as "Report a vulnerability" on the
[security page](https://github.com/ION-FX/Graviton/security) of this repository.

If GitHub does not offer you that, open an issue that only says that you have found a security hole, without what it is or
where, and wait until somebody opens a private way for you.

What helps:

- the version (Settings → Updates & About, or `graviton --version`) and your system
- what somebody who uses the hole could do, and what they need for it: a page that is opened, a click, the same network
- a page or a file that shows it, as small as it can be
- whether the lock was on; the settings say that at the bottom

Please keep it to yourself until there is a release with a fix.

## What counts

Above all, anything that lets a website do more than a website may: read files or another site's cookies, logins and stored
data, start programs, run native code, get out of the lock, or make Graviton take a wrong certificate or a wrong
update. The same goes for holes in the packages, the workflow and `tools`.

[Security](README.md#security) in the README describes how Graviton protects you and what is known to be missing, such as
a lock around the browser itself on Windows. That these things are missing is no news, but a way to make use of them is.

A hole in the JavaScript engine may be in [QuickJS-ng](https://github.com/quickjs-ng/quickjs) too, and not only in our copy
of it. Please say so if you know.
