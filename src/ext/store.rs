//! Which extensions are there, and what each of them may do. The process of the browser has this, and
//! those of the tabs only hear what concerns a page that they show.
use super::folder::{self, Files};
use super::locale::Texts;
use super::manifest::{At, Manifest, Script};
use super::pattern::{self, Pattern};
use crate::json::{self, Json};
use crate::net::url::Url;
use crate::net::Response;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// The scheme of the addresses that the files of extensions have.
pub const SCHEME: &str = "chrome-extension";

/// An extension that is on.
pub struct Live {
    pub id: String,
    pub m: Manifest,
    pub texts: Texts,
    /// Where its files are, or what they are.
    from: PathBuf,
    /// What the user has allowed. It is never more than the manifest asks for.
    pub hosts: Vec<Pattern>,
    pub rights: Vec<String>,
    /// Scripts that it has added itself.
    pub extra: Vec<Script>,
    /// What `chrome` has to know everywhere, as JSON.
    pub about: Arc<str>,
    /// What its files add up to.
    pub stamp: String,
    read: Mutex<HashMap<String, Option<Arc<str>>>>,
}

/// What a document gets from one extension.
#[derive(Clone, Debug, PartialEq)]
pub struct Put {
    pub id: String,
    pub about: Arc<str>,
    pub parts: Vec<Piece>,
    /// The page itself may send messages to the extension.
    pub outer: bool,
    /// A page of the extension that is in a sandbox: it is not one of its own any more.
    pub boxed: bool,
}
/// A content script.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub at: At,
    pub main: bool,
    /// For a script of the user: the name of its world, and whether it can send messages.
    pub user: Option<(String, bool)>,
    /// Addresses and texts.
    pub js: Vec<(String, Arc<str>)>,
    pub css: Vec<Arc<str>>,
}

static LIVE: RwLock<Vec<Arc<Live>>> = RwLock::new(vec![]);

pub fn live() -> Vec<Arc<Live>> {
    LIVE.read().unwrap().clone()
}
pub fn set_live(l: Vec<Arc<Live>>) {
    *LIVE.write().unwrap() = l;
}
pub fn by_id(id: &str) -> Option<Arc<Live>> {
    LIVE.read().unwrap().iter().find(|l| l.id == id).cloned()
}
/// Whether a site is an extension that may put something into the clipboard at any time.
pub fn copies(site: &str) -> bool {
    Url::parse(site).filter(Url::is_ext).and_then(|u| by_id(&u.host)).is_some_and(|l| l.may("clipboardWrite"))
}

impl Live {
    pub fn new(id: &str, m: Manifest, texts: Texts, from: PathBuf, hosts: Vec<Pattern>, rights: Vec<String>, extra: Vec<Script>) -> Live {
        let l = |l: &[String]| Json::from(l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>());
        let about = Json::Obj(vec![
            ("id".into(), id.into()),
            ("manifest".into(), m.json.clone()),
            ("texts".into(), Json::Obj(texts.0.iter().map(|(k, v)| (k.clone(), v.as_str().into())).collect())),
            ("language".into(), super::locale::LANGUAGE.into()),
            ("rights".into(), l(&rights)),
            ("hosts".into(), l(&hosts.iter().map(|h| h.text.clone()).collect::<Vec<_>>())),
        ]);
        Live { id: id.into(), m, texts, from, hosts, rights, extra, about: about.to_string().into(), stamp: String::new(), read: Default::default() }
    }
    /// What is in one of its files.
    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        let p = super::manifest::path(path)?;
        std::fs::read(self.from.join(p)).ok()
    }
    /// Tells its files apart from those of another version.
    pub fn stamp(&self) -> &str {
        &self.stamp
    }
    /// A script or a style sheet.
    pub fn source(&self, path: &str) -> Option<Arc<str>> {
        if let Some(t) = self.read.lock().unwrap().get(path) {
            return t.clone();
        }
        let t = self.file(path).map(|b| {
            let t = String::from_utf8_lossy(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).into_owned();
            if path.ends_with(".css") { self.texts.put(&t, &self.id).into() } else { Arc::from(t) }
        });
        self.read.lock().unwrap().insert(path.into(), t.clone());
        t
    }
    pub fn url(&self, path: &str) -> String {
        format!("{SCHEME}://{}/{path}", self.id)
    }
    /// Whether the user has allowed it to see and change a website.
    pub fn reaches(&self, u: &Url) -> bool {
        self.hosts.iter().any(|h| h.reaches(u))
    }
    /// Whether it gets what follows its word in the address bar.
    pub fn answers(&self) -> bool {
        !self.m.keyword.is_empty() && self.may(&super::manifest::by_word(&self.m.keyword))
    }
    pub fn may(&self, right: &str) -> bool {
        self.rights.iter().any(|r| r == right)
    }
    /// Whether a page, or whoever asks, may use one of its files.
    pub fn lends(&self, path: &str, who: &Url) -> bool {
        let fits = |f: &String| pattern::glob(f, path, false);
        self.m.web.iter().any(|w| w.files.iter().any(fits) && (pattern::any(&w.matches, who) || who.scheme == SCHEME && w.ids.iter().any(|i| i == "*" || *i == who.host)))
    }
    /// Whether it lends anything to pages of this site.
    pub fn lends_to(&self, site: &str) -> bool {
        self.m.web.iter().any(|w| !w.files.is_empty() && w.matches.iter().any(|m| m.touches(site)))
    }
    /// The scripts that can be in a page. Those that it has added itself need the right to see it.
    fn scripts(&self, u: &Url) -> impl Iterator<Item = &Script> {
        self.m.scripts.iter().chain(if self.reaches(u) { &self.extra[..] } else { &[] })
    }
    /// Whether one of its scripts belongs into this page.
    pub fn writes(&self, u: &Url) -> bool {
        self.scripts(u).any(|s| s.user.is_none() && s.fits(u, false, false))
    }
    /// What a script is made of. Files that are not there are told about when it is loaded.
    pub fn piece(&self, s: &Script) -> Piece {
        let all = |l: &[String]| l.iter().filter_map(|f| Some((self.url(f), self.source(f)?))).collect::<Vec<_>>();
        let js = s.user.as_ref().map_or_else(|| all(&s.js), |u| self.sources(&s.id, u));
        Piece { at: s.at, main: s.main, user: s.user.as_ref().map(|u| (u.world.clone(), u.messages)), js, css: all(&s.css).into_iter().map(|c| c.1).collect() }
    }
    #[cfg(test)]
    pub fn at(&self, u: &Url) -> Option<Put> {
        self.put(u, false, false)
    }
    /// Whether this page of it is in a sandbox.
    fn boxes(&self, u: &Url) -> bool {
        !self.m.boxed.is_empty() && super::manifest::path(&String::from_utf8_lossy(&crate::net::url::percent_decode(&u.path))).is_some_and(|p| self.m.boxed.contains(&p))
    }
    fn put(&self, u: &Url, framed: bool, blank: bool) -> Option<Put> {
        let parts: Vec<Piece> = self.scripts(u).filter(|s| s.fits(u, framed, blank)).map(|s| self.piece(s)).collect();
        // Where the page itself may talk to the extension.
        let outer = !blank && super::pattern::any(&self.m.outer, u);
        (outer || !parts.is_empty()).then(|| Put { id: self.id.clone(), about: self.about.clone(), parts, outer, boxed: false })
    }
}

/// A file of an extension for somebody: the extension itself, whoever the manifest lends it to, or the user
/// who opens a page of it, for which there is no `from`.
pub fn serve(u: &Url, from: Option<&Url>, page: bool) -> Result<Response, String> {
    let l = by_id(&u.host).ok_or("There is no such extension, or it is off")?;
    let own = from.map_or(page, |f| f.scheme == SCHEME && f.host == u.host);
    if u.path == "/_favicon/" && own && l.may("favicon") {
        let (body, kind) = super::desk::icon(u);
        return Ok(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), kind)], body: Arc::new(body), redirected: false, times: Default::default() });
    }
    let path = String::from_utf8_lossy(&crate::net::url::percent_decode(&u.path)).into_owned();
    let path = super::manifest::path(&path).filter(|p| !p.is_empty()).ok_or("There is no such file in the extension")?;
    if !own && !from.is_some_and(|f| l.lends(&path, f)) {
        return Err(format!("\"{path}\" has to be in \"web_accessible_resources\" of the extension's manifest.json for this page to use it"));
    }
    // Style sheets may have texts of the extension's languages in them.
    let mut body = if path.ends_with(".css") { l.source(&path).map(|t| t.as_bytes().to_vec()) } else { l.file(&path) };
    if let (None, true, Some(w)) = (&body, own, &l.m.worker) {
        let start = format!("new Worker({}, {{ type: {} }});", Json::from(format!("/{}", w.0)), if w.1 { "\"module\"" } else { "\"classic\"" });
        body = [(super::hub::BACK, r#"<!DOCTYPE html><script src="/_graviton_background.js"></script>"#.to_string()), ("_graviton_background.js", start)].into_iter().find(|b| b.0 == path).map(|b| b.1.into_bytes());
    }
    let body = body.ok_or(format!("There is no \"{path}\" in the extension"))?;
    let mut kind = crate::given::mime(&path).to_string();
    if kind.starts_with("text/") || kind.ends_with("json") {
        kind += "; charset=utf-8";
    }
    let mut headers = vec![("content-type".into(), if kind.is_empty() { "application/octet-stream".into() } else { kind })];
    if l.boxes(u) {
        headers.push(("content-security-policy".into(), "sandbox allow-scripts allow-forms allow-popups allow-modals".into()));
    }
    if !own {
        headers.push(("access-control-allow-origin".into(), "*".into()));
    }
    Ok(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers, body: Arc::new(body), redirected: false, times: Default::default() })
}

/// What a document gets from all extensions. `blank`: it has no address of its own, and `u` is that of the
/// page that has made it.
pub fn puts(u: &Url, framed: bool, blank: bool) -> Vec<Put> {
    // Its own pages only have to know who they are.
    if u.scheme == SCHEME {
        // Those in a sandbox do not even learn that.
        return by_id(&u.host).map(|l| {
            let boxed = l.boxes(u);
            Put { id: l.id.clone(), about: if boxed { "{}".into() } else { l.about.clone() }, parts: vec![], outer: false, boxed }
        }).into_iter().collect();
    }
    // Nobody but the browser itself writes the others, and what is on the disk is not for extensions either: `<all_urls>`
    // would include it, and Chrome has a switch for that, which is off.
    if !u.is_http() {
        return vec![];
    }
    live().iter().filter_map(|l| l.put(u, framed, blank)).collect()
}

// ---------------------------------------------------------------- what is kept

/// An extension that the user has added, as it is in the list on the disk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: String,
    /// The folder that it comes from.
    pub from: String,
    pub on: bool,
    /// What the user has agreed to, in the words of the manifest. `None`: not asked yet.
    pub agreed: Option<Agreed>,
    /// What it has said last that it listens for in the background, so that it can be woken for it.
    pub hears: Vec<String>,
    /// The version that ran last.
    pub ran: String,
    /// What its files add up to (`folder::sum`).
    pub sum: String,
    /// Only for as long as the browser runs, as somebody wanted it on the command line.
    pub guest: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Agreed {
    pub rights: Vec<String>,
    pub hosts: Vec<String>,
    /// Beyond those that the manifest insists on.
    pub more_rights: Vec<String>,
    pub more_hosts: Vec<String>,
}
impl Agreed {
    /// Everything that an extension insists on.
    pub fn to(m: &Manifest) -> Agreed {
        let mut hosts: Vec<String> = m.hosts.iter().chain(m.scripts.iter().flat_map(|s| &s.matches)).map(|h| h.text.clone()).collect();
        hosts.sort();
        hosts.dedup();
        Agreed { rights: m.rights.clone(), hosts, ..Default::default() }
    }
    /// Whether nothing has been added since then that the user would have to know about.
    pub fn covers(&self, m: &Manifest) -> bool {
        let had: Vec<Pattern> = self.hosts.iter().filter_map(|h| Pattern::parse(h).ok()).collect();
        let now = Agreed::to(m);
        now.rights.iter().all(|r| self.rights.contains(r) || super::manifest::words(r).is_none())
            && now.hosts.iter().all(|h| Pattern::parse(h).is_ok_and(|h| had.iter().any(|a| a.covers(&h))))
    }
}

fn list(l: &[String]) -> Json {
    Json::from(l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>())
}
fn texts(j: &Json, k: &str) -> Vec<String> {
    j.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect()
}
impl Entry {
    fn write(&self) -> Json {
        let mut o = vec![("id".to_string(), Json::from(self.id.as_str())), ("from".into(), self.from.as_str().into()), ("on".into(), self.on.into()), ("ran".into(), self.ran.as_str().into()), ("hears".into(), list(&self.hears)), ("sum".into(), self.sum.as_str().into())];
        if let Some(a) = &self.agreed {
            o.push(("agreed".into(), Json::Obj(vec![("rights".into(), list(&a.rights)), ("hosts".into(), list(&a.hosts)), ("more_rights".into(), list(&a.more_rights)), ("more_hosts".into(), list(&a.more_hosts))])));
        }
        Json::Obj(o)
    }
    fn read(j: &Json) -> Option<Entry> {
        let agreed = j.get("agreed").map(|a| Agreed { rights: texts(a, "rights"), hosts: texts(a, "hosts"), more_rights: texts(a, "more_rights"), more_hosts: texts(a, "more_hosts") });
        let e = Entry { id: j.s("id").into(), from: j.s("from").into(), on: j.b("on") && agreed.is_some(), agreed, hears: texts(j, "hears"), ran: j.s("ran").into(), sum: j.s("sum").into(), guest: false };
        folder::is_id(&e.id).then_some(e)
    }
}

/// The folder of the profile where all of this is.
pub struct Shelf(pub PathBuf);
impl Shelf {
    pub fn dir(&self, id: &str) -> PathBuf {
        self.0.join(id)
    }
    pub fn load(&self) -> Vec<Entry> {
        let t = std::fs::read_to_string(self.0.join("list.json")).unwrap_or_default();
        json::parse(&t).map_or(vec![], |j| j.as_arr().iter().filter_map(Entry::read).collect())
    }
    pub fn save(&self, l: &[Entry]) {
        let l: Vec<Json> = l.iter().filter(|e| !e.guest).map(Entry::write).collect();
        // Most people have none.
        if l.is_empty() && !self.0.is_dir() {
            return;
        }
        crate::shell::settings::write(&self.0.join("list.json"), &Json::from(l).to_string());
    }
    /// Reads the manifest of the copy that is here.
    pub fn manifest(&self, id: &str) -> Result<(Manifest, Texts), String> {
        let dir = self.dir(id).join("files");
        let file = |f: &str| std::fs::read(dir.join(super::manifest::path(f)?)).ok();
        let t = file("manifest.json").ok_or("Its files are gone. Load it again")?;
        let m = folder::manifest(&String::from_utf8_lossy(&t), id, file)?;
        let texts = if m.locale.is_empty() { Texts::default() } else { folder::texts(&m.locale, file)? };
        Ok((m, texts))
    }
    pub fn keep(&self, id: &str, l: &Files) -> Result<(), String> {
        folder::keep(&self.dir(id), l)
    }
    /// Removes everything that is here of an extension, also what it has stored.
    pub fn remove(&self, id: &str) {
        if folder::is_id(id) {
            let _ = folder::gone(&self.dir(id));
        }
    }
    /// Makes one that runs. It may do what the user has agreed to, as far as the manifest still asks for it.
    pub fn start(&self, e: &Entry, extra: Vec<Script>) -> Result<Live, String> {
        let (m, texts) = self.manifest(&e.id)?;
        let a = e.agreed.clone().unwrap_or_default();
        if !a.covers(&m) {
            return Err("It wants more than you have agreed to".into());
        }
        let (rights, hosts) = granted(&m, &a);
        Ok(Live { stamp: e.sum.clone(), ..Live::new(&e.id, m, texts, self.dir(&e.id).join("files"), hosts, rights, extra) })
    }
    pub fn place(&self, id: &str, name: &str) -> PathBuf {
        self.dir(id).join(name)
    }
}
/// What an extension may do, and which websites it reaches with `fetch` and `chrome.scripting`.
fn granted(m: &Manifest, a: &Agreed) -> (Vec<String>, Vec<Pattern>) {
    let mut rights: Vec<String> = m.rights.iter().filter(|r| a.rights.contains(r) || super::manifest::words(r).is_none()).cloned().collect();
    rights.extend(m.more_rights.iter().filter(|r| a.more_rights.contains(r)).cloned());
    let had: Vec<Pattern> = a.hosts.iter().filter_map(|h| Pattern::parse(h).ok()).collect();
    let mut hosts: Vec<Pattern> = m.hosts.iter().filter(|h| had.iter().any(|a| a.covers(h))).cloned().collect();
    hosts.extend(a.more_hosts.iter().filter_map(|h| Pattern::parse(h).ok()).filter(|h| m.more_hosts.iter().any(|m| m.covers(h))));
    (rights, hosts)
}

/// Whether a folder is one that a list can name.
pub fn is_folder(p: &str) -> bool {
    Path::new(p).is_absolute() && !p.contains('\0')
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::folder::tests::place;
    use super::*;

    /// Which extensions are on is the same for the whole process, so only one test at a time changes that.
    pub fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }
    fn files(m: &str) -> Files {
        vec![("a.css".into(), b"a{b:url(chrome-extension://__MSG_@@extension_id__/x.png)}".to_vec()), ("a.js".into(), b"\xef\xbb\xbf1+1".to_vec()), ("manifest.json".into(), format!(r#"{{"manifest_version": 3, "name": "x", "version": "1", {m}}}"#).into_bytes())]
    }
    const M: &str = r#""permissions": ["storage", "tabs"], "optional_permissions": ["notifications"], "host_permissions": ["https://a.example/*"], "optional_host_permissions": ["https://*.b.example/*"],
        "content_scripts": [{"matches": ["https://c.example/*"], "js": ["a.js"], "css": ["a.css"]}, {"matches": ["<all_urls>"], "js": ["a.js"], "all_frames": true, "world": "MAIN", "run_at": "document_start"}],
        "web_accessible_resources": [{"resources": ["img/*.png"], "matches": ["https://c.example/*"]}]"#;

    #[test]
    fn what_a_page_gets() {
        let (dir, id) = (place("store"), "a".repeat(32));
        let s = Shelf(dir.clone());
        s.keep(&id, &files(M)).unwrap();
        let (m, _) = s.manifest(&id).unwrap();
        let e = Entry { id: id.clone(), from: "/x".into(), on: true, agreed: Some(Agreed::to(&m)), hears: vec!["tabs.onUpdated".into()], ran: "1".into(), sum: "2".into(), guest: false };
        s.save(&[e.clone(), Entry { guest: true, ..e.clone() }]);
        assert_eq!(s.load(), [e.clone()]);
        let l = s.start(&e, vec![]).unwrap();
        let p = l.put(&u("https://c.example/x"), false, false).unwrap();
        assert_eq!(p.parts.len(), 2);
        assert_eq!((p.parts[0].at, p.parts[0].main, &*p.parts[0].js[0].1), (At::Idle, false, "1+1"));
        assert_eq!(p.parts[0].js[0].0, format!("chrome-extension://{id}/a.js"));
        assert_eq!(&*p.parts[0].css[0], format!("a{{b:url(chrome-extension://{id}/x.png)}}"));
        // Only one of them wants to be in frames, and none in those without an address.
        assert!(l.put(&u("https://c.example/x"), true, false).unwrap().parts[0].main);
        assert!(l.put(&u("https://c.example/x"), true, true).is_none());
        // Scripts may run where the extension cannot reach otherwise.
        assert!(l.reaches(&u("https://a.example/")) && !l.reaches(&u("https://c.example/")) && !l.reaches(&u("https://x.b.example/")));
        assert!(l.may("tabs") && !l.may("notifications"));
        assert!(l.lends("img/a/b.png", &u("https://c.example/")) && !l.lends("img/a.js", &u("https://c.example/")) && !l.lends("img/a.png", &u("https://d.example/")));
        assert!(l.file("a.js").is_some() && l.file("../list.json").is_none() && l.file("").is_none());
        s.remove(&id);
        assert!(!s.dir(&id).exists() && s.manifest(&id).is_err());
        let _ = folder::gone(&dir);
    }

    #[test]
    fn only_what_was_agreed_to() {
        let read = |t: &str| folder::check(&files(t), "x").unwrap();
        let m = read(M);
        let a = Agreed::to(&m);
        assert!(a.covers(&m));
        // More than before has to be asked for, less has not.
        assert!(a.covers(&read(r#""permissions": ["tabs", "alarms"], "host_permissions": ["https://a.example/*"]"#)) && !Agreed::default().covers(&m));
        assert!(!Agreed { hosts: vec!["https://a.example/*".into()], ..a.clone() }.covers(&m));
        assert!(!a.covers(&read(r#""permissions": ["notifications"]"#)));
        // What nobody has agreed to is not there, also if a list says that it is.
        let (r, h) = granted(&m, &Agreed { rights: vec!["cookies".into()], hosts: vec!["https://z.example/*".into()], more_rights: vec!["notifications".into(), "scripting".into()], more_hosts: vec!["https://x.b.example/*".into(), "https://z.example/*".into()] });
        assert_eq!(r, ["storage", "notifications"]);
        assert_eq!(h.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(), ["https://x.b.example/*"]);
    }

    #[test]
    fn who_gets_a_file() {
        let _alone = alone();
        let (dir, id) = (place("serve"), "b".repeat(32));
        let s = Shelf(dir);
        let m = r#""background": {"service_worker": "bg.js", "type": "module"}, "web_accessible_resources": [{"resources": ["img/*", "a.css"], "matches": ["https://c.example/*"]}]"#;
        let mut l = files(m);
        l.extend(["bg.js", "img/x.png", "page.html"].map(|f| (f.to_string(), b"x".to_vec())));
        s.keep(&id, &l).unwrap();
        let e = Entry { id: id.clone(), on: true, agreed: Some(Default::default()), ..Default::default() };
        set_live(vec![Arc::new(s.start(&e, vec![]).unwrap())]);
        let get = |path: &str, from: Option<&str>, page: bool| serve(&u(&format!("{SCHEME}://{id}/{path}")), from.map(u).as_ref(), page);
        let own = format!("{SCHEME}://{id}/page.html");
        // The extension itself gets everything, also the page that the browser writes for it.
        let r = get("page.html", Some(&own), false).unwrap();
        assert_eq!((r.headers, &**r.body), (vec![("content-type".into(), "text/html; charset=utf-8".into())], &b"x"[..]));
        assert!(get("_graviton_background.js", Some(&own), false).unwrap().text().contains(r#"new Worker("/bg.js", { type: "module" })"#));
        assert!(get(super::super::hub::BACK, None, true).is_ok());
        // The user can open a page of it, but only as a page.
        assert!(get("page.html", None, true).is_ok() && get("page.html", None, false).is_err());
        // Pages from the disk get nothing, whatever a manifest says.
        assert!(puts(&u("file:///home/a.html"), false, false).is_empty());
        // Others get what the manifest lends them.
        for (path, from, ok) in [("img/x.png", "https://c.example/y", true), ("img/x.png", "https://d.example/", false), ("page.html", "https://c.example/", false), ("bg.js", "https://c.example/", false), ("img/../bg.js", "https://c.example/", false), ("img/%2e%2e/bg.js", "https://c.example/", false), ("img%2f..%2fbg.js", "https://c.example/", false), ("..%5c..%5clist.json", &own, false), ("img/x.png", "about:blank", false), (super::super::hub::BACK, "https://c.example/", false)] {
            let r = get(path, Some(from), false);
            assert_eq!(r.is_ok(), ok, "{path} {from}");
            assert!(!ok || r.unwrap().header("access-control-allow-origin") == Some("*"));
        }
        // There the names of texts have been replaced.
        assert!(get("a.css", Some("https://c.example/"), false).unwrap().text().contains(&id));
        let none = "c".repeat(32);
        assert!(serve(&u(&format!("{SCHEME}://{none}/page.html")), None, true).is_err());
        set_live(vec![]);
    }
}
