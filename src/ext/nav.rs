//! `chrome.webNavigation`: where the tabs go. All of it comes from what the window knows of its tabs, so it is about
//! the page itself. Of the frames in there only those are known that have a script of the extension.
use super::hub::{first, now, Env, Got, Hub, Now, Res, Tab};
use crate::json::Json;
use crate::net::url::Url;
use crate::shell::regex::Regex;
use crate::obj;

/// Which addresses something is about: an `UrlFilter`.
#[derive(Default)]
pub(super) struct Leads {
    texts: Vec<(&'static str, &'static str, String)>,
    rules: Vec<(bool, Option<Regex>)>,
    schemes: Option<Vec<String>>,
    ports: Option<Vec<(f64, f64)>>,
}
impl Leads {
    pub(super) fn read(j: &Json) -> Leads {
        let mut l = Leads::default();
        for part in ["host", "path", "query", "url"] {
            for how in ["Contains", "Equals", "Prefix", "Suffix"] {
                l.texts.extend(j.get(&format!("{part}{how}")).and_then(Json::as_str).map(|t| (part, how, t.to_string())));
            }
        }
        for (k, short) in [("urlMatches", false), ("originAndPathMatches", true)] {
            l.rules.extend(j.get(k).and_then(Json::as_str).map(|t| (short, Regex::new(t, false))));
        }
        l.schemes = j.get("schemes").map(|s| s.as_arr().iter().filter_map(|t| t.as_str().map(String::from)).collect());
        l.ports = j.get("ports").map(|s| s.as_arr().iter().filter_map(|p| p.as_f64().map(|n| (n, n)).or_else(|| Some((p.as_arr().first()?.as_f64()?, p.as_arr().get(1)?.as_f64()?)))).collect());
        l
    }
    pub(super) fn fits(&self, u: &Url) -> bool {
        let whole = u.without_fragment().to_string();
        let port = u.port.unwrap_or(if u.scheme == "https" { 443 } else { 80 }) as f64;
        self.texts.iter().all(|(part, how, t)| {
            let of = match *part {
                // With the dot in front `.example.com` finds `example.com` as well.
                "host" if *how == "Contains" => format!(".{}", u.host),
                "host" => u.host.clone(),
                "path" => u.path.clone(),
                "query" => u.query.clone().unwrap_or_default(),
                _ => whole.clone(),
            };
            match *how {
                "Contains" => of.contains(t),
                "Equals" => of == *t,
                "Prefix" => of.starts_with(t),
                _ => of.ends_with(t),
            }
        }) && self.rules.iter().all(|(short, r)| r.as_ref().is_some_and(|r| r.is_match(if *short { whole.split('?').next().unwrap_or("") } else { &whole })))
            && self.schemes.as_ref().is_none_or(|l| l.contains(&u.scheme)) && self.ports.as_ref().is_none_or(|l| l.iter().any(|p| p.0 <= port && port <= p.1))
    }
}

/// What has happened to a tab since the last look, and at which address. `began`: how many documents it had had when it
/// began to load.
fn steps(o: Option<&Tab>, t: &Tab, began: &mut Option<u32>) -> Vec<(&'static str, String)> {
    let (docs, loading) = o.map_or((0, false), |o| (o.docs, o.loading));
    let (new, mut l) = (t.docs != docs, vec![]);
    let mut say = |what, u: &str| l.push((what, u.to_string()));
    if t.loading && !loading || new && began.is_none() {
        *began = Some(docs);
        say("onBeforeNavigate", &t.url);
    }
    if new {
        say("onCommitted", &t.url);
    }
    let here = began.is_none_or(|b| b != t.docs);
    match o {
        // What leads elsewhere before there is a document is a part of the way.
        Some(o) if !new && here && t.awake && o.awake && o.url != t.url => {
            let place = |u: &str| u.split('#').next().unwrap_or("").to_string();
            say(if place(&o.url) == place(&t.url) { "onReferenceFragmentUpdated" } else { "onHistoryStateUpdated" }, &t.url);
        }
        Some(o) if !t.loading && !here => say("onErrorOccurred", &o.url),
        _ => {}
    }
    if !t.loading && began.take().is_some() && here {
        say("onDOMContentLoaded", &t.url);
        say("onCompleted", &t.url);
    }
    l
}

fn frame(t: &Tab, frame: u32, url: &str) -> Json {
    obj! {
        "frameId": frame as f64, "parentFrameId": if frame == 0 { -1. } else { 0. }, "processId": -1., "url": url, "documentId": format!("{}-{frame}", t.inst),
        "documentLifecycle": "active", "frameType": if frame == 0 { "outermost_frame" } else { "sub_frame" },
    }
}

impl Hub {
    /// Tells of the ways of all tabs, for those extensions that may know.
    pub(super) fn went(&mut self, old: &[Tab], new: &[Tab], env: &mut dyn Env) {
        self.began.retain(|id, _| new.iter().any(|t| t.id == *id));
        for t in new {
            let mut b = self.began.remove(&t.id);
            let l = steps(old.iter().find(|o| o.id == t.id), t, &mut b);
            b.into_iter().for_each(|b| _ = self.began.insert(t.id, b));
            for (what, url) in l {
                let mut j = frame(t, 0, &url);
                j.set("tabId", (t.id as f64).into());
                j.set("timeStamp", now().into());
                if matches!(what, "onCommitted" | "onReferenceFragmentUpdated" | "onHistoryStateUpdated") {
                    j.set("transitionType", "link".into());
                    j.set("transitionQualifiers", Json::Arr(vec![]));
                } else if what == "onErrorOccurred" {
                    j.set("error", "net::ERR_ABORTED".into());
                }
                let name = format!("webNavigation.{what}");
                for i in (0..self.items.len()).filter(|i| self.items[*i].live.as_ref().is_some_and(|l| l.may("webNavigation"))).collect::<Vec<_>>() {
                    self.fire_to(i, &name, format!(r#"{{"event":"{name}","filter":true,"args":[{j}]}}"#), &|_, e| !e.kind.web(), env);
                }
            }
        }
    }
    pub(super) fn navigation(&self, i: usize, name: &str, a: &[Json], env: &dyn Env) -> Res<Got> {
        let (tabs, o) = (env.tabs(), first(a));
        let which = o.get("tabId").and_then(Json::as_f64).ok_or("tabId is missing")?;
        let Some(t) = tabs.iter().find(|t| t.id as f64 == which && t.awake) else { return Ok(Now(Json::Null)) };
        let id = &self.items[i].e.id;
        let mut l = vec![(0, t.url.clone())];
        l.extend(self.ends.iter().filter(|(w, e)| w.0 == t.inst && e.ext == *id && e.kind.web() && e.frame != 0).map(|(_, e)| (e.frame, e.url.clone())));
        l.sort();
        l.dedup_by_key(|f| f.0);
        let one = |f: &(u32, String)| {
            let mut j = frame(t, f.0, &f.1);
            j.set("errorOccurred", false.into());
            j
        };
        Ok(Now(match name {
            "getAllFrames" => l.iter().map(one).collect::<Vec<_>>().into(),
            "getFrame" => l.iter().find(|f| Some(f.0 as f64) == o.get("frameId").and_then(Json::as_f64).or(Some(0.))).map_or(Json::Null, one),
            _ => return Err(format!("chrome.webNavigation.{name} does not exist")),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::hub::tests::Set;
    use super::*;
    use crate::page::ext::Kind;

    #[test]
    fn where_tabs_go() {
        let tab = |url: &str, docs, loading| Tab { id: 1, url: url.into(), docs, loading, awake: true, ..Default::default() };
        let mut began = None;
        let mut was: Option<Tab> = None;
        let mut go = |url, docs, loading| {
            let t = tab(url, docs, loading);
            let l = steps(was.as_ref(), &t, &mut began);
            was = Some(t);
            l.iter().map(|(w, u)| format!("{} {u}", &w[2..])).collect::<Vec<_>>().join(", ")
        };
        assert_eq!(go("a", 0, true), "BeforeNavigate a");
        // The server sends it somewhere else.
        assert_eq!(go("b", 0, true), "");
        assert_eq!(go("b", 1, true), "Committed b");
        assert_eq!(go("b#x", 1, true), "ReferenceFragmentUpdated b#x");
        assert_eq!(go("b#x", 1, false), "DOMContentLoaded b#x, Completed b#x");
        assert_eq!(go("b#x", 1, false), "");
        assert_eq!(go("c", 1, false), "HistoryStateUpdated c");
        // It was a file to save.
        assert_eq!(go("d", 1, true), "BeforeNavigate d");
        assert_eq!(go("c", 1, false), "ErrorOccurred d");
        // Faster than anybody looks.
        assert_eq!(go("e", 2, false), "BeforeNavigate e, Committed e, DOMContentLoaded e, Completed e");
        assert_eq!(go("f", 3, true), "BeforeNavigate f, Committed f");
        assert_eq!(go("f", 3, false), "DOMContentLoaded f, Completed f");
    }

    /// It says where the user goes, so it needs the right to know that.
    #[test]
    fn only_with_the_right() {
        for (right, heard) in [("webNavigation", true), ("alarms", false)] {
            let mut s = Set::new(&format!(r#""permissions": ["{right}"]"#), &[]);
            s.page((900, 1), &format!("chrome-extension://{}/x.html", s.2), Kind::Page);
            s.page((10, 1), "https://a.hub.test/x", Kind::Content);
            s.0.look(&mut s.1);
            for w in [(900, 1), (10, 1)] {
                s.say(w, r#"{"on":"webNavigation.onCommitted","yes":true}"#);
            }
            s.1.said.clear();
            (s.1.tabs[0].docs, s.1.tabs[0].url) = (7, "https://a.hub.test/new".into());
            s.0.look(&mut s.1);
            let l = s.1.news();
            assert_eq!(l.iter().map(|n| (n.0, n.1.get("args").unwrap().as_arr()[0].s("url").to_string())).collect::<Vec<_>>(), if heard { vec![((900, 1), "https://a.hub.test/new".to_string())] } else { vec![] });
            let all = s.call((900, 1), "webNavigation.getAllFrames", r#"[{"tabId":1}]"#);
            assert_eq!(all.map(|l| l.as_arr().len()).ok(), heard.then_some(1));
        }
    }
}
