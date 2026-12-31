//! Settings, history and the profile directory. Everything is plain JSON.
use crate::json::{self, Json};
use crate::obj;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ENGINES: &[(&str, &str, &str)] = &[
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("google", "Google", "https://www.google.com/search?q=%s"),
    ("bing", "Bing", "https://www.bing.com/search?q=%s"),
    ("brave", "Brave", "https://search.brave.com/search?q=%s"),
    ("startpage", "Startpage", "https://www.startpage.com/sp/search?query=%s"),
    ("ecosia", "Ecosia", "https://www.ecosia.org/search?q=%s"),
    ("custom", "Custom…", ""),
];

fn defaults() -> Json {
    let link = |t: &str, u: &str| obj! {"title": t, "url": u};
    let cat = |id: &str, name: &str, color: &str| obj! {"id": id, "name": name, "color": color};
    let mut waste = cat("waste", "Waste", "#8b93a5");
    waste.set("waste", true.into());
    obj! {
        "theme": "liquid",
        "accent": "#7aa2ff",
        "tabLabels": true,
        "topBar": true,
        "sidebarSide": "left",
        "sidebarWidth": 268.,
        "glassOpacity": 52.,
        "cornerRadius": 14.,
        "compact": false,
        "reduceMotion": false,
        "contextMenu": true,
        "webDark": "dark",
        "webDarkOff": Vec::<Json>::new(),
        "uiScale": 1.,
        "pageZoom": 1.,
        "ntpShowClock": true,
        "suspendToasts": true,
        // Origins that may show notices, and those that must not even ask.
        "noticesOn": Vec::<Json>::new(),
        "noticesOff": Vec::<Json>::new(),
        "clearOnExit": obj! {"cache": false, "cookies": false, "history": false},
        // Minutes; 0 never suspends background tabs.
        "suspendAfterMin": 10.,
        // The same for tabs with a video, and for the tab in front if nobody touches it.
        "suspendVideoMin": 5.,
        "suspendFrontMin": 0.,
        // "idle" goes by these times, "full" waits until memory runs low.
        "suspendWhen": "idle",
        // What Graviton should stay below; 0 is no limit.
        "memoryLimitMB": 0.,
        // Whether sites that stream should send VP9 or H.264 instead of AV1.
        "avoidAv1": true,
        "lazyRestore": true,
        "restoreSession": true,
        // Null restores everything except waste.
        "restoreCategories": Json::Null,
        "searchEngine": "duckduckgo",
        "customEngine": "",
        "adblock": obj! {
            "enabled": true,
            "cosmetic": true,
            "strictTracking": true,
            // Sites without the blocker, each with all that is below it.
            "spared": Vec::<Json>::new(),
            "lists": std::iter::once(obj! {"id": "core", "name": "Graviton Core (bundled)", "url": "", "enabled": true, "builtin": true}).chain(LISTS.iter().map(list)).collect::<Vec<Json>>(),
            // Whether `lists` has had the chance to contain the first of `LISTS`, and with how many it has had it since.
            "withLists": true,
            "offered": LISTS.len() as f64,
        },
        // Whether Graviton gets new versions of itself, and when it has looked last, in hours.
        "autoUpdate": true,
        "updateLooked": 0.,
        // Whether there is a sign-in to Proton Pass, and whether the desktop keeps the key to it.
        "pass": obj! {"on": false, "dbus": false},
        "categories": vec![cat("main", "Main", "#7aa2ff"), cat("work", "Work", "#4fd1a5"), cat("research", "Research", "#e8b45a"), waste],
        "defaultCategory": "main",
        "collapsedCategories": Vec::<Json>::new(),
        "homePage": "graviton://newtab/",
        "quickLinks": vec![
            link("YouTube", "https://www.youtube.com"),
            link("GitHub", "https://github.com"),
            link("Wikipedia", "https://wikipedia.org"),
            link("Hacker News", "https://news.ycombinator.com"),
        ],
    }
}

/// Writes through a temporary file, so a crash never leaves half a file behind.
pub fn write(p: &Path, text: impl AsRef<[u8]>) {
    let tmp = p.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(&tmp);
    let done = f.and_then(|mut f| std::io::Write::write_all(&mut f, text.as_ref())).and_then(|_| std::fs::rename(&tmp, p));
    if let Err(e) = done {
        eprintln!("graviton: {}: {e}", p.display());
    }
}

pub struct Settings {
    pub v: Json,
    file: PathBuf,
    dirty: bool,
}

/// Objects are merged key by key, one level deep, as the settings page sends partial groups.
fn merge(into: &mut Json, patch: &Json) {
    let Json::Obj(p) = patch else { return };
    for (k, v) in p {
        match (into.get(k).cloned(), v) {
            (Some(mut old @ Json::Obj(_)), Json::Obj(new)) => {
                new.iter().for_each(|(k, v)| old.set(k, v.clone()));
                into.set(k, old);
            }
            _ => into.set(k, v.clone()),
        }
    }
}

/// Leaves out what is of another kind than `like`, as after an accident or an edit by hand.
fn sound(j: &Json, like: &Json) -> Json {
    let (Json::Obj(j), Json::Obj(_)) = (j, like) else { return j.clone() };
    let same = |v: &Json, l: &Json| *l == Json::Null || std::mem::discriminant(v) == std::mem::discriminant(l);
    Json::Obj(j.iter().filter_map(|(k, v)| match like.get(k) {
        Some(l) => same(v, l).then(|| (k.clone(), sound(v, l))),
        None => Some((k.clone(), v.clone())),
    }).collect())
}

/// Filter lists that are fetched from their authors and kept up to date.
const LISTS: [(&str, &str, &str); 7] = [
    ("easylist", "EasyList", "https://easylist.to/easylist/easylist.txt"),
    ("easyprivacy", "EasyPrivacy", "https://easylist.to/easylist/easyprivacy.txt"),
    ("ublockfilters", "uBlock filters", "https://ublockorigin.github.io/uAssets/filters/filters.min.txt"),
    ("ublockprivacy", "uBlock filters – Privacy", "https://ublockorigin.github.io/uAssets/filters/privacy.min.txt"),
    ("ublockquick", "uBlock filters – Quick fixes", "https://ublockorigin.github.io/uAssets/filters/quick-fixes.min.txt"),
    ("ublockunbreak", "uBlock filters – Unbreak", "https://ublockorigin.github.io/uAssets/filters/unbreak.min.txt"),
    ("ublockbadware", "uBlock filters – Badware risks", "https://ublockorigin.github.io/uAssets/filters/badware.min.txt"),
];
/// How many of them there were before settings began to say which ones they have been offered.
const FIRST: usize = 6;
fn list(l: &(&str, &str, &str)) -> Json {
    obj! {"id": l.0, "name": l.1, "url": l.2, "enabled": true}
}

impl Settings {
    pub fn load(file: PathBuf) -> Settings {
        let mut v = defaults();
        if let Some(j) = std::fs::read_to_string(&file).ok().and_then(|t| json::parse(&t)) {
            let j = sound(&j, &v);
            merge(&mut v, &j);
            // Settings of a version that had fewer lists get the new ones, but none that the user has taken out.
            if let Some(a) = j.get("adblock").filter(|a| a.get("lists").is_some()) {
                let had = if a.get("withLists").is_none() { 0 } else { a.get("offered").and_then(Json::as_f64).map_or(FIRST, |n| n as usize) };
                let mut l = a.get("lists").unwrap().as_arr().to_vec();
                l.extend(LISTS.iter().skip(had).filter(|n| !l.iter().any(|l| l.s("url") == n.2)).map(list).collect::<Vec<_>>());
                merge(&mut v, &obj! {"adblock": obj! {"lists": l, "offered": LISTS.len() as f64}});
            }
        }
        let mut s = Settings { v, file, dirty: false };
        s.mend();
        s
    }
    /// Things the browser relies on: folders for tabs and for waste, and the default is one of the former.
    fn mend(&mut self) {
        let d = defaults();
        let mut l: Vec<Json> = self.list("categories").iter().filter(|c| !c.s("id").is_empty()).cloned().collect();
        for (waste, i) in [(false, 0), (true, 3)] {
            if !l.iter().any(|c| c.b("waste") == waste) {
                l.insert(if waste { l.len() } else { 0 }, d.get("categories").unwrap().as_arr()[i].clone());
            }
        }
        if !l.iter().any(|c| c.s("id") == self.v.s("defaultCategory")) {
            self.v.set("defaultCategory", l.iter().find(|c| !c.b("waste")).unwrap().s("id").into());
        }
        self.v.set("categories", l.into());
    }
    pub fn set(&mut self, patch: &Json) {
        merge(&mut self.v, patch);
        self.mend();
        self.dirty = true;
    }
    pub fn save(&mut self) {
        if std::mem::take(&mut self.dirty) {
            write(&self.file, &self.v.to_string());
        }
    }
    pub fn list(&self, k: &str) -> &[Json] {
        self.v.get(k).map_or(&[], Json::as_arr)
    }
    pub fn group(&self, g: &str, k: &str) -> bool {
        self.v.get(g).is_some_and(|g| g.b(k))
    }
    pub fn has_category(&self, id: &str) -> bool {
        self.list("categories").iter().any(|c| c.s("id") == id)
    }
    /// Where a new tab goes. If nobody says where, it is the folder of the active tab, as what people
    /// open belongs to what they are at.
    pub fn category_for<'a>(&'a self, asked: Option<&'a str>, active: Option<&'a str>) -> &'a str {
        asked.or(active).filter(|c| self.has_category(c)).unwrap_or(self.v.s("defaultCategory"))
    }
    pub fn is_waste(&self, id: &str) -> bool {
        self.list("categories").iter().any(|c| c.s("id") == id && c.b("waste"))
    }
    /// Search address with `%s` for the query.
    pub fn engine(&self) -> String {
        let id = self.v.s("searchEngine");
        let custom = self.v.s("customEngine");
        if id == "custom" && !custom.is_empty() {
            let custom = if custom.contains("://") { custom.into() } else { format!("https://{custom}") };
            return if custom.contains("%s") { custom } else { format!("{custom}?q=%s") };
        }
        ENGINES.iter().find(|e| e.0 == id && !e.2.is_empty()).unwrap_or(&ENGINES[0]).2.into()
    }
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0., |d| d.as_millis() as f64)
}

/// Visited pages, newest first.
#[derive(Default)]
pub struct History {
    items: Vec<(String, String, f64)>,
    file: PathBuf,
    dirty: bool,
    /// What has changed since somebody has asked last.
    news: Vec<Past>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Past {
    New(String),
    Gone(Vec<String>),
    All,
}
impl History {
    const MAX: usize = 3000;
    pub fn load(file: PathBuf) -> History {
        let j = std::fs::read_to_string(&file).ok().and_then(|t| json::parse(&t)).unwrap_or(Json::Null);
        let items = j.as_arr().iter().map(|e| (e.s("u").to_string(), e.s("t").to_string(), e.n("ts"))).filter(|e| !e.0.is_empty()).collect();
        History { items, file, ..Default::default() }
    }
    pub fn record(&mut self, url: &str) {
        if self.items.first().is_some_and(|e| e.0 == url) {
            return;
        }
        // Coming back to a page moves it to the front.
        let title = self.items.iter().position(|e| e.0 == url).map(|i| self.items.remove(i).1).unwrap_or_default();
        self.items.insert(0, (url.into(), title, now_ms()));
        self.items.truncate(Self::MAX);
        self.dirty = true;
        self.news.push(Past::New(url.into()));
    }
    /// Address, title and time.
    pub fn list(&self) -> &[(String, String, f64)] {
        &self.items
    }
    /// Takes those away for which `f` says so.
    pub fn forget(&mut self, f: impl Fn(&(String, String, f64)) -> bool) {
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(f);
        self.items = left;
        if !gone.is_empty() {
            self.dirty = true;
            self.news.push(Past::Gone(gone.into_iter().map(|e| e.0).collect()));
        }
    }
    pub fn news(&mut self) -> Vec<Past> {
        std::mem::take(&mut self.news)
    }
    pub fn title(&mut self, url: &str, title: &str) {
        if let Some(e) = self.items.iter_mut().find(|e| e.0 == url).filter(|e| e.1 != title) {
            e.1 = title.into();
            self.dirty = true;
        }
    }
    pub fn search(&self, q: &str, limit: usize) -> Vec<(&str, &str)> {
        let q = q.to_lowercase();
        let mut hits: Vec<(f64, &(String, String, f64))> = self
            .items
            .iter()
            .filter_map(|e| {
                let hay = format!("{} {}", e.1, e.0).to_lowercase();
                let score = match hay.find(&q) {
                    Some(i) => 100. - i as f64 * 0.1,
                    None => {
                        let mut want = q.chars().peekable();
                        hay.chars().for_each(|c| {
                            want.next_if_eq(&c);
                        });
                        if want.peek().is_some() {
                            return None;
                        }
                        // Scattered letters are a weak match.
                        20.
                    }
                };
                Some((score, e))
            })
            .collect();
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        hits.into_iter().take(limit).map(|(_, e)| (e.0.as_str(), e.1.as_str())).collect()
    }
    pub fn clear(&mut self) {
        self.items.clear();
        self.dirty = true;
        self.news.push(Past::All);
    }
    pub fn save(&mut self) {
        if std::mem::take(&mut self.dirty) {
            let v: Vec<Json> = self.items.iter().map(|e| obj! {"u": e.0.as_str(), "t": e.1.as_str(), "ts": e.2}).collect();
            write(&self.file, &Json::Arr(v).to_string());
        }
    }
}

/// Endings of files that are no top-level domains: whoever types `node.js` searches for it.
const FILES: &[&str] = &["js", "jsx", "ts", "tsx", "mjs", "css", "html", "htm", "php", "json", "xml", "yml", "yaml", "toml", "ini", "cfg", "conf", "txt", "log", "csv", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "png", "jpg", "jpeg", "gif", "svg", "webp", "mp3", "mp4", "mkv", "wav", "exe", "dll", "msi", "apk", "deb", "rpm", "jar", "java", "cpp", "hpp", "sql", "bat", "tar", "gz", "rar", "iso", "bak", "vue"];

/// What the text in the address bar means: an address, or words to search for.
pub fn address(text: &str, s: &Settings) -> String {
    let t = text.trim();
    if t.is_empty() {
        return s.v.s("homePage").into();
    }
    let lower = t.to_ascii_lowercase();
    if ["http://", "https://", "file://", "graviton://", "chrome-extension://", "about:", "data:"].iter().any(|p| lower.starts_with(p)) {
        return t.into();
    }
    if (t.starts_with('/') || crate::net::url::windows_path(t).is_some_and(|_| cfg!(windows))) && Path::new(t).exists() {
        return crate::net::url::of_file(t);
    }
    let host_part = &t[..t.find(['/', '?', '#']).unwrap_or(t.len())];
    let (name, port) = host_part.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or((host_part, ""), |(n, p)| (n, p));
    let ip = name.split('.').count() == 4 && name.split('.').all(|p| p.parse::<u8>().is_ok());
    let ip6 = name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).is_some_and(|n| n.parse::<std::net::Ipv6Addr>().is_ok());
    if name.eq_ignore_ascii_case("localhost") || ip || ip6 {
        return format!("http://{t}");
    }
    let labels: Vec<&str> = name.split('.').collect();
    let tld = labels.last().unwrap_or(&"").to_ascii_lowercase();
    let host = !t.contains(char::is_whitespace) && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'));
    // Computers at home have names without a dot. Those are clear with a port, or with nothing but `/` behind them.
    let home = labels.len() == 1 && name.chars().any(char::is_alphabetic) && (!port.is_empty() || t.strip_suffix('/') == Some(host_part));
    let web = labels.len() > 1 && tld.chars().count() > 1 && (!port.is_empty() || !tld.chars().all(|c| c.is_ascii_digit())) && !FILES.contains(&&*tld);
    if host && (home || web) {
        // No other port than its own speaks TLS as a rule, and nobody can get certificates for these names.
        let plain = home || !port.is_empty() && port != "443" || ["localhost", "local", "lan", "internal", "test"].contains(&&*tld);
        return format!("{}://{t}", if plain { "http" } else { "https" });
    }
    s.engine().replace("%s", &encode(t))
}

pub fn encode(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
        o
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fresh() -> Settings {
        Settings::load("/nonexistent/settings.json".into())
    }
    #[test]
    fn addresses() {
        let s = fresh();
        for (t, u) in [
            ("g2g.com", "https://g2g.com"),
            ("  www.g2g.com/a?b#c ", "https://www.g2g.com/a?b#c"),
            ("localhost:3000/x", "http://localhost:3000/x"),
            ("192.168.1.1", "http://192.168.1.1"),
            ("https://a.b", "https://a.b"),
            ("räksmörgås.se", "https://räksmörgås.se"),
            ("rust lang", "https://duckduckgo.com/?q=rust%20lang"),
            ("what is g2g.com", "https://duckduckgo.com/?q=what%20is%20g2g.com"),
            ("3.14", "https://duckduckgo.com/?q=3.14"),
            ("c++", "https://duckduckgo.com/?q=c%2B%2B"),
            ("node.js", "https://duckduckgo.com/?q=node.js"),
            ("Index.HTML", "https://duckduckgo.com/?q=Index.HTML"),
            ("example.com/index.html", "https://example.com/index.html"),
            ("[::1]:8080/a", "http://[::1]:8080/a"),
            ("[solved]", "https://duckduckgo.com/?q=%5Bsolved%5D"),
            ("nas:5000", "http://nas:5000"),
            ("router/", "http://router/"),
            ("and/or", "https://duckduckgo.com/?q=and%2For"),
            ("10:30", "https://duckduckgo.com/?q=10%3A30"),
            ("example.com:8080", "http://example.com:8080"),
            ("example.com:443", "https://example.com:443"),
            ("app.localhost:3000", "http://app.localhost:3000"),
            ("printer.local", "http://printer.local"),
            if cfg!(windows) { ("C:\\Windows\\win.ini", "file:///C:/Windows/win.ini") } else { ("/etc/passwd", "file:///etc/passwd") },
            ("", "graviton://newtab/"),
            ("chrome-extension://abc/a.html", "chrome-extension://abc/a.html"),
        ] {
            assert_eq!(address(t, &s), u, "{t:?}");
        }
    }
    #[test]
    fn files() {
        let u = crate::net::url::of_file("/tmp/50% off? #1 ü.html");
        assert_eq!(crate::net::url::percent_decode(&crate::net::url::Url::parse(&u).unwrap().path), "/tmp/50% off? #1 ü.html".as_bytes());
    }
    #[test]
    fn new_lists_are_offered_once() {
        let f = std::env::temp_dir().join(format!("graviton-offered-{}.json", std::process::id()));
        let of = |t: &str| {
            std::fs::write(&f, t).unwrap();
            let s = Settings::load(f.clone());
            (s.v.get("adblock").unwrap().get("lists").unwrap().as_arr().iter().map(|l| l.s("id").to_string()).collect::<Vec<_>>().join(" "), s.v.get("adblock").unwrap().n("offered"))
        };
        let all = LISTS.len() as f64;
        // Somebody who has taken EasyPrivacy out gets what is new, and does not get that back.
        let easy = r#"{"id": "easylist", "name": "EasyList", "url": "https://easylist.to/easylist/easylist.txt", "enabled": false}"#;
        assert_eq!(of(&format!(r#"{{"adblock": {{"withLists": true, "lists": [{easy}]}}}}"#)), ("easylist ublockbadware".into(), all));
        assert_eq!(of(&format!(r#"{{"adblock": {{"withLists": true, "offered": {all}, "lists": [{easy}]}}}}"#)), ("easylist".into(), all));
        assert_eq!(of(&format!(r#"{{"adblock": {{"lists": [{easy}]}}}}"#)).0.split(' ').count(), LISTS.len());
        assert_eq!(of("{}").0.split(' ').count(), LISTS.len() + 1);
        std::fs::remove_file(&f).unwrap();
    }
    #[test]
    fn groups_merge() {
        let mut s = fresh();
        s.set(&obj! {"adblock": obj! {"enabled": false}, "theme": "galaxy"});
        assert!(!s.group("adblock", "enabled") && s.group("adblock", "cosmetic"));
        assert_eq!(s.v.s("theme"), "galaxy");
    }
    #[test]
    fn damage() {
        let f = std::env::temp_dir().join(format!("graviton-settings-{}", std::process::id()));
        std::fs::write(&f, r#"{"theme":"galaxy","clearOnExit":null,"sidebarWidth":"wide","adblock":{"enabled":0,"cosmetic":false},"categories":[1,{"name":"x"}],"own":1}"#).unwrap();
        let s = Settings::load(f.clone());
        std::fs::remove_file(f).unwrap();
        assert_eq!((s.v.s("theme"), s.v.n("sidebarWidth"), s.v.n("own")), ("galaxy", 268., 1.));
        assert!(s.v.get("clearOnExit").unwrap().get("cache").is_some() && s.group("adblock", "enabled") && !s.group("adblock", "cosmetic"));
        assert!(s.has_category("main") && s.has_category("waste") && s.list("categories").len() == 2);
    }
    #[test]
    fn folders() {
        let mut s = fresh();
        let without = |s: &Settings, id: &str| obj! {"categories": s.list("categories").iter().filter(|c| c.s("id") != id).cloned().collect::<Vec<_>>()};
        s.set(&without(&s, "main"));
        assert_eq!((s.list("categories").len(), s.v.s("defaultCategory")), (3, "work"));
        s.set(&without(&s, "work"));
        s.set(&without(&s, "research"));
        assert!(s.has_category("main") && s.has_category("waste") && s.v.s("defaultCategory") == "main");
    }
    #[test]
    fn folder_of_a_new_tab() {
        let mut s = fresh();
        assert_eq!([s.category_for(None, Some("work")), s.category_for(None, Some("waste")), s.category_for(None, None)], ["work", "waste", "main"]);
        // Who says where a tab goes gets that, whatever is active.
        assert_eq!([s.category_for(Some("research"), Some("work")), s.category_for(Some("gone"), Some("work")), s.category_for(None, Some("gone"))], ["research", "main", "main"]);
        s.set(&obj! {"defaultCategory": "research"});
        assert_eq!([s.category_for(None, Some("work")), s.category_for(None, None)], ["work", "research"]);
    }
    #[test]
    fn history_search() {
        let mut h = History::load("/nonexistent/history.json".into());
        for u in ["https://a.org/", "https://rust-lang.org/", "https://a.org/"] {
            h.record(u);
        }
        h.title("https://rust-lang.org/", "Rust");
        assert_eq!(h.items.len(), 2);
        assert_eq!(h.search("rust", 9), [("https://rust-lang.org/", "Rust")]);
        assert_eq!(h.search("", 9)[0].0, "https://a.org/");
    }
}
