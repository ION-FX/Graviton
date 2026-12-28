//! Match patterns: which addresses an extension means, like `https://*.example.com/news/*`.
use crate::net::url::{self, Url};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Host {
    Any,
    /// This one, and everything below it if the second part is set.
    One(String, bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Port {
    Any,
    One(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    /// As it was written, to show it.
    pub text: String,
    /// `<all_urls>` has all of `SCHEMES`.
    schemes: Vec<String>,
    host: Host,
    port: Port,
    path: String,
}

const SCHEMES: [&str; 5] = ["http", "https", "ws", "wss", "file"];

/// Whether a text fits a pattern where `*` stands for anything, and `?` for one letter if `one` is set.
pub fn glob(p: &str, t: &str, one: bool) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (p.chars().collect(), t.chars().collect());
    let (mut i, mut k) = (0, 0);
    // Where to go on after the last `*` if what comes next does not fit.
    let mut back = None;
    while k < t.len() {
        match p.get(i) {
            Some('*') => {
                back = Some((i + 1, k));
                i += 1;
            }
            Some(c) if *c == t[k] || one && *c == '?' => (i, k) = (i + 1, k + 1),
            _ => {
                let Some((a, b)) = back else { return false };
                (i, k, back) = (a, b + 1, Some((a, b + 1)));
            }
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

impl Pattern {
    /// The error is for whoever has written the pattern.
    pub fn parse(s: &str) -> Result<Pattern, String> {
        if s == "<all_urls>" {
            return Ok(Pattern { text: s.into(), schemes: SCHEMES.map(String::from).into(), host: Host::Any, port: Port::Any, path: "/*".into() });
        }
        let bad = |why: &str| format!("\u{201c}{s}\u{201d} is not a match pattern: {why}. It should look like https://*.example.com/*");
        let (scheme, rest) = s.split_once("://").ok_or_else(|| bad("there is no :// in it"))?;
        let schemes: Vec<String> = match scheme {
            "*" => vec!["http".into(), "https".into(), "ws".into(), "wss".into()],
            // A page is asked for with http, and its sockets belong to it.
            "http" => vec!["http".into(), "ws".into()],
            "https" => vec!["https".into(), "wss".into()],
            "ws" | "wss" | "file" | "ftp" | "chrome-extension" => vec![scheme.into()],
            _ => return Err(bad(&format!("Graviton does not know {scheme}://"))),
        };
        if scheme == "file" {
            let path = rest.strip_prefix('/').ok_or_else(|| bad("the address of a file has three slashes"))?;
            return Ok(Pattern { text: s.into(), schemes, host: Host::Any, port: Port::Any, path: format!("/{path}") });
        }
        let (host, path) = rest.split_once('/').ok_or_else(|| bad("there has to be a / after the name of the website"))?;
        let (host, port) = match host.rsplit_once(':').filter(|(h, _)| !h.starts_with('[') || h.ends_with(']')) {
            Some((h, "*")) => (h, Port::Any),
            Some((h, p)) => (h, Port::One(p.parse().map_err(|_| bad("the port is not a number"))?)),
            None => (host, Port::Any),
        };
        let host = match host {
            "" => return Err(bad("the name of the website is missing")),
            "*" => Host::Any,
            h => {
                let (h, below) = h.strip_prefix("*.").map_or((h, false), |h| (h, true));
                if h.contains('*') {
                    return Err(bad("a * in the name of a website can only stand for its first part, as in *.example.com"));
                }
                // The same letters as in addresses.
                let u = Url::parse(&format!("https://{h}/")).filter(|u| !u.host.is_empty() && u.path == "/").ok_or_else(|| bad("this is not the name of a website"))?;
                Host::One(u.host, below)
            }
        };
        Ok(Pattern { text: s.into(), schemes, host, port, path: format!("/{path}") })
    }

    fn host(&self, u: &Url) -> bool {
        let port = |p| match self.port {
            Port::Any => true,
            Port::One(n) => p == Some(n),
        };
        self.schemes.contains(&u.scheme) && port(u.port.or(url::default_port(&u.scheme))) && match &self.host {
            Host::Any => true,
            Host::One(h, below) => u.host == *h || *below && u.host.strip_suffix(h.as_str()).is_some_and(|r| r.ends_with('.')),
        }
    }
    /// Whether it means this address.
    pub fn fits(&self, u: &Url) -> bool {
        self.host(u) && glob(&self.path, &u.path_query(), false)
    }
    /// The same for the right to reach something, which is one for whole websites.
    pub fn reaches(&self, u: &Url) -> bool {
        self.host(u)
    }
    /// Whether it is about nothing but pages from the disk.
    pub fn only_files(&self) -> bool {
        self.schemes == ["file"]
    }
    /// Whether it means all websites.
    pub fn all(&self) -> bool {
        self.host == Host::Any && self.schemes.iter().any(|s| s == "https" || s == "http")
    }
    /// Whether everything that `o` reaches is reached by this one.
    pub fn covers(&self, o: &Pattern) -> bool {
        let host = match (&self.host, &o.host) {
            (Host::Any, _) => true,
            (_, Host::Any) => false,
            (Host::One(a, true), Host::One(b, _)) => a == b || b.strip_suffix(a.as_str()).is_some_and(|r| r.ends_with('.')),
            (Host::One(a, false), Host::One(b, below)) => a == b && !below,
        };
        host && (self.port == Port::Any || self.port == o.port) && o.schemes.iter().all(|s| self.schemes.contains(s))
    }
    /// Whether it reaches anything of a website, as `Url::site` calls it.
    pub fn touches(&self, site: &str) -> bool {
        match &self.host {
            Host::Any => !self.only_files(),
            Host::One(h, below) => crate::net::url::site_of(h) == site || *below && site.strip_suffix(h.as_str()).is_some_and(|r| r.ends_with('.')),
        }
    }
    /// The website, to tell people.
    pub fn site(&self) -> String {
        match &self.host {
            Host::Any if self.only_files() => "files on this computer".into(),
            Host::Any => "all websites".into(),
            Host::One(h, true) => format!("{h} and everything below it"),
            Host::One(h, false) => h.clone(),
        }
    }
}

/// For lists of patterns.
pub fn any(l: &[Pattern], u: &Url) -> bool {
    l.iter().any(|p| p.fits(u))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &str) -> Pattern {
        Pattern::parse(s).unwrap()
    }
    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn globs() {
        for (g, t, ok) in [("*", "", true), ("a*c", "abc", true), ("a*c", "abcd", false), ("a*b*c", "aXbYbZc", true), ("*/x", "/a/x", true), ("a?c", "abc", false), ("", "", true), ("", "a", false), ("a**", "a", true)] {
            assert_eq!(glob(g, t, false), ok, "{g} {t}");
        }
        assert!(glob("a?c", "abc", true) && !glob("a?c", "ac", true));
        // Must not take forever.
        assert!(!glob(&("a*".repeat(40) + "c"), &"a".repeat(4000), false));
    }

    #[test]
    fn patterns_touch_sites() {
        for (s, site, ok) in [("<all_urls>", "example.com", true), ("file:///*", "example.com", false), ("https://a.b.example.com/*", "example.com", true), ("*://*.example.com/x", "example.com", true), ("*://*.co.uk/*", "example.co.uk", true), ("*://*.ample.com/*", "example.com", false), ("*://example.com/*", "example.net", false)] {
            assert_eq!(p(s).touches(site), ok, "{s} {site}");
        }
    }

    #[test]
    fn patterns_fit_addresses() {
        for (s, a, ok) in [
            ("<all_urls>", "https://a.example/x?y#z", true),
            ("<all_urls>", "file:///home/a", true),
            ("<all_urls>", "graviton://newtab/", false),
            ("<all_urls>", "about:blank", false),
            ("*://*/*", "http://a.example/", true),
            ("*://*/*", "file:///a", false),
            ("https://*/*", "http://a.example/", false),
            ("https://*.example.com/*", "https://example.com/", true),
            ("https://*.example.com/*", "https://a.b.example.com/", true),
            ("https://*.example.com/*", "https://notexample.com/", false),
            ("https://*.example.com/*", "https://example.com.evil.net/", false),
            ("https://*.example.com/*", "https://evil.net/https://example.com/", false),
            ("https://example.com/*", "https://www.example.com/", false),
            ("https://example.com/*", "https://user@example.com:443/", true),
            ("https://EXAMPLE.com/*", "https://example.com/", true),
            ("https://räksmörgås.se/*", "https://räksmörgås.se/a", true),
            ("https://example.com/", "https://example.com/a", false),
            ("https://example.com/a*b", "https://example.com/a/x?q=b", true),
            ("https://example.com/a", "https://example.com/a#part", true),
            ("https://example.com/a", "https://example.com/a?b", false),
            ("http://localhost:8000/*", "http://localhost:8000/", true),
            ("http://localhost:8000/*", "http://localhost:9000/", false),
            ("http://localhost/*", "http://localhost:9000/", true),
            ("http://localhost:*/*", "http://localhost:9000/", true),
            ("http://localhost:80/*", "http://localhost/", true),
            ("http://127.0.0.1/*", "http://127.0.0.1:81/x", true),
            ("http://[::1]:81/*", "http://[::1]:81/x", true),
            ("https://a.example/*", "wss://a.example/socket", true),
            ("file:///home/*", "file:///home/x.html", true),
        ] {
            assert_eq!(p(s).fits(&u(a)), ok, "{s} {a}");
        }
        // For a right, only the website counts.
        assert!(p("https://a.example/only/this").reaches(&u("https://a.example/other")));
        assert!(!p("https://a.example/*").reaches(&u("https://b.example/")));
    }

    #[test]
    fn wrong_patterns_say_why() {
        for (s, why) in [
            ("example.com", "://"),
            ("https://example.com", "/ after"),
            ("https://exam*ple.com/*", "first part"),
            ("https://*example.com/*", "first part"),
            ("https:///*", "missing"),
            ("https://a.example:x/*", "port"),
            ("https://a b/*", "not the name"),
            ("gopher://a/*", "gopher"),
            ("file://a/*", "three slashes"),
            ("", "://"),
        ] {
            let e = Pattern::parse(s).unwrap_err();
            assert!(e.contains(why), "{s}: {e}");
        }
    }

    #[test]
    fn patterns_cover_others() {
        for (a, b, ok) in [
            ("<all_urls>", "https://a.example/*", true),
            ("*://*/*", "<all_urls>", false),
            ("https://*.a.example/*", "https://b.a.example/*", true),
            ("https://*.a.example/*", "https://*.b.a.example/*", true),
            ("https://a.example/*", "https://*.a.example/*", false),
            ("https://a.example/*", "http://a.example/*", false),
            ("https://a.example/*", "https://a.example:81/*", true),
            ("https://a.example:81/*", "https://a.example/*", false),
        ] {
            assert_eq!(p(a).covers(&p(b)), ok, "{a} {b}");
        }
    }
}
