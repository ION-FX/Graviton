//! What extensions do with the window around the pages: files that are saved, news for the user, words in the address
//! bar, the page of new tabs, a picture of the page, and when their button is of use.
use super::hub::{first, origin, Env, Got, Hub, Later, Now, Res, Tab, Who, DONE};
use super::nav::Leads;
use super::store::SCHEME;
use crate::gfx::image::encode_png;
use crate::json::Json;
use crate::net::url::Url;
use crate::obj;
use std::collections::{BTreeSet, HashMap};
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// A file that is being saved, or has been since the start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub no: u32,
    pub url: String,
    /// Where it is, or is going to be.
    pub path: String,
    /// `in_progress`, `interrupted` or `complete`.
    pub state: &'static str,
    pub paused: bool,
    pub error: String,
    pub got: u64,
    pub size: Option<u64>,
    /// Milliseconds since 1970.
    pub at: f64,
    /// The extension that wanted it.
    pub by: Option<String>,
}
impl Loaded {
    fn json(&self) -> Json {
        let mut j = obj! {
            "id": self.no as f64, "url": self.url.as_str(), "finalUrl": self.url.as_str(), "referrer": "", "filename": self.path.as_str(), "incognito": false, "danger": "safe", "mime": crate::given::mime(&self.path),
            "startTime": iso(self.at), "state": self.state, "paused": self.paused, "canResume": self.paused, "bytesReceived": self.got as f64, "totalBytes": self.size.map_or(-1., |n| n as f64),
            "fileSize": self.size.map_or(-1., |n| n as f64), "exists": self.state != "interrupted",
        };
        if !self.error.is_empty() {
            j.set("error", (if self.error == "canceled" { "USER_CANCELED" } else { "NETWORK_FAILED" }).into());
        }
        self.by.iter().for_each(|b| j.set("byExtensionId", b.as_str().into()));
        j
    }
}
/// A time as `2026-12-28T09:30:00.000Z`.
fn iso(ms: f64) -> String {
    let (s, days) = ((ms / 1000.).floor() as i64, (ms / 86_400_000.).floor() as i64);
    // Howard Hinnant's way from days to a date.
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    let t = s.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", t / 3600, t / 60 % 60, t % 60, (ms.rem_euclid(1000.)) as i64)
}
/// Something that an extension wants to have saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub url: String,
    pub name: String,
    /// The extension has chosen the name, so the server has no say in it.
    pub named: bool,
    pub data: Option<Vec<u8>>,
    pub by: String,
}
/// News for the user. Without an extension nobody wants to know what becomes of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub ext: String,
    pub no: String,
    pub text: String,
    pub buttons: Vec<String>,
    /// It does not go away by itself.
    pub stays: bool,
}
/// How often an extension gets a picture of the page, as in Chrome.
const PICTURES: Duration = Duration::from_millis(500);

/// What the window has to remember of an extension.
#[derive(Default)]
pub(super) struct Desk {
    /// When its button is of use, as `chrome.declarativeContent` says it, and the tabs where it is.
    pub pages: Vec<Json>,
    pub lit: BTreeSet<u32>,
    /// What the address bar says for its keyword.
    hint: String,
    typing: bool,
    pictured: Option<Instant>,
}

impl Desk {
    /// What is left of it from the last time.
    pub fn kept(pages: Option<&Json>) -> Desk {
        Desk { pages: pages.map_or(vec![], |l| l.as_arr().to_vec()), ..Desk::default() }
    }
}

/// The icons of websites, for extensions that show them. Only kept if there is one.
static ICONS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);
const GLOBE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="#7a8599" stroke-width="1.6"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18"/></svg>"##;
/// The icon of a website, for `chrome-extension://…/_favicon/?pageUrl=…`: its bytes and what they are.
pub fn icon(u: &Url) -> (Vec<u8>, String) {
    let q = u.query.as_deref().unwrap_or("");
    let page = q.split('&').find_map(|p| p.strip_prefix("pageUrl=").or(p.strip_prefix("page_url="))).map(|p| String::from_utf8_lossy(&crate::net::url::percent_decode(p)).into_owned());
    let has = page.and_then(|p| ICONS.read().unwrap().as_ref()?.get(&origin(&p)).cloned());
    let made = has.and_then(|d| crate::net::data_url(&Url::parse(&d)?).ok()).and_then(|r| Some((r.body.to_vec(), r.header("content-type")?.to_string())));
    made.unwrap_or((GLOBE.into(), "image/svg+xml".into()))
}

/// Descriptions for the address bar can have tags in them that say what fits.
fn bare(t: &str) -> String {
    let (mut o, mut tag) = (String::new(), false);
    for c in t.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            c if !tag => o.push(c),
            _ => {}
        }
    }
    o.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

impl Hub {
    pub(super) fn desk(&mut self, i: usize, group: &str, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        match (group, name) {
            ("downloads", _) => self.downloads(i, name, a, env),
            ("notifications", _) => self.notes(i, name, a, env),
            ("omnibox", "setDefaultSuggestion") => {
                self.items[i].desk.hint = bare(o.s("description"));
                DONE
            }
            ("omnibox", "suggest") => {
                let l = a.get(1).map_or(&[][..], Json::as_arr).iter().take(8).map(|s| obj! {"text": s.s("content"), "label": bare(s.s("description"))}).collect::<Vec<_>>();
                if self.items[i].desk.typing {
                    env.suggest(o.as_f64().unwrap_or(0.) as u32, l.into());
                }
                DONE
            }
            ("declarativeContent", _) => {
                let ids: Option<Vec<String>> = if let Json::Arr(l) = o { Some(l.iter().filter_map(|t| t.as_str().map(String::from)).collect()) } else { None };
                let named = |r: &Json| ids.as_ref().is_none_or(|l| l.iter().any(|x| x == r.s("id")));
                let had = self.items[i].desk.pages.clone();
                let new = match name {
                    "getRules" => return Ok(Now(had.iter().filter(|r| named(r)).cloned().collect::<Vec<_>>().into())),
                    "removeRules" => had.into_iter().filter(|r| !named(r)).collect(),
                    "addRules" => {
                        let mut l: Vec<Json> = o.as_arr().to_vec();
                        for r in &mut l {
                            if r.s("id").is_empty() {
                                r.set("id", format!("_{}", self.number()).as_str().into());
                            }
                        }
                        let all: Vec<Json> = had.into_iter().chain(l.iter().cloned()).collect();
                        if all.len() > 1000 || all.iter().map(|r| r.to_string().len()).sum::<usize>() > 1 << 20 {
                            return Err("There are too many rules".into());
                        }
                        self.items[i].desk.pages = all;
                        self.keep(i);
                        self.light(i, &env.tabs());
                        return Ok(Now(l.into()));
                    }
                    _ => return Err(format!("chrome.declarativeContent.{name} does not exist")),
                };
                self.items[i].desk.pages = new;
                self.keep(i);
                self.light(i, &env.tabs());
                DONE
            }
            ("system", "memory.getInfo") => {
                let (free, all) = crate::system::computer_mb();
                Ok(Now(obj! {"capacity": all * 1048576., "availableCapacity": free * 1048576.}))
            }
            ("system", "cpu.getInfo") => {
                let n = std::thread::available_parallelism().map_or(1, |n| n.get());
                Ok(Now(obj! {"numOfProcessors": n as f64, "archName": std::env::consts::ARCH, "modelName": "", "features": Json::Arr(vec![]), "processors": Json::Arr(vec![]), "temperatures": Json::Arr(vec![])}))
            }
            ("system", "display.getInfo") => {
                let (w, h, k) = env.screen();
                let area = || obj! {"left": 0., "top": 0., "width": w, "height": h};
                Ok(Now(vec![obj! {"id": "0", "name": "", "isPrimary": true, "isInternal": false, "isEnabled": true, "isUnified": false, "bounds": area(), "workArea": area(), "dpiX": 96. * k, "dpiY": 96. * k, "rotation": 0., "displayZoomFactor": 1., "deviceScaleFactor": k}].into()))
            }
            ("power", "requestKeepAwake" | "releaseKeepAwake") => {
                self.awake.remove(&self.items[i].e.id);
                if name.starts_with("req") {
                    self.awake.insert(self.items[i].e.id.clone(), o.as_str() == Some("display"));
                }
                self.stay_awake()
            }
            ("power", "reportActivity") => DONE,
            _ => Err(format!("chrome.{group}.{name} does not exist in Graviton")),
        }
    }
    /// The computer stays on as long as an extension wants that.
    fn stay_awake(&self) -> Res<Got> {
        if crate::system::keep_awake(!self.awake.is_empty(), self.awake.values().any(|s| *s)) { DONE } else { Err("Graviton cannot keep this system awake.".into()) }
    }

    // ---- files that are saved

    fn downloads(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        let l = env.loads();
        let which = || o.as_f64().and_then(|n| l.iter().find(|x| x.no as f64 == n)).cloned().ok_or("Invalid download id".to_string());
        match name {
            "download" => {
                let base = Url::parse(&self.live(i).url("")).unwrap();
                let u = base.join(o.s("url")).filter(|u| u.is_http() || u.scheme == "data" || u.scheme == SCHEME && u.host == base.host).ok_or("Invalid URL")?;
                if !matches!(o.s("method"), "" | "GET") {
                    return Err("Graviton only saves what a GET request brings.".into());
                }
                // Folders are the user's business. What is left of the name goes through the same check as that of a website.
                let wish = o.s("filename");
                if wish.starts_with(['/', '\\']) || wish.split(['/', '\\']).any(|p| p == "..") || wish.contains(':') {
                    return Err("Invalid filename".into());
                }
                let r = match &*u.scheme {
                    "data" => Some(crate::net::data_url(&u)?),
                    SCHEME => Some(super::store::serve(&u, Some(&base), false)?),
                    _ => None,
                };
                let file = |t: &str| t.rsplit(['/', '\\']).next().unwrap_or("").to_string();
                let named = !file(wish).is_empty();
                let name = Some(file(wish)).filter(|_| named).unwrap_or_else(|| if u.scheme == "data" { "download".into() } else { String::from_utf8_lossy(&crate::net::url::percent_decode(&file(&u.path))).into_owned() });
                // Whoever has begun to listen in the same moment hears of this one as well.
                self.loads.get_or_insert(l);
                let url = if u.scheme == "data" { String::new() } else { u.to_string() };
                let no = env.save(Save { url, name, named, data: r.map(|r| r.body.to_vec()), by: self.items[i].e.id.clone() }).ok_or("There are too many downloads")?;
                Ok(Now((no as f64).into()))
            }
            "search" => {
                let words: Vec<String> = o.get("query").map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(str::to_lowercase)).collect();
                let fits = |j: &Json| {
                    ["id", "url", "finalUrl", "filename", "state", "paused", "mime", "exists", "danger"].iter().all(|k| o.get(k).is_none_or(|v| j.get(k) == Some(v)))
                        && words.iter().all(|w| w.strip_prefix('-').map_or_else(|| format!("{} {}", j.s("url"), j.s("filename")).to_lowercase().contains(w), |n| !format!("{} {}", j.s("url"), j.s("filename")).to_lowercase().contains(n)))
                };
                let mut v: Vec<Json> = l.iter().map(Loaded::json).filter(fits).collect();
                let order = o.get("orderBy").map_or(&[][..], Json::as_arr).first().and_then(Json::as_str).unwrap_or("");
                if order.contains("startTime") {
                    v.sort_by(|a, b| a.s("startTime").cmp(b.s("startTime")));
                    if order.starts_with('-') {
                        v.reverse();
                    }
                }
                match o.get("limit").and_then(Json::as_f64) {
                    Some(n) if n > 0. => v.truncate(n as usize),
                    _ => v.truncate(1000),
                }
                Ok(Now(v.into()))
            }
            "pause" | "resume" | "cancel" => {
                let x = which()?;
                if x.state == "in_progress" || name == "resume" && x.state == "interrupted" {
                    env.load_do(match name { "pause" => "pause", "resume" => "go", _ => "cancel" }, x.no);
                } else if name != "cancel" {
                    return Err("Download must be in progress".into());
                }
                DONE
            }
            "erase" => {
                // Only the list is shorter then. What is still under way stays.
                let Got::Now(v) = self.downloads(i, "search", a, env)? else { return DONE };
                let gone: Vec<Json> = v.as_arr().iter().filter(|j| j.s("state") != "in_progress").map(|j| j.n("id").into()).collect();
                gone.iter().for_each(|n| env.load_do("forget", n.as_f64().unwrap_or(0.) as u32));
                Ok(Now(gone.into()))
            }
            "show" | "showDefaultFolder" => {
                env.load_do("show", 0);
                DONE
            }
            "setUiOptions" | "setShelfEnabled" => DONE,
            "open" | "removeFile" | "acceptDanger" => Err("Only the user can do this in Graviton.".into()),
            "getFileIcon" => Err("Graviton has no icons for files.".into()),
            _ => Err(format!("chrome.downloads.{name} does not exist")),
        }
    }
    /// Whether an extension wants to know what becomes of downloads.
    pub fn hears_loads(&self) -> bool {
        self.loads.is_some()
    }
    /// Tells what has become of them since the last time.
    pub fn loads(&mut self, env: &mut dyn Env) {
        let new = env.loads();
        let Some(old) = self.loads.replace(new.clone()) else { return };
        for x in &new {
            // A small one is complete before anybody has looked. Extensions still wait for the change.
            let fresh = Loaded { state: "in_progress", error: String::new(), ..x.clone() };
            let o = old.iter().find(|o| o.no == x.no).unwrap_or_else(|| {
                self.fire_may("downloads", "downloads.onCreated", &format!("[{}]", fresh.json()), env);
                &fresh
            });
            let (a, b) = (o.json(), x.json());
            let mut d = obj! {"id": x.no as f64};
            let mut any = false;
            for k in ["url", "finalUrl", "filename", "mime", "state", "paused", "canResume", "error", "fileSize", "totalBytes", "exists"] {
                if a.get(k) != b.get(k) {
                    let side = |j: &Json| j.get(k).cloned();
                    d.set(k, Json::Obj([("previous", side(&a)), ("current", side(&b))].into_iter().filter_map(|(n, v)| Some((n.to_string(), v?))).collect()));
                    any = true;
                }
            }
            if any {
                self.fire_may("downloads", "downloads.onChanged", &format!("[{d}]"), env);
            }
        }
        for o in old.iter().filter(|o| !new.iter().any(|x| x.no == o.no)) {
            // The list forgets at once what somebody has stopped.
            if o.state == "in_progress" {
                let d = obj! {"id": o.no as f64, "state": obj! {"previous": o.state, "current": "interrupted"}, "error": obj! {"current": "USER_CANCELED"}};
                self.fire_may("downloads", "downloads.onChanged", &format!("[{d}]"), env);
            }
            self.fire_may("downloads", "downloads.onErased", &format!("[{}]", o.no), env);
        }
    }

    // ---- news for the user

    fn notes(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let which = first(a).as_str().unwrap_or("").to_string();
        if which.len() > 500 {
            return Err("The notification's ID should not be longer than 500 characters.".into());
        }
        Ok(Now(match name {
            "create" | "update" => {
                let o = a.get(1).unwrap_or(&Json::Null);
                let had = self.items[i].notes.contains(&which);
                if name == "update" && !had {
                    return Ok(Now(false.into()));
                }
                if name == "create" && (o.s("title").is_empty() || o.get("message").is_none()) {
                    return Err("Some of the required properties are missing: type, iconUrl, title and message.".into());
                }
                let no = if which.is_empty() { format!("n{}", self.number()) } else { which };
                let who = self.live(i).m.name.clone();
                let mut text = if o.s("title").is_empty() { who } else { format!("{who}: {}", o.s("title")) };
                let items = o.get("items").map_or(&[][..], Json::as_arr).iter().map(|x| format!("{} {}", x.s("title"), x.s("message")));
                for t in [o.s("message").to_string()].into_iter().chain(items).filter(|t| !t.trim().is_empty()) {
                    text += &format!("\n{t}");
                }
                let buttons = o.get("buttons").map_or(&[][..], Json::as_arr).iter().take(2).map(|b| b.s("title").chars().take(40).collect()).collect();
                env.note(Notice { ext: self.items[i].e.id.clone(), no: no.clone(), text: text.chars().take(600).collect(), buttons, stays: o.b("requireInteraction") });
                let l = &mut self.items[i].notes;
                if !l.contains(&no) {
                    l.push(no.clone());
                }
                if l.len() > 200 {
                    l.remove(0);
                }
                if name == "create" { no.as_str().into() } else { true.into() }
            }
            "clear" => {
                let l = &mut self.items[i].notes;
                let n = l.len();
                l.retain(|x| *x != which);
                let had = l.len() < n;
                if had {
                    env.unnote(&self.items[i].e.id, &which);
                }
                had.into()
            }
            "getAll" => Json::Obj(self.items[i].notes.iter().map(|n| (n.clone(), true.into())).collect()),
            "getPermissionLevel" => "granted".into(),
            _ => return Err(format!("chrome.notifications.{name} does not exist")),
        }))
    }
    /// The user has done something with a notice: clicked on it, or on one of its buttons, or closed it. Or it has gone by
    /// itself.
    pub fn noted(&mut self, id: &str, no: &str, what: &str, button: usize, env: &mut dyn Env) {
        let Some(i) = self.find(id).filter(|i| self.items[*i].live.is_some() && self.items[*i].notes.iter().any(|n| n == no)) else { return };
        let q = Json::from(no);
        match what {
            "click" => self.fire(i, "notifications.onClicked", &format!("[{q}]"), env),
            "button" => self.fire(i, "notifications.onButtonClicked", &format!("[{q},{button}]"), env),
            _ => {
                self.items[i].notes.retain(|n| n != no);
                self.fire(i, "notifications.onClosed", &format!("[{q},{}]", what == "close"), env);
            }
        }
    }

    // ---- the address bar, and new tabs

    /// The words that hand what follows to an extension, for the address bar.
    pub fn words(&self) -> Json {
        self.items.iter().filter_map(|x| {
            let l = x.live.as_ref().filter(|l| l.answers())?;
            Some(obj! {"word": l.m.keyword.as_str(), "id": l.id.as_str(), "name": l.m.name.as_str(), "hint": x.desk.hint.as_str()})
        }).collect::<Vec<_>>().into()
    }
    /// The extension that something in the address bar is for, and what it gets.
    fn worded(&self, t: &str) -> Option<(usize, String)> {
        let (w, rest) = t.trim_start().split_once(' ')?;
        let i = self.items.iter().position(|x| x.live.as_ref().is_some_and(|l| l.answers() && l.m.keyword.eq_ignore_ascii_case(w)))?;
        Some((i, rest.trim().to_string()))
    }
    /// Somebody types into the address bar. `no` comes back with the suggestions.
    pub fn typed(&mut self, t: &str, no: u32, env: &mut dyn Env) {
        let at = self.worded(t);
        for i in 0..self.items.len() {
            if self.items[i].desk.typing && at.as_ref().is_none_or(|a| a.0 != i) {
                self.items[i].desk.typing = false;
                self.fire(i, "omnibox.onInputCancelled", "[]", env);
            }
        }
        if let Some((i, text)) = at {
            if !std::mem::replace(&mut self.items[i].desk.typing, true) {
                self.fire(i, "omnibox.onInputStarted", "[]", env);
            }
            self.fire(i, "omnibox.onInputChanged", &format!("[{},{no}]", Json::from(text.as_str())), env);
        }
    }
    /// Whether what has been entered into the address bar is for an extension, which gets it then.
    pub fn entered(&mut self, t: &str, new: bool, env: &mut dyn Env) -> Option<String> {
        let (i, text) = self.worded(t)?;
        self.items[i].desk.typing = false;
        let how = if new { "newForegroundTab" } else { "currentTab" };
        self.fire(i, "omnibox.onInputEntered", &format!("[{},\"{how}\"]", Json::from(text.as_str())), env);
        Some(self.items[i].e.id.clone())
    }
    /// What new tabs show, if an extension has something else for them. The one that came last wins.
    pub fn new_tab(&self) -> Option<String> {
        self.items.iter().rev().filter_map(|x| x.live.as_ref()).find(|l| !l.m.new_tab.is_empty() && l.may("chrome_url_overrides")).map(|l| l.url(&l.m.new_tab))
    }

    // ---- pictures, buttons and icons

    /// `tabs.captureVisibleTab`
    pub(super) fn picture(&mut self, i: usize, who: Who, id: f64, env: &mut dyn Env) -> Res<Got> {
        let t = env.tabs().into_iter().find(|t| t.active).ok_or("There is no tab")?;
        // A page of its own shows nothing that it does not know.
        if !self.reaches(i, &t) && !t.here.starts_with(&self.live(i).url("")) {
            return Err("Either the '<all_urls>' or 'activeTab' permission is required.".into());
        }
        if self.items[i].desk.pictured.is_some_and(|t| t.elapsed() < PICTURES) {
            return Err("This request exceeds the MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND quota.".into());
        }
        self.items[i].desk.pictured = Some(Instant::now());
        let b = env.picture().ok_or("The page has not been drawn yet.")?;
        env.later(who, id, Box::new(move || Json::from(format!("data:image/png;base64,{}", crate::page::js::base64(&encode_png(&b))).as_str())));
        Ok(Later)
    }
    /// Looks on which tabs the button of an extension is of use.
    fn light(&mut self, i: usize, l: &[Tab]) {
        let rules: Vec<Vec<Leads>> = self.items[i].desk.pages.iter().map(|r| r.get("conditions").map_or(&[][..], Json::as_arr).iter().map(|c| Leads::read(c.get("pageUrl").unwrap_or(&Json::Null))).collect()).collect();
        let on: BTreeSet<u32> = l.iter().filter(|t| rules.iter().flatten().any(|c| Url::parse(&t.url).is_some_and(|u| c.fits(&u)))).map(|t| t.id).collect();
        if on == self.items[i].desk.lit {
            return;
        }
        self.items[i].desk.lit = on;
        self.changed = true;
    }
    /// The tabs are not the same any more.
    pub(super) fn desks(&mut self, l: &[Tab]) {
        for i in 0..self.items.len() {
            if self.items[i].live.is_some() && !(self.items[i].desk.pages.is_empty() && self.items[i].desk.lit.is_empty()) {
                self.light(i, l);
            }
        }
        let wants = self.items.iter().any(|x| x.live.as_ref().is_some_and(|l| l.may("favicon")));
        if wants {
            let mut k = ICONS.write().unwrap();
            let k = k.get_or_insert_default();
            for t in l.iter().filter(|t| t.icon.starts_with("data:") && !t.here.is_empty()) {
                if k.len() < 500 && k.get(&origin(&t.here)) != Some(&t.icon) {
                    k.insert(origin(&t.here), t.icon.clone());
                }
            }
        } else if ICONS.read().unwrap().is_some() {
            *ICONS.write().unwrap() = None;
        }
    }
    /// See `attend`.
    pub(super) fn desk_turn(&mut self, env: &mut dyn Env) {
        let on = ["onCreated", "onChanged", "onErased"].iter().any(|k| self.wanted(&format!("downloads.{k}")));
        if on != self.loads.is_some() {
            self.loads = on.then(|| env.loads());
        }
        let n = self.awake.len();
        let live: Vec<String> = self.items.iter().filter(|x| x.live.is_some()).map(|x| x.e.id.clone()).collect();
        self.awake.retain(|a, _| live.contains(a));
        if self.awake.len() != n {
            let _ = self.stay_awake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::hub::tests::Set;
    use super::*;
    use crate::page::ext::Kind;

    /// While the next page is on its way the one before is still there, with all that is on it.
    #[test]
    fn a_page_on_its_way_is_not_there_yet() {
        let mut s = Set::new(r#""background": {"service_worker": "bg.js"}, "permissions": ["storage", "scripting"], "host_permissions": ["https://a.hub.test/*"]"#, &[("bg.js", "")]);
        let w = s.back(&[]);
        let t = |s: &mut Set| s.call(w, "tabs.get", "[1]").unwrap();
        assert_eq!((t(&mut s).s("url"), t(&mut s).s("title")), ("https://a.hub.test/x", "A"));
        // From a bank to where the extension may see something, and it is not allowed to know the bank.
        (s.1.tabs[0].here, s.1.tabs[0].title, s.1.tabs[0].icon) = ("https://bank.test/".into(), "Your money".into(), "data:bank".into());
        let j = t(&mut s);
        assert_eq!((j.s("url"), j.s("title"), j.get("favIconUrl")), ("https://a.hub.test/x", "https://a.hub.test/x", None));
        assert!(s.call(w, "tabs.captureVisibleTab", "[]").unwrap_err().contains("permission"));
        assert_eq!(s.call(w, "tabs.query", r#"[{"title":"Your*"}]"#).unwrap().as_arr().len(), 0);
        assert!(s.call(w, "scripting.executeScript", r#"[{"target":{"tabId":1},"code":"1"}]"#).unwrap_err().contains("Cannot access"));
        // A script there is one of the bank, whatever it says.
        s.page((10, 3), "https://a.hub.test/x", Kind::Content);
        assert_eq!(s.end((10, 3)), ("https://bank.test".into(), "https://bank.test/".into()));
        // The other way round it may see what is there, but not where that goes.
        (s.1.tabs[0].here, s.1.tabs[0].url, s.1.tabs[0].title) = ("https://a.hub.test/x".into(), "https://bank.test/".into(), "A".into());
        let j = t(&mut s);
        assert_eq!((j.get("url"), j.s("title")), (None, "A"));
        s.1.tabs[0].title.clear();
        assert_eq!(t(&mut s).get("title"), None);
        assert!(s.call(w, "tabs.captureVisibleTab", "[]").is_ok());
    }
    #[test]
    fn a_word_in_the_address_bar_has_to_be_agreed_to() {
        use super::super::{folder, store::Agreed};
        let m = |w: &str| folder::manifest(&format!(r#"{{"manifest_version": 3, "name": "T", "version": "1", "omnibox": {{"keyword": "{w}"}}}}"#), "x", |_| None).unwrap();
        assert!(m("go").wants()[0].contains("\u{201c}go\u{201d}"), "{:?}", m("go").wants());
        assert!(Agreed::to(&m("go")).covers(&m("go")) && !Agreed::to(&m("go")).covers(&m("how")));
    }

    const M: &str = r#""background": {"service_worker": "bg.js"}, "permissions": ["downloads", "notifications", "declarativeContent", "favicon", "system.cpu", "system.memory", "system.display"], "action": {},
        "host_permissions": ["https://a.hub.test/*"], "omnibox": {"keyword": "go"}, "chrome_url_overrides": {"newtab": "new.html"}"#;
    fn set() -> Set {
        Set::new(M, &[("bg.js", ""), ("new.html", ""), ("file.txt", "abc")])
    }
    fn events(s: &mut Set, w: Who) -> Vec<(String, String)> {
        s.1.news().into_iter().filter(|n| n.0 == w).map(|n| (n.1.s("event").to_string(), n.1.get("args").unwrap().to_string())).collect()
    }

    #[test]
    fn files() {
        let mut s = set();
        let w = s.back(&["downloads.onCreated", "downloads.onChanged", "downloads.onErased"]);
        s.0.turn(&mut s.1);
        assert!(s.0.hears_loads());
        for bad in [r#"{"url":"file:///etc/passwd"}"#, r#"{"url":"https://x.test/","filename":"../x"}"#, r#"{"url":"https://x.test/","filename":"/x"}"#, r#"{"url":"https://x.test/","filename":"C:\\x"}"#, r#"{"url":"https://x.test/","method":"POST"}"#, r#"{"url":"chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/x"}"#, r#"{"url":"graviton://settings/"}"#] {
            assert!(s.call(w, "downloads.download", &format!("[{bad}]")).is_err(), "{bad}");
        }
        assert_eq!(s.call(w, "downloads.download", r#"[{"url":"https://x.test/a%20b.zip?q"}]"#).unwrap(), 1f64.into());
        s.call(w, "downloads.download", r#"[{"url":"data:text/plain,hi","filename":"in/hi.txt"}]"#).unwrap();
        s.call(w, "downloads.download", r#"[{"url":"file.txt"}]"#).unwrap();
        let l: Vec<_> = s.1.saves.iter().map(|x| (&*x.url, &*x.name, x.data.as_deref())).collect();
        assert_eq!(l[..2], [("https://x.test/a%20b.zip?q", "a b.zip", None), ("", "hi.txt", Some(&b"hi"[..]))]);
        assert_eq!((l[2].1, l[2].2), ("file.txt", Some(&b"abc"[..])));
        s.0.loads(&mut s.1);
        assert_eq!(events(&mut s, w).iter().filter(|e| e.0 == "downloads.onCreated").count(), 3);
        s.1.files[0].state = "complete";
        s.0.loads(&mut s.1);
        assert_eq!(events(&mut s, w), [("downloads.onChanged".to_string(), r#"[{"id":1,"state":{"previous":"in_progress","current":"complete"}}]"#.to_string())]);
        assert_eq!(s.call(w, "downloads.search", r#"[{"state":"complete"}]"#).unwrap().as_arr().len(), 1);
        assert_eq!(s.call(w, "downloads.erase", r#"[{}]"#).unwrap().to_string(), "[1]");
        assert!(s.call(w, "downloads.open", "[1]").is_err());
        s.page((10, 1), "https://a.hub.test/x", Kind::Content);
        assert!(s.call((10, 1), "downloads.search", "[{}]").is_err());
    }

    #[test]
    fn words_and_notices() {
        let mut s = set();
        let w = s.back(&["omnibox.onInputStarted", "omnibox.onInputChanged", "omnibox.onInputEntered", "omnibox.onInputCancelled", "notifications.onClicked", "notifications.onButtonClicked", "notifications.onClosed"]);
        s.1.news();
        s.0.typed("go fish", 4, &mut s.1);
        s.0.typed("go fishing", 5, &mut s.1);
        s.call(w, "omnibox.suggest", r#"[5,[{"content":"x","description":"<match>a</match> &amp; b"}]]"#).unwrap();
        assert_eq!(s.1.words, [(5, r#"[{"text":"x","label":"a & b"}]"#.to_string())]);
        s.0.typed("gone", 6, &mut s.1);
        assert!(s.0.entered("gone fishing", false, &mut s.1).is_none() && s.0.entered("GO home", true, &mut s.1).is_some());
        s.1.news();
        s.0.typed("go fish", 7, &mut s.1);
        s.0.typed("x", 8, &mut s.1);
        assert_eq!(events(&mut s, w).iter().map(|e| &e.0[8..]).collect::<Vec<_>>(), ["onInputStarted", "onInputChanged", "onInputCancelled"]);
        assert!(s.0.new_tab().unwrap().ends_with("/new.html"));

        assert_eq!(s.call(w, "notifications.create", r#"["a",{"title":"T","message":"M","buttons":[{"title":"Yes"}]}]"#).unwrap(), "a".into());
        assert_eq!((s.1.notes[0].text.as_str(), s.1.notes[0].buttons.len()), ("T: T\nM", 1));
        let id = s.2.clone();
        s.1.news();
        for (what, no) in [("click", "a"), ("button", "a"), ("click", "b"), ("close", "a"), ("click", "a")] {
            s.0.noted(&id, no, what, 0, &mut s.1);
        }
        assert_eq!(events(&mut s, w), [("onClicked", r#"["a"]"#), ("onButtonClicked", r#"["a",0]"#), ("onClosed", r#"["a",true]"#)].map(|e| (format!("notifications.{}", e.0), e.1.to_string())));
    }

    #[test]
    fn buttons_pictures_and_icons() {
        let mut s = set();
        let w = s.back(&[]);
        s.call(w, "action.disable", "[null]").unwrap();
        s.call(w, "declarativeContent.addRules", r#"[[{"conditions":[{"pageUrl":{"hostSuffix":"b.hub.test","schemes":["https"]}}],"actions":[{}]}]]"#).unwrap();
        let on = |s: &Set, t: u32| s.0.buttons(t).as_arr()[0].b("on");
        assert_eq!((on(&s, 1), on(&s, 2)), (false, true));
        // Whoever asks does not hear it: that would tell the address of every tab, bit by bit.
        assert_eq!(s.call(w, "action.isEnabled", "[2]").unwrap(), false.into());
        // What it says itself about a tab counts more.
        s.call(w, "action.disable", "[2]").unwrap();
        assert!(!on(&s, 2));
        s.call(w, "action.enable", "[2]").unwrap();
        assert!(on(&s, 2) && s.call(w, "action.isEnabled", "[2]").unwrap() == true.into());
        s.0.items[0].faces.clear();
        s.1.tabs[1].url = "https://a.hub.test/".into();
        s.0.look(&mut s.1);
        assert!(!on(&s, 2));
        // Only of pages that it may see.
        assert!(s.call(w, "tabs.captureVisibleTab", "[]").unwrap().as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(s.call(w, "tabs.captureVisibleTab", "[]").unwrap_err().contains("quota"));
        s.0.items[0].desk.pictured = None;
        s.1.tabs[0].url = "https://other.test/".into();
        assert!(s.call(w, "tabs.captureVisibleTab", "[]").unwrap_err().contains("permission"));
        s.1.tabs[1].icon = "data:image/png;base64,AAAA".into();
        s.0.look(&mut s.1);
        let u = |p: &str| Url::parse(&format!("chrome-extension://{}/_favicon/?pageUrl={p}&size=32", s.2)).unwrap();
        assert_eq!((icon(&u("https%3A%2F%2Fa.hub.test%2Fzz")).1.as_str(), icon(&u("https://none.test")).1.as_str()), ("image/png", "image/svg+xml"));
        assert_eq!(s.call(w, "system.display.getInfo", "[]").unwrap().as_arr()[0].get("bounds").unwrap().n("width"), 1920.);
        assert!(s.call(w, "power.requestKeepAwake", "[\"system\"]").is_err());
        assert_eq!((iso(0.), iso(1_798_450_201_007.)), ("1970-01-01T00:00:00.000Z".to_string(), "2026-12-28T09:30:01.007Z".to_string()));
    }
}
