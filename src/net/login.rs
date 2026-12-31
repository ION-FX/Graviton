//! Logins that a server asks for itself (`WWW-Authenticate: Basic`), as routers do. They stay in memory
//! until the browser ends, and each goes to the origin that has asked for it, for its pages and what
//! those load from there. The process of a tab never sees them.
use super::cookies::Reach;
use super::{Job, Kind, Net, Request, Response};
use crate::page::js::base64;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// A server wants to know who is there. If this is dropped, nobody has answered.
pub struct Login {
    pub origin: String,
    /// With the port, if that is not the usual one.
    pub host: String,
    /// What the server calls it.
    pub realm: String,
    /// Others in the network cannot read it.
    pub safe: bool,
    /// The one before was wrong.
    pub again: bool,
    done: Option<Box<dyn FnOnce(Option<(String, String)>) + Send>>,
}
impl Login {
    pub fn answer(mut self, who: Option<(String, String)>) {
        self.done.take().into_iter().for_each(|f| f(who.clone()));
    }
}
impl Drop for Login {
    fn drop(&mut self) {
        self.done.take().into_iter().for_each(|f| f(None));
    }
}

/// Asks the user.
#[derive(Clone)]
pub struct Asker(pub Arc<dyn Fn(Login) + Send + Sync>);
impl std::fmt::Debug for Asker {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Asker")
    }
}

#[derive(Default)]
pub struct Logins {
    /// The header for each origin.
    known: Mutex<HashMap<String, String>>,
    /// When the user did not want to log in. The parts of a page do not ask again right after that.
    refused: Mutex<HashMap<String, Instant>>,
    /// For requests that do not bring their own.
    pub asker: RwLock<Option<Asker>>,
}

/// Whether a request may bring a login along: pages may, unless another site sends a form there, and what
/// they load from their own origin. Nobody else, whatever the process says that wants it.
fn may(r: &Request) -> bool {
    let own = || r.initiator.as_ref().is_some_and(|i| i.around.origin.is_none() && i.origin() == r.url.server()) && r.bound.as_ref().is_none_or(|b| **b == *r.url.site());
    r.credentials && if r.kind == Kind::Document { r.reach() != Reach::Any } else { own() && r.reach() == Reach::Same }
}

/// The name of what is protected, if a server wants a login of this kind.
fn realm(r: &Response) -> Option<String> {
    let all = r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("www-authenticate"));
    let mut found = all.flat_map(|h| {
        let l = h.1.to_ascii_lowercase();
        // It may be the second of several, separated by commas like what belongs to each of them.
        let at = l.match_indices("basic").map(|m| m.0).find(|&i| l[..i].trim_end().chars().next_back().is_none_or(|c| c == ',') && !l[i + 5..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-'))?;
        let rest = &h.1[at + 5..];
        let name = l[at + 5..].find("realm=").map(|i| &rest[i + 6..]).unwrap_or("");
        Some(match name.strip_prefix('"') {
            Some(q) => {
                let (mut out, mut c) = (String::new(), q.chars());
                while let Some(x) = c.next().filter(|x| *x != '"') {
                    out.extend(if x == '\\' { c.next() } else { Some(x) });
                }
                out
            }
            None => name.split([',', ' ']).next().unwrap_or("").into(),
        })
    });
    found.next().map(|n| n.chars().filter(|c| !c.is_control()).take(200).collect())
}

fn header(user: &str, pass: &str) -> String {
    format!("Basic {}", base64(format!("{user}:{pass}").as_bytes()))
}

impl Logins {
    /// For the head of a request, if there is one.
    pub(super) fn of(&self, r: &Request) -> Option<String> {
        self.known.lock().unwrap().get(&r.url.server()).filter(|_| may(r)).cloned()
    }
    /// For a connection of a page to its own origin that is no request.
    pub fn at(&self, origin: &str) -> Option<String> {
        self.known.lock().unwrap().get(origin).cloned()
    }
    pub fn clear(&self) {
        self.known.lock().unwrap().clear();
        self.refused.lock().unwrap().clear();
    }
}

impl Net {
    /// Sends a job once more with a login if that is what its answer asks for, perhaps after asking the
    /// user. Returns it if there is nothing to be done.
    pub(super) fn log_in(&'static self, mut job: Job, resp: Response) -> Option<(Job, Response)> {
        let own = job.req.headers.iter().any(|h| h.0.eq_ignore_ascii_case("authorization"));
        let Some(realm) = Some(()).filter(|_| resp.status == 401 && !own && may(&job.req)).and_then(|_| realm(&resp)) else { return Some((job, resp)) };
        let (origin, u) = (job.req.url.server(), &job.req.url);
        let mut l = self.logins.known.lock().unwrap();
        let now = l.get(&origin).cloned();
        let again = job.login.is_some();
        if now.is_some() && now != job.login {
            // Somebody has logged in meanwhile.
            drop(l);
            self.once_more(job);
            return None;
        }
        l.remove(&origin);
        // The address itself can have one, if it is not a stranger's.
        if !u.username.is_empty() && !again && job.req.reach() == Reach::Same {
            let plain = |t: &str| String::from_utf8_lossy(&super::url::percent_decode(t)).into_owned();
            l.insert(origin, header(&plain(&u.username), &plain(&u.password)));
            drop(l);
            self.once_more(job);
            return None;
        }
        drop(l);
        let Some(ask) = job.req.asks.clone().or_else(|| self.logins.asker.read().unwrap().clone()) else { return Some((job, resp)) };
        let mut no = self.logins.refused.lock().unwrap();
        no.retain(|_, t| t.elapsed() < Duration::from_secs(60));
        if job.req.kind != Kind::Document && no.contains_key(&origin) {
            return Some((job, resp));
        }
        drop(no);
        let (host, safe) = (u.host_port(), u.scheme == "https");
        job.login = None;
        let name = origin.clone();
        let done = move |who: Option<(String, String)>| match who {
            Some((user, pass)) => {
                self.logins.known.lock().unwrap().insert(name, header(&user, &pass));
                self.once_more(job);
            }
            None => {
                self.logins.refused.lock().unwrap().insert(name, Instant::now());
                crate::pool::run(move || self.done(job, resp, None))
            }
        };
        ask.0(Login { origin, host, realm, safe, again, done: Some(Box::new(done)) });
        None
    }
    fn once_more(&'static self, mut job: Job) {
        (job.tries, job.got) = (0, None);
        self.push(job, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::url::Url;

    #[test]
    fn what_servers_call_it() {
        let r = |h: &[&str]| realm(&Response { url: Url::parse("http://a/").unwrap(), status: 401, status_text: String::new(), headers: h.iter().map(|h| ("www-authenticate".into(), h.to_string())).collect(), body: Default::default(), redirected: false, times: Default::default() });
        for (h, want) in [("Basic realm=\"My \\\"router\\\"\"", "My \"router\""), ("basic", ""), ("Basic realm=x, charset=\"UTF-8\"", "x"), ("Digest realm=\"a\", nonce=\"b\", Basic realm=\"c\"", "c"), ("Basic Realm=\"\u{202}a\nb\"", "\u{202}ab")] {
            assert_eq!(r(&[h]).as_deref(), Some(want), "{h}");
        }
        assert_eq!(r(&["Bearer realm=\"basic\"", "Digest realm=\"Basic\", nonce=x", "Basic-x realm=1"]), None);
        assert_eq!(r(&["Negotiate", "Basic realm=\"b\""]).as_deref(), Some("b"));
        assert_eq!(r(&[&format!("Basic realm=\"{}", "x".repeat(999))]).unwrap().len(), 200);
    }

    #[test]
    fn who_may_bring_it_along() {
        let u = |s: &str| Url::parse(s).unwrap();
        let q = |url: &str, kind, from: Option<&str>, bound: Option<&str>| Request { bound: bound.map(Into::into), ..Request::get(u(url), kind, from.map(u)) };
        let router = "http://router.lan/x";
        assert!(may(&q(router, Kind::Document, None, None)) && may(&q(router, Kind::Document, Some("https://evil.example/"), None)));
        assert!(!may(&Request { method: "POST".into(), ..q(router, Kind::Document, Some("https://evil.example/"), None) }));
        assert!(may(&q(router, Kind::Image, Some("http://router.lan/"), Some("router.lan"))));
        for (from, bound) in [("https://evil.example/", None), ("http://router.lan:81/", None), ("https://router.lan/", None), ("http://router.lan/", Some("evil.example")), ("http://router.lan/", Some("?"))] {
            for kind in [Kind::Image, Kind::Fetch, Kind::Frame] {
                assert!(!may(&q(router, kind, Some(from), bound)), "{from} {bound:?} {kind:?}");
            }
        }
        assert!(!may(&Request { credentials: false, ..q(router, Kind::Fetch, Some("http://router.lan/"), None) }));
        // What a process says the origin is counts for nothing: a login goes to the server it was given to.
        let l = Logins::default();
        l.known.lock().unwrap().insert("http://router.lan".into(), "Basic x".into());
        let mut liar = q("http://evil.example/x", Kind::Document, None, Some("evil.example"));
        liar.url.around.origin = Some("http://router.lan".into());
        assert_eq!(l.of(&liar), None);
        assert_eq!(l.of(&q(router, Kind::Document, None, None)).as_deref(), Some("Basic x"));
        let mut from = u("http://evil.router.lan/");
        from.around.origin = Some("http://router.lan".into());
        assert!(!may(&Request { initiator: Some(from), ..q(router, Kind::Image, None, Some("router.lan")) }));
    }
}
