//! What extensions may do with what the browser knows: cookies, the pages that have been visited, closed tabs, keys, and
//! pages of their own that nobody sees or that stand at the side.
use super::desk::Notice;
use super::hub::{first, now, Env, Got, Hub, Later, Now, Res, Tab, TabDo, Who, DONE};
use super::store::SCHEME;
use crate::json::Json;
use crate::net::cookies::{Cookie, Reach};
use crate::net::url::{site_of, Url};
use crate::obj;
use crate::page::ext::Kind;
use crate::page::input::Key;
use crate::shell::settings::{encode, Past};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// What Graviton does itself with these keys comes first. See `Browser::shortcut`, and what is typed for the clipboard.
const TAKEN: [&str; 37] = [
    "Ctrl+T", "Ctrl+W", "Ctrl+Shift+T", "Ctrl+L", "Ctrl+K", "Ctrl+J", "Ctrl+F", "Ctrl+Comma", "Alt+Down", "Alt+Up", "Alt+Left", "Alt+Right", "Ctrl+R", "F5", "Ctrl+Shift+R", "Ctrl+F5", "Ctrl+0",
    "Ctrl+Shift+0", "Ctrl+Q", "F11", "F1", "Ctrl+Shift+D", "Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5", "Ctrl+6", "Ctrl+7", "Ctrl+8", "Ctrl+9", "Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A", "Ctrl+Z", "Ctrl+Shift+Z",
];
/// The command that presses the button.
const PRESS: &str = "_execute_action";
/// Nobody owns this name: a login that ends there is over, and the extension gets the address.
pub const ENDS_AT: &str = ".chromiumapp.org";
/// How often it is looked whether somebody is back.
const BACK_AGAIN: Duration = Duration::from_secs(2);

/// Something that keys do in an extension.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub about: String,
    /// In the order `Ctrl+Alt+Shift+K`, or nothing.
    pub keys: String,
}
/// Reads keys as a manifest has them. `None` for those that cannot be used.
pub fn keys(t: &str) -> Option<String> {
    let (mut ctrl, mut alt, mut shift, mut key) = (false, false, false, None);
    for p in t.split('+').map(str::trim) {
        match p {
            "Ctrl" | "Command" | "MacCtrl" => ctrl = true,
            "Alt" | "Option" => alt = true,
            "Shift" => shift = true,
            _ if key.is_some() => return None,
            _ => key = Some(p),
        }
    }
    let k = key?;
    let f = k.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n));
    let one = k.len() == 1 && k.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let named = matches!(k, "Comma" | "Period" | "Home" | "End" | "PageUp" | "PageDown" | "Space" | "Insert" | "Delete" | "Up" | "Down" | "Left" | "Right");
    // Both together write letters on many keyboards.
    if !(f || one || named) || ctrl && alt || !(ctrl || alt || f) {
        return None;
    }
    Some(shown(ctrl, alt, shift, k))
}
fn shown(ctrl: bool, alt: bool, shift: bool, k: &str) -> String {
    [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (true, k)].iter().filter(|p| p.0).map(|p| p.1).collect()
}
/// The same for a key that somebody presses.
fn pressed(k: &Key) -> String {
    let m = k.mods;
    let name = match k.code.as_str() {
        // With the shift key these are other characters.
        c if c.strip_prefix("Digit").is_some_and(|d| d.len() == 1) => c[5..].to_string(),
        "Comma" | "Period" | "Space" => k.code.clone(),
        _ => match k.key.as_str() {
            "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" => k.key[5..].into(),
            t if t.chars().count() == 1 => t.to_uppercase(),
            t => t.into(),
        },
    };
    shown(m.ctrl || cfg!(target_os = "macos") && m.meta, m.alt, m.shift, &name)
}

/// A tab that has been closed.
pub struct Closed {
    pub no: u32,
    pub url: String,
    pub title: String,
    pub icon: String,
    pub category: String,
    pub at: f64,
}
/// A page of an extension that nobody sees.
pub(super) struct Aside {
    pub inst: u32,
    url: String,
    /// Whoever has asked for it hears when it is there.
    waits: Option<(Who, f64)>,
}
/// The page at the side.
#[derive(Clone, Default)]
pub(super) struct Panel {
    path: Option<String>,
    off: bool,
    /// For single tabs.
    tabs: HashMap<u32, (Option<String>, bool)>,
    /// The button opens it.
    pub click: bool,
}
/// Somebody signs in, and an extension waits for where that ends.
pub(super) struct Flow {
    pub ext: String,
    pub from: Who,
    id: f64,
    tab: u32,
}
/// What an extension wants to know of whether somebody is there.
pub(super) struct Idle {
    after: f64,
    was: &'static str,
}
impl Default for Idle {
    fn default() -> Idle {
        Idle { after: 60., was: "active" }
    }
}

fn number(j: &Json, k: &str) -> Option<f64> {
    j.get(k).and_then(Json::as_f64).filter(|n| n.is_finite())
}
/// A text that is part of a cookie as a server writes it.
fn plain(t: &str) -> Res<&str> {
    if t.contains(|c: char| c.is_control() || c == ';') { Err("Failed to parse or set cookie: a character in there is not allowed.".into()) } else { Ok(t) }
}

impl Hub {
    // ---- cookies

    /// Whether an extension may know of a cookie: also of the site around it, if it is only for frames in there.
    fn tastes(&self, i: usize, c: &Cookie) -> bool {
        let l = self.live(i);
        let u = |host: &str, path: &str| Url::parse(&format!("{}://{host}{path}", if c.secure { "https" } else { "http" }));
        l.may("cookies") && u(&c.domain, &c.path).is_some_and(|u| l.reaches(&u)) && (c.part.is_empty() || u(&c.part, "/").is_some_and(|u| l.reaches(&u)))
    }
    pub(super) fn cookies(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let key = o.get("partitionKey").filter(|k| **k != Json::Null);
        let part = match key.and_then(|k| k.get("topLevelSite")).and_then(Json::as_str) {
            Some(t) if !t.is_empty() => Some(Url::parse(t).ok_or("Invalid value for CookiePartitionKey.topLevelSite.")?.site()),
            // An empty key means all of them.
            _ => key.is_none().then(String::new),
        };
        let within = |c: &Cookie| part.as_ref().is_none_or(|p| c.part == *p);
        let url = || -> Res<Url> {
            let t = o.s("url");
            let u = Url::parse(t).filter(Url::is_http).ok_or(format!("Invalid url: \"{t:.200}\"."))?;
            if self.live(i).reaches(&u) { Ok(u) } else { Err(format!("No host permissions for cookies at url: \"{t:.200}\".")) }
        };
        let mut l: Vec<Cookie> = vec![];
        env.jar(&mut |j| {
            j.tidy();
            l = j.list.iter().filter(|c| within(c) && self.tastes(i, c)).cloned().collect();
        });
        l.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        Ok(Now(match name {
            "get" => {
                let u = url()?;
                l.iter().find(|c| c.name == o.s("name") && c.fits(&u)).map_or(Json::Null, cookie)
            }
            "getAll" => {
                let u = if o.get("url").is_some_and(|u| *u != Json::Null) { Some(url()?) } else { None };
                let text = |k: &str, v: &str| o.get(k).and_then(Json::as_str).is_none_or(|t| t == v);
                let flag = |k: &str, v: bool| o.get(k).and_then(Json::as_bool).is_none_or(|t| t == v);
                let below = |c: &Cookie| o.get("domain").and_then(Json::as_str).map(|d| d.trim_start_matches('.').to_ascii_lowercase()).is_none_or(|d| c.domain == d || c.domain.ends_with(&format!(".{d}")));
                let f = |c: &&Cookie| u.as_ref().is_none_or(|u| c.fits(u)) && text("name", &c.name) && text("path", &c.path) && below(c) && flag("secure", c.secure) && flag("session", c.expires.is_none());
                l.iter().filter(f).map(cookie).collect::<Vec<_>>().into()
            }
            "set" => {
                let u = url()?;
                let (n, v) = (plain(o.s("name"))?, plain(o.s("value"))?);
                if n.contains('=') {
                    return Err("Failed to parse or set cookie: the name must not have = in it.".into());
                }
                let mut t = format!("{n}={v}");
                for (k, w) in [("domain", "Domain"), ("path", "Path")] {
                    let v = plain(o.s(k))?;
                    t += &if v.is_empty() { String::new() } else { format!("; {w}={v}") };
                }
                t += if o.b("secure") { "; Secure" } else { "" };
                t += if o.b("httpOnly") { "; HttpOnly" } else { "" };
                t += match o.s("sameSite") {
                    "strict" => "; SameSite=Strict",
                    "lax" => "; SameSite=Lax",
                    "no_restriction" => "; SameSite=None",
                    _ => "",
                };
                if let Some(e) = number(o, "expirationDate") {
                    t += &format!("; Max-Age={}", (e - now() / 1000.).ceil().max(0.) as i64);
                }
                let part = part.clone().unwrap_or_default();
                if !part.is_empty() && !Url::parse(&format!("https://{part}/")).is_some_and(|p| self.live(i).reaches(&p)) {
                    return Err("No host permissions for the site around this cookie.".into());
                }
                let mut set = None;
                env.jar(&mut |j| {
                    j.set(&u, &t, false, Reach::Same, &part);
                    // The newest one is the last.
                    set = j.list.last().filter(|c| c.name == n && c.value == v.trim() && c.part == part).cloned();
                });
                match set {
                    Some(c) => cookie(&c),
                    None if number(o, "expirationDate").is_some_and(|e| e * 1000. <= now()) => Json::Null,
                    None => return Err(format!("Failed to parse or set cookie named \"{n}\".")),
                }
            }
            "remove" => {
                let u = url()?;
                let n = o.s("name");
                let mut gone = vec![];
                env.jar(&mut |j| gone = j.remove("explicit", |c| c.name == n && within(c) && c.fits(&u) && self.tastes(i, c)));
                if gone.is_empty() { Json::Null } else { obj! {"url": o.s("url"), "name": n, "storeId": "0"} }
            }
            "getAllCookieStores" => vec![obj! {"id": "0", "tabIds": env.tabs().iter().map(|t| Json::from(t.id as f64)).collect::<Vec<_>>()}].into(),
            _ => return Err(format!("chrome.cookies.{name} does not exist")),
        }))
    }
    /// Cookies have changed.
    pub fn crumbs(&mut self, env: &mut dyn Env) {
        let mut l = vec![];
        env.jar(&mut |j| l = j.news.as_mut().map_or(vec![], |n| std::mem::take(&mut n.list)));
        for (c, gone, why) in l {
            for i in (0..self.items.len()).filter(|i| self.items[*i].live.is_some()).collect::<Vec<_>>() {
                if self.tastes(i, &c) {
                    let j = obj! {"removed": gone, "cookie": cookie(&c), "cause": why};
                    self.fire(i, "cookies.onChanged", &format!("[{j}]"), env);
                }
            }
        }
    }
    /// Whether somebody listens for something that costs a little.
    pub(super) fn wanted(&self, name: &str) -> bool {
        self.items.iter().any(|x| x.live.is_some() && (x.e.hears.iter().any(|h| h == name) || self.ends.values().any(|e| e.ext == x.e.id && e.hears.contains(name))))
    }

    // ---- where the user has been

    pub(super) fn history(name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let h = env.past();
        Ok(Now(match name {
            "search" => {
                let words: Vec<String> = o.s("text").to_lowercase().split_whitespace().map(String::from).collect();
                // Without a beginning it is the last day.
                let (from, to) = (number(o, "startTime").unwrap_or(now() - 86_400_000.), number(o, "endTime").unwrap_or(f64::MAX));
                let most = number(o, "maxResults").map_or(100, |n| if n <= 0. { usize::MAX } else { n as usize });
                let fits = |e: &&(String, String, f64)| e.2 >= from && e.2 <= to && { let t = format!("{} {}", e.0, e.1).to_lowercase(); words.iter().all(|w| t.contains(w)) };
                h.list().iter().filter(fits).take(most).map(visited).collect::<Vec<_>>().into()
            }
            "getVisits" => h.list().iter().filter(|e| e.0 == o.s("url")).map(|e| obj! {"id": number_of(&e.0), "visitId": number_of(&e.0), "visitTime": e.2, "referringVisitId": "0", "transition": "link", "isLocal": true}).collect::<Vec<_>>().into(),
            "addUrl" => {
                let u = Url::parse(o.s("url")).filter(Url::is_http).ok_or("Url is invalid.")?;
                h.record(&u.to_string());
                Json::Null
            }
            "deleteUrl" => {
                h.forget(|e| e.0 == o.s("url"));
                Json::Null
            }
            "deleteRange" => {
                let (from, to) = number(o, "startTime").zip(number(o, "endTime")).ok_or("startTime and endTime are missing")?;
                h.forget(|e| e.2 >= from && e.2 < to);
                Json::Null
            }
            "deleteAll" => {
                h.clear();
                Json::Null
            }
            _ => return Err(format!("chrome.history.{name} does not exist")),
        }))
    }
    /// What has become of the pages that have been visited.
    pub fn been(&mut self, l: Vec<Past>, env: &mut dyn Env) {
        for p in l {
            let (name, args) = match p {
                Past::New(u) => ("history.onVisited", env.past().list().iter().find(|e| e.0 == u).map(visited).unwrap_or(Json::Null)),
                Past::Gone(l) => ("history.onVisitRemoved", obj! {"allHistory": false, "urls": l.into_iter().map(Json::from).collect::<Vec<_>>()}),
                Past::All => ("history.onVisitRemoved", obj! {"allHistory": true, "urls": Json::Arr(vec![])}),
            };
            self.fire_may("history", name, &format!("[{args}]"), env);
        }
    }
    /// Tells those that have this right.
    pub(super) fn fire_may(&mut self, right: &str, name: &str, args: &str, env: &mut dyn Env) {
        for i in (0..self.items.len()).filter(|i| self.items[*i].live.as_ref().is_some_and(|l| l.may(right))).collect::<Vec<_>>() {
            self.fire(i, name, args, env);
        }
    }
    /// The sites with the most pages among those that have been visited.
    fn top_sites(&self, env: &mut dyn Env) -> Json {
        let (mut l, mut at): (Vec<(String, String, u32)>, HashMap<String, usize>) = (vec![], HashMap::new());
        for (u, title, _) in env.past().list() {
            let Some(p) = Url::parse(u).filter(Url::is_http) else { continue };
            let k = *at.entry(p.origin()).or_insert_with(|| {
                l.push((format!("{}/", p.origin()), title.clone(), 0));
                l.len() - 1
            });
            l[k].2 += 1;
        }
        l.sort_by_key(|s| std::cmp::Reverse(s.2));
        l.into_iter().take(10).map(|(u, t, _)| obj! {"title": if t.is_empty() { u.clone() } else { t }, "url": u}).collect::<Vec<_>>().into()
    }
    fn sessions(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let session = |me: &Hub, c: &Closed| {
            let t = [Tab { id: 0, url: c.url.clone(), title: c.title.clone(), icon: c.icon.clone(), zoom: 1., ..Default::default() }];
            let Json::Obj(l) = me.tab(i, &t, 0) else { unreachable!() };
            let mut j = Json::Obj(l.into_iter().filter(|f| f.0 != "id").collect());
            j.set("sessionId", c.no.to_string().into());
            obj! {"lastModified": (c.at / 1000.).floor(), "tab": j}
        };
        match name {
            "getRecentlyClosed" => {
                let most = number(first(a), "maxResults").map_or(25, |n| n.max(0.) as usize);
                let l: Vec<Json> = env.closed().iter().take(most).map(|c| session(self, c)).collect();
                Ok(Now(l.into()))
            }
            "getDevices" => Ok(Now(Json::Arr(vec![]))),
            "restore" => {
                let l = env.closed();
                let k = match first(a).as_str() {
                    Some(n) => l.iter().position(|c| c.no.to_string() == n).ok_or(format!("Invalid session id: \"{n:.50}\"."))?,
                    None if l.is_empty() => return Err("There are no recently closed sessions.".into()),
                    None => 0,
                };
                let c = l.remove(k);
                let j = session(self, &c);
                env.reopen(c);
                self.fire_may("sessions", "sessions.onChanged", "[]", env);
                Ok(Now(j))
            }
            _ => Err(format!("chrome.sessions.{name} does not exist")),
        }
    }

    // ---- small things

    pub(super) fn little(&mut self, i: usize, who: Who, id: f64, group: &str, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let none = || Err(format!("chrome.{group}.{name} does not exist in Graviton"));
        match (group, name) {
            ("topSites", "get") => Ok(Now(self.top_sites(env))),
            ("sessions", _) => self.sessions(i, name, a, env),
            ("search", "query") => {
                let text = o.s("text").trim();
                if text.is_empty() {
                    return Err("Empty text parameter.".into());
                }
                let (u, l) = (env.engine().replace("%s", &encode(text)), env.tabs());
                match number(o, "tabId").or_else(|| (!matches!(o.s("disposition"), "NEW_TAB" | "NEW_WINDOW")).then(|| l.iter().find(|t| t.active).map(|t| t.id as f64)).flatten()) {
                    Some(t) if l.iter().any(|x| x.id as f64 == t) => env.act(t as u32, TabDo::Go(u)),
                    Some(t) => return Err(format!("No tab with id: {t}.")),
                    None => _ = env.open(&u, true, None, None),
                }
                DONE
            }
            // Graviton has none, so there are none to be found.
            ("bookmarks", "getTree" | "getSubTree") => {
                let folder = |id: &str, k: usize, title: &str| obj! {"id": id, "index": k, "parentId": "0", "title": title, "syncing": false, "children": Json::Arr(vec![])};
                Ok(Now(vec![obj! {"id": "0", "title": "", "syncing": false, "children": vec![folder("1", 0, "Bookmarks bar"), folder("2", 1, "Other bookmarks")]}].into()))
            }
            ("bookmarks", "getChildren" | "getRecent" | "search") => Ok(Now(Json::Arr(vec![]))),
            ("bookmarks", _) => Err("Graviton has no bookmarks.".into()),
            ("management", "getSelf") => Ok(Now(self.info(i))),
            ("management", _) if !self.live(i).may("management") => Err("This needs \"management\" in \"permissions\" of manifest.json".into()),
            ("management", "getAll") => Ok(Now((0..self.items.len()).filter(|k| self.items[*k].m.is_some()).map(|k| self.info(k)).collect::<Vec<_>>().into())),
            ("management", "get") => {
                let k = first(a).as_str().and_then(|n| self.find(n)).filter(|k| self.items[*k].m.is_some()).ok_or("Failed to find extension with that id.")?;
                Ok(Now(self.info(k)))
            }
            ("management", "getPermissionWarningsById") => {
                let k = first(a).as_str().and_then(|n| self.find(n)).ok_or("Failed to find extension with that id.")?;
                Ok(Now(self.items[k].m.as_ref().map_or(vec![], |m| m.wants()).into_iter().map(Json::from).collect::<Vec<_>>().into()))
            }
            ("management", _) => Err("Only the user can change extensions, in the settings of Graviton.".into()),
            ("commands", "getAll") => {
                let l = self.live(i).m.commands.iter().map(|c| obj! {"name": c.name.as_str(), "description": c.about.as_str(), "shortcut": self.keys_of(i, c)}).collect::<Vec<_>>();
                Ok(Now(l.into()))
            }
            ("idle", "queryState") => {
                let after = first(a).as_f64().unwrap_or(60.).max(15.);
                Ok(Now(if env.idle().as_secs_f64() >= after { "idle" } else { "active" }.into()))
            }
            ("idle", "setDetectionInterval") => {
                self.items[i].idle.after = first(a).as_f64().unwrap_or(60.).max(15.);
                DONE
            }
            ("idle", "getAutoLockDelay") => Ok(Now(0f64.into())),
            ("browsingData", _) => self.wipe(i, name, a, env),
            ("identity", "launchWebAuthFlow") => {
                let u = Url::parse(o.s("url")).filter(Url::is_http).ok_or("The auth url is not a valid one.")?;
                if !o.b("interactive") {
                    return Err("User interaction required.".into());
                }
                let tab = env.open(&u.to_string(), true, None, None).ok_or("The page could not be opened.")?;
                self.flows.push(Flow { ext: self.items[i].e.id.clone(), from: who, id, tab });
                Ok(Later)
            }
            ("identity", "getProfileUserInfo") => Ok(Now(obj! {"email": "", "id": ""})),
            ("identity", "getAccounts") => Ok(Now(Json::Arr(vec![]))),
            ("identity", "removeCachedAuthToken" | "clearAllCachedAuthTokens") => DONE,
            ("identity", "getAuthToken") => Err("Nobody is signed in to the browser with a Google account in Graviton. Use launchWebAuthFlow.".into()),
            ("offscreen", _) => self.aside(i, who, id, name, a, env),
            ("sidePanel", _) => self.side(i, name, a, env),
            _ => none(),
        }
    }
    fn info(&self, i: usize) -> Json {
        let x = &self.items[i];
        let Some(m) = &x.m else { return Json::Null };
        let l = |l: Vec<String>| l.into_iter().map(Json::from).collect::<Vec<_>>();
        obj! {
            "id": x.e.id.as_str(), "name": m.name.as_str(), "shortName": m.name.as_str(), "description": m.about.as_str(), "version": m.version.as_str(), "mayDisable": true, "enabled": x.live.is_some(),
            "isApp": false, "type": "extension", "offlineEnabled": false, "optionsUrl": if m.options.is_empty() { String::new() } else { format!("{SCHEME}://{}/{}", x.e.id, m.options) },
            "permissions": l(m.rights.clone()), "hostPermissions": l(m.hosts.iter().map(|h| h.text.clone()).collect()), "installType": "development",
        }
    }
    /// Deletes what the browser has kept. It never deletes more than it was asked to.
    fn wipe(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let since = number(o, "since").unwrap_or(0.);
        let one = |k: &str| Json::Obj(vec![(k.to_string(), true.into())]);
        let what = match name {
            "remove" => a.get(1).cloned().unwrap_or(Json::Null),
            "removeCache" => one("cache"),
            "removeCookies" => one("cookies"),
            "removeHistory" => one("history"),
            _ => return Err(format!("chrome.browsingData.{name} does not exist in Graviton")),
        };
        let Json::Obj(l) = &what else { return Err("What to delete is missing: { cache: true }".into()) };
        let wants = |k: &str| l.iter().any(|x| x.0 == k && x.1 == Json::Bool(true));
        if let Some(k) = l.iter().find(|x| x.1 == Json::Bool(true) && !matches!(x.0.as_str(), "cache" | "cookies" | "history")) {
            return Err(format!("Graviton cannot delete \"{:.50}\" for extensions, so nothing was deleted.", k.0));
        }
        if o.get("origins").is_some() || o.get("excludeOrigins").is_some() {
            return Err("Graviton cannot do this for single websites, so nothing was deleted.".into());
        }
        if wants("cookies") && since > 0. {
            return Err("Graviton does not know when cookies were made, so nothing was deleted. Without \"since\" it deletes all of them.".into());
        }
        if wants("history") && since > 0. {
            env.past().forget(|e| e.2 >= since);
        }
        env.clear(wants("cache"), wants("cookies"), wants("history") && since <= 0.);
        let who = self.live(i).m.name.clone();
        env.note(Notice { text: format!("{who}: It has deleted what you have asked it to: cookies, visited pages or stored files."), ..Notice::default() });
        DONE
    }

    // ---- keys

    /// The keys of a command, unless somebody else has them.
    fn keys_of(&self, i: usize, c: &Command) -> String {
        let before = self.items[..i].iter().filter_map(|x| x.live.as_ref()).flat_map(|l| &l.m.commands);
        let own = self.live(i).m.commands.iter().take_while(|o| o.name != c.name);
        if TAKEN.contains(&c.keys.as_str()) || before.chain(own).any(|o| o.keys == c.keys) { String::new() } else { c.keys.clone() }
    }
    /// Somebody has pressed a key that Graviton has no use for. Returns whose it is, and whether it presses the button.
    pub fn key(&self, k: &Key) -> Option<(String, String)> {
        let t = pressed(k);
        let live = (0..self.items.len()).filter(|i| self.items[*i].live.is_some());
        live.flat_map(|i| self.live(i).m.commands.iter().map(move |c| (i, c))).find(|(i, c)| !c.keys.is_empty() && c.keys == t && self.keys_of(*i, c) == t).map(|(i, c)| (self.items[i].e.id.clone(), c.name.clone()))
    }
    pub fn command(&mut self, id: &str, name: &str, env: &mut dyn Env) {
        let Some(i) = self.find(id).filter(|i| self.items[*i].live.is_some()) else { return };
        if name == PRESS {
            return self.click(id, env);
        }
        let l = env.tabs();
        let k = l.iter().position(|t| t.active);
        k.into_iter().for_each(|k| self.lend(i, &l[k]));
        let t = k.map_or(Json::Null, |k| self.tab(i, &l, k));
        self.fire(i, "commands.onCommand", &format!("[{},{t}]", super::hub::quoted(name)), env);
    }

    // ---- pages that nobody sees

    fn aside(&mut self, i: usize, who: Who, id: f64, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        match name {
            "createDocument" => {
                if self.items[i].aside.is_some() {
                    return Err("Only a single offscreen document may be created.".into());
                }
                let base = Url::parse(&self.live(i).url("")).unwrap();
                let u = base.join(first(a).s("url")).filter(|u| u.scheme == SCHEME && u.host == base.host).ok_or("The url has to be one of the extension.")?;
                let inst = env.wake(&u.to_string()).ok_or("The page could not be opened.")?;
                self.items[i].aside = Some(Aside { inst, url: u.to_string(), waits: Some((who, id)) });
                Ok(Later)
            }
            "closeDocument" => {
                let n = self.items[i].aside.as_ref().ok_or("No current offscreen document.")?.inst;
                self.gone(n, env);
                DONE
            }
            "hasDocument" => Ok(Now(self.items[i].aside.is_some().into())),
            _ => Err(format!("chrome.offscreen.{name} does not exist")),
        }
    }
    /// A page that nobody sees is there with everything in it.
    pub fn loaded(&mut self, inst: u32, env: &mut dyn Env) {
        let w = self.items.iter_mut().filter_map(|x| x.aside.as_mut()).find(|a| a.inst == inst).and_then(|a| a.waits.take());
        w.into_iter().for_each(|(who, id)| self.reply(who, id, DONE, env));
    }
    /// It is not there any more.
    pub(super) fn aside_gone(&mut self, inst: u32, env: &mut dyn Env) {
        let Some(i) = self.items.iter().position(|x| x.aside.as_ref().is_some_and(|a| a.inst == inst)) else { return };
        let a = self.items[i].aside.take().unwrap();
        env.rest(inst);
        a.waits.into_iter().for_each(|(who, id)| self.reply(who, id, Err("The page is gone.".into()), env));
    }
    pub(super) fn is_aside(&self, i: usize, inst: u32) -> bool {
        self.items[i].aside.as_ref().is_some_and(|a| a.inst == inst && !a.url.is_empty())
    }

    // ---- the page at the side

    fn side(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let tab = number(o, "tabId").map(|t| t as u32);
        let known = |p: &str| super::manifest::path(p).ok_or(format!("There is no such file: {p:.200}"));
        match name {
            "setOptions" => {
                let path = match o.get("path").and_then(Json::as_str) {
                    Some(p) => {
                        known(p)?;
                        Some(p.trim_start_matches('/').to_string())
                    }
                    None => None,
                };
                let on = o.get("enabled").and_then(Json::as_bool);
                let p = &mut self.items[i].panel;
                if let Some(t) = tab {
                    if !env.tabs().iter().any(|x| x.id == t) {
                        return Err(format!("No tab with id: {t}."));
                    }
                    let had = p.tabs.entry(t).or_insert((None, p.off));
                    *had = (path.or(had.0.take()), on.map_or(had.1, |o| !o));
                } else {
                    (p.path, p.off) = (path.or(p.path.take()), on.map_or(p.off, |o| !o));
                }
                DONE
            }
            "getOptions" => {
                let (path, off) = self.panel(i, tab);
                let mut j = obj! {"enabled": !off, "path": path};
                tab.into_iter().for_each(|t| j.set("tabId", (t as f64).into()));
                Ok(Now(j))
            }
            "setPanelBehavior" => {
                self.items[i].panel.click = o.b("openPanelOnActionClick");
                self.keep(i);
                DONE
            }
            "getPanelBehavior" => Ok(Now(obj! {"openPanelOnActionClick": self.items[i].panel.click})),
            "open" => {
                let tab = tab.or_else(|| env.tabs().iter().find(|t| t.active).map(|t| t.id));
                let (path, off) = self.panel(i, tab);
                if path.is_empty() || off {
                    return Err("No active side panel for this tab.".into());
                }
                if !env.panel(&self.items[i].e.id, &path) {
                    return Err("`sidePanel.open()` may only be called in response to a user gesture.".into());
                }
                DONE
            }
            "close" => {
                env.panel(&self.items[i].e.id, "");
                DONE
            }
            _ => Err(format!("chrome.sidePanel.{name} does not exist in Graviton")),
        }
    }
    /// The page at the side for a tab, and whether it is switched off there.
    fn panel(&self, i: usize, tab: Option<u32>) -> (String, bool) {
        let p = &self.items[i].panel;
        let own = tab.and_then(|t| p.tabs.get(&t));
        let path = own.and_then(|o| o.0.clone()).or(p.path.clone()).unwrap_or_else(|| self.live(i).m.panel.clone());
        (path, own.map_or(p.off, |o| o.1))
    }
    /// What the button opens at the side, if it does.
    pub(super) fn panel_by_click(&self, i: usize, tab: u32) -> Option<String> {
        let (path, off) = self.panel(i, Some(tab));
        (self.items[i].panel.click && !off && !path.is_empty()).then_some(path)
    }

    // ---- what goes on by itself

    /// Tabs have changed: somebody may have signed in, or has given up.
    pub(super) fn flow(&mut self, tabs: &[Tab], env: &mut dyn Env) {
        let l = std::mem::take(&mut self.flows);
        let open: HashSet<u32> = tabs.iter().map(|t| t.id).collect();
        for f in l {
            let at = tabs.iter().find(|t| t.id == f.tab).filter(|t| t.url.starts_with(&format!("https://{}{ENDS_AT}/", f.ext)));
            if let Some(t) = at {
                env.act(f.tab, TabDo::Close);
                self.reply(f.from, f.id, Ok(Now(t.url.as_str().into())), env);
            } else if !open.contains(&f.tab) {
                self.reply(f.from, f.id, Err("The user did not approve access.".into()), env);
            } else {
                self.flows.push(f);
            }
        }
        self.items.iter_mut().for_each(|x| x.panel.tabs.retain(|t, _| open.contains(t)));
    }
    /// Tells of whether somebody is there, and says when to look again.
    pub(super) fn attend(&mut self, env: &mut dyn Env) -> Option<Instant> {
        self.eyes();
        self.desk_turn(env);
        let on = self.wanted("cookies.onChanged");
        if std::mem::replace(&mut self.tasting, on) != on {
            env.listen(on);
        }
        if !self.wanted("idle.onStateChanged") {
            return None;
        }
        let (still, mut next) = (env.idle().as_secs_f64(), None);
        for i in (0..self.items.len()).filter(|i| self.items[*i].live.as_ref().is_some_and(|l| l.may("idle"))).collect::<Vec<_>>() {
            let x = &mut self.items[i].idle;
            let is = if still >= x.after { "idle" } else { "active" };
            let again = if is == "idle" { BACK_AGAIN } else { Duration::from_secs_f64((x.after - still).clamp(0.1, 86_400.)) };
            next = Some(next.map_or(Instant::now() + again, |n: Instant| n.min(Instant::now() + again)));
            if std::mem::replace(&mut x.was, is) != is {
                self.fire(i, "idle.onStateChanged", &format!("[\"{is}\"]"), env);
            }
        }
        next
    }
    pub(super) fn kind_of(&self, i: usize, w: &Who, k: Kind, tab: bool) -> &'static str {
        match k {
            Kind::Worker => "BACKGROUND",
            _ if tab => "TAB",
            _ if self.is_aside(i, w.0) => "OFFSCREEN_DOCUMENT",
            _ => "POPUP",
        }
    }
}

fn cookie(c: &Cookie) -> Json {
    let mut j = obj! {
        "name": c.name.as_str(), "value": c.value.as_str(), "domain": if c.host_only { c.domain.clone() } else { format!(".{}", c.domain) }, "hostOnly": c.host_only, "path": c.path.as_str(),
        "secure": c.secure, "httpOnly": c.http_only, "session": c.expires.is_none(), "storeId": "0",
        "sameSite": match c.same_site { Reach::Same => "strict", Reach::Link => "lax", Reach::Any if c.secure => "no_restriction", Reach::Any => "unspecified" },
    };
    c.expires.into_iter().for_each(|e| j.set("expirationDate", (e as f64).into()));
    if !c.part.is_empty() {
        j.set("partitionKey", obj! {"topLevelSite": format!("https://{}", site_of(&c.part)), "hasCrossSiteAncestor": true});
    }
    j
}
/// A number for an address that stays the same.
fn number_of(u: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    u.hash(&mut h);
    (h.finish() >> 12).to_string()
}
fn visited(e: &(String, String, f64)) -> Json {
    obj! {"id": number_of(&e.0), "url": e.0.as_str(), "title": e.1.as_str(), "lastVisitTime": e.2, "visitCount": 1., "typedCount": 0.}
}

#[cfg(test)]
mod tests {
    use super::super::hub::tests::Set;
    use super::*;
    const PAGE: Who = (50, 1);

    fn set(m: &str) -> Set {
        let mut s = Set::new(m, &[("bg.js", ""), ("a.html", "")]);
        s.page(PAGE, "a.html", Kind::Page);
        s
    }
    fn j(t: &str) -> Json {
        crate::json::parse(t).unwrap()
    }

    #[test]
    fn keys_that_are_read_and_pressed() {
        for (t, want) in [("Ctrl+Shift+Y", Some("Ctrl+Shift+Y")), ("Shift+Alt+D", Some("Alt+Shift+D")), ("Command+Period", Some("Ctrl+Period")), ("F8", Some("F8")), ("Y", None), ("Shift+Y", None), ("Ctrl+Alt+Y", None), ("MediaPlayPause", None), ("Ctrl+Y+X", None), ("Ctrl+ö", None), ("Ctrl", None)] {
            assert_eq!(keys(t).as_deref(), want, "{t}");
        }
        let key = |key: &str, code: &str, ctrl, alt, shift| pressed(&Key { down: true, key: key.into(), code: code.into(), mods: crate::page::input::Mods { ctrl, alt, shift, ..Default::default() }, repeat: false });
        assert_eq!(key("Y", "KeyY", true, false, true), "Ctrl+Shift+Y");
        assert_eq!(key("%", "Digit5", false, true, true), "Alt+Shift+5");
        assert_eq!(key("ArrowUp", "ArrowUp", true, false, false), "Ctrl+Up");
        assert_eq!(key("å", "BracketLeft", true, false, false), "Ctrl+Å");
    }

    #[test]
    fn keys_belong_to_one() {
        let mut s = set(r#""background": {"service_worker": "bg.js"}, "action": {}, "permissions": ["activeTab"], "commands": {
            "go": {"suggested_key": {"default": "Ctrl+Shift+Y"}, "description": "Goes"}, "too": {"suggested_key": "Ctrl+Shift+Y"}, "own": {"suggested_key": "Ctrl+T"}, "_execute_action": {"suggested_key": {"default": "Alt+P"}}, "none": {}}"#);
        let l = s.call(PAGE, "commands.getAll", "[]").unwrap();
        assert_eq!(l.as_arr().iter().map(|c| format!("{}={}", c.s("name"), c.s("shortcut"))).collect::<Vec<_>>(), ["go=Ctrl+Shift+Y", "too=", "own=", "_execute_action=Alt+P", "none="]);
        let key = |key: &str, code: &str, ctrl, alt, shift| Key { down: true, key: key.into(), code: code.into(), mods: crate::page::input::Mods { ctrl, alt, shift, ..Default::default() }, repeat: false };
        assert_eq!(s.0.key(&key("y", "KeyY", true, false, true)).unwrap().1, "go");
        assert_eq!(s.0.key(&key("t", "KeyT", true, false, false)), None);
        s.say(PAGE, r#"{"on":"commands.onCommand","yes":true}"#);
        let id = s.2.clone();
        s.1.news();
        s.0.command(&id, "go", &mut s.1);
        let n = s.1.news().into_iter().find(|n| n.0 == PAGE).unwrap().1;
        assert_eq!((n.s("event"), n.get("args").unwrap().as_arr()[0].as_str()), ("commands.onCommand", Some("go")));
        assert_eq!(s.0.lent.len(), 1, "it may get at the page where somebody has pressed it");
    }

    #[test]
    fn cookies_only_of_its_own_sites() {
        let mut s = set(r#""permissions": ["cookies"], "host_permissions": ["https://*.shop.test/*"]"#);
        let u = |t: &str| Url::parse(t).unwrap();
        for (at, c, part) in [("https://www.shop.test/a/b", "id=1; Secure; HttpOnly", ""), ("https://www.shop.test/", "all=2; Domain=shop.test; Path=/; Secure; SameSite=Lax; Max-Age=100", ""), ("https://bank.test/", "secret=3; Secure", ""), ("https://www.shop.test/", "far=4; Secure", "bank.test"), ("http://www.shop.test/", "open=5", "")] {
            s.1.jar.set(&u(at), c, false, Reach::Same, part);
        }
        let names = |j: Json| j.as_arr().iter().map(|c| c.s("name").to_string()).collect::<Vec<_>>();
        assert_eq!(names(s.call(PAGE, "cookies.getAll", "[{}]").unwrap()), ["id", "all"]);
        assert_eq!(names(s.call(PAGE, "cookies.getAll", r#"[{"partitionKey":{}}]"#).unwrap()), ["id", "all"], "the site around it is not its own");
        assert_eq!(names(s.call(PAGE, "cookies.getAll", r#"[{"domain":"shop.test","session":false}]"#).unwrap()), ["all"]);
        let c = s.call(PAGE, "cookies.get", r#"[{"url":"https://www.shop.test/a/b","name":"id"}]"#).unwrap();
        assert_eq!((c.s("value"), c.s("path"), c.b("httpOnly"), c.b("hostOnly"), c.s("sameSite")), ("1", "/a", true, true, "no_restriction"));
        assert_eq!(s.call(PAGE, "cookies.get", r#"[{"url":"https://www.shop.test/","name":"id"}]"#).unwrap(), Json::Null);
        for what in ["get", "set", "remove"] {
            assert!(s.call(PAGE, &format!("cookies.{what}"), r#"[{"url":"https://bank.test/","name":"secret"}]"#).unwrap_err().starts_with("No host permissions"), "{what}");
        }
        let c = s.call(PAGE, "cookies.set", r#"[{"url":"https://www.shop.test/","name":"new","value":"v","domain":".shop.test","sameSite":"strict","secure":true}]"#).unwrap();
        assert_eq!((c.s("domain"), c.s("sameSite"), c.b("session")), (".shop.test", "strict", true));
        // It cannot say more than one thing at once, nor set one for others.
        for bad in [r#""value":"v; Domain=test""#, r#""value":"v","domain":"bank.test""#, r#""value":"v\r\nX: y""#] {
            assert!(s.call(PAGE, "cookies.set", &format!(r#"[{{"url":"https://www.shop.test/","name":"x",{bad}}}]"#)).is_err(), "{bad}");
        }
        assert_eq!(s.call(PAGE, "cookies.remove", r#"[{"url":"https://www.shop.test/","name":"new"}]"#).unwrap().s("name"), "new");
        assert_eq!(s.1.jar.list.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5"]);
        // News are only of those, too.
        s.say(PAGE, r#"{"on":"cookies.onChanged","yes":true}"#);
        s.0.turn(&mut s.1);
        s.1.news();
        s.1.jar.set(&u("https://bank.test/"), "secret=9; Secure", false, Reach::Same, "");
        s.1.jar.set(&u("https://www.shop.test/"), "all=7; Domain=shop.test; Path=/; Secure", false, Reach::Same, "");
        s.0.crumbs(&mut s.1);
        let l: Vec<String> = s.1.news().iter().map(|n| { let a = &n.1.get("args").unwrap().as_arr()[0]; format!("{}{}{}", a.s("cause"), a.b("removed"), a.get("cookie").unwrap().s("value")) }).collect();
        assert_eq!(l, ["overwritetrue2", "explicitfalse7"]);
    }
    #[test]
    fn the_clipboard() {
        let mut s = set(r#""permissions": ["clipboardWrite", "offscreen"]"#);
        assert!(s.call(PAGE, "clipboard.read", "[]").unwrap_err().contains("clipboardRead"));
        s.say(PAGE, r#"{"id":8,"do":"offscreen.createDocument","args":[{"url":"a.html","reasons":["CLIPBOARD"],"justification":"x"}]}"#);
        // Another page that nobody sees may not write, and neither may any if the extension has not asked for it.
        assert_eq!([s.0.copies(901), s.0.copies(900)], [true, false]);
        drop(s);
        let mut s = set(r#""permissions": ["clipboardRead", "offscreen"]"#);
        assert_eq!(s.call(PAGE, "clipboard.read", "[]").unwrap().as_str(), Some("copied"));
        s.page((10, 1), "https://a.hub.test/x", Kind::Content);
        assert!(s.call((10, 1), "clipboard.read", "[]").unwrap_err().starts_with("Only the extension itself"));
        s.say(PAGE, r#"{"id":8,"do":"offscreen.createDocument","args":[{"url":"a.html","reasons":["CLIPBOARD"],"justification":"x"}]}"#);
        assert!(!s.0.copies(901));
    }

    #[test]
    fn nothing_without_the_right() {
        let mut s = set(r#""permissions": ["storage"], "host_permissions": ["<all_urls>"]"#);
        for what in ["cookies.getAll", "history.search", "history.deleteAll", "topSites.get", "sessions.getRecentlyClosed", "search.query", "bookmarks.getTree", "management.getAll", "idle.queryState", "browsingData.removeHistory", "identity.launchWebAuthFlow", "offscreen.createDocument", "sidePanel.open"] {
            assert!(s.call(PAGE, what, "[{}]").unwrap_err().contains("permissions"), "{what}");
        }
        assert_eq!(s.call(PAGE, "management.getSelf", "[]").unwrap().s("name"), "T");
        drop(s);
        // Scripts in web pages have none of it, whatever the extension may do.
        let mut s = set(r#""permissions": ["cookies", "history", "management"], "host_permissions": ["<all_urls>"]"#);
        s.page((10, 1), "https://a.hub.test/x", Kind::Content);
        for what in ["cookies.getAll", "history.search", "management.getSelf"] {
            assert!(s.call((10, 1), what, "[{}]").unwrap_err().starts_with("Only the extension itself"), "{what}");
        }
    }

    #[test]
    fn visited_pages() {
        let mut s = set(r#""permissions": ["history", "topSites", "browsingData"]"#);
        for (u, t) in [("https://a.test/one", "First page"), ("https://b.test/", "Other"), ("https://a.test/two", "Second page")] {
            s.1.past.record(u);
            s.1.past.title(u, t);
        }
        let urls = |j: Json| j.as_arr().iter().map(|c| c.s("url").to_string()).collect::<Vec<_>>();
        assert_eq!(urls(s.call(PAGE, "history.search", r#"[{"text":"page a.test"}]"#).unwrap()), ["https://a.test/two", "https://a.test/one"]);
        assert_eq!(urls(s.call(PAGE, "history.search", r#"[{"text":"","maxResults":1}]"#).unwrap()), ["https://a.test/two"]);
        assert!(urls(s.call(PAGE, "history.search", r#"[{"text":"","endTime":5}]"#).unwrap()).is_empty());
        assert_eq!(urls(s.call(PAGE, "topSites.get", "[]").unwrap()), ["https://a.test/", "https://b.test/"]);
        s.call(PAGE, "history.deleteUrl", r#"[{"url":"https://b.test/"}]"#).unwrap();
        s.say(PAGE, r#"{"on":"history.onVisitRemoved","yes":true}"#);
        let l = s.1.past.news();
        assert_eq!(l.last(), Some(&Past::Gone(vec!["https://b.test/".into()])));
        s.1.news();
        s.0.been(l, &mut s.1);
        assert_eq!(s.1.news().len(), 1);
        // It rather does nothing than more than was asked for.
        for (o, what) in [("{\"since\":5}", r#"{"cookies":true}"#), ("{}", r#"{"cache":true,"passwords":true}"#), (r#"{"origins":["https://a.test"]}"#, r#"{"history":true}"#)] {
            assert!(s.call(PAGE, "browsingData.remove", &format!("[{o},{what}]")).unwrap_err().contains("nothing was deleted"));
        }
        assert_eq!(s.1.cleared, vec![]);
        s.call(PAGE, "browsingData.remove", r#"[{"since":5},{"history":true}]"#).unwrap();
        assert_eq!((s.1.past.list().len(), s.1.cleared.clone()), (0, vec![(false, false, false)]));
    }

    #[test]
    fn closed_tabs() {
        let mut s = set(r#""permissions": ["sessions"], "host_permissions": ["https://a.test/*"]"#);
        for (no, u) in [(2, "https://b.test/"), (1, "https://a.test/")] {
            s.1.closed.push(Closed { no, url: u.into(), title: "T".into(), icon: String::new(), category: "main".into(), at: 5000. });
        }
        let l = s.call(PAGE, "sessions.getRecentlyClosed", "[]").unwrap();
        let t: Vec<_> = l.as_arr().iter().map(|x| x.get("tab").unwrap()).map(|t| (t.s("sessionId").to_string(), t.s("url").to_string())).collect();
        assert_eq!(t, [("2".into(), "".into()), ("1".into(), "https://a.test/".to_string())], "of others it does not see where they were");
        assert!(s.call(PAGE, "sessions.restore", "[\"7\"]").is_err());
        s.call(PAGE, "sessions.restore", "[\"1\"]").unwrap();
        assert_eq!((s.1.closed.len(), s.1.tabs.last().unwrap().url.as_str()), (1, "https://a.test/"));
    }

    #[test]
    fn signing_in() {
        let mut s = set(r#""permissions": ["identity"]"#);
        assert!(s.call(PAGE, "identity.launchWebAuthFlow", r#"[{"url":"https://login.test/"}]"#).unwrap_err().contains("interaction"));
        for (n, end) in [(1, "ok"), (2, "err")] {
            s.1.news();
            s.say(PAGE, &format!(r#"{{"id":{n},"do":"identity.launchWebAuthFlow","args":[{{"url":"https://login.test/","interactive":true}}]}}"#));
            s.0.look(&mut s.1);
            assert!(s.1.news().iter().all(|m| m.1.n("id") != n as f64));
            let t = s.1.tabs.last_mut().unwrap();
            assert_eq!(t.url, "https://login.test/");
            // Where others end is nothing for it.
            t.url = "https://other.chromiumapp.org/#token=1".into();
            s.0.look(&mut s.1);
            assert!(s.1.news().iter().all(|m| m.1.n("id") != n as f64));
            let to = format!("https://{}.chromiumapp.org/cb#token=1", s.2);
            if end == "ok" { s.1.tabs.last_mut().unwrap().url = to.clone() } else { _ = s.1.tabs.pop() }
            s.0.look(&mut s.1);
            let m = s.1.news().into_iter().find(|m| m.1.n("id") == n as f64).unwrap().1;
            assert_eq!(m.get(end).and_then(Json::as_str), Some(if end == "ok" { &*to } else { "The user did not approve access." }));
        }
    }

    #[test]
    fn a_page_nobody_sees() {
        let mut s = set(r#""permissions": ["offscreen"]"#);
        assert!(s.call(PAGE, "offscreen.createDocument", r#"[{"url":"https://evil.test/"}]"#).is_err());
        s.say(PAGE, r#"{"id":8,"do":"offscreen.createDocument","args":[{"url":"a.html","reasons":["AUDIO_PLAYBACK"],"justification":"x"}]}"#);
        assert!(s.1.news().iter().all(|m| m.1.n("id") != 8.));
        assert_eq!(s.call(PAGE, "offscreen.hasDocument", "[]").unwrap(), Json::Bool(true));
        assert!(s.call(PAGE, "offscreen.createDocument", r#"[{"url":"a.html"}]"#).unwrap_err().starts_with("Only a single"));
        s.page((901, 3), "a.html", Kind::Page);
        s.1.news();
        s.0.loaded(901, &mut s.1);
        assert_eq!(s.1.news()[0].1.n("id"), 8.);
        let l = s.call(PAGE, "runtime.getContexts", r#"[{"contextTypes":["OFFSCREEN_DOCUMENT"]}]"#).unwrap();
        assert_eq!(l.as_arr().len(), 1);
        s.call(PAGE, "offscreen.closeDocument", "[]").unwrap();
        assert_eq!((s.1.rests.clone(), s.call(PAGE, "offscreen.hasDocument", "[]").unwrap()), (vec![901], Json::Bool(false)));
    }

    #[test]
    fn at_the_side() {
        let mut s = set(r#""permissions": ["sidePanel"], "action": {"default_popup": "a.html"}, "side_panel": {"default_path": "a.html"}"#);
        let id = s.2.clone();
        s.0.click(&id, &mut s.1);
        assert_eq!((s.1.pops.len(), s.1.panels.len()), (1, 0));
        s.call(PAGE, "sidePanel.setPanelBehavior", r#"[{"openPanelOnActionClick":true}]"#).unwrap();
        s.0.click(&id, &mut s.1);
        s.call(PAGE, "sidePanel.setOptions", r#"[{"tabId":1,"path":"b.html"}]"#).unwrap();
        s.call(PAGE, "sidePanel.open", r#"[{"tabId":1}]"#).unwrap();
        s.1.calm = true;
        assert!(s.call(PAGE, "sidePanel.open", r#"[{"tabId":1}]"#).unwrap_err().contains("gesture"));
        (s.1.calm, _) = (false, s.1.panels.pop());
        assert!(s.call(PAGE, "sidePanel.setOptions", r#"[{"tabId":77,"path":"b.html"}]"#).is_err());
        assert_eq!((s.1.pops.len(), s.1.panels.clone()), (1, vec!["a.html".to_string(), "b.html".into()]));
        s.call(PAGE, "sidePanel.setOptions", r#"[{"enabled":false}]"#).unwrap();
        assert!(s.call(PAGE, "sidePanel.open", r#"[{"tabId":2}]"#).is_err());
        assert_eq!(s.call(PAGE, "sidePanel.getOptions", r#"[{"tabId":1}]"#).unwrap(), j(r#"{"enabled":true,"path":"b.html","tabId":1}"#));
    }
}
