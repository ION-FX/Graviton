//! `chrome.storage`: what extensions keep. Values stay the JSON texts that they came as.
use crate::json::{self, Json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const NAMES: [&str; 4] = ["local", "sync", "session", "managed"];
/// The same limits as in Chrome. `unlimitedStorage` lifts the first one.
const LOCAL: usize = 10 << 20;
const SYNC: usize = 100 << 10;
const SYNC_ITEM: usize = 8192;
const SYNC_ITEMS: usize = 512;
/// Changes are written together with those that come soon after.
const SOON: Duration = Duration::from_secs(1);

type Map = BTreeMap<String, String>;
type Res<T> = Result<T, String>;

#[derive(Default)]
pub struct Area {
    map: Map,
    bytes: usize,
    /// `None`: gone at the end, like `session`.
    file: Option<PathBuf>,
    sync: bool,
    fixed: bool,
    most: usize,
    /// Since when there is something that is not on the disk.
    new: Option<Instant>,
}

fn size(m: &Map) -> usize {
    m.iter().map(|(k, v)| k.len() + v.len()).sum()
}
fn names(j: &Json) -> Res<Vec<&str>> {
    let bad = || "The keys have to be a text or a list of texts".to_string();
    match j {
        Json::Str(s) => Ok(vec![s]),
        Json::Arr(l) => l.iter().map(|k| k.as_str().ok_or_else(bad)).collect(),
        _ => Err(bad()),
    }
}
/// `{"key": value, …}` out of texts.
fn object<'a>(l: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut o = String::from("{");
    for (k, v) in l {
        if o.len() > 1 {
            o.push(',');
        }
        let _ = json::quote(k, &mut o);
        o.push(':');
        o += v;
    }
    o + "}"
}

impl Area {
    /// `dir`: the folder of the extension.
    pub fn open(name: &str, dir: PathBuf, unlimited: bool) -> Area {
        let file = matches!(name, "local" | "sync").then(|| dir.join(format!("{name}.json")));
        let j = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| json::parse(&t));
        let map: Map = if let Some(Json::Obj(l)) = j { l.into_iter().map(|(k, v)| (k, v.to_string())).collect() } else { Map::new() };
        let most = if name == "sync" { SYNC } else if unlimited && name == "local" { usize::MAX } else { LOCAL };
        Area { bytes: size(&map), map, file, sync: name == "sync", fixed: name == "managed", most, new: None }
    }
    /// What the caller of `get` wants: everything, some, or some with values for those that are not there.
    pub fn get(&self, want: &Json) -> Res<String> {
        let own = |k: &str| self.map.get_key_value(k).map(|(k, v)| (k.as_str(), v.as_str()));
        Ok(match want {
            Json::Null => object(self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
            Json::Obj(l) => {
                let l: Vec<(&str, String)> = l.iter().map(|(k, v)| (k.as_str(), own(k).map_or_else(|| v.to_string(), |o| o.1.to_string()))).collect();
                object(l.iter().map(|(k, v)| (*k, v.as_str())))
            }
            l => object(names(l)?.into_iter().filter_map(own)),
        })
    }
    pub fn keys(&self) -> Json {
        self.map.keys().map(|k| Json::from(k.as_str())).collect::<Vec<_>>().into()
    }
    pub fn used(&self, want: &Json) -> Res<usize> {
        Ok(match want {
            Json::Null => self.bytes,
            l => names(l)?.into_iter().filter_map(|k| self.map.get(k).map(|v| k.len() + v.len())).sum(),
        })
    }
    /// Returns what has changed, for `onChanged`, or nothing. All of it is stored, or nothing is.
    pub fn set(&mut self, j: &Json) -> Res<Option<String>> {
        let Json::Obj(l) = j else { return Err("What to store has to be an object".into()) };
        self.may()?;
        let l: BTreeMap<&str, String> = l.iter().map(|(k, v)| (k.as_str(), v.to_string())).collect();
        let more: usize = l.iter().map(|(k, v)| k.len() + v.len()).sum();
        let less: usize = l.keys().filter_map(|k| self.map.get(*k).map(|v| k.len() + v.len())).sum();
        if self.sync && l.iter().any(|(k, v)| k.len() + v.len() > SYNC_ITEM) {
            return Err("QUOTA_BYTES_PER_ITEM quota exceeded".into());
        }
        if self.sync && self.map.len() + l.keys().filter(|k| !self.map.contains_key(**k)).count() > SYNC_ITEMS {
            return Err("MAX_ITEMS quota exceeded".into());
        }
        if self.bytes - less + more > self.most {
            return Err("QUOTA_BYTES quota exceeded".into());
        }
        self.bytes = self.bytes - less + more;
        let mut diff = vec![];
        for (k, v) in l {
            let old = self.map.insert(k.into(), v.clone());
            if old.as_ref() != Some(&v) {
                diff.push((k.to_string(), old, Some(v)));
            }
        }
        Ok(self.changed(diff))
    }
    pub fn remove(&mut self, j: &Json) -> Res<Option<String>> {
        self.may()?;
        let l: Vec<String> = names(j)?.into_iter().map(String::from).collect();
        let diff: Vec<_> = l.into_iter().filter_map(|k| self.map.remove(&k).map(|v| (k, Some(v), None))).collect();
        Ok(self.changed(diff))
    }
    pub fn clear(&mut self) -> Res<Option<String>> {
        self.may()?;
        let diff: Vec<_> = std::mem::take(&mut self.map).into_iter().map(|(k, v)| (k, Some(v), None)).collect();
        Ok(self.changed(diff))
    }
    fn may(&self) -> Res<()> {
        if self.fixed { Err("chrome.storage.managed can only be read".into()) } else { Ok(()) }
    }
    fn changed(&mut self, diff: Vec<(String, Option<String>, Option<String>)>) -> Option<String> {
        self.bytes = size(&self.map);
        if diff.is_empty() {
            return None;
        }
        self.new.get_or_insert_with(Instant::now);
        let l: Vec<(String, String)> = diff.into_iter().map(|(k, old, new)| (k, object([("oldValue", old), ("newValue", new)].iter().filter_map(|(k, v)| Some((*k, v.as_deref()?)))))).collect();
        Some(object(l.iter().map(|(k, v)| (k.as_str(), v.as_str()))))
    }
    /// Writes what has changed, if it was some time ago or `now`. Returns when to come back.
    pub fn save(&mut self, now: bool) -> Option<Instant> {
        let due = self.new? + SOON;
        if !now && Instant::now() < due {
            return Some(due);
        }
        self.new = None;
        if let Some(f) = &self.file {
            crate::shell::settings::write(f, object(self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn j(t: &str) -> Json {
        json::parse(t).unwrap()
    }

    #[test]
    fn values_come_and_go() {
        let dir = super::super::folder::tests::place("area");
        let mut a = Area::open("local", dir.clone(), false);
        assert_eq!(a.set(&j(r#"{"a": 1, "b": {"x": ["\u00e5"]}}"#)).unwrap().unwrap(), r#"{"a":{"newValue":1},"b":{"newValue":{"x":["å"]}}}"#);
        // Nobody hears of what stays as it was.
        assert_eq!(a.set(&j(r#"{"a": 1}"#)), Ok(None));
        assert_eq!(a.set(&j(r#"{"a": 2, "c": null}"#)).unwrap().unwrap(), r#"{"a":{"oldValue":1,"newValue":2},"c":{"newValue":null}}"#);
        assert_eq!(a.get(&Json::Null).unwrap(), r#"{"a":2,"b":{"x":["å"]},"c":null}"#);
        assert_eq!(a.get(&j(r#"["c", "z"]"#)).unwrap() + &a.get(&j(r#""a""#)).unwrap() + &a.get(&j(r#"{"a": 7, "z": [8]}"#)).unwrap(), r#"{"c":null}{"a":2}{"a":2,"z":[8]}"#);
        assert!(a.get(&j("[1]")).is_err() && a.set(&j("[1]")).is_err());
        assert_eq!((a.used(&Json::Null), a.used(&j(r#""a""#))), (Ok(20), Ok(2)));
        assert!(a.save(false).is_some());
        assert_eq!(a.save(true), None);
        assert_eq!(a.remove(&j(r#"["a", "z"]"#)).unwrap().unwrap(), r#"{"a":{"oldValue":2}}"#);
        let mut b = Area::open("local", dir.clone(), false);
        assert_eq!(b.get(&Json::Null).unwrap(), r#"{"a":2,"b":{"x":["å"]},"c":null}"#);
        b.clear().unwrap().unwrap();
        assert_eq!((b.get(&Json::Null).unwrap().as_str(), b.used(&Json::Null)), ("{}", Ok(0)));
        assert_eq!(b.clear(), Ok(None));
        let _ = super::super::folder::gone(&dir);
    }
    #[test]
    fn there_are_limits() {
        let mut a = Area::open("sync", PathBuf::new(), true);
        let big = |k: &str, n: usize| obj_of(k, n);
        fn obj_of(k: &str, n: usize) -> Json {
            Json::Obj(vec![(k.into(), "x".repeat(n).into())])
        }
        assert_eq!(a.set(&big("a", 8200)).unwrap_err(), "QUOTA_BYTES_PER_ITEM quota exceeded");
        for i in 0..12 {
            a.set(&big(&format!("k{i}"), 8000)).unwrap();
        }
        a.set(&big("k1", 8100)).unwrap();
        assert_eq!(a.set(&big("more", 8000)).unwrap_err(), "QUOTA_BYTES quota exceeded");
        assert!(a.get(&Json::Str("more".into())).unwrap() == "{}");
        let mut m = Area::open("managed", PathBuf::new(), false);
        assert!(m.set(&big("a", 1)).is_err() && m.get(&Json::Null).unwrap() == "{}");
    }
}
