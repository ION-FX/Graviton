//! `Content-Security-Policy`: what a page has said it is made of, so that something which somebody has slipped into
//! its text does nothing. Here is only what the rules mean. Whoever starts something asks them: the document for
//! its files, styles and scripts, `net` again for each address that a server sends a request on to.
use super::url::{default_port, percent_decode};
use super::{Response, Url};
use crate::apart::wire::Wire;
use crate::page::js::base64;
use ring::digest;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// The beginning of the error of a request that the rules have stopped. After it are the numbers of those rules.
const BLOCKED: &str = "blocked by the Content Security Policy of the page";
/// More than any page has. Everything that a page starts goes through all of them.
const MAX_POLICIES: usize = 64;

/// What something is, as far as the rules know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// `eval()` and the like.
    Script,
    ScriptElem,
    ScriptAttr,
    StyleElem,
    StyleAttr,
    Img,
    Font,
    Media,
    Connect,
    Worker,
    Frame,
    Object,
    Base,
    Form,
    /// Text that becomes markup or code without being one of the objects that the page trusts.
    Trusted,
    /// Who may make such objects.
    Trusting,
    /// Connections to other pages.
    Peers,
}
impl Dir {
    /// The directives that speak about it. The first that is there counts, and the first of all is what it is called.
    fn names(self) -> &'static [&'static str] {
        match self {
            Dir::Script => &["script-src", "default-src"],
            Dir::ScriptElem => &["script-src-elem", "script-src", "default-src"],
            Dir::ScriptAttr => &["script-src-attr", "script-src", "default-src"],
            Dir::StyleElem => &["style-src-elem", "style-src", "default-src"],
            Dir::StyleAttr => &["style-src-attr", "style-src", "default-src"],
            Dir::Img => &["img-src", "default-src"],
            Dir::Font => &["font-src", "default-src"],
            Dir::Media => &["media-src", "default-src"],
            Dir::Connect => &["connect-src", "default-src"],
            Dir::Worker => &["worker-src", "child-src", "script-src", "default-src"],
            Dir::Frame => &["frame-src", "child-src", "default-src"],
            Dir::Object => &["object-src", "default-src"],
            Dir::Base => &["base-uri"],
            Dir::Form => &["form-action"],
            Dir::Trusted => &["require-trusted-types-for"],
            Dir::Trusting => &["trusted-types"],
            Dir::Peers => &["webrtc"],
        }
    }
    pub fn name(self) -> &'static str {
        self.names()[0]
    }
    /// Whether it brings code, for which a nonce and `'strict-dynamic'` count as well.
    fn runs(self) -> bool {
        matches!(self, Dir::ScriptElem | Dir::Worker)
    }
}

/// What the text of `crossorigin` says about cookies.
pub fn cookies(how: &str) -> bool {
    how.eq_ignore_ascii_case("use-credentials")
}

/// Why a file may be trusted, apart from where it is, and how it is asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trust {
    pub nonce: String,
    /// It stands in the text of the page. `'strict-dynamic'` trusts only what scripts have added.
    pub parsed: bool,
    /// What `integrity` says about the file.
    pub sums: String,
    /// An extension wants it, for which the rules of the page do not go.
    pub free: bool,
    /// What `crossorigin` says, if it is there: whether other origins get cookies.
    pub cross: Option<bool>,
}

/// One policy, as a server or a `<meta>` has given it.
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    pub text: Arc<str>,
    /// It only wants to be told, and stops nothing.
    pub quiet: bool,
    /// It has come with the answer of the server.
    head: bool,
    /// Where it comes from, which is what `'self'` means, also for a document that has inherited it.
    own: Url,
    dirs: Vec<(String, Vec<String>)>,
}
/// A rule that something has broken.
#[derive(Clone, Debug, PartialEq)]
pub struct Broken {
    /// Which of the policies.
    pub no: usize,
    pub dir: Dir,
    /// Whether the beginning of the text may be told.
    pub sample: bool,
}
/// All policies of a document. Something has to please each of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Csp {
    l: Arc<Vec<Policy>>,
    /// A page around this one wants everything over a safe line, which goes for what is in it as well.
    around: bool,
}

/// Those of a document that is there, for its frames as well: a `<meta>` may bring more at any time.
#[derive(Debug, Default)]
pub struct Live {
    rules: Mutex<Csp>,
    /// See `Csp::strict`. Every text that becomes markup asks for it.
    strict: AtomicU8,
    /// What frames have broken, with the policies of that moment and the address.
    news: Mutex<Vec<(Csp, Vec<Broken>, String)>>,
}
impl Live {
    pub fn new(c: Csp) -> Arc<Live> {
        Arc::new(Live { strict: c.strict().into(), rules: Mutex::new(c), news: Default::default() })
    }
    pub fn get(&self) -> Csp {
        self.rules.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn strict(&self) -> u8 {
        self.strict.load(Relaxed)
    }
    pub fn set(&self, c: Csp) {
        self.strict.store(c.strict(), Relaxed);
        *self.rules.lock().unwrap_or_else(|e| e.into_inner()) = c;
    }
    /// A frame says what it was sent to that the page around it does not want.
    pub fn tell(&self, c: Csp, l: Vec<Broken>, blocked: String) {
        let mut news = self.news.lock().unwrap_or_else(|e| e.into_inner());
        if !l.is_empty() && news.len() < 100 {
            news.push((c, l, blocked));
        }
    }
    pub fn news(&self) -> Vec<(Csp, Vec<Broken>, String)> {
        std::mem::take(&mut *self.news.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Policy {
    fn read(text: &str, quiet: bool, head: bool, own: &Url) -> Option<Policy> {
        let mut dirs: Vec<(String, Vec<String>)> = vec![];
        for d in text.split(';') {
            let mut w = d.split_ascii_whitespace();
            let Some(name) = w.next().map(str::to_ascii_lowercase) else { continue };
            // The first one counts, so that nobody can add something weaker behind it. What no policy can have in it
            // makes a directive mean nothing, as in other browsers.
            if !d.bytes().all(|c| c.is_ascii_graphic() || c.is_ascii_whitespace()) || dirs.iter().any(|x| x.0 == name) {
                continue;
            }
            // These say something about the answer of the server, and mean nothing within the page.
            if !head && matches!(name.as_str(), "frame-ancestors" | "sandbox" | "report-uri") {
                continue;
            }
            dirs.push((name, w.map(Into::into).collect()));
        }
        // What is in a blob belongs to the page that has made it.
        let own = if own.scheme == "blob" { Url::parse(&own.path).unwrap_or(own.clone()) } else { own.clone() };
        (!dirs.is_empty()).then(|| Policy { text: text.trim().into(), quiet, head, own: Url { around: Default::default(), ..own }, dirs })
    }
    /// What it says about something, if it says anything.
    fn list(&self, dir: Dir) -> Option<&[String]> {
        dir.names().iter().find_map(|n| self.dirs.iter().find(|d| d.0 == *n)).map(|d| &*d.1)
    }
    fn has(l: &[String], word: &str) -> bool {
        l.iter().any(|s| s.eq_ignore_ascii_case(word))
    }
    /// Whether a file may come from an address. `turned`: a server has sent the request on to there.
    fn lets(&self, dir: Dir, u: &Url, turned: bool, t: &Trust) -> bool {
        let Some(l) = self.list(dir) else { return true };
        if (dir.runs() || dir == Dir::StyleElem) && nonce(l, &t.nonce) {
            return true;
        }
        // `worker-src` and what stands in for it but `script-src` are about addresses alone.
        let code = dir == Dir::ScriptElem || dir == Dir::Worker && !self.dirs.iter().any(|d| matches!(d.0.as_str(), "worker-src" | "child-src"));
        if code && (summed(l, &t.sums) || Policy::has(l, "'strict-dynamic'")) {
            return !t.parsed || summed(l, &t.sums);
        }
        l.iter().any(|s| fits(s, u, &self.own, turned))
    }
    /// Whether code or style may stand in the page itself.
    fn lets_inline(&self, dir: Dir, address: bool, key: Option<&str>, text: &str) -> bool {
        let Some(l) = self.list(dir) else { return true };
        let code = matches!(dir, Dir::ScriptElem | Dir::ScriptAttr);
        // Whoever has given out a nonce or a hash means only that. The other word is there for old browsers.
        let exact = l.iter().any(|s| nonce_of(s).is_some() || sum_of(s).is_some() || code && s.eq_ignore_ascii_case("'strict-dynamic'"));
        if !exact && Policy::has(l, "'unsafe-inline'") {
            return true;
        }
        let element = matches!(dir, Dir::ScriptElem | Dir::StyleElem) && !address;
        if element && key.is_some_and(|k| nonce(l, k)) {
            return true;
        }
        (element || Policy::has(l, "'unsafe-hashes'")) && l.iter().filter_map(|s| sum_of(s)).any(|(a, v)| same_sum(v, &base64(digest::digest(a, text.as_bytes()).as_ref())))
    }
    fn lets_eval(&self, wasm: bool) -> bool {
        self.list(Dir::Script).is_none_or(|l| Policy::has(l, "'unsafe-eval'") || wasm && Policy::has(l, "'wasm-unsafe-eval'"))
    }
    /// Whether text has to be trusted before it becomes markup or code.
    fn wants_trust(&self) -> bool {
        self.list(Dir::Trusted).is_some_and(|l| Policy::has(l, "'script'"))
    }
    /// Whether there may be a policy with this name. `had`: there has been one already.
    fn lets_policy(&self, name: &str, had: bool) -> bool {
        self.list(Dir::Trusting).is_none_or(|l| (!had || Policy::has(l, "'allow-duplicates'")) && l.iter().any(|s| s == "*" || s == name))
    }
}

impl Csp {
    /// What the server has said about its answer.
    pub fn of(r: &Response) -> Csp {
        let mut c = Csp::default();
        for (k, v) in &r.headers {
            match k.to_ascii_lowercase().as_str() {
                "content-security-policy" => c.add(v, false, true, &r.url),
                "content-security-policy-report-only" => c.add(v, true, true, &r.url),
                _ => {}
            }
        }
        c
    }
    /// The same from the text of a page, where it cannot ask to be told only.
    pub fn meta(&mut self, text: &str, own: &Url) {
        // The same once more would say nothing new, but tell everything twice.
        if self.l.len() <= MAX_POLICIES && !self.l.iter().any(|p| !p.head && *p.text == *text.trim()) {
            self.add(text, false, false, own);
        }
    }
    fn add(&mut self, text: &str, quiet: bool, head: bool, own: &Url) {
        let l = Arc::make_mut(&mut self.l);
        for p in text.split(',').filter_map(|t| Policy::read(t, quiet, head, own)) {
            // One policy too many must not free the page of it: those that stop something go first, and if there are too
            // many of them, nothing is allowed any more.
            if l.len() >= MAX_POLICIES {
                match l.iter().rposition(|p| p.quiet).filter(|_| !quiet) {
                    Some(i) => drop(l.remove(i)),
                    None if quiet => continue,
                    None => {
                        if l.len() == MAX_POLICIES {
                            l.extend(Policy::read("default-src 'none'; base-uri 'none'; form-action 'none'", false, head, own));
                        }
                        continue;
                    }
                }
            }
            l.push(p);
        }
    }
    /// Those of a page in a frame, `outer` being the ones of the page around it.
    pub fn within(self, outer: &Csp) -> Csp {
        Csp { around: self.around || outer.upgrades(), ..self }
    }
    pub fn is_empty(&self) -> bool {
        self.l.is_empty()
    }
    pub fn policies(&self) -> &[Policy] {
        &self.l
    }
    /// Whether the page wants everything over a safe line.
    pub fn upgrades(&self) -> bool {
        self.around || self.l.iter().any(|p| !p.quiet && p.dirs.iter().any(|d| d.0 == "upgrade-insecure-requests"))
    }
    /// Whether the nonces of the page are out of reach for what can only read its attributes, like a style.
    pub fn hides(&self) -> bool {
        self.l.iter().any(|p| p.head)
    }
    /// Whether one of those that are in `l` stops something.
    pub fn stops(&self, l: &[Broken]) -> bool {
        l.iter().any(|b| self.l.get(b.no).is_some_and(|p| !p.quiet))
    }
    fn all(&self, dir: Dir, ok: impl Fn(&Policy) -> bool) -> Vec<Broken> {
        let sample = |p: &Policy| p.list(dir).is_some_and(|l| Policy::has(l, "'report-sample'"));
        self.l.iter().enumerate().filter(|(_, p)| !ok(p)).map(|(no, p)| Broken { no, dir, sample: sample(p) }).collect()
    }
    /// The rules that a request to an address breaks.
    pub fn request(&self, dir: Dir, u: &Url, turned: bool, t: &Trust) -> Vec<Broken> {
        // What a page may use of an extension is for the extension to say.
        if self.is_empty() || u.is_ext() {
            return vec![];
        }
        self.all(dir, |p| p.lets(dir, u, turned, t))
    }
    /// Whether it is only because of what `integrity` says that a file may come from there. Then it has to be that file.
    pub fn by_sum(&self, dir: Dir, u: &Url, t: &Trust) -> bool {
        !t.sums.is_empty() && self.request(dir, u, false, t) != self.request(dir, u, false, &Trust { sums: String::new(), ..t.clone() })
    }
    /// The same for code or style in the page itself. `key` is the nonce of the element, unless it may not have one,
    /// and `parsed` as in `Trust`.
    pub fn inline(&self, dir: Dir, key: Option<&str>, parsed: bool, text: &str) -> Vec<Broken> {
        self.all(dir, |p| dir == Dir::ScriptElem && !parsed && p.list(dir).is_some_and(|l| Policy::has(l, "'strict-dynamic'")) || p.lets_inline(dir, false, key, text))
    }
    /// The same for a `javascript:` address.
    pub fn address(&self, text: &str) -> Vec<Broken> {
        self.all(Dir::ScriptElem, |p| p.lets_inline(Dir::ScriptElem, true, None, text))
    }
    /// The same for text that a script makes into code.
    pub fn eval(&self, wasm: bool) -> Vec<Broken> {
        // What the page trusts may become code if it says so, as nothing else gets this far then.
        let trusts = !wasm && self.l.iter().any(|p| !p.quiet && p.wants_trust());
        self.all(Dir::Script, |p| p.lets_eval(wasm) || trusts && p.list(Dir::Script).is_some_and(|l| Policy::has(l, "'trusted-types-eval'")))
    }
    /// Whether text has to be trusted before it becomes markup or code: 2, or 1 if the page only wants to be told.
    fn strict(&self) -> u8 {
        self.l.iter().filter(|p| p.wants_trust()).map(|p| if p.quiet { 1 } else { 2 }).max().unwrap_or(0)
    }
    /// The rules that text breaks which is not.
    pub fn untrusted(&self) -> Vec<Broken> {
        self.told(Dir::Trusted, |p| !p.wants_trust())
    }
    /// The same for a policy that makes such text, by its name.
    pub fn policy(&self, name: &str, had: bool) -> Vec<Broken> {
        self.told(Dir::Trusting, |p| p.lets_policy(name, had))
    }
    /// The same for connections to other pages. Anything but the one word means that there are none.
    pub fn peers(&self) -> Vec<Broken> {
        self.all(Dir::Peers, |p| p.list(Dir::Peers).is_none_or(|l| l.len() == 1 && Policy::has(l, "'allow'")))
    }
    /// Those of which the beginning of the text is always told.
    fn told(&self, dir: Dir, ok: impl Fn(&Policy) -> bool) -> Vec<Broken> {
        self.all(dir, ok).into_iter().map(|b| Broken { sample: true, ..b }).collect()
    }
}

/// Goes with a request, so that it does not get anywhere that the page has ruled out.
#[derive(Clone, Debug)]
pub struct Guard {
    pub rules: Csp,
    pub dir: Dir,
    pub trust: Trust,
    /// Whether the page wants a safe line, by its own rules or those of the page around it.
    pub upgrade: bool,
    /// Somebody else has something to say as well: a form can lead into a frame.
    pub also: Option<Box<Guard>>,
}
impl Guard {
    /// The address that a server sends the request on to, or the error if the page does not want that.
    pub fn turn(&self, to: &Url) -> Result<Url, String> {
        let to = if self.upgrade { safer(to) } else { to.clone() };
        let l = self.rules.request(self.dir, &to, true, &self.trust);
        if self.rules.stops(&l) {
            return Err(error(&l));
        }
        self.also.as_ref().map_or(Ok(to.clone()), |g| g.turn(&to))
    }
}

impl Guard {
    /// The rules that are broken by where an answer has come from in the end, or that have stopped it on the way.
    pub fn end<T>(&self, res: &Result<T, String>, last: impl FnOnce(&T) -> Option<Url>) -> Vec<Broken> {
        match res {
            Ok(r) => last(r).map_or(vec![], |u| self.rules.request(self.dir, &u, true, &self.trust)),
            Err(e) => told(e).map_or(vec![], |t| t.1).into_iter().map(|no| Broken { no, dir: self.dir, sample: false }).collect(),
        }
    }
}

/// From one process to another. The text says everything, and is read again there.
impl Wire for Csp {
    fn put(&self, o: &mut Vec<u8>) {
        self.around.put(o);
        self.l.iter().map(|p| (p.text.to_string(), (p.quiet, p.head), p.own.clone())).collect::<Vec<_>>().put(o);
    }
    fn get(i: &mut &[u8]) -> Option<Csp> {
        let (around, l) = (Wire::get(i)?, Vec::<(String, (bool, bool), Url)>::get(i)?);
        let l = l.iter().take(MAX_POLICIES + 1).filter_map(|(t, (quiet, head), own)| Policy::read(t, *quiet, *head, own)).collect();
        Some(Csp { l: Arc::new(l), around })
    }
}
pub fn error(l: &[Broken]) -> String {
    let name = l.first().map_or("", |b| b.dir.name());
    format!("{BLOCKED} ({name} {})", l.iter().map(|b| b.no.to_string()).collect::<Vec<_>>().join(","))
}
/// Whether that is what has gone wrong: the name of the directive and the numbers of the policies.
pub fn told(e: &str) -> Option<(&str, Vec<usize>)> {
    let (name, l) = e.strip_prefix(BLOCKED)?.strip_prefix(" (")?.strip_suffix(')')?.split_once(' ')?;
    Some((name, l.split(',').filter_map(|n| n.parse().ok()).collect()))
}

/// An address over a safe line, if it is not safe already.
pub fn safer(u: &Url) -> Url {
    let mut u = u.clone();
    if !matches!(u.host.as_str(), "localhost" | "127.0.0.1" | "[::1]") && !u.host.ends_with(".localhost") {
        match u.scheme.as_str() {
            "http" => u.scheme = "https".into(),
            "ws" => u.scheme = "wss".into(),
            _ => return u,
        }
        // The port that stood for the open line is not the one of the safe line.
        u.port = u.port.filter(|p| !matches!(p, 80 | 443));
    }
    u
}

/// An address as others may be told of it. What it holds itself is nobody's business.
pub fn told_as(u: &Url) -> String {
    if !u.is_http() && !matches!(u.scheme.as_str(), "ws" | "wss") {
        return u.scheme.clone();
    }
    Url { username: String::new(), password: String::new(), ..u.without_fragment() }.to_string()
}

/// The same for the page around a frame. Where a frame has gone by itself, only its own site knows, and there can be
/// secrets in that. Other browsers do not tell apart who has sent it there either.
pub fn told_around(u: &Url, page: Option<&Url>) -> String {
    if !u.is_http() || page.is_some_and(|p| p.origin() == u.server()) { told_as(u) } else { u.server() }
}
/// Whether the attributes of a script look as if something before it had swallowed the beginning of its tag.
pub fn torn<'a>(mut l: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    let bad = |s: &str| { let s = s.to_ascii_lowercase(); ["<script", "<style", "<link"].iter().any(|t| s.contains(t)) };
    l.any(|a| bad(a.0) || bad(a.1))
}

fn nonce_of(s: &str) -> Option<&str> {
    let s = s.strip_suffix('\'')?;
    s.get(..7).filter(|p| p.eq_ignore_ascii_case("'nonce-"))?;
    Some(&s[7..]).filter(|n| !n.is_empty())
}
fn nonce(l: &[String], key: &str) -> bool {
    let key = key.trim_matches(|c: char| c.is_ascii_whitespace());
    !key.is_empty() && l.iter().any(|s| nonce_of(s) == Some(key))
}
fn sum_of(s: &str) -> Option<(&'static digest::Algorithm, &str)> {
    sum(s.strip_prefix('\'')?.strip_suffix('\'')?)
}
fn sum(s: &str) -> Option<(&'static digest::Algorithm, &str)> {
    let (a, v) = s.split_once('-').filter(|x| !x.1.is_empty())?;
    let a = match a.to_ascii_lowercase().as_str() {
        "sha256" => &digest::SHA256,
        "sha384" => &digest::SHA384,
        "sha512" => &digest::SHA512,
        _ => return None,
    };
    Some((a, v))
}
/// Both ways of writing base64 are allowed there.
fn same_sum(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim_end_matches('=').replace('-', "+").replace('_', "/");
    n(a) == n(b)
}
/// Whether all that `integrity` allows a file to be is in the list. Then `holds` has to say that the file is that.
fn summed(l: &[String], sums: &str) -> bool {
    let mut own = sums.split_ascii_whitespace().filter_map(|s| sum(s.split('?').next()?)).peekable();
    own.peek().is_some() && own.all(|(a, v)| l.iter().filter_map(|s| sum_of(s)).any(|(b, w)| a == b && same_sum(v, w)))
}
/// The same for an answer. `open`: the page may read it. If not, it would learn from this what is in there.
pub fn sound(sums: &str, open: bool, body: &[u8]) -> Result<(), String> {
    let any = || sums.split_ascii_whitespace().filter_map(|s| sum(s.split('?').next()?)).next().is_some();
    if sums.is_empty() || (open || !any()) && holds(sums, body) {
        return Ok(());
    }
    Err(if open { "the file is not the one that `integrity` stands for" } else { "`integrity` needs `crossorigin` for a file of another origin" }.into())
}
/// Whether a file is what `integrity` says. Only the strongest kind that is given counts.
pub fn holds(sums: &str, body: &[u8]) -> bool {
    let l = sums.split_ascii_whitespace().filter_map(|s| sum(s.split('?').next()?)).collect::<Vec<_>>();
    let Some(best) = l.iter().map(|s| s.0.output_len()).max() else { return true };
    l.iter().filter(|s| s.0.output_len() == best).any(|(a, v)| same_sum(v, &base64(digest::digest(a, body).as_ref())))
}

/// Whether an address is among those that a source in a policy stands for. `own` is where the policy comes from, and
/// `turned` that a server has sent somebody on to there: the path would tell the page where that was.
pub fn fits(src: &str, u: &Url, own: &Url, turned: bool) -> bool {
    let s = src.to_ascii_lowercase();
    let web = |s: &str| matches!(s, "http" | "https" | "ws" | "wss");
    // What is asked for in the open may always come over a safe line instead.
    let scheme = |a: &str, b: &str| a == b || matches!(a, "http" | "ws") && web(b) || matches!(a, "https" | "wss") && matches!(b, "https" | "wss");
    let port = |u: &Url| u.port.or(default_port(&u.scheme)).unwrap_or(0);
    if s == "*" {
        return web(&u.scheme) || u.scheme == own.scheme && own.scheme != "data";
    }
    if s == "'self'" {
        let usual = |u: &Url| u.port.is_none() || u.port == default_port(&u.scheme);
        return !matches!(own.scheme.as_str(), "data" | "about") && scheme(&own.scheme, &u.scheme) && u.host == own.host && (port(u) == port(own) || usual(u) && usual(own));
    }
    if s.starts_with('\'') {
        return false;
    }
    if let Some(sch) = s.strip_suffix(':').filter(|x| !x.contains([':', '/', '.', '*'])) {
        return scheme(sch, &u.scheme);
    }
    // The path keeps its letters as they are.
    let (sch, rest) = src.split_once("://").map_or((None, src), |x| (Some(x.0.to_ascii_lowercase()), x.1));
    let (at, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    let at = at.to_ascii_lowercase();
    let (host, want) = match at.rsplit_once(':') {
        Some((h, p)) if !p.ends_with(']') => (h, Some(p)),
        _ => (at.as_str(), None),
    };
    let sch_ok = match &sch {
        Some(s) => scheme(s, &u.scheme),
        None => scheme(&own.scheme, &u.scheme),
    };
    let host_ok = !u.host.is_empty() && match host.strip_prefix("*.") {
        Some(d) => u.host.strip_suffix(d).is_some_and(|r| r.ends_with('.')),
        None => host == "*" || u.host == host,
    };
    let port_ok = match want {
        Some("*") => true,
        Some(p) => p.parse() == Ok(port(u)) || p == "80" && port(u) == 443,
        None => u.port.is_none() || u.port == default_port(&u.scheme),
    };
    sch_ok && host_ok && port_ok && (turned || below(path, &u.path))
}
/// Whether a path is the one that a source names, or below it if that ends with a slash.
fn below(src: &str, path: &str) -> bool {
    let src = src.split(['?', '#']).next().unwrap_or("");
    if src.is_empty() || src == "/" {
        return true;
    }
    let whole = !src.ends_with('/');
    let (a, b) = (src.split('/').collect::<Vec<_>>(), path.split('/').collect::<Vec<_>>());
    // The last piece of a source that ends with a slash is empty.
    let n = if whole { a.len() } else { a.len() - 1 };
    (if whole { a.len() == b.len() } else { b.len() >= a.len() }) && a[..n].iter().zip(&b).all(|(x, y)| percent_decode(x) == percent_decode(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }
    fn csp(l: &[&str]) -> Csp {
        let mut c = Csp::default();
        l.iter().for_each(|t| c.add(t, false, true, &u("https://a.example/dir/page")));
        c
    }

    #[test]
    fn where_things_may_come_from() {
        let own = u("https://a.example/dir/page");
        let ok = |s: &str, to: &str| fits(s, &u(to), &own, false);
        // The site itself, also over a safer line, but not under it or beside it.
        assert!(ok("'self'", "https://a.example/x") && ok("'SELF'", "https://a.example:443/") && ok("'self'", "wss://a.example/s"));
        assert!(!ok("'self'", "http://a.example/x") && !ok("'self'", "https://b.a.example/") && !ok("'self'", "https://a.example:8443/") && !ok("'self'", "data:,x"));
        assert!(fits("'self'", &u("https://a.example/"), &u("http://a.example/"), false));
        // A star is the web, and not what a page can write itself.
        assert!(ok("*", "https://b.example/") && ok("*", "http://b.example:81/") && ok("*", "wss://b.example/") && !ok("*", "data:text/plain,x") && !ok("*", "blob:https://a.example/1"));
        assert!(ok("data:", "data:,x") && ok("BLOB:", "blob:https://a.example/1") && ok("https:", "https://b.example/") && !ok("https:", "http://b.example/") && ok("http:", "https://b.example/"));
        assert!(!ok("'none'", "https://a.example/") && !ok("'unsafe-inline'", "https://a.example/") && !ok("", "https://a.example/"));
        // Hosts and what is below them.
        assert!(ok("b.example", "https://b.example/") && ok("B.Example", "https://b.example/") && !ok("b.example", "http://b.example/") && !ok("b.example", "https://x.b.example/"));
        assert!(ok("*.b.example", "https://x.b.example/") && ok("*.b.example", "https://y.x.b.example/") && !ok("*.b.example", "https://b.example/") && !ok("*.b.example", "https://evilb.example/"));
        assert!(ok("http://b.example", "https://b.example/") && !ok("https://b.example", "http://b.example/") && ok("https://*", "https://b.example/") && ok("ws://b.example", "wss://b.example/"));
        assert!(!ok("b.example", "https://b.example.evil.test/") && !ok("b.example", "https://evil.test/b.example") && !ok("b.example", "https://b.example@evil.test/"));
        // Ports.
        assert!(!ok("b.example", "https://b.example:8443/") && ok("b.example:8443", "https://b.example:8443/") && ok("b.example:*", "https://b.example:8443/") && ok("https://b.example:443", "https://b.example/"));
        assert!(ok("http://b.example:80", "https://b.example/") && !ok("b.example:x", "https://b.example/") && ok("[::1]:*", "https://[::1]:99/"));
        // Paths, which nobody hears of after a redirect.
        assert!(ok("b.example/js/", "https://b.example/js/a.js?x") && ok("b.example/js/", "https://b.example/js/x/a.js") && !ok("b.example/js/", "https://b.example/js") && !ok("b.example/js", "https://b.example/js/a.js"));
        assert!(ok("b.example/a.js", "https://b.example/a.js") && !ok("b.example/a.js", "https://b.example/A.js") && ok("b.example/%61.js", "https://b.example/a.js") && ok("b.example/", "https://b.example/x"));
        assert!(!ok("b.example/a.js", "https://b.example/b.js") && fits("b.example/a.js", &u("https://b.example/b.js"), &own, true));
        // A document without an origin has no `'self'`.
        assert!(!fits("'self'", &u("data:,x"), &u("data:,y"), false));
    }

    #[test]
    fn which_directive_speaks() {
        let t = Trust::default();
        let ok = |p: &str, d: Dir, to: &str| !csp(&[p]).stops(&csp(&[p]).request(d, &u(to), false, &t));
        let (a, b) = ("https://a.example/x", "https://b.example/x");
        for d in [Dir::ScriptElem, Dir::StyleElem, Dir::Img, Dir::Font, Dir::Media, Dir::Connect, Dir::Worker, Dir::Frame, Dir::Object] {
            assert!(ok("default-src 'self'", d, a) && !ok("default-src 'self'", d, b) && ok("base-uri 'none'", d, b), "{d:?}");
            assert!(!ok("default-src 'none'", d, a) && !ok("default-src", d, a), "{d:?}");
        }
        // These are on their own.
        assert!(ok("default-src 'none'", Dir::Base, b) && ok("default-src 'none'", Dir::Form, b) && !ok("base-uri 'self'", Dir::Base, b) && !ok("form-action 'self'", Dir::Form, b));
        assert!(ok("default-src 'none'; IMG-src b.example", Dir::Img, b) && !ok("script-src 'self'; script-src b.example", Dir::ScriptElem, b));
        assert!(ok("script-src 'none'; script-src-elem b.example", Dir::ScriptElem, b) && !ok("script-src b.example; script-src-elem 'none'", Dir::ScriptElem, b));
        assert!(ok("child-src b.example; script-src 'none'", Dir::Worker, b) && ok("script-src b.example", Dir::Worker, b) && !ok("worker-src 'none'; script-src b.example", Dir::Worker, b));
        assert!(ok("child-src b.example", Dir::Frame, b) && !ok("frame-src 'none'; child-src b.example", Dir::Frame, b));
        // All policies have to agree, whether they come in one header or in two.
        assert!(!ok("img-src *, img-src 'self'", Dir::Img, b));
        let two = csp(&["img-src *", "img-src 'self'"]);
        assert_eq!(two.request(Dir::Img, &u(b), false, &t), [Broken { no: 1, dir: Dir::Img, sample: false }]);
        // What only wants to be told stops nothing.
        let mut c = Csp::default();
        c.add("img-src 'none'", true, true, &u(a));
        let l = c.request(Dir::Img, &u(b), false, &t);
        assert!(l.len() == 1 && !c.stops(&l));
        // The files of an extension are not for the page to rule out.
        assert!(ok("script-src 'none'", Dir::ScriptElem, "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/x.js"));
    }

    #[test]
    fn peers() {
        let ok = |p: &str| csp(&[p]).peers().is_empty();
        assert!(ok("default-src 'none'; connect-src 'none'") && ok("webrtc 'allow'") && ok("WebRTC 'ALLOW'") && ok("webrtc 'allow'; webrtc 'block'"));
        assert!(!ok("webrtc 'block'") && !ok("webrtc") && !ok("webrtc 'other'") && !ok("webrtc allow") && !ok("webrtc 'allow' 'block'") && !ok("webrtc 'allow' 'allow'"));
        // The strictest one counts.
        let c = csp(&["webrtc 'allow'", "webrtc 'block'"]);
        assert!(c.stops(&c.peers()) && c.peers().len() == 1 && c.peers()[0].dir.name() == "webrtc");
    }
    /// What wants text to be trusted, and who may do that.
    #[test]
    fn trusted_types() {
        let c = |p: &str| csp(&[p]);
        assert_eq!(["img-src x", "require-trusted-types-for 'script'", "require-trusted-types-for", "require-trusted-types-for 'style'", "require-trusted-types-for 'SCRIPT'"].map(|p| c(p).strict()), [0, 2, 0, 0, 2]);
        let b = c("require-trusted-types-for 'script'");
        assert!(b.stops(&b.untrusted()) && b.untrusted()[0].sample && c("trusted-types a").untrusted().is_empty());
        let ok = |p: &str, name: &str, had: bool| c(p).policy(name, had).is_empty();
        assert!(ok("trusted-types a b", "a", false) && ok("trusted-types a b", "b", false) && !ok("trusted-types a b", "c", false) && !ok("trusted-types a b", "A", false));
        assert!(!ok("trusted-types a", "a", true) && ok("trusted-types a 'allow-duplicates'", "a", true) && !ok("trusted-types a 'allow-duplicates'", "b", false));
        assert!(ok("trusted-types *", "x", false) && !ok("trusted-types *", "x", true) && !ok("trusted-types 'none'", "x", false) && !ok("trusted-types", "x", false) && ok("script-src 'none'", "x", true));
        // Text that has been trusted may become code if a policy says so, but only if text has to be.
        let e = |p: &str| c(p).eval(false).is_empty();
        assert!(!e("script-src 'self' 'trusted-types-eval'") && e("script-src 'self' 'trusted-types-eval'; require-trusted-types-for 'script'") && !e("script-src 'self'; require-trusted-types-for 'script'"));
    }

    #[test]
    fn trusted_scripts() {
        let b = u("https://b.example/x.js");
        let ok = |p: &str, d: Dir, nonce: &str, parsed: bool| {
            let c = csp(&[p]);
            !c.stops(&c.request(d, &b, false, &Trust { nonce: nonce.into(), parsed, ..Default::default() }))
        };
        assert!(ok("script-src 'nonce-abc'", Dir::ScriptElem, "abc", true) && !ok("script-src 'nonce-abc'", Dir::ScriptElem, "ABC", true) && !ok("script-src 'nonce-abc'", Dir::ScriptElem, "", true));
        assert!(!ok("script-src 'nonce-'", Dir::ScriptElem, "", true) && ok("style-src 'nonce-abc'", Dir::StyleElem, "abc", true) && !ok("img-src 'nonce-abc'", Dir::Img, "abc", true));
        let p = "script-src 'strict-dynamic' 'nonce-abc' https: 'self'";
        assert!(ok(p, Dir::ScriptElem, "abc", true) && ok(p, Dir::ScriptElem, "", false) && !ok(p, Dir::ScriptElem, "", true) && ok(p, Dir::Worker, "", false));
        // For `worker-src` that word means nothing.
        assert!(!ok("worker-src 'strict-dynamic'", Dir::Worker, "", false));
        // A file that is known by its hash.
        let text = b"alert(1)";
        let sum = format!("sha256-{}", base64(digest::digest(&digest::SHA256, text).as_ref()));
        let c = csp(&[&format!("script-src '{sum}'")]);
        let lets = |sums: &str| c.request(Dir::ScriptElem, &b, false, &Trust { sums: sums.into(), parsed: true, ..Default::default() }).is_empty();
        assert!(lets(&sum) && !lets("") && !lets(&format!("{sum} sha256-other")) && !lets("nonsense"));
        assert!(holds(&sum, text) && !holds(&sum, b"alert(2)") && holds("", b"x") && !holds(&format!("{sum} sha512-xx"), text));
        // A page that may not read a file does not hear whether it has guessed what is in there.
        assert!(sound(&sum, true, text).is_ok() && sound(&sum, true, b"alert(2)").is_err());
        assert_eq!(sound(&sum, false, text), sound(&sum, false, b"alert(2)"));
        assert!(sound(&sum, false, text).is_err() && sound("", false, text).is_ok() && sound("nonsense", false, text).is_ok());
    }

    #[test]
    fn inline_code() {
        let ok = |p: &str, d: Dir, key: Option<&str>, t: &str| {
            let c = csp(&[p]);
            !c.stops(&c.inline(d, key, true, t))
        };
        let (s, h, st) = (Dir::ScriptElem, Dir::ScriptAttr, Dir::StyleElem);
        assert!(!ok("script-src 'self'", s, None, "x") && ok("script-src 'unsafe-inline'", s, None, "x") && ok("script-src 'unsafe-inline'", h, None, "x") && ok("img-src 'none'", s, None, "x"));
        assert!(!ok("default-src *", s, None, "x") && !ok("default-src *", st, None, "x") && !ok("default-src *", Dir::StyleAttr, None, "x"));
        // A nonce or hash makes the older word mean nothing.
        assert!(!ok("script-src 'unsafe-inline' 'nonce-a'", s, None, "x") && ok("script-src 'unsafe-inline' 'nonce-a'", s, Some("a"), "x") && !ok("script-src 'unsafe-inline' 'nonce-a'", h, Some("a"), "x"));
        assert!(!ok("script-src 'unsafe-inline' 'strict-dynamic'", s, None, "x") && ok("style-src 'unsafe-inline' 'strict-dynamic'", st, None, "x"));
        // `echo -n "alert('Hello, world.');" | openssl dgst -sha256 -binary | openssl base64`, from the standard.
        let sum = "'sha256-qznLcsROx4GACP2dm0UCKCzCG+HiZ1guq6ZZDob/Tng='";
        assert!(ok(&format!("script-src {sum}"), s, None, "alert('Hello, world.');") && !ok(&format!("script-src {sum}"), s, None, "alert('Hello, world.') ;"));
        assert!(ok(&format!("script-src {}", sum.replace('+', "-").replace('/', "_")), s, None, "alert('Hello, world.');"));
        assert!(!ok(&format!("script-src {sum}"), h, None, "alert('Hello, world.');") && ok(&format!("script-src {sum} 'unsafe-hashes'"), h, None, "alert('Hello, world.');"));
        assert!(ok("script-src 'none'; script-src-attr 'unsafe-inline'", h, None, "x") && !ok("script-src 'none'; script-src-attr 'unsafe-inline'", s, None, "x"));
        let addr = |p: &str| !csp(&[p]).stops(&csp(&[p]).address("alert('Hello, world.');"));
        assert!(addr("script-src 'unsafe-inline'") && !addr("script-src 'self'") && !addr(&format!("script-src {sum}")) && addr(&format!("script-src {sum} 'unsafe-hashes'")) && !addr("script-src 'nonce-a' 'unsafe-inline'"));
        assert!(csp(&["script-src 'report-sample'"]).inline(s, None, true, "x")[0].sample);
        assert!(ok("script-src 'nonce-a'", s, Some(" a\n"), "x") && !ok("script-src 'nonce-a'", s, Some("a a"), "x"));
        // What a trusted script adds is trusted too, but only as an element.
        let c = csp(&["script-src 'strict-dynamic' 'nonce-a'"]);
        assert!(c.inline(s, None, false, "x").is_empty() && !c.inline(s, None, true, "x").is_empty() && !c.inline(h, None, false, "x").is_empty() && !csp(&["script-src 'nonce-a'"]).inline(s, None, false, "x").is_empty());
        let ev = |p: &str, w: bool| csp(&[p]).eval(w).is_empty();
        assert!(!ev("script-src 'self'", false) && ev("script-src 'unsafe-eval'", false) && !ev("default-src 'wasm-unsafe-eval'", false) && ev("default-src 'wasm-unsafe-eval'", true) && ev("script-src-elem 'none'", false) && ev("script-src 'unsafe-eval'", true));
    }

    #[test]
    fn headers_and_elements() {
        let r = |h: &[(&str, &str)]| Response { url: u("https://a.example/x"), status: 200, status_text: String::new(), headers: h.iter().map(|h| (h.0.into(), h.1.into())).collect(), body: Default::default(), redirected: false, times: Default::default() };
        let c = Csp::of(&r(&[("Content-Security-Policy", "img-src 'self', , font-src x ;; "), ("content-security-policy-report-only", "default-src 'none'"), ("x", "img-src y")]));
        let l = c.policies().iter().map(|p| (&*p.text, p.quiet)).collect::<Vec<_>>();
        assert_eq!(l, [("img-src 'self'", false), ("font-src x ;;", false), ("default-src 'none'", true)]);
        assert!(c.hides() && !c.upgrades() && Csp::of(&r(&[("Content-Security-Policy", "UPGRADE-insecure-requests")])).upgrades() && !Csp::of(&r(&[("Content-Security-Policy-Report-Only", "upgrade-insecure-requests")])).upgrades());
        let mut m = Csp::default();
        m.meta("sandbox; frame-ancestors 'none'; report-uri /x", &u("https://a.example/"));
        assert!(m.is_empty());
        m.meta("img-src 'self'", &u("https://a.example/"));
        m.meta(" img-src 'self' ", &u("https://a.example/"));
        assert!(m.policies().len() == 1 && !m.hides());
        // Those that stop nothing do not take the place of one that does.
        let mut many = Csp::default();
        (0..MAX_POLICIES + 5).for_each(|_| many.add("img-src *", true, true, &u("https://a.example/")));
        many.add("img-src 'none'", false, true, &u("https://a.example/"));
        assert!(many.policies().len() == MAX_POLICIES && many.stops(&many.request(Dir::Img, &u("https://a.example/"), false, &Trust::default())));
        // Too many of the others allow nothing, and do not grow without end.
        (0..MAX_POLICIES + 5).for_each(|i| many.add(&format!("img-src https://a.example/{i}"), false, false, &u("https://a.example/")));
        assert!(many.policies().len() == MAX_POLICIES + 1 && !many.address("x").is_empty());
        let mut o = vec![];
        many.put(&mut o);
        assert_eq!(Csp::get(&mut &o[..]).unwrap(), many);
        // A blob is of the page that has made it.
        let mut b = Csp::default();
        b.meta("img-src 'self'", &u("blob:https://a.example/123"));
        assert!(b.request(Dir::Img, &u("https://a.example/i"), false, &Trust::default()).is_empty() && !b.request(Dir::Img, &u("https://b.example/i"), false, &Trust::default()).is_empty());
    }

    #[test]
    fn on_the_way() {
        let g = |p: &str, upgrade| Guard { rules: csp(&[p]), dir: Dir::Img, trust: Trust::default(), upgrade, also: None };
        assert_eq!(g("img-src b.example/a.png", false).turn(&u("https://b.example/other")).unwrap().to_string(), "https://b.example/other");
        let e = g("img-src 'self'", false).turn(&u("https://b.example/")).unwrap_err();
        assert!(told(&e) == Some(("img-src", vec![0])) && told("timeout").is_none() && e.contains("blocked"));
        // The safe line is there before anybody asks whether the open one would do.
        assert_eq!(g("img-src https:", true).turn(&u("http://b.example:80/x")).unwrap().to_string(), "https://b.example/x");
        assert!(g("img-src https:", false).turn(&u("http://b.example/x")).is_err());
        let s = |x: &str| safer(&u(x)).to_string();
        assert!(s("ws://b.example/") == "wss://b.example/" && s("http://b.example:8080/") == "https://b.example:8080/" && s("http://localhost/") == "http://localhost/" && s("data:,x") == "data:,x");
        assert!(told_as(&u("https://me:pw@b.example/x?q#f")) == "https://b.example/x?q" && told_as(&u("data:text/html,secret")) == "data" && told_as(&u("blob:https://a.example/1")) == "blob");
        let (a, sealed) = (u("https://a.example/p"), Url { around: crate::net::url::Around { origin: Some("null".into()), ..Default::default() }, ..u("https://a.example/p") });
        assert_eq!([told_around(&u("https://b.example/x?code=1"), Some(&a)), told_around(&u("https://a.example/x?q#f"), Some(&a)), told_around(&u("https://a.example/x?q"), Some(&sealed)), told_around(&u("data:,x"), Some(&a))], ["https://b.example", "https://a.example/x?q", "https://a.example", "data"]);
    }
}
