//! Reads `manifest.json`. Whoever builds an extension sees the errors, so they say what to do.
use super::more::Command;
use super::pattern::{self, Pattern};
use crate::json::{self, Json};
use crate::net::url::Url;

/// When a content script runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum At {
    Start,
    End,
    Idle,
}
/// A file with rules, and whether they are in use from the beginning.
#[derive(Clone, Debug, PartialEq)]
pub struct Ruleset {
    pub id: String,
    pub path: String,
    pub on: bool,
}
/// What an extension puts into pages.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    /// For those that were added while it runs.
    pub id: String,
    pub matches: Vec<Pattern>,
    pub not: Vec<Pattern>,
    pub globs: Vec<String>,
    pub not_globs: Vec<String>,
    pub js: Vec<String>,
    pub css: Vec<String>,
    pub at: At,
    pub frames: bool,
    /// Also in empty frames, which have no address of their own.
    pub blank: bool,
    /// In the world of the page, where the page can get at it.
    pub main: bool,
    /// One of the user, see `user.rs`.
    pub user: Option<User>,
}
/// What there is to know about a script of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct User {
    /// It runs in the world with this name.
    pub world: String,
    /// Whether it can send messages to the extension.
    pub messages: bool,
    /// Files of the extension, or texts.
    pub code: Vec<(String, Option<std::sync::Arc<str>>)>,
}
/// Files that web pages may use.
#[derive(Clone, Debug, PartialEq)]
pub struct Web {
    pub files: Vec<String>,
    pub matches: Vec<Pattern>,
    pub ids: Vec<String>,
}
/// The button of an extension.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Action {
    pub title: String,
    pub popup: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub about: String,
    /// The largest one that is needed.
    pub icon: String,
    pub scripts: Vec<Script>,
    /// The background script, and whether it is a module.
    pub worker: Option<(String, bool)>,
    pub action: Option<Action>,
    pub options: String,
    /// The page at the side.
    pub panel: String,
    /// Files with rules for `declarativeNetRequest`.
    pub rulesets: Vec<Ruleset>,
    pub commands: Vec<Command>,
    /// What comes after this word in the address bar is for the extension.
    pub keyword: String,
    /// Its page for new tabs.
    pub new_tab: String,
    /// Websites that may send messages to it.
    pub outer: Vec<Pattern>,
    /// Pages that may run any script they like, and get nothing of the extension for it.
    pub boxed: Vec<String>,
    /// Names like `storage`, only those that Graviton knows.
    pub rights: Vec<String>,
    pub hosts: Vec<Pattern>,
    pub more_rights: Vec<String>,
    pub more_hosts: Vec<Pattern>,
    pub web: Vec<Web>,
    pub locale: String,
    /// What it wants and Graviton does not have, in words.
    pub missing: Vec<String>,
    /// As it was written, with the texts of the language.
    pub json: Json,
}

/// Rights that do something here, or that need nothing.
pub const RIGHTS: &[&str] = &[
    "activeTab", "alarms", "bookmarks", "browsingData", "clipboardRead", "clipboardWrite", "contextMenus", "cookies", "declarativeContent", "declarativeNetRequest", "declarativeNetRequestFeedback", "declarativeNetRequestWithHostAccess", "downloads", "downloads.open", "downloads.shelf", "downloads.ui", "favicon", "history", "identity", "identity.email", "idle", "management", "notifications", "offscreen", "power", "scripting",
    "search", "sessions", "sidePanel", "storage", "system.cpu", "system.display", "system.memory", "tabs", "topSites", "unlimitedStorage", "userScripts", "webNavigation", "webRequest",
];
/// Rights of Chrome for something that is not here, and what that is.
const NOT_HERE: &[(&str, &str)] = &[
    ("accessibilityFeatures.modify", "settings for accessibility"),
    ("accessibilityFeatures.read", "settings for accessibility"),
    ("audio", "sound devices"),
    ("background", "staying open without a window"),
    ("contentSettings", "settings for single websites"),
    ("debugger", "the debugger"),
    ("desktopCapture", "recording the screen"),
    ("fontSettings", "settings for fonts"),
    ("geolocation", "where the computer is"),
    ("nativeMessaging", "talking to other programs"),
    ("pageCapture", "saving pages as MHTML"),
    ("privacy", "chrome.privacy"),
    ("proxy", "proxies"),
    ("readingList", "a reading list"),
    ("tabCapture", "recording a tab"),
    ("tabGroups", "groups of tabs"),
];
/// Whole parts of a manifest that are not looked at.
const NO_PART: &[(&str, &str)] = &[
    ("chrome_settings_overrides", "changing the settings of the browser"),
    ("devtools_page", "developer tools"),
];

/// What is wrong with a right that Graviton does not know, and nothing if it is fine.
fn lacks(right: &str) -> Option<String> {
    if RIGHTS.contains(&right) {
        return None;
    }
    Some(match NOT_HERE.iter().find(|n| n.0 == right) {
        Some((r, what)) => format!("It wants {what} (\u{201c}{r}\u{201d}), which Graviton does not have"),
        None => format!("It wants \u{201c}{right}\u{201d}, which Graviton does not know"),
    })
}

/// The key that an extension has in Chrome's store, which makes its name.
pub fn key(t: &str) -> Option<String> {
    Some(json::read(&uncomment(t)).ok()?.get("key")?.as_str()?.split_whitespace().collect())
}

/// `//` and `/* */` are not JSON, but manifests have them. Everything stays in its place.
fn uncomment(t: &str) -> String {
    let (mut out, mut text) = (String::with_capacity(t.len()), false);
    let mut l = t.strip_prefix('\u{feff}').unwrap_or(t).chars().peekable();
    while let Some(c) = l.next() {
        match (c, l.peek()) {
            ('\\', Some(_)) if text => {
                out.push(c);
                out.extend(l.next());
                continue;
            }
            ('"', _) => text = !text,
            ('/', Some('/')) if !text => {
                while l.next_if(|c| *c != '\n').is_some() {}
                continue;
            }
            ('/', Some('*')) if !text => {
                l.next();
                let mut last = ' ';
                for c in l.by_ref() {
                    if c == '\n' {
                        out.push(c);
                    }
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// The path of a file in an extension without `/` or `./` in front. `None` if it leads out of there, or if Windows would take
/// it for another one: that does not see dots and spaces at the end.
pub fn path(p: &str) -> Option<String> {
    let p = p.split(['?', '#']).next()?;
    let l: Vec<&str> = p.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let fine = !l.is_empty() && l.iter().all(|s| !s.ends_with(['.', ' ']) && !s.contains(['\\', ':', '\0']));
    fine.then(|| l.join("/"))
}

type Res<T> = Result<T, String>;

/// Reads parts of a manifest, and knows where it is for errors.
struct Part<'a>(&'a Json, String);
impl<'a> Part<'a> {
    fn name(&self, k: &str) -> String {
        if self.1.is_empty() { format!("\u{201c}{k}\u{201d}") } else { format!("\u{201c}{}.{k}\u{201d}", self.1) }
    }
    fn get(&self, k: &str) -> Option<&'a Json> {
        self.0.get(k).filter(|j| **j != Json::Null)
    }
    fn text(&self, k: &str) -> Res<&'a str> {
        self.get(k).map_or(Ok(""), |v| v.as_str().ok_or_else(|| format!("{} has to be a text", self.name(k))))
    }
    fn flag(&self, k: &str) -> Res<bool> {
        self.get(k).map_or(Ok(false), |v| v.as_bool().ok_or_else(|| format!("{} has to be true or false", self.name(k))))
    }
    fn texts(&self, k: &str) -> Res<Vec<String>> {
        let Some(v) = self.get(k) else { return Ok(vec![]) };
        let bad = || format!("{} has to be a list of texts", self.name(k));
        let Json::Arr(l) = v else { return Err(bad()) };
        l.iter().map(|t| t.as_str().map(String::from).ok_or_else(bad)).collect()
    }
    fn file(&self, k: &str) -> Res<String> {
        let t = self.text(k)?;
        if t.is_empty() { Ok(String::new()) } else { path(t).ok_or_else(|| format!("{}: \u{201c}{t}\u{201d} is not a file of the extension", self.name(k))) }
    }
    fn files(&self, k: &str) -> Res<Vec<String>> {
        self.texts(k)?.iter().map(|t| path(t).ok_or_else(|| format!("{}: \u{201c}{t}\u{201d} is not a file of the extension", self.name(k)))).collect()
    }
    fn patterns(&self, k: &str) -> Res<Vec<Pattern>> {
        self.texts(k)?.iter().map(|t| Pattern::parse(t).map_err(|e| format!("{}: {e}", self.name(k)))).collect()
    }
    fn list(&self, k: &str) -> Res<Vec<Part<'a>>> {
        let Some(v) = self.get(k) else { return Ok(vec![]) };
        let Json::Arr(l) = v else { return Err(format!("{} has to be a list", self.name(k))) };
        let name = if self.1.is_empty() { k.to_string() } else { format!("{}.{k}", self.1) };
        l.iter().enumerate().map(|(i, j)| if let Json::Obj(_) = j { Ok(Part(j, format!("{name}[{i}]"))) } else { Err(format!("\u{201c}{name}[{i}]\u{201d} has to be an object")) }).collect()
    }
    fn part(&self, k: &str) -> Res<Option<Part<'a>>> {
        match self.get(k) {
            None => Ok(None),
            Some(j @ Json::Obj(_)) => Ok(Some(Part(j, k.into()))),
            _ => Err(format!("{} has to be an object", self.name(k))),
        }
    }
    /// One file, or several by their size: `{"16": "a.png", "128": "b.png"}`. The smallest that is still large enough.
    fn icon(&self, k: &str) -> Res<String> {
        match self.get(k) {
            None => Ok(String::new()),
            Some(Json::Str(_)) => self.file(k),
            Some(Json::Obj(l)) => {
                let mut l: Vec<(u32, &str)> = l.iter().filter_map(|(n, f)| Some((n.parse().ok()?, f.as_str()?))).collect();
                l.sort();
                let best = l.iter().find(|i| i.0 >= 32).or(l.last());
                best.map_or(Ok(String::new()), |i| path(i.1).ok_or_else(|| format!("{}: \u{201c}{}\u{201d} is not a file of the extension", self.name(k), i.1)))
            }
            _ => Err(format!("{} has to be a file, or files by their size", self.name(k))),
        }
    }
}

impl Script {
    /// From a manifest, or from `chrome.scripting.registerContentScripts`.
    fn read(p: &Part) -> Res<Script> {
        let camel = p.get("runAt").is_some() || p.get("excludeMatches").is_some() || p.get("allFrames").is_some() || p.get("matchOriginAsFallback").is_some();
        let k = |a: &'static str, b: &'static str| if camel { b } else { a };
        let at = match p.text(k("run_at", "runAt"))? {
            "" | "document_idle" => At::Idle,
            "document_end" => At::End,
            "document_start" => At::Start,
            t => return Err(format!("{}: \u{201c}{t}\u{201d} is not one of document_start, document_end and document_idle", p.name(k("run_at", "runAt")))),
        };
        let main = match p.text("world")? {
            "" | "ISOLATED" => false,
            "MAIN" => true,
            t => return Err(format!("{}: \u{201c}{t}\u{201d} is not one of ISOLATED and MAIN", p.name("world"))),
        };
        let s = Script {
            id: p.text("id")?.into(),
            matches: p.patterns("matches")?,
            not: p.patterns(k("exclude_matches", "excludeMatches"))?,
            globs: p.texts("include_globs")?,
            not_globs: p.texts("exclude_globs")?,
            js: p.files("js")?,
            css: p.files("css")?,
            at,
            frames: p.flag(k("all_frames", "allFrames"))?,
            blank: p.flag("match_about_blank")? || p.flag(k("match_origin_as_fallback", "matchOriginAsFallback"))?,
            main,
            user: None,
        };
        if s.matches.is_empty() {
            return Err(format!("{} is missing: it says on which pages the script runs, like [\"https://*.example.com/*\"]", p.name("matches")));
        }
        if s.js.is_empty() && s.css.is_empty() {
            return Err(format!("{} and {} are missing: there is nothing to run", p.name("js"), p.name("css")));
        }
        Ok(s)
    }
    pub fn from_json(j: &Json) -> Res<Script> {
        Script::read(&Part(j, "script".into()))
    }

    /// Whether it runs in a document. `framed`: it is one of a frame; `blank`: it has no address, and this is that of the page
    /// that has made it.
    pub fn fits(&self, u: &Url, framed: bool, blank: bool) -> bool {
        let t = u.without_fragment().to_string();
        let (here, glob) = (pattern::any(&self.matches, u), self.globs.iter().any(|g| pattern::glob(g, &t, true)));
        // For scripts of the user one of them is enough.
        let fits = if self.user.is_some() { here || glob } else { here && (glob || self.globs.is_empty()) };
        (!framed || self.frames) && (!blank || self.blank) && fits && !pattern::any(&self.not, u) && !self.not_globs.iter().any(|g| pattern::glob(g, &t, true))
    }
}

impl Manifest {
    /// `texts` puts the texts of the language in, and is asked with the language that the manifest names.
    pub fn read(t: &str, texts: impl FnOnce(&str) -> Res<super::locale::Texts>, id: &str) -> Res<Manifest> {
        let mut j = json::read(&uncomment(t))?;
        if !matches!(j, Json::Obj(_)) {
            return Err("it has to be an object: { \"manifest_version\": 3, … }".into());
        }
        match j.get("manifest_version") {
            Some(Json::Num(3.)) => {}
            Some(Json::Num(2.) | Json::Num(1.)) => return Err("this is an extension of the old kind (\"manifest_version\": 2). Graviton only runs Manifest V3, as Chrome does".into()),
            Some(_) => return Err("\u{201c}manifest_version\u{201d} has to be 3".into()),
            None => return Err("\u{201c}manifest_version\u{201d} is missing. It has to be 3".into()),
        }
        let locale = Part(&j, String::new()).text("default_locale")?.to_string();
        if !locale.is_empty() || t.contains("__MSG_") {
            if locale.is_empty() {
                return Err("\u{201c}default_locale\u{201d} is missing: there are texts like __MSG_name__, which are in _locales".into());
            }
            if !locale.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err(format!("\u{201c}default_locale\u{201d}: \u{201c}{locale}\u{201d} is not a language"));
            }
            let texts = texts(&locale)?;
            translate(&mut j, &texts, id);
        }
        let p = Part(&j, String::new());
        let need = |k: &str| p.text(k).and_then(|t| if t.trim().is_empty() { Err(format!("\u{201c}{k}\u{201d} is missing")) } else { Ok(t.trim().to_string()) });
        let (name, version) = (need("name")?, need("version")?);
        if version.split('.').count() > 4 || version.split('.').any(|n| n.parse::<u32>().is_err()) {
            return Err(format!("\u{201c}version\u{201d}: \u{201c}{version}\u{201d} has to be one to four numbers with dots in between, like 1.0.2"));
        }
        let mut missing: Vec<String> = vec![];
        let worker = match p.part("background")? {
            None => None,
            Some(b) => {
                let f = b.file("service_worker")?;
                let module = match b.text("type")? {
                    "" | "classic" => false,
                    "module" => true,
                    t => return Err(format!("\u{201c}background.type\u{201d}: \u{201c}{t}\u{201d} is not one of classic and module")),
                };
                if f.is_empty() {
                    return Err("\u{201c}background.service_worker\u{201d} is missing: it names the file with the background script".into());
                }
                Some((f, module))
            }
        };
        let action = match p.part("action")? {
            None => None,
            Some(a) => Some(Action { title: a.text("default_title")?.into(), popup: a.file("default_popup")?, icon: a.icon("default_icon")? }),
        };
        let options = match p.part("options_ui")? {
            Some(o) => o.file("page")?,
            None => p.file("options_page")?,
        };
        let mut rights = |k: &str| -> Res<(Vec<String>, Vec<Pattern>)> {
            let (mut l, mut hosts) = (vec![], vec![]);
            for r in p.texts(k)? {
                if r.contains("://") || r == "<all_urls>" {
                    hosts.push(Pattern::parse(&r).map_err(|e| format!("\u{201c}{k}\u{201d}: {e}"))?);
                } else if let Some(m) = lacks(&r) {
                    if !missing.contains(&m) {
                        missing.push(m);
                    }
                } else if !l.contains(&r) {
                    l.push(r);
                }
            }
            Ok((l, hosts))
        };
        let ((mut rights, _), (more_rights, mut more_hosts)) = (rights("permissions")?, rights("optional_permissions")?);
        more_hosts.extend(p.patterns("optional_host_permissions")?);
        let hosts = p.patterns("host_permissions")?;
        let scripts: Vec<Script> = p.list("content_scripts")?.iter().map(Script::read).collect::<Res<_>>()?;
        missing.extend(NO_PART.iter().filter(|n| p.get(n.0).is_some()).map(|(k, what)| format!("It wants {what} (\u{201c}{k}\u{201d}), which Graviton does not have")));
        if hosts.iter().chain(&more_hosts).any(|h| h.only_files()) || scripts.iter().any(|s| s.matches.iter().any(|h| h.only_files())) {
            missing.push("It wants to read pages from your disk (\u{201c}file:\u{201d}), which Graviton does not let extensions do".into());
        }
        let web = p.list("web_accessible_resources")?.iter().map(|w| {
            let files = w.texts("resources")?.iter().map(|f| f.trim_start_matches('/').to_string()).collect();
            Ok(Web { files, matches: w.patterns("matches")?, ids: w.texts("extension_ids")? })
        }).collect::<Res<Vec<Web>>>()?;
        let policy = p.part("content_security_policy")?.map_or(Ok(""), |c| c.text("extension_pages"))?;
        // What it may say about these is what holds for every extension here.
        let stricter = |d: &str| d.split_whitespace().next().is_some_and(|d| !matches!(d.to_ascii_lowercase().as_str(), "script-src" | "object-src" | "worker-src"));
        if policy.split(';').any(stricter) {
            missing.push("It wants stricter rules for its own pages than usual (\u{201c}content_security_policy\u{201d}), which Graviton does not apply".into());
        }
        let icon = p.icon("icons")?;
        let panel = p.part("side_panel")?.map_or(Ok(String::new()), |s| s.file("default_path"))?;
        let mut rulesets: Vec<Ruleset> = vec![];
        for r in p.part("declarative_net_request")?.map_or(Ok(vec![]), |d| d.list("rule_resources"))? {
            let (id, path) = (r.text("id")?.to_string(), r.file("path")?);
            if id.is_empty() || id.starts_with('_') || path.is_empty() || rulesets.iter().any(|x| x.id == id) {
                return Err("Every one of the \"rule_resources\" in \"declarative_net_request\" needs a \"path\", and an \"id\" of its own that does not begin with \"_\"".into());
            }
            rulesets.push(Ruleset { id, path, on: r.0.b("enabled") });
        }
        let outer = p.part("externally_connectable")?.map_or(Ok(vec![]), |c| c.patterns("matches"))?;
        let boxed = p.part("sandbox")?.map_or(Ok(vec![]), |s| s.texts("pages"))?.iter().filter_map(|f| path(f)).collect();
        let keyword = p.part("omnibox")?.map_or(Ok(String::new()), |o| o.text("keyword").map(|t| t.trim().to_string()))?;
        let over = p.part("chrome_url_overrides")?;
        let new_tab = over.as_ref().map_or(Ok(String::new()), |o| o.file("newtab"))?;
        if !new_tab.is_empty() {
            // The user has to agree to that like to a right.
            rights.push("chrome_url_overrides".into());
        }
        if !keyword.is_empty() {
            rights.push(by_word(&keyword));
        }
        for (k, what) in [("history", "history"), ("bookmarks", "bookmarks")] {
            if over.as_ref().is_some_and(|o| o.get(k).is_some()) {
                missing.push(format!("It wants a page of its own for the {what} (\u{201c}chrome_url_overrides\u{201d}), which Graviton does not have"));
            }
        }
        let mut commands = vec![];
        if let Some(c) = p.part("commands")? {
            let Json::Obj(l) = c.0 else { unreachable!() };
            for (name, _) in l {
                let Some(c) = c.part(name)? else { continue };
                // The same keys everywhere, or others for each system.
                let system = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "linux" };
                let k = c.0.get("suggested_key").and_then(|k| k.as_str().or_else(|| k.get(system).or(k.get("default"))?.as_str()));
                commands.push(Command { name: name.clone(), about: c.text("description")?.into(), keys: k.and_then(super::more::keys).unwrap_or_default() });
            }
        }
        let about = p.text("description")?.into();
        Ok(Manifest { name, version, about, icon, scripts, worker, action, options, panel, rulesets, commands, keyword, new_tab, outer, boxed, rights, hosts, more_rights, more_hosts, web, locale, missing, json: j })
    }

    /// Files that have to be there.
    pub fn files(&self) -> Vec<(String, &'static str)> {
        let mut l: Vec<(String, &'static str)> = vec![];
        l.extend(self.worker.iter().map(|w| (w.0.clone(), "background.service_worker")));
        l.extend(self.scripts.iter().flat_map(|s| s.js.iter().map(|f| (f.clone(), "content_scripts.js")).chain(s.css.iter().map(|f| (f.clone(), "content_scripts.css")))));
        l.extend(self.action.iter().filter(|a| !a.popup.is_empty()).map(|a| (a.popup.clone(), "action.default_popup")));
        if !self.options.is_empty() {
            l.push((self.options.clone(), "options_ui.page"));
        }
        if !self.panel.is_empty() {
            l.push((self.panel.clone(), "side_panel.default_path"));
        }
        if !self.new_tab.is_empty() {
            l.push((self.new_tab.clone(), "chrome_url_overrides.newtab"));
        }
        l.extend(self.rulesets.iter().map(|r| (r.path.clone(), "declarative_net_request.rule_resources")));
        l
    }

    /// What it may do, for the user to decide: the first part is about websites.
    pub fn wants(&self) -> Vec<String> {
        let mut l = vec![];
        let hosts: Vec<&Pattern> = self.hosts.iter().chain(self.scripts.iter().flat_map(|s| &s.matches)).filter(|p| !p.only_files()).collect();
        if hosts.iter().any(|p| p.all()) {
            l.push("Read and change everything on all websites, also what you type there".to_string());
        } else {
            let mut sites: Vec<String> = hosts.iter().map(|p| p.site()).collect();
            sites.sort();
            sites.dedup();
            if !sites.is_empty() {
                l.push(format!("Read and change everything on {}", sites.join(", ")));
            }
        }
        l.extend(self.rights.iter().filter_map(|r| words(r)));
        l
    }
}
/// The right to answer in the address bar after this word. With another one it is another right.
pub fn by_word(w: &str) -> String {
    format!("omnibox {w}")
}
/// What a right means, if the user has to know of it.
pub fn words(right: &str) -> Option<String> {
    if let Some(w) = right.strip_prefix("omnibox ") {
        return Some(format!("Get what you type into the address bar after the word \u{201c}{w}\u{201d}, instead of the search engine"));
    }
    Some(match right {
        "userScripts" => "Run scripts on websites that you, or somebody else, have written for it",
        "tabs" => "See the addresses and titles of all your tabs",
        "webNavigation" => "See the addresses of all pages that you open",
        "activeTab" => "Read and change the page you are on, when you click its button",
        "clipboardRead" => "Read what you have copied, at any time",
        "clipboardWrite" => "Put something into the clipboard",
        "notifications" => "Show messages",
        "cookies" => "Read and change the cookies of the websites that it may read, also those that keep you signed in",
        "chrome_url_overrides" => "Replace the page that new tabs show",
        "downloads" => "Save files, and see what you have downloaded",
        "favicon" => "See the icons of the websites that you visit",
        "declarativeNetRequest" => "Decide what websites may load, and block it",
        "declarativeNetRequestFeedback" => "See which addresses its rules are used on",
        "history" => "See and change the list of all pages that you have visited",
        "topSites" => "See which websites you visit most",
        "sessions" => "See and open the tabs that you have closed",
        "browsingData" => "Delete cookies, stored files and the list of visited pages",
        "management" => "See which other extensions you have",
        _ => return None,
    }.into())
}

fn translate(j: &mut Json, t: &super::locale::Texts, id: &str) {
    match j {
        Json::Str(s) if s.contains("__MSG_") => *s = t.put(s, id),
        Json::Arr(l) => l.iter_mut().for_each(|j| translate(j, t, id)),
        Json::Obj(l) => l.iter_mut().for_each(|j| translate(&mut j.1, t, id)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(t: &str) -> Res<Manifest> {
        Manifest::read(t, |l| if l == "en" { let mut t = super::super::locale::Texts::default(); t.add(r#"{"name": {"message": "Hello"}}"#)?; Ok(t) } else { Err("no such file".into()) }, "abc")
    }
    fn with(t: &str) -> Res<Manifest> {
        read(&format!(r#"{{"manifest_version": 3, "name": "x", "version": "1.0", {t}}}"#))
    }

    #[test]
    fn a_whole_manifest() {
        let m = read(r#"{
            // Comments are allowed.
            "manifest_version": 3, /* here,
            too */
            "name": "__MSG_name__", "version": "1.2.3", "description": "a // b \"/* c", "default_locale": "en",
            "icons": {"16": "a.png", "48": "/img/b.png", "128": "c.png"},
            "background": {"service_worker": "./bg.js", "type": "module"},
            "action": {"default_popup": "popup.html?x=1", "default_title": "T", "default_icon": "a.png"},
            "options_ui": {"page": "options.html", "open_in_tab": true},
            "permissions": ["storage", "tabs", "storage", "proxy", "frobnicate"], "optional_permissions": ["alarms", "https://b.example/*"],
            "host_permissions": ["https://*.a.example/*"],
            "content_scripts": [{"matches": ["https://a.example/*"], "js": ["a.js", "b.js"], "css": ["a.css"], "run_at": "document_start", "all_frames": true}],
            "web_accessible_resources": [{"resources": ["img/*", "/x.js"], "matches": ["<all_urls>"]}],
            "commands": {"a": {"suggested_key": "Ctrl+Shift+9"}}, "side_panel": {"default_path": "side.html"}, "devtools_page": "d.html"
        }"#).unwrap();
        assert_eq!((m.name.as_str(), m.version.as_str(), m.about.as_str(), m.icon.as_str()), ("Hello", "1.2.3", "a // b \"/* c", "img/b.png"));
        assert_eq!(m.worker, Some(("bg.js".into(), true)));
        assert_eq!(m.action, Some(Action { title: "T".into(), popup: "popup.html".into(), icon: "a.png".into() }));
        assert_eq!((m.options.as_str(), &m.rights[..], &m.more_rights[..]), ("options.html", &["storage".to_string(), "tabs".into()][..], &["alarms".to_string()][..]));
        assert_eq!(m.more_hosts[0].text, "https://b.example/*");
        assert_eq!(m.web[0].files, ["img/*", "x.js"]);
        assert_eq!(m.missing.len(), 3, "{:?}", m.missing);
        assert!(m.missing[0].contains("proxies") && m.missing[1].contains("frobnicate") && m.missing[2].contains("developer tools"));
        assert_eq!(m.json.s("name"), "Hello");
        assert_eq!((m.commands[0].keys.as_str(), m.panel.as_str()), ("Ctrl+Shift+9", "side.html"));
        assert_eq!(m.files().len(), 7);
        // Nobody is asked about what it does not get.
        let files = with(r#""host_permissions": ["file:///home/*"]"#).unwrap();
        assert!(files.wants().is_empty() && files.missing[0].contains("disk"), "{:?}", files.missing);
        assert_eq!(m.wants(), ["Read and change everything on a.example, a.example and everything below it", "See the addresses and titles of all your tabs"]);
        let s = &m.scripts[0];
        assert!(s.at == At::Start && s.frames && !s.main && !s.blank);
    }

    #[test]
    fn errors_say_what_to_do() {
        for (t, why) in [
            ("", "ends"),
            ("{\n  \"manifest_version\": 3,\n  \"name\" \"x\"\n}", "line 3"),
            ("[]", "object"),
            ("{}", "manifest_version"),
            (r#"{"manifest_version": 2}"#, "Manifest V3"),
            (r#"{"manifest_version": "3"}"#, "has to be 3"),
            (r#"{"manifest_version": 3}"#, "\u{201c}name\u{201d} is missing"),
            (r#"{"manifest_version": 3, "name": "x"}"#, "\u{201c}version\u{201d} is missing"),
            (r#"{"manifest_version": 3, "name": "x", "version": "1.0b"}"#, "numbers"),
            (r#"{"manifest_version": 3, "name": 5, "version": "1"}"#, "has to be a text"),
            (r#"{"manifest_version": 3, "name": "__MSG_a__", "version": "1"}"#, "default_locale"),
            (r#"{"manifest_version": 3, "name": "a", "version": "1", "default_locale": "../x"}"#, "not a language"),
            (r#"{"manifest_version": 3, "name": "a", "version": "1", "default_locale": "sv"}"#, "no such file"),
        ] {
            let e = read(t).unwrap_err();
            assert!(e.contains(why), "{t}: {e}");
        }
        for (t, why) in [
            (r#""background": {"scripts": ["a.js"]}"#, "service_worker"),
            (r#""background": {"service_worker": "../a.js"}"#, "not a file"),
            (r#""background": {"service_worker": "a.js", "type": "x"}"#, "classic"),
            (r#""content_scripts": {}"#, "list"),
            (r#""content_scripts": [1]"#, "content_scripts[0]"),
            (r#""content_scripts": [{"js": ["a.js"]}]"#, "matches"),
            (r#""content_scripts": [{"js": ["a.js"], "matches": ["a"]}]"#, "content_scripts[0].matches"),
            (r#""content_scripts": [{"matches": ["*://*/*"]}]"#, "nothing to run"),
            (r#""content_scripts": [{"matches": ["*://*/*"], "js": ["a.js"], "run_at": "now"}]"#, "document_start"),
            (r#""content_scripts": [{"matches": ["*://*/*"], "js": ["C:\\a.js"]}]"#, "not a file"),
            (r#""host_permissions": ["a"]"#, "host_permissions"),
            (r#""permissions": "storage""#, "list of texts"),
            (r#""action": 1"#, "object"),
        ] {
            let e = with(t).unwrap_err();
            assert!(e.contains(why), "{t}: {e}");
        }
    }

    #[test]
    fn scripts_fit_documents() {
        let s = |t: &str| Script::from_json(&json::parse(&format!(r#"{{"js": ["a.js"], {t}}}"#)).unwrap()).unwrap();
        let u = |t: &str| Url::parse(t).unwrap();
        let a = s(r#""matches": ["https://a.example/*"], "exclude_matches": ["https://a.example/no*"], "include_globs": ["*/x*", "*/?.html"], "exclude_globs": ["*xx*"]"#);
        assert!(a.fits(&u("https://a.example/x#y"), false, false) && a.fits(&u("https://a.example/1.html"), false, false));
        for t in ["https://a.example/y", "https://a.example/no/x", "https://a.example/xx", "https://b.example/x", "https://a.example/y#x"] {
            assert!(!a.fits(&u(t), false, false), "{t}");
        }
        assert!(!a.fits(&u("https://a.example/x"), true, false) && !a.fits(&u("https://a.example/x"), false, true));
        let b = s(r#""matches": ["https://a.example/*"], "allFrames": true, "matchOriginAsFallback": true, "runAt": "document_end", "world": "MAIN", "id": "q""#);
        assert!(b.fits(&u("https://a.example/x"), true, true) && b.main && b.at == At::End && b.id == "q");
    }

    #[test]
    fn paths_stay_inside() {
        for (p, to) in [("a.js", Some("a.js")), ("/a/b.js", Some("a/b.js")), ("./a//b.js?x#y", Some("a/b.js")), ("../a", None), ("a/../b", None), ("", None), ("/", None), ("a\\b", None), ("c:/x", None)] {
            assert_eq!(path(p).as_deref(), to, "{p}");
        }
    }
}
