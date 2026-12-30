//! `localStorage`, shared by all tabs and kept in the profile, and time zone data. The process of a tab
//! has a copy of what its page uses.
use super::{ports, Msg};
use crate::apart::inside;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub type Map = BTreeMap<String, String>;
/// UTF-16 units for the keys and values of an origin.
const QUOTA: usize = 5 << 20;
/// Bytes that the other origins of a site may hold in memory before one more of them gets nothing: a site has as
/// many origins as it wants, and each has a quota of its own.
const SITE: usize = 5 * QUOTA;

struct Store {
    dir: Option<PathBuf>,
    maps: HashMap<String, Kept>,
}
struct Kept {
    /// The site of the origin, see `SITE`.
    site: String,
    map: Map,
    /// Has something that is not on disk.
    dirty: bool,
    used: Instant,
    /// What has been changed here and is on its way to the browser.
    pending: HashMap<Option<String>, u32>,
}
/// How long what is on disk stays in memory as well.
const KEEP: Duration = Duration::from_secs(120);
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.get_or_init(|| Mutex::new(Store { dir: None, maps: HashMap::new() })).lock().unwrap()
}

/// Directory that persists storage; without it everything stays in memory.
pub fn set_dir(d: PathBuf) {
    let _ = std::fs::create_dir_all(&d);
    store().dir = Some(d);
}

fn file(origin: &str) -> String {
    // An underscore of a host is written in another way than the `_` that the signs between the parts become: with
    // it, a host could take the name of what a frame keeps apart for the site around it (`^`).
    origin.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else if c == '_' { '~' } else { '_' }).collect::<String>() + ".tsv"
}
/// The site that an origin belongs to, also one that is kept apart for the site around a frame.
fn site_of(origin: &str) -> String {
    let o = origin.split('^').next().unwrap_or("");
    crate::net::url::Url::parse(o).map_or_else(|| o.to_string(), |u| u.site())
}
/// Whether the other origins of its site hold too much already for this one to get more.
fn crowded(origin: &str, more: usize) -> bool {
    let (s, site) = (store(), site_of(origin));
    let rest = s.maps.iter().filter(|(o, k)| o.as_str() != origin && k.site == site);
    rest.map(|(_, k)| k.map.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()).sum::<usize>() + more > SITE
}
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t").replace('\r', "\\r")
}
fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut c = s.chars();
    while let Some(x) = c.next() {
        match (x, if x == '\\' { c.next() } else { None }) {
            (_, Some('n')) => o.push('\n'),
            (_, Some('t')) => o.push('\t'),
            (_, Some('r')) => o.push('\r'),
            (_, Some(y)) => o.push(y),
            (x, None) => o.push(x),
        }
    }
    o
}

/// YouTube keeps its quality low for a month in browsers that could not keep up with a video. Before
/// the end of 2026, that was the fault of Graviton and not of the computer, so it is forgotten once.
fn forgive(origin: &str, m: &mut Map) -> bool {
    const FIXED: u64 = 1_798_416_000_000;
    let n = m.len();
    if origin.starts_with("https://www.youtube.com") {
        m.retain(|k, v| {
            let made = v.split_once("\"creation\":").and_then(|v| v.1.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u64>().ok());
            !k.starts_with("yt-player-performance-cap") || made.is_none_or(|t| t >= FIXED)
        });
    }
    m.len() != n
}

/// Loads what an origin has stored, unless it is here.
fn kept<'a>(s: &'a mut Store, origin: &str) -> &'a mut Kept {
    let dir = s.dir.clone();
    let e = s.maps.entry(origin.to_string()).or_insert_with(|| {
        let text = dir.and_then(|d| std::fs::read_to_string(d.join(file(origin))).ok()).unwrap_or_default();
        let mut map: Map = text.lines().filter_map(|l| l.split_once('\t').map(|(k, v)| (unesc(k), unesc(v)))).collect();
        let dirty = forgive(origin, &mut map);
        Kept { site: site_of(origin), map, dirty, used: Instant::now(), pending: HashMap::new() }
    });
    e.used = Instant::now();
    e
}
/// What an origin has stored, which the process of a tab gets from the browser first.
fn with<R>(origin: &str, f: impl FnOnce(&mut Kept) -> R) -> R {
    if let Some(t) = inside::me() {
        // Not while this is locked, as the answer comes in here.
        if !store().maps.contains_key(origin) {
            t.storage(origin);
        }
    }
    f(kept(&mut store(), origin))
}

pub fn local<R>(origin: &str, f: impl FnOnce(&Map) -> R) -> R {
    with(origin, |k| f(&k.map))
}
/// Stores something, unless there is too much already. Without a value it is removed, and without a key
/// everything.
pub fn store_local(origin: &str, key: Option<&str>, value: Option<&str>) -> bool {
    if let (Some(k), Some(v)) = (key, value) {
        if crowded(origin, k.len() + v.len()) {
            return false;
        }
    }
    with(origin, |k| {
        if !k.change(key, value) {
            return false;
        }
        if let Some(t) = inside::me() {
            // Until the browser has it, what others have stored before does not count.
            *k.pending.entry(key.map(Into::into)).or_insert(0) += 1;
            t.store(origin, key, value);
        }
        true
    })
}
impl Kept {
    /// False if there is no room, or nothing to do.
    fn change(&mut self, key: Option<&str>, value: Option<&str>) -> bool {
        let ok = change(&mut self.map, key, value);
        self.dirty |= ok;
        ok
    }
}
/// The same for a store that does not last.
pub fn change(m: &mut Map, key: Option<&str>, value: Option<&str>) -> bool {
    match (key, value) {
        (Some(k), Some(v)) => set(m, k, v),
        (Some(k), None) => m.remove(k).is_some(),
        (None, _) => !std::mem::take(m).is_empty(),
    }
}

/// In the process of a tab: what the browser says is stored, and what has been changed.
pub fn fill(origin: &str, map: Map) {
    store().maps.entry(origin.into()).or_insert(Kept { site: site_of(origin), map, dirty: false, used: Instant::now(), pending: HashMap::new() });
}
pub fn changed(origin: &str, key: Option<String>, value: Option<String>, mine: bool) {
    let mut s = store();
    let Some(k) = s.maps.get_mut(origin) else { return };
    if mine {
        // The browser has got it. It has told all others in the same order.
        if let Some(n) = k.pending.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                k.pending.remove(&key);
            }
        }
    } else if !k.pending.contains_key(&key) && !k.pending.contains_key(&None) {
        let old = key.as_ref().and_then(|x| k.map.get(x).cloned());
        if k.change(key.as_deref(), value.as_deref()) && (key.is_none() || old != value) {
            drop(s);
            let url = origin.split('^').next().unwrap_or("").to_string() + "/";
            ports::tell(&ports::store_of(origin), None, |gen| Msg::Stored { gen, session: false, key: key.clone(), old: old.clone(), new: value.clone(), url: url.clone() });
        }
    }
}

fn set(m: &mut Map, k: &str, v: &str) -> bool {
    // Without the value that goes away, and counted like everybody does if it could be too much.
    let size = |len: fn(&str) -> usize| m.iter().filter(|o| o.0 != k).map(|(k, v)| len(k) + len(v)).sum::<usize>() + len(k) + len(v);
    if size(str::len) > QUOTA && size(|s| s.encode_utf16().count()) > QUOTA {
        return false;
    }
    m.insert(k.into(), v.into());
    true
}

/// Writes changed origins to disk, and forgets those that nobody has used for a while.
pub fn save() {
    let mut s = store();
    let Some(dir) = s.dir.clone() else { return };
    s.maps.retain(|o, k| {
        if std::mem::take(&mut k.dirty) {
            let p = dir.join(file(o));
            if k.map.is_empty() {
                let _ = std::fs::remove_file(p);
            } else {
                let t: String = k.map.iter().map(|(k, v)| format!("{}\t{}\n", esc(k), esc(v))).collect();
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, t).and_then(|_| std::fs::rename(tmp, p)).is_err() {
                    // Only here from now on.
                    k.used = Instant::now() + KEEP * 1000;
                }
            }
        }
        k.used.elapsed() < KEEP
    });
}

pub fn clear() {
    let mut s = store();
    s.maps.values_mut().for_each(|m| (m.map, m.dirty) = (Map::new(), true));
    if let Some(d) = &s.dir {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "tsv") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// The process of a tab has it from the browser: Windows says less to somebody who is locked in.
#[cfg(windows)]
static ZONE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
#[cfg(windows)]
pub fn settled(zone: String) {
    let _ = ZONE.set(zone);
}

/// Name of the system time zone. Pages ask for it again and again, and the system takes its time.
pub fn local_zone() -> String {
    #[cfg(windows)]
    if let Some(z) = ZONE.get() {
        return z.clone();
    }
    thread_local!(static LAST: std::cell::RefCell<Option<(std::time::Instant, String)>> = Default::default());
    LAST.with_borrow_mut(|l| match l {
        Some((t, z)) if t.elapsed().as_secs() < 1 => z.clone(),
        _ => l.insert((std::time::Instant::now(), zone_now())).1.clone(),
    })
}
fn zone_now() -> String {
    if let Ok(z) = std::env::var("TZ") {
        let z = z.trim_start_matches(':').to_string();
        if !z.is_empty() && zone_offset(&z, 0.).is_some() {
            return z;
        }
    }
    #[cfg(windows)]
    return crate::system::zone_of_user().filter(|z| zone_offset(z, 0.).is_some()).unwrap_or_else(|| "UTC".into());
    #[cfg(not(windows))]
    zone_of_files()
}
#[cfg(not(windows))]
fn zone_of_files() -> String {
    let link = std::fs::read_link("/etc/localtime").ok().and_then(|p| p.to_string_lossy().split("zoneinfo/").nth(1).map(str::to_string));
    link.or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string())).filter(|z| zone_offset(z, 0.).is_some()).unwrap_or_else(|| "UTC".into())
}

/// Offset from UTC in minutes for a zone at a time in milliseconds.
pub fn zone_offset(zone: &str, ms: f64) -> Option<f64> {
    if matches!(zone, "UTC" | "Etc/UTC") {
        return Some(0.);
    }
    if zone.is_empty() || zone.contains("..") || zone.starts_with('/') || !zone.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)) {
        return None;
    }
    #[cfg(windows)]
    return crate::system::zone_offset(zone, ms);
    #[cfg(not(windows))]
    offset_of_files(zone, ms)
}
#[cfg(not(windows))]
fn offset_of_files(zone: &str, ms: f64) -> Option<f64> {
    thread_local!(static CACHE: std::cell::RefCell<HashMap<String, Option<Vec<(i64, i32)>>>> = Default::default());
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let t = c.entry(zone.into()).or_insert_with(|| tzif(&std::fs::read(format!("/usr/share/zoneinfo/{zone}")).ok()?)).as_ref()?;
        let s = (ms / 1000.).floor() as i64;
        let i = t.partition_point(|x| x.0 <= s);
        Some(t[i.saturating_sub(1)].1 as f64 / 60.)
    })
}

/// Transitions of a TZif file as (start, offset seconds); the footer rule is expanded to 2060.
#[cfg(not(windows))]
fn tzif(b: &[u8]) -> Option<Vec<(i64, i32)>> {
    let be = |i: usize, n: usize| -> Option<i64> { Some(b.get(i..i + n)?.iter().fold(if b[i] & 128 != 0 { -1i64 } else { 0 }, |a, x| a << 8 | *x as i64)) };
    let head = |o: usize| -> Option<[usize; 6]> {
        if b.get(o..o + 4)? != b"TZif" {
            return None;
        }
        let mut v = [0; 6];
        for (i, x) in v.iter_mut().enumerate() {
            *x = be(o + 20 + i * 4, 4)? as usize;
        }
        Some(v)
    };
    let [ig, is, lp, nt, ty, ch] = head(0)?;
    let o = 44 + nt * 5 + ty * 6 + ch + lp * 8 + is + ig;
    let [ig, is, lp, nt, ty, ch] = head(o)?;
    let t = o + 44;
    let off = |k: usize| be(t + nt * 9 + k * 6, 4);
    let mut out = vec![(i64::MIN, off(0)? as i32)];
    for i in 0..nt {
        out.push((be(t + i * 8, 8)?, off(*b.get(t + nt * 8 + i)? as usize)? as i32));
    }
    let foot = b.get(t + nt * 9 + ty * 6 + ch + lp * 12 + is + ig + 1..).unwrap_or(&[]);
    let foot = String::from_utf8_lossy(foot.split(|c| *c == b'\n').next().unwrap_or(&[])).into_owned();
    posix(&foot, &mut out);
    Some(out)
}

/// Expands a POSIX rule such as `CET-1CEST,M3.5.0,M10.5.0/3`.
#[cfg(not(windows))]
fn posix(s: &str, out: &mut Vec<(i64, i32)>) {
    fn name(s: &str) -> &str {
        match s.strip_prefix('<') {
            Some(r) => &r[r.find('>').map_or(r.len(), |i| i + 1)..],
            None => s.trim_start_matches(|c: char| c.is_ascii_alphabetic()),
        }
    }
    fn hms(s: &str) -> (i32, &str) {
        let e = s.find(|c: char| !(c.is_ascii_digit() || ":+-".contains(c))).unwrap_or(s.len());
        let neg = s.starts_with('-');
        let v = s[..e].trim_start_matches(['+', '-']).split(':').zip([3600, 60, 1]).map(|(x, k)| x.parse().unwrap_or(0) * k).sum::<i32>();
        (if neg { -v } else { v }, &s[e..])
    }
    let mut p = s.split(',');
    let (std, rest) = hms(name(p.next().unwrap_or("")));
    let (Some(a), Some(z)) = (p.next(), p.next()) else { return };
    let r = name(rest);
    let dst = if r.is_empty() { -std + 3600 } else { -hms(r).0 };
    let last = out.last().map_or(0, |x| x.0);
    let days = |y: i64, m: i64, d: i64| {
        let y = if m <= 2 { y - 1 } else { y };
        let e = y.div_euclid(400);
        let yo = y - e * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        e * 146097 + yo * 365 + yo / 4 - yo / 100 + doy - 719468
    };
    let at = |r: &str, y: i64| -> Option<i64> {
        let (d, t) = r.split_once('/').unwrap_or((r, "2"));
        let v: Vec<i64> = d.strip_prefix('M')?.split('.').filter_map(|x| x.parse().ok()).collect();
        let [m, w, wd] = v[..] else { return None };
        let first = days(y, m, 1);
        let mut day = first + (wd - (first + 4).rem_euclid(7)).rem_euclid(7) + (w - 1) * 7;
        let end = if m == 12 { days(y + 1, 1, 1) } else { days(y, m + 1, 1) };
        while day >= end {
            day -= 7;
        }
        Some(day * 86400 + hms(t).0 as i64)
    };
    for y in 2007..2061 {
        let mut v: Vec<_> = [at(a, y).map(|t| (t + std as i64, dst)), at(z, y).map(|t| (t - dst as i64, -std))].into_iter().flatten().filter(|x| x.0 > last).collect();
        v.sort();
        out.extend(v);
    }
}

pub fn zones() -> Vec<String> {
    #[cfg(windows)]
    let all = crate::system::zones();
    #[cfg(not(windows))]
    let t = std::fs::read_to_string("/usr/share/zoneinfo/tzdata.zi").unwrap_or_default();
    #[cfg(not(windows))]
    let all = t.lines().filter_map(|l| l.strip_prefix("Z ")?.split(' ').next().map(str::to_string));
    let mut v: Vec<String> = all.into_iter().filter(|z| z.contains('/')).collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zone_offsets() {
        assert_eq!(zone_offset("UTC", 0.), Some(0.));
        assert_eq!(zone_offset("../x", 0.), None);
        // 2026-07-01 and 2026-12-01, past and present rules.
        if cfg!(windows) || std::path::Path::new("/usr/share/zoneinfo/Europe/Stockholm").exists() {
            assert_eq!(zone_offset("Europe/Nowhere", 0.), None);
            assert!(zones().iter().any(|z| z == "Europe/Stockholm"));
            assert_eq!((zone_offset("Europe/Stockholm", 1782864000e3), zone_offset("Europe/Stockholm", 1796083200e3)), (Some(120.), Some(60.)));
            assert_eq!((zone_offset("America/New_York", 1782864000e3), zone_offset("Asia/Kolkata", 1796083200e3)), (Some(-240.), Some(330.)));
        }
    }
    #[test]
    fn old_limits_are_forgotten() {
        let item = |t: u64| format!("{{\"data\":\"{{\\\"hp60\\\":480}}\",\"expiration\":9,\"creation\":{t}}}");
        let all = || Map::from([("yt-player-performance-cap".to_string(), item(1_798_000_000_000)), ("yt-player-performance-cap-active-set".into(), item(1_798_500_000_000)), ("yt-player-quality".into(), item(5))]);
        let mut m = all();
        assert!(forgive("https://www.youtube.com", &mut m));
        assert_eq!(m.keys().collect::<Vec<_>>(), ["yt-player-performance-cap-active-set", "yt-player-quality"]);
        assert!(!forgive("https://www.youtube.com", &mut m) && !forgive("https://a.test", &mut all()));
    }
    #[test]
    fn quota() {
        let (mut m, big) = (Map::new(), "x".repeat(3 << 20));
        assert!(set(&mut m, "a", &big) && set(&mut m, "a", &big) && !set(&mut m, "b", &big));
        assert!(set(&mut m, "a", &"ö".repeat(5_000_000)) && !set(&mut m, "b", &"ö".repeat(300_000)));
    }
    #[test]
    fn escaping() {
        assert_eq!(unesc(&esc("a\tb\\n\nc")), "a\tb\\n\nc");
    }
    #[test]
    fn names_of_files() {
        // What profiles have keeps its name.
        assert_eq!(file("https://a.test:8080^b.test"), "https___a.test_8080_b.test.tsv");
        assert_ne!(file("https://a.test^b.test"), file("https://a.test_b.test"));
    }
    #[test]
    fn sites_share() {
        // However one origin came to hold that much, the others of its site get no more.
        fill("https://a.shared.test", Map::from([("k".to_string(), "x".repeat(SITE))]));
        assert!(!store_local("https://b.shared.test", Some("k"), Some("v")) && !store_local("https://b.shared.test^other.test", Some("k"), Some("v")));
        assert!(store_local("https://a.shared.test", Some("k"), Some("v")) && store_local("https://shared.example", Some("k"), Some("v")));
        assert!(store_local("https://b.shared.test", Some("k"), Some("v")));
    }
}
