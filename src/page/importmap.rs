//! Import maps: which file a script gets for the name or address that it imports.
use crate::{json::Json, net::url::{is_special, Url}};
use std::collections::HashMap;

/// Names and addresses with what to load for them; nothing if they must not be loaded.
#[derive(Default)]
struct Rules {
    exact: HashMap<Box<str>, Option<Box<str>>>,
    /// Those that end with a slash, longer ones first.
    prefixes: Vec<(Box<str>, Option<Box<str>>)>,
}

/// The address that a specifier spells out, if it is not a bare name.
fn address(spec: &str, base: &Url) -> Option<Url> {
    if ["/", "./", "../"].iter().any(|p| spec.starts_with(p)) { base.join(spec) } else { Url::parse(spec) }
}

/// Longer texts first, so that the most specific prefix is found first.
fn place<T>(l: &mut Vec<(Box<str>, T)>, k: &str) -> Result<usize, usize> {
    l.binary_search_by(|e| k.len().cmp(&e.0.len()).then_with(|| (*e.0).cmp(k)))
}

impl Rules {
    /// Earlier rules win over those that come later.
    fn add(&mut self, map: &Json, base: &Url) {
        let Json::Obj(map) = map else { return };
        let mut new = Rules::default();
        for (k, v) in map.iter().filter(|e| !e.0.is_empty()) {
            let k: Box<str> = address(k, base).map_or_else(|| k.as_str().into(), |u| u.to_string().into());
            let to = v.as_str().and_then(|v| address(v, base)).map(|u| u.to_string()).filter(|u| !k.ends_with('/') || u.ends_with('/')).map(Into::into);
            // Within one map the last rule counts.
            if k.ends_with('/') {
                match place(&mut new.prefixes, &k) {
                    Ok(i) => new.prefixes[i].1 = to,
                    Err(i) => new.prefixes.insert(i, (k, to)),
                }
            } else {
                new.exact.insert(k, to);
            }
        }
        for (k, to) in new.exact {
            self.exact.entry(k).or_insert(to);
        }
        for (k, to) in new.prefixes {
            if let Err(i) = place(&mut self.prefixes, &k) {
                self.prefixes.insert(i, (k, to));
            }
        }
    }
    /// Nothing if no rule applies, `Some(None)` if one forbids it.
    fn find(&self, spec: &str, url: Option<&Url>) -> Option<Option<String>> {
        if let Some(to) = self.exact.get(spec) {
            return Some(to.as_ref().map(|t| t.to_string()));
        }
        let mut l = self.prefixes.iter().filter(|e| spec.starts_with(&*e.0));
        let (k, to) = l.find(|e| *e.0 == *spec || url.is_none_or(|u| is_special(&u.scheme)))?;
        let to = to.as_deref();
        // What follows must not lead out of the folder.
        Some(to.and_then(|to| Url::parse(to)?.join(&spec[k.len()..]).map(|u| u.to_string()).filter(|u| u.starts_with(to))))
    }
}

#[derive(Default)]
pub struct ImportMap {
    top: Rules,
    /// Rules for scripts at an address or below it, longer addresses first.
    scopes: Vec<(Box<str>, Rules)>,
    /// What the files at addresses have to be, as `integrity` has it.
    sums: HashMap<Box<str>, Box<str>>,
}

impl ImportMap {
    /// Adds the rules of a map. Returns whether the text was one.
    pub fn add(&mut self, text: &str, base: &Url) -> bool {
        let Some(j @ Json::Obj(_)) = crate::json::parse(text) else { return false };
        if let Some(m) = j.get("imports") {
            self.top.add(m, base);
        }
        if let Some(Json::Obj(l)) = j.get("scopes") {
            for (k, m) in l {
                let Some(k) = base.join(k).map(|u| u.to_string()) else { continue };
                let i = place(&mut self.scopes, &k).unwrap_or_else(|i| {
                    self.scopes.insert(i, (k.into(), Rules::default()));
                    i
                });
                self.scopes[i].1.add(m, base);
            }
        }
        if let Some(Json::Obj(l)) = j.get("integrity") {
            for (k, v) in l {
                if let (Some(u), Some(v)) = (address(k, base), v.as_str()) {
                    self.sums.entry(u.to_string().into()).or_insert(v.into());
                }
            }
        }
        true
    }
    pub fn sum(&self, url: &str) -> &str {
        self.sums.get(url).map_or("", |s| s)
    }
    /// The address of what a script at `base` means by `spec`.
    pub fn resolve(&self, base: &str, spec: &str) -> Option<String> {
        let url = if ["/", "./", "../"].iter().any(|p| spec.starts_with(p)) { Url::parse(base).and_then(|b| b.join(spec)) } else { Url::parse(spec) };
        let full = url.as_ref().map(|u| u.to_string());
        let name = full.as_deref().unwrap_or(spec);
        let scopes = self.scopes.iter().filter(|(k, _)| **k == *base || k.ends_with('/') && base.starts_with(&**k)).map(|s| &s.1);
        scopes.chain([&self.top]).find_map(|r| r.find(name, url.as_ref())).unwrap_or(full)
    }
    /// How many rules there are: for names, for addresses, for parts of the site.
    pub fn count(&self) -> (usize, usize, usize) {
        let all = self.top.exact.keys().chain(self.top.prefixes.iter().map(|p| &p.0));
        let urls = all.clone().filter(|k| k.contains("://")).count();
        (all.count() - urls, urls, self.scopes.iter().map(|s| s.1.exact.len() + s.1.prefixes.len()).sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(l: &[&str]) -> ImportMap {
        let mut m = ImportMap::default();
        l.iter().for_each(|t| assert!(m.add(t, &Url::parse("https://a.example/app/page").unwrap())));
        m
    }
    #[test]
    fn sums() {
        let m = map(&[r#"{"integrity": {"./x.js": "sha256-a", "https://b.example/y.js": "sha256-b", "bare": "sha256-c", "/z.js": 1}}"#, r#"{"integrity": {"/app/x.js": "sha256-d"}}"#]);
        assert_eq!(["https://a.example/app/x.js", "https://b.example/y.js", "bare", "https://a.example/z.js"].map(|u| m.sum(u)), ["sha256-a", "sha256-b", "", ""]);
    }
    const FROM: &str = "https://cdn.example/assets/main.js";

    #[test]
    fn addresses_are_mapped_too() {
        let m = map(&[r#"{"imports": {
            "https://cdn.example/assets/run~time-aaaa.js": "https://cdn.example/assets/run-1.js",
            "/app/x.js": "./y.js", "react": "https://cdn.example/react.js", "bad": "react.js", "none": null, "": "/empty.js"}}"#]);
        let r = |from: &str, s: &str| m.resolve(from, s);
        for s in ["./run~time-aaaa.js", "../assets/run~time-aaaa.js", "/assets/run~time-aaaa.js", "https://cdn.example/assets/run~time-aaaa.js"] {
            assert_eq!(r(FROM, s).as_deref(), Some("https://cdn.example/assets/run-1.js"), "{s}");
        }
        assert_eq!(r("https://a.example/app/", "./x.js").as_deref(), Some("https://a.example/app/y.js"));
        assert_eq!(r(FROM, "./other.js").as_deref(), Some("https://cdn.example/assets/other.js"));
        assert_eq!(r(FROM, "react").as_deref(), Some("https://cdn.example/react.js"));
        assert_eq!([r(FROM, "bad"), r(FROM, "none"), r(FROM, "missing"), r(FROM, "")], [None, None, None, None]);
        assert_eq!(m.count(), (3, 2, 0));
    }

    #[test]
    fn folders() {
        let m = map(&[r#"{"imports": {"lib/": "/l/", "lib/deep/": "/d/", "lib/no/": null, "https://cdn.example/v1/": "https://cdn.example/v2/", "odd/": "/file"}}"#]);
        let r = |s: &str| m.resolve(FROM, s);
        assert_eq!(r("lib/a.js").as_deref(), Some("https://a.example/l/a.js"));
        assert_eq!(r("lib/deep/a.js").as_deref(), Some("https://a.example/d/a.js"));
        assert_eq!(r("../v1/a/b.js").as_deref(), Some("https://cdn.example/v2/a/b.js"));
        assert_eq!([r("lib/no/a.js"), r("lib/../../secret.js"), r("odd/x.js"), r("lib")], [None, None, None, None]);
    }

    #[test]
    fn scopes() {
        let m = map(&[r#"{"imports": {"a": "/1.js", "b": "/b.js"}, "scopes": {"/s/": {"a": "/2.js"}, "/s/t/": {"a": "/3.js"}, "/one.js": {"a": "/4.js"}}}"#]);
        let r = |from: &str, s: &str| m.resolve(&format!("https://a.example{from}"), s).unwrap();
        let l = [r("/x.js", "a"), r("/s/x.js", "a"), r("/s/t/x.js", "a"), r("/one.js", "a"), r("/one.jsx", "a"), r("/s/x.js", "b")];
        assert_eq!(l.map(|u| u[17..].to_string()), ["/1.js", "/2.js", "/3.js", "/4.js", "/1.js", "/b.js"]);
    }

    #[test]
    fn several_maps() {
        let m = map(&[r#"{"imports": {"a": "/1.js", "p/": "/p/"}}"#, r#"{"imports": {"a": "/2.js", "b": "/b.js", "p/q/": "/q/"}}"#]);
        let r = |s: &str| m.resolve(FROM, s).unwrap()[17..].to_string();
        assert_eq!([r("a"), r("b"), r("p/x"), r("p/q/x")], ["/1.js", "/b.js", "/p/x", "/q/x"]);
        assert!(!ImportMap::default().add("[1]", &Url::parse(FROM).unwrap()));
    }
}
