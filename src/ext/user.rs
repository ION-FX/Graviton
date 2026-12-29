//! `chrome.userScripts`: scripts that an extension runs for its user, who has written them or got them from somebody
//! else. They run in worlds of their own, which know nothing of the extension but how to send it a message, and only
//! on websites that the extension may see itself.
use super::hub::{first, Env, Got, Hub, Now, Res, Who, DONE};
use super::manifest::{path, At, Script, User};
use super::pattern::Pattern;
use super::store::Live;
use crate::json::{self, Json};
use crate::obj;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What an extension has set about them, as `chrome.userScripts` says it.
#[derive(Default)]
pub(super) struct Users {
    pub scripts: Vec<Json>,
    /// By their names; the one without a name is for all that have not set anything.
    pub worlds: BTreeMap<String, Json>,
}
/// So many of them can be there, and so many worlds.
const MOST: usize = 5000;
const WORLDS: usize = 100;

impl Users {
    pub(super) fn read(j: &Json) -> Users {
        let worlds = if let Some(Json::Obj(l)) = j.get("worlds") { l.iter().cloned().collect() } else { BTreeMap::new() };
        Users { scripts: j.get("scripts").map_or(vec![], |l| l.as_arr().to_vec()), worlds }
    }
    fn write(&self) -> Json {
        obj! {"scripts": self.scripts.clone(), "worlds": Json::Obj(self.worlds.iter().map(|(k, v)| (k.clone(), v.clone())).collect())}
    }
    /// Whether scripts in a world may send messages to the extension.
    fn speaks(&self, world: &str) -> bool {
        self.worlds.get(world).or(self.worlds.get("")).is_some_and(|w| w.b("messaging"))
    }
    /// Whether those in any world may.
    pub(super) fn speak(&self) -> bool {
        self.worlds.values().any(|w| w.b("messaging"))
    }
    /// The scripts as pages get them.
    pub(super) fn made(&self) -> Vec<Script> {
        self.scripts.iter().filter_map(|s| self.script(s).ok()).collect()
    }
    fn world(&self, j: &Json) -> Res<User> {
        let world = j.s("worldId").to_string();
        if world.starts_with('_') || world.len() > 256 || world.contains('\n') {
            return Err("World IDs beginning with '_' are reserved.".into());
        }
        Ok(User { messages: self.speaks(&world), world, code: code(j)? })
    }
    fn script(&self, j: &Json) -> Res<Script> {
        let id = j.s("id");
        if id.is_empty() || id.starts_with('_') {
            return Err("Script's ID must not be empty, and must not start with '_'".into());
        }
        let texts = |k: &str| j.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect::<Vec<_>>();
        let patterns = |k: &str| texts(k).iter().map(|t| Pattern::parse(t).map_err(|e| format!("Script with ID '{id}' has an invalid value for {k}: {e}"))).collect::<Res<Vec<_>>>();
        let s = Script {
            id: id.into(), matches: patterns("matches")?, not: patterns("excludeMatches")?, globs: texts("includeGlobs"), not_globs: texts("excludeGlobs"), js: vec![], css: vec![],
            at: match j.s("runAt") {
                "document_start" => At::Start,
                "document_end" => At::End,
                "" | "document_idle" => At::Idle,
                t => return Err(format!("\"{t}\" is not one of document_start, document_end and document_idle")),
            },
            frames: j.b("allFrames"), blank: false, main: main(j)?, user: Some(self.world(j)?),
        };
        if s.matches.is_empty() && s.globs.is_empty() {
            return Err(format!("User script with ID '{id}' must specify at least one of matches and includeGlobs."));
        }
        if s.user.as_ref().is_some_and(|u| u.code.is_empty()) {
            return Err(format!("User script with ID '{id}' must specify at least one js source."));
        }
        Ok(s)
    }
}
fn main(j: &Json) -> Res<bool> {
    match j.s("world") {
        "" | "USER_SCRIPT" => Ok(false),
        "MAIN" => Ok(true),
        t => Err(format!("\"{t}\" is not one of MAIN and USER_SCRIPT")),
    }
}
/// Files, and texts with nothing in front.
fn code(j: &Json) -> Res<Vec<(String, Option<Arc<str>>)>> {
    j.get("js").map_or(&[][..], Json::as_arr).iter().map(|s| match (s.get("code").and_then(Json::as_str), s.get("file").and_then(Json::as_str)) {
        (Some(c), None) => Ok((String::new(), Some(c.into()))),
        (None, Some(f)) => Ok((path(f).ok_or(format!("Could not load file: '{f}'."))?, None)),
        _ => Err("Exactly one of 'code' and 'file' must be specified as a js source.".into()),
    }).collect()
}
impl Live {
    /// What is to run, with addresses for errors.
    pub(super) fn sources(&self, id: &str, u: &User) -> Vec<(String, Arc<str>)> {
        u.code.iter().filter_map(|(f, t)| match t {
            Some(t) => Some((self.url(&format!("user script {id}")), t.clone())),
            None => Some((self.url(f), self.source(f)?)),
        }).collect()
    }
}

impl Hub {
    pub(super) fn users_read(&mut self, i: usize) {
        let t = std::fs::read_to_string(self.shelf.place(&self.items[i].e.id, "user.json")).ok();
        self.items[i].users = Users::read(&t.and_then(|t| json::parse(&t)).unwrap_or(Json::Null));
    }
    fn users_keep(&self, i: usize) {
        crate::shell::settings::write(&self.shelf.place(&self.items[i].e.id, "user.json"), &self.items[i].users.write().to_string());
    }
    /// A new version puts them there again itself.
    pub(super) fn users_new(&mut self, i: usize) {
        if !self.items[i].users.scripts.is_empty() || !self.items[i].users.worlds.is_empty() {
            self.items[i].users = Users::default();
            self.users_keep(i);
        }
    }
    pub(super) fn user_scripts(&mut self, i: usize, who: Who, id: f64, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a).clone();
        let ids: Option<Vec<String>> = o.get("ids").map(|l| l.as_arr().iter().filter_map(|t| t.as_str().map(String::from)).collect());
        let named = |s: &Json| ids.as_ref().is_none_or(|l| l.iter().any(|x| x == s.s("id")));
        match name {
            "getScripts" => return Ok(Now(self.items[i].users.scripts.iter().filter(|s| named(s)).cloned().collect::<Vec<_>>().into())),
            "getWorldConfigurations" => return Ok(Now(self.items[i].users.worlds.values().cloned().collect::<Vec<_>>().into())),
            "register" | "update" => {
                let mut l = self.items[i].users.scripts.clone();
                for s in o.as_arr() {
                    let at = l.iter().position(|x| x.s("id") == s.s("id"));
                    let new = match (name, at) {
                        ("register", None) => s.clone(),
                        ("update", Some(k)) => {
                            let (mut old, Json::Obj(new)) = (l.remove(k), s) else { return Err("A script has to be an object".into()) };
                            new.iter().for_each(|(k, v)| old.set(k, v.clone()));
                            old
                        }
                        (_, None) => return Err(format!("User script with ID '{}' does not exist or is not fully registered", s.s("id"))),
                        _ => return Err(format!("Duplicate script ID '{}'", s.s("id"))),
                    };
                    let read = self.items[i].users.script(&new)?;
                    if let Some(f) = read.user.iter().flat_map(|u| &u.code).find(|c| c.1.is_none() && self.live(i).file(&c.0).is_none()) {
                        return Err(format!("Could not load file: '{}'.", f.0));
                    }
                    l.push(new);
                }
                if l.len() > MOST {
                    return Err(format!("There can be no more than {MOST} user scripts"));
                }
                self.items[i].users.scripts = l;
            }
            "unregister" => {
                if let Some(id) = ids.iter().flatten().find(|id| !self.items[i].users.scripts.iter().any(|s| s.s("id") == **id)) {
                    return Err(format!("Nonexistent script ID '{id}'"));
                }
                self.items[i].users.scripts.retain(|s| !named(s));
            }
            "configureWorld" => {
                let w = self.items[i].users.world(&o)?.world;
                let l = &mut self.items[i].users.worlds;
                if l.len() >= WORLDS && !l.contains_key(&w) {
                    return Err(format!("There can be no more than {WORLDS} worlds"));
                }
                l.insert(w, o);
            }
            "resetWorldConfiguration" => _ = self.items[i].users.worlds.remove(o.as_str().unwrap_or("")),
            "execute" => {
                let u = self.items[i].users.world(&o)?;
                if u.code.is_empty() {
                    return Err("User script must specify at least one js source.".into());
                }
                let js = self.live(i).sources("that runs once", &u);
                if js.len() < u.code.len() {
                    return Err("Could not load a file of the user script.".into());
                }
                let main = main(&o)?;
                return self.shoot(i, (who, id), &o, |s| (s.main, s.js, s.user) = (main, js, Some((u.world, u.messages))), env);
            }
            _ => return Err(format!("chrome.userScripts.{name} does not exist")),
        }
        self.users_keep(i);
        self.regrant(i)?;
        DONE
    }
}

#[cfg(test)]
mod tests {
    use super::super::hub::tests::Set;
    use super::*;
    use crate::net::url::Url;
    use crate::page::ext::Kind;

    const M: &str = r#""background": {"service_worker": "bg.js"}, "permissions": ["userScripts", "scripting"], "host_permissions": ["https://a.hub.test/*"]"#;

    #[test]
    fn scripts_of_users() {
        let mut s = Set::new(M, &[("bg.js", ""), ("lib.js", "1")]);
        let w = s.back(&["runtime.onUserScriptMessage", "runtime.onMessage"]);
        let u = |t: &str| Url::parse(t).unwrap();
        let gets = |s: &Set, t: &str| s.0.items[0].live.as_ref().unwrap().at(&u(t)).map_or(vec![], |p| p.parts);
        s.call(w, "userScripts.register", r#"[[{"id":"one","matches":["*://*/*"],"js":[{"file":"lib.js"},{"code":"go()"}],"runAt":"document_start"},{"id":"two","includeGlobs":["*/two*"],"world":"MAIN","js":[{"code":"2"}]}]]"#).unwrap();
        let l = gets(&s, "https://a.hub.test/two");
        assert_eq!(l.iter().map(|p| (p.main, p.at, p.js.iter().map(|j| &*j.1).collect::<Vec<_>>(), p.user.clone())).collect::<Vec<_>>(), [
            (false, At::Start, vec!["1", "go()"], Some((String::new(), false))), (true, At::Idle, vec!["2"], Some((String::new(), false))),
        ]);
        // What the script says does not matter where the extension itself may do nothing.
        assert!(gets(&s, "https://b.hub.test/two").is_empty());
        // Neither does it for those that `chrome.scripting` adds.
        s.call(w, "scripting.registerContentScripts", r#"[[{"id":"x","matches":["<all_urls>"],"js":["lib.js"]}]]"#).unwrap();
        assert_eq!((gets(&s, "https://a.hub.test/").len(), gets(&s, "https://b.hub.test/").len()), (2, 0));
        for bad in [r#"[[{"id":"one","matches":["*://*/*"],"js":[{"code":""}]}]]"#, r#"[[{"id":"3","js":[{"code":""}]}]]"#, r#"[[{"id":"3","matches":["*://*/*"],"js":[]}]]"#, r#"[[{"id":"3","matches":["*://*/*"],"js":[{"file":"../x.js"}]}]]"#, r#"[[{"id":"3","matches":["*://*/*"],"js":[{"file":"none.js"}]}]]"#, r#"[[{"id":"_3","matches":["*://*/*"],"js":[{"code":""}]}]]"#] {
            assert!(s.call(w, "userScripts.register", bad).is_err(), "{bad}");
        }
        // Nobody hears them until the extension says so.
        let e = (10, 4);
        s.page(e, "https://a.hub.test/x", Kind::User);
        assert!(s.call(e, "runtime.sendMessage", "[null,1]").is_err());
        s.call(w, "userScripts.configureWorld", r#"[{"messaging":true}]"#).unwrap();
        s.call(w, "userScripts.configureWorld", r#"[{"worldId":"quiet"}]"#).unwrap();
        assert_eq!(gets(&s, "https://a.hub.test/")[1].user, Some((String::new(), true)));
        s.1.news();
        s.say(e, r#"{"id":1,"do":"runtime.sendMessage","args":[null,"hi"]}"#);
        let l = s.1.news();
        assert_eq!((l[0].0, l[0].1.s("event"), l[0].1.get("args").unwrap().as_arr()[1].s("url")), (w, "runtime.onUserScriptMessage", "https://a.hub.test/x"));
        // That is all that they can do.
        for no in ["storage.local.get", "tabs.query", "userScripts.getScripts", "scripting.executeScript"] {
            assert!(s.call(e, no, "[null]").is_err(), "{no}");
        }
        s.say(e, r#"{"on":"runtime.onMessage","yes":true}"#);
        assert!(s.0.ends[&e].hears.is_empty());
        // They are still there after a start, and gone with a new version.
        let id = s.2.clone();
        s.0.switch(&id, false, &mut s.1);
        s.0.switch(&id, true, &mut s.1);
        assert_eq!(gets(&s, "https://a.hub.test/two").iter().filter(|p| p.user.is_some()).count(), 2);
        s.0.users_new(0);
        s.0.switch(&id, false, &mut s.1);
        s.0.switch(&id, true, &mut s.1);
        assert_eq!(gets(&s, "https://a.hub.test/two").iter().filter(|p| p.user.is_some()).count(), 0);
    }
}
