//! Cookie jar shared by every tab.
use super::url::{is_suffix, site_of, Url};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    /// Unix seconds; `None` is a session cookie.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Reach,
    /// The site around the frame it belongs to, or nothing.
    pub part: String,
}

/// Where a request comes from. As `SameSite` of a cookie: the farthest place it is sent from.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Default)]
pub enum Reach {
    /// `Strict`: pages of the same site, or the address bar.
    Same,
    /// `Lax`: also links from elsewhere.
    Link,
    /// `None`, or not given: also files, frames and forms in pages of other sites.
    #[default]
    Any,
}

/// How long a cookie may be, and how many a site may have, as in other browsers.
const LARGEST: usize = 4096;
const MOST: usize = 180;

#[derive(Default)]
pub struct Jar {
    pub list: Vec<Cookie>,
    /// What has changed, as long as an extension wants to know.
    pub news: Option<News>,
}
pub struct News {
    /// Cookies, whether they are gone, and why, in the words of `chrome.cookies`.
    pub list: Vec<(Cookie, bool, &'static str)>,
    /// Hears that there is something in a list that was empty.
    pub tell: Box<dyn Fn() + Send>,
}
/// So many of them are kept until somebody looks.
const NEWS: usize = 1000;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Reads a date in any of the ways that servers and scripts write it, as RFC 6265 says: whatever looks like a
/// time, a day, a month or a year is one, the first of each counts, and the rest does not matter.
pub fn parse_date(s: &str) -> Option<i64> {
    let (mut time, mut day, mut mon, mut year) = (None, None, None, None);
    for t in s.split(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric() && c != ':').filter(|t| !t.is_empty()) {
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        let n = || t[..digits].parse::<i64>().ok();
        if t.contains(':') {
            let mut p = t.split(':').map(|x| x.parse::<i64>().ok());
            if let (None, Some(Some(h)), Some(Some(m)), Some(Some(s))) = (time, p.next(), p.next(), p.next()) {
                time = Some((h, m, s));
            }
        } else if day.is_none() && matches!(digits, 1 | 2) {
            day = n();
        } else if let Some(i) = t.get(..3).filter(|_| mon.is_none()).and_then(|t| ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| m.eq_ignore_ascii_case(t))) {
            mon = Some(i as i64 + 1);
        } else if year.is_none() && (2..5).contains(&digits) {
            year = n().map(|n| if n < 70 { n + 2000 } else if n < 100 { n + 1900 } else { n });
        }
    }
    let ((h, min, sec), d, m, y) = (time?, day?, mon?, year?);
    if !(1..=31).contains(&d) || h > 23 || min > 59 || sec > 60 {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + min * 60 + sec)
}

/// Whether nobody on the way can read along. What stays on this computer counts as such.
fn safe(u: &Url) -> bool {
    matches!(u.scheme.as_str(), "https" | "wss") || matches!(u.host.as_str(), "localhost" | "127.0.0.1" | "[::1]") || u.host.ends_with(".localhost")
}

/// Whether a cookie for `of` goes along to `path`.
fn on_path(path: &str, of: &str) -> bool {
    path == of || path.starts_with(of) && (of.ends_with('/') || path.as_bytes().get(of.len()) == Some(&b'/'))
}

impl Cookie {
    /// Whether it is for this address. Who asks, and from where, is another question.
    pub fn fits(&self, url: &Url) -> bool {
        (url.host == self.domain || !self.host_only && url.host.ends_with(&format!(".{}", self.domain))) && on_path(&url.path, &self.path) && (!self.secure || safe(url))
    }
}

impl Jar {
    fn note(&mut self, c: &Cookie, gone: bool, why: &'static str) {
        let Some(n) = self.news.as_mut().filter(|n| n.list.len() < NEWS) else { return };
        n.list.push((c.clone(), gone, why));
        if n.list.len() == 1 {
            (n.tell)();
        }
    }
    /// Takes those away for which `f` says so.
    pub fn remove(&mut self, why: &'static str, f: impl Fn(&Cookie) -> bool) -> Vec<Cookie> {
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.list).into_iter().partition(f);
        self.list = left;
        gone.iter().for_each(|c| self.note(c, true, why));
        if !gone.is_empty() {
            crate::apart::outside::cookies_changed();
        }
        gone
    }
    /// Takes those away whose time is over.
    pub fn tidy(&mut self) {
        let t = now();
        if self.list.iter().any(|c| c.expires.is_some_and(|e| e <= t)) {
            self.remove("expired", |c| c.expires.is_some_and(|e| e <= t));
        }
    }
    /// `from` is where the request came from that this answers.
    pub fn set(&mut self, url: &Url, header: &str, from_js: bool, from: Reach, part: &str) {
        // They would get lost on the way through the profile, or do harm there.
        if header.chars().any(|c| c.is_control()) {
            return;
        }
        let mut parts = header.split(';');
        let first = parts.next().unwrap_or("");
        let (name, value) = first.split_once('=').unwrap_or(("", first));
        let mut c = Cookie {
            name: name.trim().into(),
            value: value.trim().into(),
            domain: url.host.clone(),
            host_only: true,
            path: match url.path.rfind('/') {
                // Not one as long as an address can be made: each cookie would keep its own.
                Some(i) if i > 0 && i <= 1024 => url.path[..i].into(),
                _ => "/".into(),
            },
            expires: None,
            secure: false,
            http_only: false,
            same_site: Reach::Any,
            part: part.into(),
        };
        // Servers turn away requests with too much in them, so nobody keeps larger ones.
        if c.name.is_empty() && c.value.is_empty() || c.name.len() + c.value.len() > LARGEST {
            return;
        }
        // The start of a name says what a cookie promises, however it is written. Without a name the value is
        // all that the server gets, and it reads a name out of it.
        let starts = |s: &str, p: &str| s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
        if c.name.is_empty() && (c.value.contains('=') || starts(&c.value, "__Secure-") || starts(&c.value, "__Host-")) {
            return;
        }
        let mut max_age = None;
        for p in parts {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let v = v.trim();
            // Longer ones are none (RFC 6265bis), or a cookie could be as large as a response's headers.
            if v.len() > 1024 {
                continue;
            }
            match k.trim().to_ascii_lowercase().as_str() {
                "domain" if !v.is_empty() => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    // Reject foreign domains and bare public suffixes.
                    if d != url.host && (!url.host.ends_with(&format!(".{d}")) || !d.contains('.') || site_of(&url.host).len() > d.len()) {
                        return;
                    }
                    // A host under whose name others have theirs keeps its cookies to itself.
                    if !is_suffix(&d) {
                        c.domain = d;
                        c.host_only = false;
                    }
                }
                "path" if v.starts_with('/') => c.path = v.into(),
                "expires" => c.expires = parse_date(v),
                "max-age" => max_age = v.parse::<i64>().ok(),
                "secure" => c.secure = true,
                "httponly" => c.http_only = true,
                "samesite" => {
                    c.same_site = match v.to_ascii_lowercase().as_str() {
                        "strict" => Reach::Same,
                        "lax" => Reach::Link,
                        _ => Reach::Any,
                    }
                }
                _ => {}
            }
        }
        if let Some(m) = max_age {
            c.expires = Some(now().saturating_add(m));
        }
        let safe = safe(url);
        if c.secure && !safe || from_js && c.http_only {
            return;
        }
        // Whoever can change what comes unencrypted must not get at the logins of the encrypted site.
        let within = |a: &str, b: &str| a == b || a.strip_suffix(b).is_some_and(|a| a.ends_with('.'));
        let seen = if c.name.is_empty() { &c.value } else { &c.name };
        if !safe && self.list.iter().any(|o| o.secure && o.name == *seen && o.part == c.part && (within(&o.domain, &c.domain) || within(&c.domain, &o.domain)) && on_path(&c.path, &o.path)) {
            return;
        }
        if from == Reach::Any && c.same_site != Reach::Any {
            return;
        }
        if starts(&c.name, "__Secure-") && !c.secure || starts(&c.name, "__Host-") && (!c.secure || !c.host_only || c.path != "/") {
            return;
        }
        crate::apart::outside::cookies_changed();
        if let Some(i) = self.list.iter().position(|o| o.name == c.name && o.domain == c.domain && o.path == c.path && o.part == c.part) {
            if from_js && self.list[i].http_only {
                return;
            }
            let old = self.list.remove(i);
            self.note(&old, true, if c.expires.is_some_and(|e| e <= now()) { "expired_overwrite" } else { "overwrite" });
        }
        if c.expires.map_or(true, |e| e > now()) {
            let site = site_of(&c.domain);
            let same = self.list.iter().enumerate().filter(|(_, o)| o.part == c.part && site_of(&o.domain) == site);
            if same.clone().count() >= MOST {
                // Scripts that make many should not sign anybody out. And one that came encrypted goes last, and
                // never for one that did not: whoever sits on the line would make room for a cookie of that name.
                let first = |secure: bool| same.clone().filter(|o| o.1.secure == secure).min_by_key(|o| o.1.http_only).map(|o| o.0);
                let Some(i) = first(false).or_else(|| first(true).filter(|_| safe)) else { return };
                let old = self.list.remove(i);
                self.note(&old, true, "evicted");
            }
            self.note(&c, false, "explicit");
            self.list.push(c);
        }
    }

    pub fn get(&mut self, url: &Url, from_js: bool, from: Reach, part: &str) -> String {
        self.tidy();
        let mut m: Vec<&Cookie> = self
            .list
            .iter()
            .filter(|c| c.fits(url) && !(from_js && c.http_only) && from <= c.same_site && c.part == part)
            .collect();
        m.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        m.iter()
            .map(|c| if c.name.is_empty() { c.value.clone() } else { format!("{}={}", c.name, c.value) })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Persistent cookies as tab-separated lines.
    pub fn serialize(&self) -> String {
        let mut s = String::new();
        for c in self.list.iter().filter(|c| c.expires.is_some()) {
            // A space cannot be part of a domain.
            let part = if c.part.is_empty() { String::new() } else { format!(" {}", c.part) };
            s += &format!("{}{part}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", c.domain, c.host_only as u8, c.path, c.expires.unwrap(), c.secure as u8, c.http_only as u8 + 2 * (Reach::Any as u8 - c.same_site as u8), c.name, c.value);
        }
        s
    }

    pub fn deserialize(s: &str) -> Jar {
        let list = s
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(8, '\t').collect();
                (f.len() == 8).then(|| Cookie {
                    domain: f[0].split(' ').next().unwrap_or("").into(),
                    part: f[0].split_once(' ').map_or(String::new(), |p| p.1.into()),
                    host_only: f[1] == "1",
                    path: f[2].into(),
                    expires: f[3].parse().ok(),
                    secure: f[4] == "1",
                    http_only: matches!(f[5], "1" | "3" | "5"),
                    same_site: match f[5] {
                        "4" | "5" => Reach::Same,
                        "2" | "3" => Reach::Link,
                        _ => Reach::Any,
                    },
                    name: f[6].into(),
                    value: f[7].into(),
                })
            })
            .collect();
        Jar { list, news: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jar() {
        let u = Url::parse("https://www.g2g.com/a/b").unwrap();
        let mut j = Jar::default();
        j.set(&u, "a=1; Domain=.g2g.com; Path=/; Secure", false, Reach::Same, "");
        j.set(&u, "h=2; HttpOnly; Path=/", false, Reach::Same, "");
        j.set(&u, "evil=1; Domain=com", false, Reach::Same, "");
        j.set(&u, "other=1; Domain=x.com", false, Reach::Same, "");
        assert_eq!(j.get(&u, false, Reach::Same, ""), "a=1; h=2");
        assert_eq!(j.get(&u, true, Reach::Same, ""), "a=1");
        assert_eq!(j.get(&Url::parse("https://assets.g2g.com/").unwrap(), false, Reach::Same, ""), "a=1");
        assert_eq!(j.get(&Url::parse("http://www.g2g.com/").unwrap(), false, Reach::Same, ""), "h=2");
        j.set(&u, "a=; Domain=.g2g.com; Path=/; Max-Age=0; Secure", true, Reach::Same, "");
        assert_eq!(j.get(&u, true, Reach::Same, ""), "");
    }
    #[test]
    fn same_site() {
        let u = Url::parse("https://a.example/").unwrap();
        let mut j = Jar::default();
        for c in ["s=1; SameSite=Strict; HttpOnly; Max-Age=99", "l=2; SameSite=lax; Max-Age=99", "n=3; SameSite=None; Secure; Max-Age=99", "o=4; Max-Age=99; HttpOnly"] {
            j.set(&u, c, false, Reach::Same, "");
        }
        j.set(&u, "x=5; SameSite=Lax", false, Reach::Any, "");
        j.set(&u, "n=9; Max-Age=99", false, Reach::Any, "b.example");
        for mut j in [Jar::deserialize(&j.serialize()), j] {
            // A frame in another site has cookies of its own.
            assert_eq!(j.get(&u, true, Reach::Any, "b.example"), "n=9");
            assert_eq!(j.get(&u, false, Reach::Same, ""), "s=1; l=2; n=3; o=4");
            assert_eq!(j.get(&u, false, Reach::Link, ""), "l=2; n=3; o=4");
            assert_eq!(j.get(&u, false, Reach::Any, ""), "n=3; o=4");
            assert_eq!(j.get(&u, true, Reach::Same, ""), "l=2; n=3");
        }
    }
    #[test]
    fn dates() {
        assert_eq!(parse_date("Thu, 01 Jan 1970 00:00:10 GMT"), Some(10));
        assert_eq!(parse_date("Sun, 06-Nov-1994 08:49:37 GMT"), Some(784111777));
        // What scripts and PHP write instead.
        for s in ["Sun Nov 06 1994 08:49:37 GMT-0500 (Eastern Standard Time)", "Sun, 06 Nov 1994 08:49:37 +0200", "Sunday, 06-Nov-94 08:49:37 GMT", "Sun Nov  6 08:49:37 1994", "06\tNov/1994_x;8:49:37"] {
            assert_eq!(parse_date(s), Some(784111777), "{s}");
        }
        for s in ["0", "-1", "", "Session", "Sun, 06 Nov 1994", "Sun, 32 Nov 1994 08:49:37 GMT", "Sun, 06 Nov 1994 25:49:37 GMT"] {
            assert_eq!(parse_date(s), None, "{s}");
        }
    }
    #[test]
    fn what_may_be_set() {
        let (s, p) = (Url::parse("https://a.example/x").unwrap(), Url::parse("http://a.example/x").unwrap());
        let mut j = Jar::default();
        j.set(&s, "id=1; Secure; Path=/", false, Reach::Same, "");
        // Whoever sits on the line must not be able to replace what was sent encrypted.
        j.set(&p, "id=2; Path=/", false, Reach::Same, "");
        j.set(&p, "id=3; Path=/x", true, Reach::Same, "");
        j.set(&p, "id=4; Path=/; Domain=a.example", true, Reach::Same, "");
        assert_eq!((j.get(&s, false, Reach::Same, ""), j.get(&p, false, Reach::Same, "")), ("id=1".into(), String::new()));
        j.set(&p, "b=1", false, Reach::Same, "");
        j.set(&Url::parse("wss://a.example/x").unwrap(), "w=1; Secure", false, Reach::Same, "");
        j.set(&s, "id=5; Secure; Path=/", false, Reach::Same, "");
        assert_eq!(j.get(&s, false, Reach::Same, ""), "b=1; w=1; id=5");
        // Servers turn away requests with too much.
        j.set(&s, &format!("big={}", "x".repeat(5000)), true, Reach::Same, "");
        assert_eq!(j.get(&s, false, Reach::Same, ""), "b=1; w=1; id=5");
        j.set(&s, "login=1; HttpOnly; Secure", false, Reach::Same, "");
        (0..400).for_each(|i| j.set(&s, &format!("n{i}=1"), true, Reach::Same, ""));
        let all = j.get(&s, false, Reach::Same, "");
        assert!(all.matches('=').count() <= 180 && all.ends_with("n399=1") && all.contains("login=1"));
        // What stays on this computer is safe.
        let l = Url::parse("http://localhost:8000/").unwrap();
        j.set(&l, "dev=1; Secure", false, Reach::Same, "");
        assert_eq!(j.get(&l, false, Reach::Same, ""), "dev=1");
        // Without a name the value is all that the server sees, and a name counts however it is written.
        let mut j = Jar::default();
        j.set(&s, "id=1; Secure; Path=/", false, Reach::Same, "");
        for c in ["=__Host-sid=evil", "=__secure-sid", "=a=b", "__HOST-x=1; Path=/x; Secure", "__secure-y=1"] {
            j.set(&s, c, false, Reach::Same, "");
        }
        j.set(&p, "id; Path=/x", false, Reach::Same, "");
        assert_eq!(j.get(&s, false, Reach::Same, ""), "id=1");
        // What is too long for an attribute is none.
        j.set(&s, &format!("long=1; Path=/{}", "x".repeat(2000)), false, Reach::Same, "");
        assert!(j.list.iter().any(|c| c.name == "long" && c.path == "/"));
        // A name under which others have theirs keeps its cookies to itself.
        let (all, one) = (Url::parse("http://github.io/").unwrap(), Url::parse("http://evil.github.io/").unwrap());
        j.set(&all, "wide=1; Domain=github.io", false, Reach::Same, "");
        assert_eq!((j.get(&all, false, Reach::Same, ""), j.get(&one, false, Reach::Same, "")), ("wide=1".into(), String::new()));
        // Nor does a crowd of others push out what was sent encrypted, whoever sets the next one, and where
        // all were sent so there is no room for one that is not.
        let mut j = Jar::default();
        j.set(&s, "id=1; Secure", false, Reach::Same, "");
        (0..400).for_each(|i| j.set(&p, &format!("p{i}=1; HttpOnly"), false, Reach::Same, ""));
        j.set(&s, "t=1; Secure", false, Reach::Same, "");
        j.set(&p, "id=2", false, Reach::Same, "");
        assert_eq!(j.list.len(), 180);
        assert_eq!(j.list.iter().filter(|c| c.name == "id").map(|c| c.value.to_string()).collect::<Vec<_>>(), ["1"]);
        let mut j = Jar::default();
        (0..180).for_each(|i| j.set(&s, &format!("s{i}=1; Secure"), true, Reach::Same, ""));
        j.set(&p, "p=1", false, Reach::Same, "");
        assert!(j.list.len() == 180 && j.list.iter().all(|c| c.secure));
    }
}
