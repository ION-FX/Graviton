//! Registrations on the disk: a list of all, and a file with the scripts of every worker.
use super::talk::{number, pack, unpack};
use super::{fits, Hub, Reg, State, Ver, Via};
use crate::json::Json;
use crate::net::url::Url;
use crate::obj;
use std::path::Path;

const INDEX: &str = "index.json";

/// The whole file is there, or the old one.
fn put(at: &Path, b: &[u8]) -> std::io::Result<()> {
    let tmp = at.with_extension("new");
    std::fs::create_dir_all(at.parent().unwrap_or(at))?;
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, at)
}

impl Hub {
    /// Writes the list. Workers that are not installed do not count.
    pub(super) fn save(&mut self) {
        let Some(d) = &self.dir else { return };
        let ver = |n: Option<u32>| n.and_then(|n| self.vers.get(&n)).filter(|v| v.whole).map_or(Json::Null, |v| obj! { "no": v.no as usize, "url": v.url.to_string(), "module": v.module, "fetches": v.fetches });
        let l: Vec<Json> = self.regs.values().filter(|r| !r.gone && (r.active.is_some() || r.waiting.is_some())).map(|r| {
            obj! { "no": r.no as usize, "scope": r.scope.to_string(), "via": r.via.name(), "checked": r.checked, "preload": r.preload, "header": r.header.as_str(), "active": ver(r.active), "waiting": ver(r.waiting) }
        }).collect();
        if l.is_empty() && !d.exists() {
            return;
        }
        let mut keep: Vec<String> = l.iter().flat_map(|r| ["active", "waiting"].map(|k| r.get(k).map_or(0, |v| number(v, "no")).to_string())).collect();
        keep.push(INDEX.into());
        if put(&d.join(INDEX), obj! { "last": self.last as usize, "regs": l }.to_string().as_bytes()).is_err() {
            return;
        }
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.file_name().to_str().is_none_or(|n| !keep.iter().any(|k| k == n)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    /// Writes the scripts of a worker.
    pub(super) fn keep(&self, ver: u32) {
        if let (Some(d), Some(v)) = (&self.dir, self.vers.get(&ver)) {
            let _ = put(&d.join(ver.to_string()), &pack(&v.scripts));
        }
    }
    /// Reads what there was the last time.
    pub(super) fn load(&mut self) {
        let Some(d) = self.dir.clone() else { return };
        let Some(j) = std::fs::read_to_string(d.join(INDEX)).ok().and_then(|t| crate::json::parse(&t)) else { return };
        self.last = number(&j, "last");
        for r in j.get("regs").map_or(&[][..], Json::as_arr) {
            let (no, Some(scope)) = (number(r, "no"), Url::parse(r.s("scope")).filter(fits)) else { continue };
            let mut ver = |k: &str, state: State| {
                let v = r.get(k)?;
                let (n, url) = (number(v, "no"), Url::parse(v.s("url"))?);
                let scripts = unpack(&std::fs::read(d.join(n.to_string())).ok()?).filter(|l| !l.is_empty())?;
                (url.origin() == scope.origin() && n > 0).then(|| self.vers.insert(n, Ver { no: n, reg: no, url, module: v.b("module"), state, scripts, lost: vec![], used: Default::default(), whole: true, fetches: v.b("fetches"), skip: false, run: None, todo: Default::default() }))?;
                Some(n)
            };
            let (active, waiting) = (ver("active", State::Activated), ver("waiting", State::Installed));
            if active.is_none() && waiting.is_none() {
                continue;
            }
            let reg = Reg { no, scope, via: Via::of(r.s("via")), active, waiting, installing: None, checked: r.n("checked"), preload: r.b("preload"), header: r.s("header").into(), gone: false, soon: false };
            self.regs.insert(no, reg);
            self.last = self.last.max(no).max(active.unwrap_or(0)).max(waiting.unwrap_or(0));
        }
        // Nobody has the old ones any more.
        let l: Vec<u32> = self.regs.keys().copied().collect();
        l.into_iter().for_each(|r| self.advance(r));
    }
}
