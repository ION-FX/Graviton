//! `chrome.declarativeNetRequest`: rules by which an extension blocks, leads elsewhere and changes what pages ask
//! for. An ad blocker has tens of thousands of them and every request is compared with them, so a book of rules
//! has an index: only those are looked at that are filed under the host or under a word of the address.
use crate::json::Json;
use crate::net::url::Url;
use crate::net::Kind;
use crate::shell::adblock::{pattern, suffixes};
use crate::shell::filters::{hash, host_key, key, page_key, word, words};
use crate::shell::regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// The kinds of requests, by their bits. The last ones never happen in Graviton, but rules may name them.
pub const TYPES: [&str; 15] = [
    "main_frame", "sub_frame", "stylesheet", "script", "image", "font", "object", "xmlhttprequest", "ping", "csp_report", "media", "websocket", "webtransport", "webbundle", "other",
];
pub const PAGE: u16 = 1;
pub const FRAME: u16 = 2;
const METHODS: [&str; 9] = ["connect", "delete", "get", "head", "options", "patch", "post", "put", "other"];
/// Headers that say how a message is put together, or to whom it goes. Nobody but the browser may write them.
const OURS: [&str; 8] = ["host", "content-length", "transfer-encoding", "connection", "upgrade", "te", "trailer", "keep-alive"];
/// A rule for more names than that is not filed under each of them.
const FEW: usize = 48;

pub fn type_of(kind: Kind, u: &Url) -> u16 {
    1 << match kind {
        Kind::Document => 0,
        Kind::Frame => 1,
        Kind::Style => 2,
        Kind::Script => 3,
        Kind::Image => 4,
        Kind::Font => 5,
        Kind::Media => 10,
        Kind::Fetch if u.scheme.starts_with("ws") => 11,
        Kind::Fetch => 7,
    }
}
pub fn type_name(bit: u16) -> &'static str {
    TYPES[(bit.trailing_zeros() as usize).min(14)]
}

/// What a rule does. Of those with the same priority the first one here wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Act {
    Headers,
    Redirect,
    Upgrade,
    Block,
    AllowAll,
    Allow,
}
const HOST: u8 = 1;
const START: u8 = 2;
const END: u8 = 4;
const CASE: u8 = 8;
const REGEX: u8 = 16;

struct Rule {
    id: u32,
    prio: u32,
    act: Act,
    flags: u8,
    /// 1: only for the site itself, 2: only for others.
    party: u8,
    types: u16,
    methods: u16,
    text: (u32, u32),
    /// Which `More` it has, if any.
    more: u32,
}
/// What most rules do not have.
#[derive(Default)]
struct More {
    to: Names,
    not_to: Names,
    from: Names,
    not_from: Names,
    top: Names,
    not_top: Names,
    tabs: Vec<i32>,
    not_tabs: Vec<i32>,
    lead: Option<Lead>,
    heads: Option<Heads>,
}
/// Hashes of hosts, sorted.
type Names = Box<[u64]>;
/// Where a rule leads to.
enum Lead {
    Url(String),
    /// A file of the extension.
    File(String),
    Change(Json),
    /// With what the groups of the regular expression have matched.
    Put(String),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Set,
    Append,
    Remove,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub name: String,
    pub how: How,
    pub value: String,
}
/// For the question and for the answer.
pub type Heads = (Vec<Head>, Vec<Head>);

/// Rules that belong together: a file of the extension, or those that it has added itself.
pub struct Book {
    pub name: String,
    rules: Vec<Rule>,
    more: Vec<More>,
    /// All texts of patterns.
    text: String,
    index: Vec<(u32, u32)>,
    /// Those that let everything on a page through.
    frees: bool,
    regexes: RwLock<HashMap<u32, Option<Arc<Regex>>>>,
}

/// A request, prepared for comparing it with rules.
pub struct Ask<'a> {
    pub url: &'a Url,
    raw: String,
    low: String,
    host: (usize, usize),
    pub types: u16,
    method: u16,
    pub from: Option<&'a Url>,
    third: bool,
    to: Vec<u64>,
    who: Vec<u64>,
    top: Vec<u64>,
    pub tab: i32,
    keys: Vec<u32>,
}
fn names(host: &str) -> Vec<u64> {
    if host.is_empty() { vec![] } else { suffixes(host).map(|h| hash(h.as_bytes())).collect() }
}
fn has(l: &[u64], n: &[u64]) -> bool {
    n.iter().any(|h| l.binary_search(h).is_ok())
}
impl<'a> Ask<'a> {
    pub fn new(url: &'a Url, types: u16, method: &str, from: Option<&'a Url>, tab: i32) -> Option<Ask<'a>> {
        let raw = url.without_fragment().to_string();
        let low = raw.to_ascii_lowercase();
        let at = low.find(&url.host)?;
        let m = method.to_ascii_lowercase();
        let method = 1 << METHODS.iter().position(|x| *x == m).unwrap_or(8);
        let host = from.map_or("", |f| f.host.as_str());
        let mut keys: Vec<u32> = suffixes(&url.host).map(host_key).collect();
        keys.extend(low.as_bytes().split(|c| !word(*c)).filter(|w| w.len() > 1).map(key));
        keys.extend(suffixes(host).map(|h| page_key(key(h.as_bytes()))));
        keys.push(0);
        keys.sort_unstable();
        keys.dedup();
        let third = from.is_some_and(|f| f.site() != url.site());
        let top = if types == PAGE { &url.host } else { from.map_or("", |f| f.page()) };
        Some(Ask { host: (at, at + url.host.len()), types, method, from, third, to: names(&url.host), who: names(host), top: names(top), tab, keys, raw, low, url })
    }
}

// ---------------------------------------------------------------- reading rules

fn list<'j>(j: &'j Json, k: &str) -> Result<Option<Vec<&'j str>>, String> {
    let Some(l) = j.get(k) else { return Ok(None) };
    let l: Vec<&str> = l.as_arr().iter().filter_map(Json::as_str).collect();
    if l.is_empty() { Err(format!("\"{k}\" must not be empty")) } else { Ok(Some(l)) }
}
fn bits(l: Option<Vec<&str>>, known: &[&str]) -> Result<Option<u16>, String> {
    let Some(l) = l else { return Ok(None) };
    l.iter().try_fold(0, |m, t| known.iter().position(|k| k == t).map(|i| m | 1u16 << i).ok_or(format!("\"{t}\" is not known"))).map(Some)
}
/// Hosts as they are written in addresses.
fn hosts(j: &Json, k: &str, old: &str) -> Result<Vec<String>, String> {
    let l = match list(j, k)? {
        None if !old.is_empty() => list(j, old)?,
        l => l,
    };
    l.unwrap_or_default().into_iter().map(|h| {
        let ok = h.is_ascii() && !h.is_empty() && !h.contains(['/', '*', ' ']);
        ok.then(|| h.to_ascii_lowercase()).ok_or(format!("\"{h}\" is not the name of a host, or not written with ASCII letters"))
    }).collect()
}
fn sorted(l: &[String]) -> Names {
    let mut v: Vec<u64> = l.iter().map(|h| hash(h.as_bytes())).collect();
    v.sort_unstable();
    v.dedup();
    v.into()
}
fn tabs(j: &Json, k: &str) -> Vec<i32> {
    j.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|n| Some(n.as_f64()? as i32)).collect()
}
fn heads(j: &Json, k: &str) -> Result<Vec<Head>, String> {
    let l = j.get(k).map_or(&[][..], Json::as_arr);
    l.iter().map(|h| {
        let name = h.s("header").to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c)) {
            return Err(format!("\"{}\" is not the name of a header", h.s("header")));
        }
        if OURS.contains(&&*name) {
            return Err(format!("The header \"{name}\" cannot be changed"));
        }
        let how = match h.s("operation") {
            "set" => How::Set,
            "append" => How::Append,
            "remove" => How::Remove,
            o => return Err(format!("\"{o}\" cannot be done with a header, only \"set\", \"append\" and \"remove\"")),
        };
        let value = h.get("value").and_then(Json::as_str);
        if how == How::Remove && value.is_some() || how != How::Remove && value.is_none() || value.is_some_and(|v| v.contains(['\r', '\n', '\0'])) {
            return Err(format!("The value for \"{name}\" is missing, or not allowed"));
        }
        Ok(Head { name, how, value: value.unwrap_or("").into() })
    }).collect()
}

impl Book {
    /// The rules that cannot be used are left out; what is wrong with them comes back as well, by their numbers.
    pub fn new(name: &str, l: &[Json]) -> (Book, Vec<(u32, String)>) {
        let mut b = Book { name: name.into(), rules: vec![], more: vec![More::default()], text: String::new(), index: vec![], frees: false, regexes: Default::default() };
        let (mut wrong, mut seen, mut filed) = (vec![], HashSet::new(), vec![]);
        for j in l {
            let id = j.get("id").and_then(Json::as_f64).filter(|n| n.fract() == 0. && (1. ..=u32::MAX as f64).contains(n)).unwrap_or(0.) as u32;
            let r = if id == 0 { Err("\"id\" has to be a whole number from 1 on".into()) } else if !seen.insert(id) { Err("There is another rule with this \"id\"".into()) } else { b.read(id, j) };
            match r {
                Ok(k) => filed.push(k),
                Err(e) => wrong.push((id, e)),
            }
        }
        // Under the word that the fewest others have.
        let mut n: HashMap<u32, u32> = HashMap::new();
        filed.iter().filter_map(|f| f.as_ref().err()).flatten().for_each(|k| *n.entry(*k).or_default() += 1);
        for (i, f) in filed.iter().enumerate() {
            match f {
                Ok(all) if !all.is_empty() => b.index.extend(all.iter().map(|k| (*k, i as u32))),
                Err(any) if !any.is_empty() => b.index.push((*any.iter().min_by_key(|k| n[*k]).unwrap(), i as u32)),
                _ => b.index.push((0, i as u32)),
            }
        }
        b.index.sort_unstable();
        b.index.shrink_to_fit();
        (b, wrong)
    }
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Adds a rule. `Ok` comes back with the keys that it has to be filed under, all of them or only one.
    fn read(&mut self, id: u32, j: &Json) -> Result<Result<Vec<u32>, Vec<u32>>, String> {
        let prio = match j.get("priority") {
            None => 1,
            Some(p) => p.as_f64().filter(|n| n.fract() == 0. && (1. ..=u32::MAX as f64).contains(n)).ok_or("\"priority\" has to be a whole number from 1 on")? as u32,
        };
        let (none, a) = (Json::Null, j.get("action").ok_or("\"action\" is missing")?);
        let c = j.get("condition").unwrap_or(&none);
        let mut m = More::default();
        let act = match a.s("type") {
            "block" => Act::Block,
            "allow" => Act::Allow,
            "allowAllRequests" => Act::AllowAll,
            "upgradeScheme" => Act::Upgrade,
            "redirect" => {
                let r = a.get("redirect").ok_or("\"redirect\" is missing")?;
                m.lead = Some(if let Some(u) = r.get("url").and_then(Json::as_str) {
                    if !Url::parse(u).is_some_and(|u| u.is_http() || u.is_ext() || u.scheme == "data") {
                        return Err(format!("\"{u}\" is not an address that can be led to"));
                    }
                    Lead::Url(u.into())
                } else if let Some(p) = r.get("extensionPath").and_then(Json::as_str) {
                    Lead::File(p.strip_prefix('/').ok_or("\"extensionPath\" has to begin with \"/\"")?.into())
                } else if let Some(t) = r.get("transform") {
                    if t.get("scheme").and_then(Json::as_str).is_some_and(|s| !matches!(s, "http" | "https" | "chrome-extension")) {
                        return Err("\"scheme\" cannot be that".into());
                    }
                    Lead::Change(t.clone())
                } else if let Some(p) = r.get("regexSubstitution").and_then(Json::as_str) {
                    c.get("regexFilter").ok_or("\"regexSubstitution\" needs a \"regexFilter\"")?;
                    Lead::Put(p.into())
                } else {
                    return Err("\"redirect\" says no address".into());
                });
                Act::Redirect
            }
            "modifyHeaders" => {
                let h = (heads(a, "requestHeaders")?, heads(a, "responseHeaders")?);
                if h.0.is_empty() && h.1.is_empty() {
                    return Err("There is no header to change".into());
                }
                m.heads = Some(h);
                Act::Headers
            }
            t => return Err(format!("\"{t}\" is not something that a rule can do")),
        };
        let types = bits(list(c, "resourceTypes")?, &TYPES)?;
        let not = bits(list(c, "excludedResourceTypes")?, &TYPES)?;
        if types.is_some() && not.is_some_and(|n| n & types.unwrap() != 0) {
            return Err("A type is in \"resourceTypes\" and in \"excludedResourceTypes\"".into());
        }
        // Whole pages have to be named.
        let types = types.unwrap_or(match not {
            Some(n) => !n,
            None => !PAGE,
        });
        if act == Act::AllowAll && types & !(PAGE | FRAME) != 0 {
            return Err("\"allowAllRequests\" is only for the \"resourceTypes\" main_frame and sub_frame".into());
        }
        let methods = bits(list(c, "requestMethods")?, &METHODS)?.unwrap_or(!0) & !bits(list(c, "excludedRequestMethods")?, &METHODS)?.unwrap_or(0);
        let party = match c.s("domainType") {
            "" => 0,
            "firstParty" => 1,
            "thirdParty" => 2,
            t => return Err(format!("\"{t}\" is not a \"domainType\"")),
        };
        let (to, from) = (hosts(c, "requestDomains", "")?, hosts(c, "initiatorDomains", "domains")?);
        (m.to, m.from) = (sorted(&to), sorted(&from));
        (m.not_to, m.not_from) = (sorted(&hosts(c, "excludedRequestDomains", "")?), sorted(&hosts(c, "excludedInitiatorDomains", "excludedDomains")?));
        (m.top, m.not_top) = (sorted(&hosts(c, "topDomains", "")?), sorted(&hosts(c, "excludedTopDomains", "")?));
        (m.tabs, m.not_tabs) = (tabs(c, "tabIds"), tabs(c, "excludedTabIds"));
        if c.get("responseHeaders").is_some() || c.get("excludedResponseHeaders").is_some() {
            return Err("Graviton cannot decide by \"responseHeaders\"".into());
        }
        let case = c.b("isUrlFilterCaseSensitive");
        let (f, r) = (c.get("urlFilter").and_then(Json::as_str), c.get("regexFilter").and_then(Json::as_str));
        let mut flags = if case { CASE } else { 0 };
        let mut keys = vec![];
        let text = match (f, r) {
            (Some(_), Some(_)) => return Err("Only one of \"urlFilter\" and \"regexFilter\" can be there".into()),
            (Some(f), _) => {
                if f.is_empty() || !f.is_ascii() || f.starts_with("||*") {
                    return Err("\"urlFilter\" must not be empty, begin with \"||*\" or have other letters than ASCII".into());
                }
                let mut t = f;
                if let Some(x) = t.strip_prefix("||") {
                    (t, flags) = (x, flags | HOST);
                } else if let Some(x) = t.strip_prefix('|') {
                    (t, flags) = (x, flags | START);
                }
                if let Some(x) = t.strip_suffix('|') {
                    (t, flags) = (x, flags | END);
                }
                let low = t.to_ascii_lowercase();
                keys = words(&low, flags & (HOST | START) != 0, flags & END != 0).into_iter().map(|w| key(w.as_bytes())).collect();
                if case { t.to_string() } else { low }
            }
            (_, Some(r)) => {
                let x = Regex::new(r, !case).ok_or("This \"regexFilter\" cannot be used: Graviton does not understand it")?;
                flags |= REGEX;
                keys = x.literals().iter().flat_map(|l| words(&l.to_ascii_lowercase(), false, false).into_iter().map(|w| key(w.as_bytes())).collect::<Vec<_>>()).collect();
                r.into()
            }
            _ => String::new(),
        };
        // A few hosts say more than a word.
        let filed = if !to.is_empty() && to.len() <= FEW {
            Ok(to.iter().map(|h| host_key(h)).collect())
        } else if !keys.is_empty() {
            Err(keys)
        } else if to.is_empty() && !from.is_empty() && from.len() <= FEW {
            Ok(from.iter().map(|h| page_key(key(h.as_bytes()))).collect())
        } else {
            Err(vec![])
        };
        let some = [&m.to, &m.not_to, &m.from, &m.not_from, &m.top, &m.not_top].iter().any(|l| !l.is_empty()) || !m.tabs.is_empty() || !m.not_tabs.is_empty() || m.lead.is_some() || m.heads.is_some();
        let more = if some { self.more.len() as u32 } else { 0 };
        if some {
            self.more.push(m);
        }
        let at = self.text.len() as u32;
        self.text.push_str(&text);
        self.frees |= act == Act::AllowAll;
        self.rules.push(Rule { id, prio, act, flags, party, types, methods, text: (at, at + text.len() as u32), more });
        Ok(filed)
    }

    // ---------------------------------------------------------------- comparing

    fn filed(&self, k: u32) -> impl Iterator<Item = &Rule> {
        let at = self.index.partition_point(|e| e.0 < k);
        self.index[at..].iter().take_while(move |e| e.0 == k).map(|e| &self.rules[e.1 as usize])
    }
    fn regex(&self, r: &Rule) -> Option<Arc<Regex>> {
        if let Some(x) = self.regexes.read().unwrap().get(&r.text.0) {
            return x.clone();
        }
        let x = Regex::new(self.pattern(r), r.flags & CASE == 0).map(Arc::new);
        self.regexes.write().unwrap().insert(r.text.0, x.clone());
        x
    }
    fn pattern(&self, r: &Rule) -> &str {
        &self.text[r.text.0 as usize..r.text.1 as usize]
    }
    fn fits(&self, r: &Rule, a: &Ask) -> bool {
        if r.types & a.types == 0 || r.methods & a.method == 0 || r.party == 1 && a.third || r.party == 2 && !a.third {
            return false;
        }
        if r.more != 0 {
            let m = &self.more[r.more as usize];
            if !m.to.is_empty() && !has(&m.to, &a.to) || has(&m.not_to, &a.to) || !m.from.is_empty() && !has(&m.from, &a.who) || has(&m.not_from, &a.who) {
                return false;
            }
            if !m.top.is_empty() && !has(&m.top, &a.top) || has(&m.not_top, &a.top) || !m.tabs.is_empty() && !m.tabs.contains(&a.tab) || m.not_tabs.contains(&a.tab) {
                return false;
            }
        }
        if r.text.0 == r.text.1 {
            return true;
        }
        let is = |f: u8| r.flags & f != 0;
        let u = if is(CASE) { &a.raw } else { &a.low };
        if is(REGEX) {
            return self.regex(r).is_some_and(|x| x.is_match(u));
        }
        let (p, b) = (self.pattern(r).as_bytes(), u.as_bytes());
        if !is(HOST) {
            return pattern(p, b, is(START), is(END));
        }
        suffixes(&a.low[a.host.0..a.host.1]).any(|h| pattern(p, &b[a.host.1 - h.len()..], true, is(END)))
    }
}

/// The books of one extension, and the numbers of the rules in each that it has switched off.
pub type Books = Vec<(Arc<Book>, Arc<HashSet<u32>>)>;

/// What comes of a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Fate {
    Pass,
    Block,
    To(String),
}
/// A rule that has decided something.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub book: String,
    pub rule: u32,
    pub act: Act,
}
/// How much a page lets through, whatever its requests are.
fn freed(books: &Books, a: &Ask) -> u32 {
    if !books.iter().any(|b| b.0.frees) {
        return 0;
    }
    let mut most = 0;
    let mut look = |u: &Url, types: u16, from: Option<&Url>| {
        let Some(p) = Ask::new(u, types, "GET", from, a.tab) else { return };
        for (b, off) in books.iter().filter(|b| b.0.frees) {
            for r in p.keys.iter().flat_map(|k| b.filed(*k)).filter(|r| r.act == Act::AllowAll && !off.contains(&r.id)) {
                if r.prio > most && b.fits(r, &p) {
                    most = r.prio;
                }
            }
        }
    };
    if let Some(f) = a.from.filter(|f| f.is_http()) {
        // Of the page around a frame only the host is known here.
        let top = (f.page() != f.host || f.around.top.is_some()).then(|| Url::parse(&format!("https://{}/", f.page()))).flatten();
        match &top {
            Some(t) => {
                look(t, PAGE, None);
                look(f, FRAME, Some(t));
            }
            None => look(f, PAGE, None),
        }
    }
    most
}

/// Compares a request with everything that an extension wants. `reaches`: whether it may change what comes from there;
/// blocking needs no such right. Also says which headers are to be changed, the most important first.
pub fn judge(books: &Books, a: &Ask, id: &str, reaches: bool) -> (Fate, Vec<Heads>, Vec<Hit>) {
    let mut best: Option<(u32, Act, &Book, &Rule)> = None;
    let mut heads: Vec<(u32, &Book, &Rule)> = vec![];
    for (b, off) in books {
        for r in a.keys.iter().flat_map(|k| b.filed(*k)) {
            let head = r.act == Act::Headers;
            if !head && best.is_some_and(|x| (x.0, x.1) >= (r.prio, r.act)) || !reaches && matches!(r.act, Act::Headers | Act::Redirect) || off.contains(&r.id) || !b.fits(r, a) {
                continue;
            }
            if r.act == Act::Upgrade && !matches!(a.url.scheme.as_str(), "http" | "ws") {
                continue;
            }
            // One can be filed under more than one key.
            if !head {
                best = Some((r.prio, r.act, b, r));
            } else if !heads.iter().any(|h| std::ptr::eq(h.2, r)) {
                heads.push((r.prio, b, r));
            }
        }
    }
    let free = freed(books, a);
    let hit = |b: &Book, r: &Rule| Hit { book: b.name.clone(), rule: r.id, act: r.act };
    let mut line = free;
    if let Some((prio, act, b, r)) = best.filter(|x| x.0 > free) {
        let to = match act {
            Act::Block => return (Fate::Block, vec![], vec![hit(b, r)]),
            Act::Upgrade => Some(a.url.to_string().replacen("http", "https", 1).replacen("ws:", "wss:", 1)),
            Act::Redirect => b.lead(r, a, id),
            _ => {
                line = prio;
                None
            }
        };
        if let Some(to) = to.filter(|t| *t != a.url.to_string()) {
            return (Fate::To(to), vec![], vec![hit(b, r)]);
        }
    }
    heads.retain(|h| h.0 > line);
    heads.sort_by_key(|h| std::cmp::Reverse(h.0));
    let hits = heads.iter().map(|h| hit(h.1, h.2)).chain(best.filter(|x| x.0 > free && x.1 >= Act::AllowAll).map(|x| hit(x.2, x.3))).collect();
    (Fate::Pass, heads.iter().filter_map(|h| h.1.more[h.2.more as usize].heads.clone()).collect(), hits)
}

/// Changes headers as rules say, the most important one first. What one has set or removed the ones after it leave alone,
/// except that they can add to what has been set.
pub fn change(h: &mut Vec<(String, String)>, l: &[Head]) {
    let mut done: HashMap<&str, How> = HashMap::new();
    for x in l {
        let was = done.get(x.name.as_str()).copied();
        if was == Some(How::Remove) || was.is_some() && x.how != How::Append {
            continue;
        }
        match x.how {
            How::Append => {
                // Cookies in a question are one line.
                match h.iter_mut().find(|k| k.0.eq_ignore_ascii_case(&x.name)).filter(|_| x.name != "set-cookie") {
                    Some(k) => k.1 += &format!("{}{}", if x.name == "cookie" { "; " } else { ", " }, x.value),
                    None => h.push((x.name.clone(), x.value.clone())),
                }
            }
            _ => h.retain(|k| !k.0.eq_ignore_ascii_case(&x.name)),
        }
        if x.how == How::Set {
            h.push((x.name.clone(), x.value.clone()));
        }
        done.entry(&x.name).or_insert(x.how);
    }
}

impl Book {
    fn lead(&self, r: &Rule, a: &Ask, id: &str) -> Option<String> {
        match self.more[r.more as usize].lead.as_ref()? {
            Lead::Url(u) => Some(u.clone()),
            Lead::File(p) => Some(format!("{}://{id}/{p}", super::store::SCHEME)),
            Lead::Put(t) => {
                let g = self.regex(r)?.find(if r.flags & CASE != 0 { &a.raw } else { &a.low })?;
                let (mut out, mut c) = (String::new(), t.chars());
                while let Some(x) = c.next() {
                    match (x, x == '\\') {
                        (_, true) => match c.next()? {
                            // The address itself has its capital letters.
                            d if d.is_ascii_digit() => out += g.get(d as usize - 48).copied().flatten().map_or("", |(x, y)| &a.raw[x..y]),
                            x => out.push(x),
                        },
                        _ => out.push(x),
                    }
                }
                // What the page asks for must not lead to something else than a page of the web.
                Url::parse(&out).filter(|u| u.is_http() || u.is_ext()).map(|u| u.to_string())
            }
            Lead::Change(t) => changed(a.url, t),
        }
    }
}
/// An address with some of its parts replaced.
fn changed(u: &Url, t: &Json) -> Option<String> {
    let mut u = u.clone();
    let s = |k: &str| t.get(k).and_then(Json::as_str);
    if let Some(x) = s("scheme") {
        u.scheme = x.into();
    }
    if let Some(x) = s("host") {
        u.host = Url::parse(&format!("https://{x}/"))?.host;
    }
    if let Some(x) = s("port") {
        u.port = if x.is_empty() { None } else { Some(x.parse().ok()?) };
    }
    s("path").into_iter().for_each(|x| u.path = if x.starts_with('/') { x.into() } else { format!("/{x}") });
    s("username").into_iter().for_each(|x| u.username = x.into());
    s("password").into_iter().for_each(|x| u.password = x.into());
    s("fragment").into_iter().for_each(|x| u.fragment = Some(x.trim_start_matches('#').into()).filter(|x: &String| !x.is_empty()));
    if let Some(x) = s("query") {
        u.query = Some(x.trim_start_matches('?').into()).filter(|x: &String| !x.is_empty());
    } else if let Some(q) = t.get("queryTransform") {
        let plain = |s: &str| String::from_utf8_lossy(&crate::net::url::percent_decode(&s.replace('+', " "))).into_owned();
        let coded = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~*".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
        let old = u.query.clone().unwrap_or_default();
        let gone: Vec<&str> = q.get("removeParams").map_or(&[][..], Json::as_arr).iter().filter_map(Json::as_str).collect();
        let name = |p: &str| plain(p.split('=').next().unwrap_or(""));
        let mut l: Vec<String> = old.split('&').filter(|p| !p.is_empty() && !gone.contains(&&*name(p))).map(String::from).collect();
        for p in q.get("addOrReplaceParams").map_or(&[][..], Json::as_arr) {
            let new = format!("{}={}", coded(p.s("key")), coded(p.s("value")));
            match l.iter().position(|x| name(x) == p.s("key")) {
                Some(i) => l[i] = new,
                None if p.b("replaceOnly") => {}
                None => l.push(new),
            }
        }
        u.query = Some(l.join("&")).filter(|q| !q.is_empty());
    }
    let out = u.to_string();
    // It has to be an address still.
    Url::parse(&out).map(|_| out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn books(rules: &str) -> Books {
        let (b, wrong) = Book::new("_dynamic", json::parse(rules).unwrap().as_arr());
        assert!(wrong.is_empty(), "{wrong:?}");
        vec![(Arc::new(b), Arc::default())]
    }
    fn ask(b: &Books, url: &str, kind: &str, from: &str) -> Fate {
        let (u, f) = (Url::parse(url).unwrap(), Url::parse(from));
        let t = 1 << TYPES.iter().position(|t| *t == kind).unwrap();
        judge(b, &Ask::new(&u, t, "GET", f.as_ref(), 3).unwrap(), "abc", true).0
    }
    fn rule(id: u32, prio: u32, act: &str, cond: &str) -> String {
        format!(r#"{{"id":{id},"priority":{prio},"action":{{"type":"{act}"}},"condition":{{{cond}}}}}"#)
    }

    #[test]
    fn patterns_and_conditions() {
        let one = |cond: &str, url: &str, kind: &str, from: &str| ask(&books(&format!("[{}]", rule(1, 1, "block", cond))), url, kind, from) == Fate::Block;
        let shop = "https://shop.test/";
        assert!(one(r#""urlFilter":"||ads.example^""#, "https://x.ads.example/a", "script", shop) && !one(r#""urlFilter":"||ads.example^""#, "https://ads.example.org/", "script", shop));
        assert!(!one(r#""urlFilter":"||ads.example^""#, "https://badads.example/a", "script", shop) && one(r#""urlFilter":"/Banner/*.GIF|""#, "https://a.test/banner/1.gif", "image", shop));
        assert!(!one(r#""urlFilter":"/Banner/","isUrlFilterCaseSensitive":true"#, "https://a.test/banner/1.gif", "image", shop) && one(r#""urlFilter":"|https://a.*/x|""#, "https://a.b/x", "image", shop));
        // Whole pages only if somebody says so.
        assert!(!one(r#""urlFilter":"shop""#, shop, "main_frame", "") && one(r#""urlFilter":"shop","resourceTypes":["main_frame"]"#, shop, "main_frame", "") && one(r#""excludedResourceTypes":["image"]"#, shop, "main_frame", ""));
        assert!(one(r#""domainType":"thirdParty""#, "https://a.test/", "font", shop) && !one(r#""domainType":"thirdParty""#, "https://cdn.shop.test/", "font", shop) && one(r#""domainType":"firstParty""#, "https://cdn.shop.test/", "font", shop));
        assert!(one(r#""requestDomains":["a.test"],"initiatorDomains":["shop.test"]"#, "https://b.a.test/", "font", "https://www.shop.test/") && !one(r#""requestDomains":["a.test"],"initiatorDomains":["shop.test"]"#, "https://b.a.test/", "font", "https://a.test/"));
        assert!(!one(r#""requestDomains":["a.test"],"excludedRequestDomains":["b.a.test"]"#, "https://b.a.test/", "font", shop) && !one(r#""excludedInitiatorDomains":["shop.test"]"#, "https://b.a.test/", "font", shop));
        assert!(one(r#""regexFilter":"^https://[a-z]+\\.test/\\d{3}$""#, "https://a.test/123", "font", shop) && !one(r#""regexFilter":"^https://[a-z]+\\.test/\\d{3}$""#, "https://a.test/12", "font", shop));
        assert!(!one(r#""requestMethods":["post"]"#, "https://a.test/", "font", shop) && one(r#""tabIds":[3]"#, "https://a.test/", "font", shop) && !one(r#""excludedTabIds":[3]"#, "https://a.test/", "font", shop));
        // More hosts than are filed one by one.
        let many = (0..500).map(|i| format!("\"h{i}.test\"")).collect::<Vec<_>>().join(",");
        assert!(one(&format!(r#""requestDomains":[{many}]"#), "https://x.h499.test/", "font", shop) && !one(&format!(r#""requestDomains":[{many}]"#), "https://h500.test/", "font", shop));
        assert!(one(&format!(r#""initiatorDomains":[{many}]"#), "https://y.test/", "font", "https://h7.test/") && one(&format!(r#""initiatorDomains":[{many}],"urlFilter":"ad.js""#), "https://y.test/ad.js", "script", "https://h7.test/"));
    }

    #[test]
    fn who_wins() {
        let page = "https://shop.test/a";
        let two = |a: String, b: String| ask(&books(&format!("[{a},{b}]")), "http://a.test/x.js", "script", page);
        let c = r#""urlFilter":"a.test""#;
        assert_eq!(two(rule(1, 1, "block", c), rule(2, 1, "allow", c)), Fate::Pass);
        assert_eq!(two(rule(1, 2, "block", c), rule(2, 1, "allow", c)), Fate::Block);
        assert_eq!(two(rule(1, 1, "upgradeScheme", c), rule(2, 1, "block", c)), Fate::Block);
        assert_eq!(two(rule(1, 3, "upgradeScheme", c), rule(2, 1, "block", c)), Fate::To("https://a.test/x.js".into()));
        // A page that lets everything through, by itself or around a frame.
        let all = |cond: &str, prio, from: &str| ask(&books(&format!("[{},{}]", rule(1, prio, "allowAllRequests", cond), rule(2, 1, "block", c))), "http://a.test/x.js", "script", from);
        let shop = r#""requestDomains":["shop.test"],"resourceTypes":["main_frame"]"#;
        assert_eq!((all(shop, 1, page), all(shop, 1, "https://other.test/")), (Fate::Pass, Fate::Block));
        let mut frame = Url::parse("https://frame.test/").unwrap();
        (frame.around.top, frame.around.page) = (Some("shop.test".into()), Some("shop.test".into()));
        let b = books(&format!("[{},{}]", rule(1, 1, "allowAllRequests", shop), rule(2, 1, "block", c)));
        let u = Url::parse("http://a.test/x.js").unwrap();
        assert_eq!(judge(&b, &Ask::new(&u, 8, "GET", Some(&frame), 1).unwrap(), "abc", true).0, Fate::Pass);
        // One that is switched off does nothing.
        let off = vec![(b[0].0.clone(), Arc::new(HashSet::from([2])))];
        assert_eq!(judge(&off, &Ask::new(&u, 8, "GET", None, 1).unwrap(), "abc", true).0, Fate::Pass);
    }

    #[test]
    fn leading_elsewhere() {
        let to = |redirect: &str, cond: &str| ask(&books(&format!(r#"[{{"id":1,"action":{{"type":"redirect","redirect":{redirect}}},"condition":{{{cond}}}}}]"#)), "https://User.test/Path?a=1&utm=X&b=%20z#f", "xmlhttprequest", "");
        let t = |s: &str| Fate::To(s.into());
        let any = r#""urlFilter":"*""#;
        assert_eq!(to(r#"{"url":"https://b.test/x"}"#, any), t("https://b.test/x"));
        assert_eq!(to(r#"{"extensionPath":"/no.js"}"#, any), t("chrome-extension://abc/no.js"));
        assert_eq!(to(r#"{"transform":{"scheme":"http","host":"c.test","port":"81","path":"q","fragment":""}}"#, any), t("http://c.test:81/q?a=1&utm=X&b=%20z"));
        assert_eq!(to(r#"{"transform":{"queryTransform":{"removeParams":["utm"],"addOrReplaceParams":[{"key":"b","value":"å&"},{"key":"c","value":"3"},{"key":"d","value":"4","replaceOnly":true}]}}}"#, any), t("https://user.test/Path?a=1&b=%C3%A5%26&c=3#f"));
        assert_eq!(to(r#"{"regexSubstitution":"https://\\1.org/\\2\\\\"}"#, r#""regexFilter":"^https://([a-z]+)\\.test/(path)""#), t("https://user.org/Path/"));
        // Nothing but websites and files of the extension.
        assert_eq!(to(r#"{"regexSubstitution":"mailto:\\1"}"#, r#""regexFilter":"^(http)s""#), Fate::Pass);
        // Only on websites that it may change.
        let b = books(&format!("[{}]", r#"{"id":1,"action":{"type":"redirect","redirect":{"url":"https://b.test/"}},"condition":{"urlFilter":"a"}}"#));
        let u = Url::parse("https://a.test/").unwrap();
        assert_eq!(judge(&b, &Ask::new(&u, 8, "GET", None, 1).unwrap(), "abc", false).0, Fate::Pass);
    }

    #[test]
    fn headers() {
        let b = books(r#"[
            {"id":1,"priority":2,"action":{"type":"modifyHeaders","requestHeaders":[{"header":"DNT","operation":"set","value":"1"},{"header":"Cookie","operation":"remove"}],"responseHeaders":[{"header":"x","operation":"set","value":"a"}]},"condition":{"urlFilter":"a"}},
            {"id":2,"priority":5,"action":{"type":"modifyHeaders","requestHeaders":[{"header":"cookie","operation":"append","value":"n=1"}],"responseHeaders":[{"header":"x","operation":"append","value":"b"}]},"condition":{"urlFilter":"a"}},
            {"id":3,"priority":1,"action":{"type":"modifyHeaders","requestHeaders":[{"header":"dnt","operation":"set","value":"0"}]},"condition":{"urlFilter":"a"}},
            {"id":4,"priority":1,"action":{"type":"allow"},"condition":{"urlFilter":"quiet"}}]"#);
        let u = Url::parse("https://a.test/").unwrap();
        let (f, h, hits) = judge(&b, &Ask::new(&u, 8, "GET", None, 1).unwrap(), "abc", true);
        assert_eq!((f, hits.iter().map(|h| h.rule).collect::<Vec<_>>()), (Fate::Pass, vec![2, 1, 3]));
        let of = |l: &[(&str, &str)]| l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let (mut q, mut r) = (of(&[("Cookie", "m=2"), ("Accept", "*/*")]), of(&[("X", "0")]));
        change(&mut q, &h.iter().flat_map(|h| h.0.clone()).collect::<Vec<_>>());
        change(&mut r, &h.iter().flat_map(|h| h.1.clone()).collect::<Vec<_>>());
        assert_eq!((q, r), (of(&[("Cookie", "m=2; n=1"), ("Accept", "*/*"), ("dnt", "1")]), of(&[("X", "0, b")])));
        // What lets a request through also leaves it as it is, but only up to its own priority.
        let u = Url::parse("https://a.test/quiet").unwrap();
        assert_eq!(judge(&b, &Ask::new(&u, 8, "GET", None, 1).unwrap(), "abc", true).1.len(), 2);
    }

    #[test]
    fn wrong_rules_say_why() {
        let why = |r: &str| Book::new("x", &[json::parse(r).unwrap()]).1.pop().map(|w| w.1).unwrap_or_default();
        assert!(why(r#"{"id":0,"action":{"type":"block"}}"#).contains("whole number"));
        assert!(why(r#"{"id":1,"priority":0,"action":{"type":"block"}}"#).contains("priority"));
        assert!(why(r#"{"id":1,"action":{"type":"explode"}}"#).contains("explode"));
        assert!(why(r#"{"id":1,"action":{"type":"block"},"condition":{"resourceTypes":["film"]}}"#).contains("film"));
        assert!(why(r#"{"id":1,"action":{"type":"block"},"condition":{"resourceTypes":[]}}"#).contains("empty"));
        assert!(why(r#"{"id":1,"action":{"type":"block"},"condition":{"urlFilter":"a","regexFilter":"b"}}"#).contains("one of"));
        assert!(why(r#"{"id":1,"action":{"type":"block"},"condition":{"regexFilter":"(?<=a)b"}}"#).contains("regexFilter"));
        assert!(why(r#"{"id":1,"action":{"type":"redirect","redirect":{"url":"javascript:1"}},"condition":{}}"#).contains("javascript"));
        assert!(why(r#"{"id":1,"action":{"type":"allowAllRequests"},"condition":{"resourceTypes":["script"]}}"#).contains("main_frame"));
        for h in [r#"{"header":"Host","operation":"set","value":"a"}"#, r#"{"header":"a b","operation":"remove"}"#, r#"{"header":"a","operation":"set","value":"b\r\nc: d"}"#, r#"{"header":"a","operation":"set"}"#] {
            assert!(!why(&format!(r#"{{"id":1,"action":{{"type":"modifyHeaders","requestHeaders":[{h}]}},"condition":{{}}}}"#)).is_empty(), "{h}");
        }
        assert_eq!(why(r#"{"id":1,"action":{"type":"block"}}"#), "");
        assert_eq!(Book::new("x", json::parse(&format!("[{},{}]", rule(1, 1, "block", ""), rule(1, 1, "allow", ""))).unwrap().as_arr()).1.len(), 1);
    }

    /// As many as a large ad blocker has. A request must not notice that.
    #[test]
    fn many_rules_are_quick() {
        let l: Vec<Json> = (0..60_000).map(|i| json::parse(&if i % 3 == 0 { rule(i + 1, 1, "block", &format!(r#""urlFilter":"||ads{i}.example^","domainType":"thirdParty""#)) } else { rule(i + 1, 1, "block", &format!(r#""urlFilter":"/track{i}/*.js""#)) }).unwrap()).collect();
        let (b, wrong) = Book::new("many", &l);
        assert!(wrong.is_empty() && b.len() == 60_000);
        assert!(b.rules.capacity() * size_of::<Rule>() + b.text.capacity() + b.index.capacity() * 8 < 8 << 20);
        let (b, t) = (vec![(Arc::new(b), Arc::default())], std::time::Instant::now());
        for i in 0..2000 {
            assert_eq!(ask(&b, &format!("https://cdn.example/lib/app{i}/main.js?v=12&x=track9"), "script", "https://shop.test/"), Fate::Pass);
        }
        assert_eq!(ask(&b, "https://x.ads3.example/a", "image", "https://shop.test/"), Fate::Block);
        // Far less than what a request takes anyway, also on a slow computer without optimization.
        assert!(t.elapsed().as_millis() < 1000, "{:?}", t.elapsed());
    }
}
