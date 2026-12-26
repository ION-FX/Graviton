//! Search suggestions for the address bar dropdown, with cache, local matches and polite timeouts.
use super::settings::{self, Settings};
use crate::json::{self, Json};
use crate::net::{net, Kind, Request};
use crate::net::url::Url;
use crate::obj;
use crate::page::{Cmd, Msg};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_ITEMS: usize = 8;
const MAX_Q_CHARS: usize = 200;
const CACHE_TTL: Duration = Duration::from_secs(300);
const NET_TIMEOUT: Duration = Duration::from_millis(4000);

type Cache = HashMap<String, (Vec<String>, Instant)>;

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn cache_get(key: &str) -> Option<Vec<String>> {
    let mut m = cache().lock().unwrap();
    if let Some((_, at)) = m.get(key) {
        if at.elapsed() < CACHE_TTL {
            return m.get(key).map(|(v, _)| v.clone());
        }
    }
    m.remove(key);
    None
}

fn cache_put(key: &str, items: &[String]) {
    let mut m = cache().lock().unwrap();
    if !m.contains_key(key) && m.len() >= 100 {
        if let Some(old) = m.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone()) {
            m.remove(&old);
        }
    }
    m.insert(key.to_string(), (items.to_vec(), Instant::now()));
}

pub fn online_enabled(settings: &Json) -> bool {
    settings.get("searchSuggestions").and_then(Json::as_bool).unwrap_or(true)
}

/// Only well-known public suggestion endpoints of known built-in engines are ever queried.
pub fn suggest_url(engine_id: &str, q: &str) -> Option<String> {
    let q = settings::encode(q);
    match engine_id {
        "google" => Some(format!("https://suggestqueries.google.com/complete/search?client=firefox&q={q}")),
        "duckduckgo" => Some(format!("https://duckduckgo.com/ac/?q={q}&type=list")),
        "bing" => Some(format!("https://api.bing.com/osjson.aspx?query={q}")),
        _ => None,
    }
}

/// Accepts both `["q", ["a", ...]]` and DuckDuckGo's `[{"phrase": ...}]` / `["q", [{"phrase": ...}]]` shapes.
pub fn parse_suggestions(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = std::str::from_utf8(bytes).ok() else { return out };
    let Some(v) = json::parse(text) else { return out };
    let Json::Arr(arr) = &v else { return out };
    if arr.is_empty() {
        return out;
    }
    let list: &[Json] = match &arr[1..] {
        [Json::Arr(inner), ..] => inner.as_slice(),
        _ if arr.iter().all(|x| matches!(x, Json::Obj(_))) => arr.as_slice(),
        _ => return out,
    };
    let mut seen = HashSet::new();
    for item in list {
        let s = match item {
            Json::Str(s) => s.as_str(),
            Json::Obj(_) => item.s("phrase"),
            _ => "",
        };
        let s = s.trim();
        if s.is_empty() || s.chars().count() > MAX_Q_CHARS || s.contains(['\n', '\r']) {
            continue;
        }
        if seen.insert(s.to_lowercase()) {
            out.push(s.to_string());
            if out.len() >= MAX_ITEMS {
                break;
            }
        }
    }
    out
}

fn fetch_url(url: &str, timeout: Duration) -> Result<Vec<String>, String> {
    let u = Url::parse(url).ok_or("bad suggest url")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let mut req = Request::get(u, Kind::Fetch, None);
    req.credentials = false;
    req.cancel = Some(cancel.clone());
    let (tx, rx) = mpsc::channel();
    net().fetch(req, move |r| {
        let _ = tx.send(r);
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(res)) if res.status == 200 => Ok(parse_suggestions(&res.body)),
        Ok(Ok(res)) => Err(format!("HTTP {}", res.status)),
        Ok(Err(e)) => Err(e),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancel.store(true, Ordering::Relaxed);
            Err("suggestions timed out".into())
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("suggestions connection closed".into()),
    }
}

/// Test and harness hook: fetches suggestions from a custom base URL (`{base}?q=<encoded>`).
#[allow(dead_code)]
pub fn suggest_with_base(base: &str, q: &str) -> (Vec<String>, bool) {
    let url = format!("{base}?q={}", settings::encode(q.trim()));
    match fetch_url(&url, Duration::from_secs(4)) {
        Ok(v) => (v, true),
        Err(_) => (vec![], false),
    }
}

fn match_score(title: &str, url: &str, q: &str) -> Option<f64> {
    let t = title.to_lowercase();
    let u = url.to_lowercase();
    let host = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(&u);
    if !q.is_empty() && t.starts_with(q) {
        Some(100.)
    } else if !q.is_empty() && (u.starts_with(q) || host.starts_with(q)) {
        Some(90.)
    } else if !q.is_empty() && t.contains(q) {
        Some(70.)
    } else if !q.is_empty() && u.contains(q) {
        Some(55.)
    } else {
        None
    }
}

/// Local open-tab and history matches, best first, at most 5, deduplicated.
pub fn local_from<'a>(tabs: impl Iterator<Item = (&'a str, &'a str)>, history: Vec<(String, String)>, q_raw: &str) -> Vec<Json> {
    let q = q_raw.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let mut scored: Vec<(f64, usize, Json)> = Vec::new();
    let mut used_urls = HashSet::new();
    for (title, url) in tabs {
        if url.is_empty() || url.starts_with("graviton://") {
            continue;
        }
        if let Some(s) = match_score(title, url, &q) {
            if used_urls.insert(url.to_string()) {
                let label = if title.is_empty() { url } else { title };
                scored.push((s, 0, obj! {"kind": "tab", "label": label, "sub": url, "url": url}));
            }
        }
    }
    for (title, url) in history.into_iter().take(12) {
        if url.is_empty() || used_urls.contains(&url) {
            continue;
        }
        let s = match_score(&title, &url, &q).unwrap_or(35.);
        used_urls.insert(url.clone());
        let label = if title.is_empty() { url.as_str() } else { title.as_str() };
        scored.push((s - 1., 1, obj! {"kind": "history", "label": label, "sub": url.as_str(), "url": url}));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(5).map(|(_, _, j)| j).collect()
}

fn build_reply(online: &[String], template: &str, local: &[Json], online_ok: bool) -> String {
    let mut items: Vec<Json> = Vec::new();
    let mut seen_labels = HashSet::new();
    for s in online {
        let key = s.to_lowercase();
        if seen_labels.insert(key) {
            let url = template.replace("%s", &settings::encode(s));
            items.push(obj! {"kind": "search", "label": s.as_str(), "sub": "", "url": url});
        }
    }
    let mut seen_urls = HashSet::new();
    for it in local {
        if items.len() >= MAX_ITEMS {
            break;
        }
        let label = it.s("label").to_lowercase();
        let url = it.s("url").to_string();
        if seen_labels.contains(&label) || (!url.is_empty() && !seen_urls.insert(url)) {
            continue;
        }
        seen_labels.insert(label);
        items.push(it.clone());
    }
    obj! {"items": items, "online": online_ok}.to_string()
}

/// Answers `search:suggest`. Sends `Cmd::Reply` exactly once, from a worker thread only when network is needed.
pub fn reply(ui_tx: mpsc::Sender<Msg>, id: u32, q_raw: &str, set: &Settings, allow_online: bool, local: Vec<Json>) {
    let q = q_raw.trim().to_string();
    let template = set.engine();
    if q.is_empty() || q.chars().count() > MAX_Q_CHARS || !allow_online {
        let json = build_reply(&[], &template, &local, false);
        let _ = ui_tx.send(Msg::Cmd(Cmd::Reply { id, ok: true, json }));
        return;
    }
    let engine_id = set.v.s("searchEngine");
    let Some(url) = suggest_url(engine_id, &q) else {
        let json = build_reply(&[], &template, &local, false);
        let _ = ui_tx.send(Msg::Cmd(Cmd::Reply { id, ok: true, json }));
        return;
    };
    let key = format!("{engine_id}\u{1}{}", q.to_lowercase());
    if let Some(cached) = cache_get(&key) {
        let json = build_reply(&cached, &template, &local, true);
        let _ = ui_tx.send(Msg::Cmd(Cmd::Reply { id, ok: true, json }));
        return;
    }
    let spawned_local = local.clone();
    let spawned_template = template.clone();
    let spawned_tx = ui_tx.clone();
    let spawned = std::thread::Builder::new().name("search-suggest".into()).stack_size(256 << 10).spawn(move || {
        let (online, ok) = match fetch_url(&url, NET_TIMEOUT) {
            Ok(v) => {
                cache_put(&key, &v);
                (v, true)
            }
            Err(e) => {
                if std::env::var("GRAVITON_LOG").is_ok_and(|v| v.contains("net")) {
                    eprintln!("suggest: {e}");
                }
                (vec![], false)
            }
        };
        let json = build_reply(&online, &spawned_template, &spawned_local, ok);
        let _ = spawned_tx.send(Msg::Cmd(Cmd::Reply { id, ok: true, json }));
    });
    if spawned.is_err() {
        let json = build_reply(&[], &set.engine(), &local, false);
        let _ = ui_tx.send(Msg::Cmd(Cmd::Reply { id, ok: true, json }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn parses_google_and_ddg_and_rejects_garbage() {
        assert_eq!(parse_suggestions(b"[\"q\", [\"alpha\", \"beta\"]]"), vec!["alpha", "beta"]);
        assert_eq!(parse_suggestions(b"[\"q\", [{\"phrase\": \"gamma\"}, {\"phrase\": \"delta\"}]]"), vec!["gamma", "delta"]);
        assert_eq!(parse_suggestions(b"[{\"phrase\": \"x\"}, {\"phrase\": \"X\"}, {\"phrase\": \"y\"}]"), vec!["x", "y"]);
        assert_eq!(parse_suggestions(b"[\"q\", [\"ok\", 12, null, \"OK\", \"   \"]]"), vec!["ok"]);
        let many = format!("[\"q\", [{}]]", (0..20).map(|i| format!("\"s{i}\"")).collect::<Vec<_>>().join(","));
        assert_eq!(parse_suggestions(many.as_bytes()).len(), 8);
        assert!(parse_suggestions(b"not json at all").is_empty());
        assert!(parse_suggestions(b"{\"suggestions\": [\"a\"]}").is_empty());
        assert!(parse_suggestions(b"").is_empty());
        assert!(parse_suggestions(&[0xff, 0xfe, 0x80]).is_empty());
    }

    #[test]
    fn url_selection_and_percent_encoding() {
        let g = suggest_url("google", "rust brows & \"q\" %").unwrap();
        assert!(g.starts_with("https://suggestqueries.google.com/complete/search?client=firefox&q="));
        assert!(g.ends_with("q=rust%20brows%20%26%20%22q%22%20%25"), "{g}");
        let d = suggest_url("duckduckgo", "räksmörgås 测试").unwrap();
        assert!(d.starts_with("https://duckduckgo.com/ac/?q=") && d.ends_with("&type=list"), "{d}");
        assert!(d.contains("%C3%A4") && !d.contains("ä"), "{d}");
        assert!(suggest_url("bing", "how to").unwrap().starts_with("https://api.bing.com/osjson.aspx?query=how%20to"));
        assert!(suggest_url("custom", "secret").is_none());
        assert!(suggest_url("brave", "secret").is_none());
        assert!(suggest_url("ecosia", "secret").is_none());
    }

    #[test]
    fn setting_and_local_ranking() {
        assert!(online_enabled(&obj! {}));
        assert!(online_enabled(&obj! {"searchSuggestions": true}));
        assert!(!online_enabled(&obj! {"searchSuggestions": false}));

        let local = local_from(
            [("Rust language", "https://www.rust-lang.org/"), ("Other page", "https://example.org/rust")].into_iter(),
            vec![("Rust blog".into(), "https://blog.rust-lang.org/".into())],
            "rust",
        );
        assert_eq!(local.len(), 3);
        assert_eq!(local[0].s("kind"), "tab");
        // Merge drops local item whose label matches an online suggestion; other local items follow.
        let out = build_reply(&["Rust language".into(), "rust tutorials".into()], "https://duckduckgo.com/?q=%s", &local, true);
        let parsed = json::parse(&out).unwrap();
        let items = parsed.get("items").unwrap().as_arr();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].s("label"), "Rust language");
        assert_eq!(items[0].s("kind"), "search");
        assert!(items[1].s("url").starts_with("https://duckduckgo.com/?q=rust%20tutorials"));
        assert!(items.iter().all(|i| i.s("label") != "Rust language" || i.s("kind") == "search"));
    }

    #[test]
    fn suggest_with_base_over_local_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let l2 = lines.clone();
        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut s, _) = listener.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_secs(3))).ok();
                let mut reader = BufReader::new(&mut s);
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                        break;
                    }
                }
                l2.lock().unwrap().push(first.trim().to_string());
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (code, body): (&str, &[u8]) = if path.starts_with("/one") {
                    ("200 OK", b"[\"q\", [\"alpha\", \"beta\"]]")
                } else if path.starts_with("/two") {
                    ("200 OK", b"[{\"phrase\":\"gamma\"},{\"phrase\":\"delta\"}]")
                } else if path.starts_with("/three") {
                    ("403 Forbidden", b"blocked")
                } else {
                    ("200 OK", b"<html>not json</html>")
                };
                let head = format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body);
                let _ = s.flush();
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let (a, a_ok) = suggest_with_base(&format!("{base}/one"), "rust brows &");
        assert!(a_ok && a == vec!["alpha", "beta"], "{a:?} {a_ok}");
        let (b, b_ok) = suggest_with_base(&format!("{base}/two"), "gamma");
        assert!(b_ok && b == vec!["gamma", "delta"]);
        let (c, c_ok) = suggest_with_base(&format!("{base}/three"), "blocked");
        assert!(c.is_empty() && !c_ok);
        let (d, d_ok) = suggest_with_base(&format!("{base}/four"), "bad");
        assert!(d_ok && d.is_empty());
        srv.join().unwrap();
        let reqs = lines.lock().unwrap();
        assert!(reqs[0].contains("q=rust%20brows%20%26"), "{reqs:?}");
    }

    // Polite live check run explicitly: cargo test ... live_polite_endpoints -- --ignored
    #[test]
    #[ignore]
    fn live_polite_endpoints() {
        for q in ["rust brows", "how to"] {
            let g = suggest_url("google", q).unwrap();
            let d = suggest_url("duckduckgo", q).unwrap();
            println!("LIVE google {q:?}: {:?}", fetch_url(&g, NET_TIMEOUT));
            println!("LIVE ddg {q:?}: {:?}", fetch_url(&d, NET_TIMEOUT));
        }
    }
}
