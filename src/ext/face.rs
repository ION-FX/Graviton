//! What people see of an extension: its button, and what it adds to menus.
use super::hub::Got::Now;
use super::hub::{Env, Got, Hub, Res, Tab, DONE};
use super::manifest;
use super::pattern::{self, Pattern};
use crate::gfx::Bitmap;
use crate::json::Json;
use crate::net::url::Url;
use crate::obj;

/// How the button is. What is not there is as in general, or as in the manifest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    title: Option<String>,
    badge: Option<String>,
    color: Option<[u8; 4]>,
    ink: Option<[u8; 4]>,
    popup: Option<String>,
    /// A `data:` address.
    icon: Option<String>,
    on: Option<bool>,
}
impl Face {
}
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// A number or a text.
    id: Json,
    parent: Json,
    title: String,
    kind: String,
    contexts: Vec<String>,
    pages: Vec<String>,
    targets: Vec<String>,
    checked: bool,
    on: bool,
    shown: bool,
}
/// Where a menu is opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    pub page: String,
    pub link: String,
    pub img: String,
    pub text: String,
    pub editable: bool,
}

const RED: [u8; 4] = [217, 0, 0, 255];
const WHITE: [u8; 4] = [255; 4];
const KINDS: [&str; 4] = ["normal", "checkbox", "radio", "separator"];

fn color(j: Option<&Json>) -> Res<[u8; 4]> {
    let bad = || "The color specification could not be parsed.".to_string();
    match j {
        Some(Json::Arr(l)) if l.len() == 4 => {
            let v: Vec<u8> = l.iter().filter_map(|n| n.as_f64().map(|n| n as u8)).collect();
            v.try_into().map_err(|_| bad())
        }
        Some(Json::Str(s)) => crate::page::canvas2d::css_color(s).map(|c| [c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8)).ok_or_else(bad),
        _ => Err(bad()),
    }
}
fn css(c: [u8; 4]) -> String {
    format!("rgba({}, {}, {}, {:.3})", c[0], c[1], c[2], c[3] as f32 / 255.)
}
fn numbers(c: [u8; 4]) -> Json {
    c.iter().map(|n| Json::from(*n as f64)).collect::<Vec<_>>().into()
}
/// A picture that a canvas has made: `{width, height, data}` with the bytes of its colours in base64.
fn drawn(j: &Json) -> Option<String> {
    let (w, h) = (j.n("width") as usize, j.n("height") as usize);
    let b = crate::net::base64_decode(j.s("data").as_bytes());
    if w == 0 || h == 0 || w > 1024 || h > 1024 || b.len() != w * h * 4 {
        return None;
    }
    let px = b.chunks_exact(4).map(|p| {
        let k = |c: u8| c as u32 * p[3] as u32 / 255;
        (p[3] as u32) << 24 | k(p[0]) << 16 | k(p[1]) << 8 | k(p[2])
    });
    let b = crate::gfx::image::encode_png(&Bitmap { w: w as i32, h: h as i32, px: px.collect(), solid: false });
    Some(format!("data:image/png;base64,{}", crate::page::js::base64(&b)))
}
/// Out of pictures of several sizes, the one that suits a button best.
fn best(l: &[(String, Json)]) -> Option<&Json> {
    let size = |k: &str| k.parse::<u32>().unwrap_or(0);
    l.iter().filter(|p| size(&p.0) >= 32).min_by_key(|p| size(&p.0)).or(l.iter().max_by_key(|p| size(&p.0))).map(|p| &p.1)
}

impl Menu {
    pub fn read(j: &Json) -> Option<Menu> {
        let l = |k: &str| j.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect::<Vec<_>>();
        let mut contexts = l("contexts");
        if contexts.is_empty() {
            contexts = vec![j.get("contexts").and_then(Json::as_str).unwrap_or("page").into()];
        }
        let kind = Some(j.s("type")).filter(|k| !k.is_empty()).unwrap_or("normal").to_string();
        let yes = |k: &str| j.get(k).and_then(Json::as_bool).unwrap_or(true);
        let id = j.get("id").filter(|i| matches!(i, Json::Num(_)) || i.as_str().is_some_and(|t| !t.is_empty()))?.clone();
        Some(Menu { id, parent: j.get("parentId").cloned().unwrap_or(Json::Null), title: j.s("title").into(), kind: if KINDS.contains(&&*kind) { kind } else { return None }, contexts, pages: l("documentUrlPatterns"), targets: l("targetUrlPatterns"), checked: j.b("checked"), on: yes("enabled"), shown: yes("visible") })
    }
    pub fn write(&self) -> Json {
        let l = |l: &[String]| Json::from(l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>());
        let mut j = obj! {"id": self.id.clone(), "title": self.title.as_str(), "type": self.kind.as_str(), "contexts": l(&self.contexts), "checked": self.checked, "enabled": self.on, "visible": self.shown};
        for (k, v) in [("documentUrlPatterns", &self.pages), ("targetUrlPatterns", &self.targets)] {
            if !v.is_empty() {
                j.set(k, l(v));
            }
        }
        if self.parent != Json::Null {
            j.set("parentId", self.parent.clone());
        }
        j
    }
    fn fits(&self, at: &Spot) -> bool {
        let any = |l: &[String], u: &str| l.is_empty() || Url::parse(u).is_some_and(|u| pattern::any(&l.iter().filter_map(|p| Pattern::parse(p).ok()).collect::<Vec<_>>(), &u));
        let plain = at.link.is_empty() && at.img.is_empty() && at.text.is_empty() && !at.editable;
        let here = self.contexts.iter().any(|c| match c.as_str() {
            "all" => true,
            "page" | "frame" => plain,
            "link" => !at.link.is_empty(),
            "image" => !at.img.is_empty(),
            "selection" => !at.text.is_empty(),
            "editable" => at.editable,
            _ => false,
        });
        let target = if at.link.is_empty() { &at.img } else { &at.link };
        self.shown && here && any(&self.pages, &at.page) && (self.targets.is_empty() || any(&self.targets, target))
    }
}

impl Hub {
    fn face(&self, i: usize, tab: u32) -> Face {
        let x = &self.items[i];
        let (a, b) = (x.faces.get(&tab).cloned().unwrap_or_default(), x.face.clone());
        Face { title: a.title.or(b.title), badge: a.badge.or(b.badge), color: a.color.or(b.color), ink: a.ink.or(b.ink), popup: a.popup.or(b.popup), icon: a.icon.or(b.icon), on: a.on.or(b.on) }
    }
    /// Whether the button can be pressed. What the extension has said about this one tab counts most, and then what
    /// `chrome.declarativeContent` says. `isEnabled` leaves that out: it would tell where all the tabs are.
    fn lit(&self, i: usize, tab: u32) -> bool {
        let x = &self.items[i];
        x.faces.get(&tab).and_then(|f| f.on).unwrap_or(x.desk.lit.contains(&tab) || x.face.on != Some(false))
    }
    /// The buttons for a tab.
    pub fn buttons(&self, tab: u32) -> Json {
        let l = self.items.iter().enumerate().filter_map(|(i, x)| {
            let l = x.live.as_ref()?;
            let (f, a) = (self.face(i, tab), l.m.action.clone()?);
            let title = f.title.filter(|t| !t.is_empty()).unwrap_or(if a.title.is_empty() { l.m.name.clone() } else { a.title });
            Some(obj! {
                "id": x.e.id.as_str(), "name": l.m.name.as_str(), "title": title, "badge": self.counted(i, tab).map(|n| n.to_string()).or(f.badge).unwrap_or_default().chars().take(6).collect::<String>(), "color": css(f.color.unwrap_or(RED)), "ink": css(f.ink.unwrap_or(WHITE)),
                "icon": f.icon.unwrap_or_else(|| self.icon_of(&x.e.id, if a.icon.is_empty() { &l.m.icon } else { &a.icon })), "on": self.lit(i, tab), "options": !l.m.options.is_empty(),
            })
        });
        l.collect::<Vec<_>>().into()
    }
    /// From now on the extension may get at this page, until it goes to another site.
    pub(super) fn lend(&mut self, i: usize, t: &Tab) {
        let id = self.items[i].e.id.clone();
        let Some(u) = Url::parse(&t.here).filter(|u| u.is_http()) else { return };
        if self.live(i).may("activeTab") {
            // Of the site that was there before, nobody may have taken it back yet.
            self.lent.retain(|l| l.0 != id || l.1 != t.id);
            self.lent.push((id, t.id, u.origin()));
        }
    }
    /// Somebody has pressed the button.
    pub fn click(&mut self, id: &str, env: &mut dyn Env) {
        let Some(i) = self.find(id).filter(|i| self.items[*i].live.is_some()) else { return };
        let l = env.tabs();
        let Some(k) = l.iter().position(|t| t.active) else { return };
        let (f, a) = (self.face(i, l[k].id), self.live(i).m.action.clone());
        let Some(a) = a.filter(|_| self.lit(i, l[k].id)) else { return };
        self.lend(i, &l[k]);
        let p = f.popup.unwrap_or(a.popup);
        if let Some(p) = self.panel_by_click(i, l[k].id) {
            env.panel(id, &p);
        } else if p.is_empty() {
            self.fire(i, "action.onClicked", &format!("[{}]", self.tab(i, &l, k)), env);
        } else {
            env.pop(id, &p);
        }
    }

    pub(super) fn action(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        if self.live(i).m.action.is_none() {
            return Err("This needs \"action\" in manifest.json".into());
        }
        let o = a.first().unwrap_or(&Json::Null);
        let tab = o.as_f64().or(o.get("tabId").and_then(Json::as_f64)).map(|t| t as u32);
        if let Some(t) = tab {
            if !env.tabs().iter().any(|x| x.id == t) {
                return Err(format!("No tab with id: {t}."));
            }
        }
        if name.starts_with("get") || name == "isEnabled" {
            let (f, m) = (tab.map_or_else(|| self.items[i].face.clone(), |t| self.face(i, t)), self.live(i).m.action.clone().unwrap());
            return Ok(Now(match name {
                "getTitle" => f.title.unwrap_or(if m.title.is_empty() { self.live(i).m.name.clone() } else { m.title }).into(),
                "getBadgeText" => f.badge.unwrap_or_default().into(),
                "getBadgeBackgroundColor" => numbers(f.color.unwrap_or(RED)),
                "getBadgeTextColor" => numbers(f.ink.unwrap_or(WHITE)),
                "getPopup" => {
                    let p = f.popup.unwrap_or(m.popup);
                    if p.is_empty() { p } else { self.live(i).url(&p) }.into()
                }
                "isEnabled" => (f.on != Some(false)).into(),
                "getUserSettings" => obj! {"isOnToolbar": true},
                _ => return Err(format!("chrome.action.{name} does not exist")),
            }));
        }
        if name == "openPopup" {
            let l = env.tabs();
            let p = l.iter().find(|t| t.active).and_then(|t| self.face(i, t.id).popup).unwrap_or(self.live(i).m.action.clone().unwrap().popup);
            if p.is_empty() {
                return Err("Extension does not have a popup on the active tab.".into());
            }
            return if env.pop(&self.items[i].e.id.clone(), &p) { DONE } else { Err("Somebody is typing. Open it when the user does something with the extension.".into()) };
        }
        let text = |k: &str| o.get(k).and_then(Json::as_str).map(String::from);
        let new = match name {
            "setIcon" => {
                let one = |j: &Json| if let Json::Obj(l) = j { best(l).cloned() } else { Some(j.clone()) };
                Some(if let Some(d) = o.get("imageData").and_then(one) {
                    drawn(&d).ok_or("The picture could not be read")?
                } else {
                    let p = o.get("path").and_then(one).and_then(|p| p.as_str().and_then(manifest::path)).ok_or("Either the path or imageData property must be specified.")?;
                    Some(self.icon_of(&self.items[i].e.id, &p)).filter(|t| !t.is_empty()).ok_or(format!("Could not load icon '{p}'."))?
                })
            }
            _ => None,
        };
        let popup = match text("popup").filter(|_| name == "setPopup") {
            Some(p) if !p.is_empty() => {
                let base = Url::parse(&self.live(i).url("")).unwrap();
                let u = base.join(&p).filter(|u| u.scheme == base.scheme && u.host == base.host).ok_or("The popup has to be a page of the extension")?;
                Some(u.path_query().trim_start_matches('/').to_string())
            }
            p => p,
        };
        let x = &mut self.items[i];
        let f = match tab {
            Some(t) => x.faces.entry(t).or_default(),
            None => &mut x.face,
        };
        match name {
            "setTitle" => f.title = text("title"),
            "setBadgeText" => f.badge = text("text"),
            "setBadgeBackgroundColor" => f.color = Some(color(o.get("color"))?),
            "setBadgeTextColor" => f.ink = Some(color(o.get("color"))?),
            "setPopup" => f.popup = popup,
            "setIcon" => f.icon = new,
            "enable" => f.on = Some(true),
            "disable" => f.on = Some(false),
            _ => return Err(format!("chrome.action.{name} does not exist")),
        }
        self.changed = true;
        DONE
    }

    // ---- menus

    pub(super) fn menu_call(&mut self, i: usize, name: &str, a: &[Json]) -> Res<Got> {
        let which = a.first().unwrap_or(&Json::Null);
        let at = |l: &[Menu], id: &Json| l.iter().position(|m| m.id == *id);
        let none = |id: &Json| format!("Cannot find menu item with id {}", id.as_str().map_or(id.to_string(), String::from));
        let mut l = self.items[i].menus.clone();
        match name {
            "create" => {
                let m = Menu::read(which).ok_or("The menu item has no id, or an unknown type")?;
                if at(&l, &m.id).is_some() {
                    return Err(format!("Cannot create item with duplicate id {}", m.id.as_str().map_or(m.id.to_string(), String::from)));
                }
                if m.kind != "separator" && m.title.is_empty() {
                    return Err("All menu items except for separators must have a title".into());
                }
                if m.parent != Json::Null && at(&l, &m.parent).is_none() {
                    return Err(none(&m.parent));
                }
                if let Some(e) = m.pages.iter().chain(&m.targets).find_map(|p| Pattern::parse(p).err()) {
                    return Err(e);
                }
                if l.len() >= 1000 {
                    return Err("There are too many menu items".into());
                }
                l.push(m);
            }
            "update" => {
                let k = at(&l, which).ok_or_else(|| none(which))?;
                let mut j = l[k].write();
                if let Some(Json::Obj(new)) = a.get(1) {
                    new.iter().filter(|(k, _)| k != "id").for_each(|(k, v)| j.set(k, v.clone()));
                }
                l[k] = Menu::read(&j).ok_or("The menu item has an unknown type")?;
            }
            "remove" => {
                at(&l, which).ok_or_else(|| none(which))?;
                let mut gone = vec![which.clone()];
                while let Some(id) = gone.pop() {
                    l.retain(|m| m.id != id);
                    gone.extend(l.iter().filter(|m| m.parent == id).map(|m| m.id.clone()));
                }
            }
            "removeAll" => l.clear(),
            _ => return Err(format!("chrome.contextMenus.{name} does not exist")),
        }
        if l != self.items[i].menus {
            self.items[i].menus = l;
            self.keep(i);
        }
        DONE
    }
    /// What extensions add to the menu of a page: `[{id, name, icon, items: [{id, title, kind, checked, on, items}]}]`.
    pub fn menus(&self, at: &Spot) -> Json {
        fn below(l: &[Menu], parent: &Json, at: &Spot) -> Vec<Json> {
            l.iter().filter(|m| m.parent == *parent && m.fits(at)).map(|m| {
                let short: String = at.text.chars().take(60).collect();
                obj! {"id": m.id.clone(), "title": m.title.replace("%s", &short).replace("&&", "\0").replace('&', "").replace('\0', "&"), "kind": m.kind.as_str(), "checked": m.checked, "on": m.on, "items": below(l, &m.id, at)}
            }).collect()
        }
        let l = self.items.iter().filter(|x| x.live.as_ref().is_some_and(|l| l.may("contextMenus"))).filter_map(|x| {
            let l = below(&x.menus, &Json::Null, at);
            (!l.is_empty()).then(|| obj! {"id": x.e.id.as_str(), "name": x.live.as_ref().unwrap().m.name.as_str(), "items": l})
        });
        l.collect::<Vec<_>>().into()
    }
    /// Somebody has chosen one of them.
    pub fn chosen(&mut self, ext: &str, id: &Json, tab: u32, at: &Spot, env: &mut dyn Env) {
        let Some(i) = self.find(ext).filter(|i| self.items[*i].live.is_some()) else { return };
        let tabs = env.tabs();
        let Some(t) = tabs.iter().position(|t| t.id == tab) else { return };
        let l = &mut self.items[i].menus;
        let Some(k) = l.iter().position(|m| m.id == *id && m.on) else { return };
        let mut j = obj! {"menuItemId": id.clone(), "editable": at.editable, "pageUrl": at.page.as_str(), "frameId": 0.};
        if l[k].parent != Json::Null {
            j.set("parentMenuItemId", l[k].parent.clone());
        }
        if !at.link.is_empty() {
            j.set("linkUrl", at.link.as_str().into());
        }
        if !at.img.is_empty() {
            j.set("srcUrl", at.img.as_str().into());
            j.set("mediaType", "image".into());
        }
        if !at.text.is_empty() {
            j.set("selectionText", at.text.as_str().into());
        }
        if l[k].kind != "normal" {
            j.set("wasChecked", l[k].checked.into());
            let on = l[k].kind == "radio" || !l[k].checked;
            if l[k].kind == "radio" {
                let p = l[k].parent.clone();
                l.iter_mut().filter(|m| m.parent == p && m.kind == "radio").for_each(|m| m.checked = false);
            }
            l[k].checked = on;
            j.set("checked", on.into());
            self.keep(i);
        }
        self.lend(i, &tabs[t]);
        self.fire(i, "contextMenus.onClicked", &format!("[{j},{}]", self.tab(i, &tabs, t)), env);
    }
}
