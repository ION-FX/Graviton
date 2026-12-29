//! Content blocker: decides about requests, hides ad slots and removes ad data from pages.
//!
//! The rules come from filter lists; `filters.rs` packs them into one block of bytes that is mapped
//! from disk. A request is only compared with the rules filed under its host or a word of its address.
use super::filters::*;
use super::instead;
use super::regex::Regex;
use crate::net::url::{percent_decode, site_of, Url};
use crate::net::{Kind, Verdict};
use crate::page::Shield;
use crate::util::{Bytes, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Matches `p` at the start of `u`; returns the rest of the address.
fn literal<'a>(p: &[u8], u: &'a [u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    for &c in p {
        match u.get(i) {
            Some(&x) if x == c || c == b'^' && separator(x) => i += 1,
            None if c == b'^' => {}
            _ => return None,
        }
    }
    Some(&u[i..])
}
/// What `^` matches: anything that cannot be part of a name, or the end.
fn separator(c: u8) -> bool {
    !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'%'))
}
pub fn pattern(p: &[u8], mut u: &[u8], start: bool, end: bool) -> bool {
    let mut parts = p.split(|c| *c == b'*');
    let first = parts.next().unwrap_or(&[]);
    let mut last = first;
    let r = if start { literal(first, u) } else { find(first, u, end && !p.contains(&b'*')) };
    match r {
        Some(r) => u = r,
        None => return false,
    }
    let mut parts = parts.peekable();
    while let Some(q) = parts.next() {
        last = q;
        match find(q, u, end && parts.peek().is_none()) {
            Some(r) => u = r,
            None => return false,
        }
    }
    !end || u.is_empty() || last.is_empty()
}
fn find<'a>(p: &[u8], u: &'a [u8], at_end: bool) -> Option<&'a [u8]> {
    if p.is_empty() {
        return Some(u);
    }
    (0..=u.len()).find_map(|i| literal(p, &u[i..]).filter(|r| !at_end || r.is_empty()))
}

/// `a.b.com`, `b.com`, `com`.
pub fn suffixes(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |h| h.split_once('.').map(|x| x.1))
}

/// Everything that rules can call the page `host` or a site it belongs to, the most exact first:
/// `www.google.co.uk`, `google.co.uk`, …, `www.google.*`, `google.*`.
fn names(host: &str) -> Vec<u32> {
    let mut v: Vec<u32> = suffixes(host).map(|d| key(d.as_bytes())).collect();
    let site = site_of(host);
    if let (Some((name, _)), Some(sub)) = (site.split_once('.'), host.strip_suffix(site.as_str())) {
        v.extend(suffixes(&format!("{sub}{name}")).map(|d| key(format!("{d}.*").as_bytes())));
    }
    v
}

/// One request, prepared for comparing it with rules.
struct Ask<'a> {
    raw: &'a str,
    low: &'a str,
    host: (usize, usize),
    types: u16,
    third: bool,
    same: bool,
    page: &'a [u32],
    to: &'a [u32],
    /// Asks for the rules that change addresses, not for those that block.
    more: bool,
    regexes: &'a RwLock<HashMap<usize, Option<Regex>>>,
}

struct Rule<'a> {
    flags: u8,
    party: u8,
    types: u16,
    pages: Option<Lists<'a>>,
    hosts: Option<Lists<'a>>,
    text: &'a str,
    /// The stand-in that a request gets, or 0.
    gives: u8,
    /// What it does with addresses.
    more: &'a str,
}
/// Names a rule is for, and names it is not for.
type Lists<'a> = (&'a [u8], &'a [u8]);

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

/// Whether a list lets one of `names` through. The most exact name decides.
fn listed((yes, no): Lists, names: &[u32]) -> bool {
    let has = |l: &[u8], n: &u32| l.chunks_exact(4).any(|c| c == n.to_le_bytes());
    names.iter().find_map(|n| if has(no, n) { Some(false) } else { has(yes, n).then_some(true) }).unwrap_or(yes.is_empty())
}

impl<'a> Rule<'a> {
    fn read(d: &'a [u8], at: u32) -> Option<Rule<'a>> {
        let mut i = at as usize;
        let (flags, party, types) = (*d.get(i)?, *d.get(i + 1)?, u16_at(d, i + 2)?);
        i += 4;
        let gives = if party & GIVES != 0 { *d.get(i)? } else { 0 };
        i += (party & GIVES != 0) as usize;
        let mut list = |on: bool| -> Option<Option<Lists<'a>>> {
            if !on {
                return Some(None);
            }
            let (a, b) = (i + 4, i + 4 + u16_at(d, i)? as usize * 4);
            let c = b + u16_at(d, i + 2)? as usize * 4;
            i = c;
            Some(Some((d.get(a..b)?, d.get(b..c)?)))
        };
        let (pages, hosts) = (list(party & 8 != 0)?, list(party & 16 != 0)?);
        let text = |i: usize| -> Option<(&'a str, usize)> {
            let end = i + 2 + u16_at(d, i)? as usize;
            Some((std::str::from_utf8(d.get(i + 2..end)?).ok()?, end))
        };
        let (t, end) = text(i)?;
        let more = if party & MORE != 0 { text(end)?.0 } else { "" };
        Some(Rule { flags, party, types, pages, hosts, text: t, gives, more })
    }

    fn test(&self, a: &Ask) -> bool {
        let p = self.party;
        if self.types & a.types == 0 || (p & MORE != 0) != a.more || p & 3 == THIRD && !a.third || p & 3 == FIRST && a.third || p & OTHER != 0 && a.same || p & SAME != 0 && !a.same {
            return false;
        }
        if self.pages.is_some_and(|l| !listed(l, a.page)) || self.hosts.is_some_and(|l| !listed(l, a.to)) {
            return false;
        }
        let has = |f: u8| self.flags & f != 0;
        let u = if has(CASE) { a.raw } else { a.low };
        if has(REGEX) {
            let at = self.text.as_ptr() as usize;
            if let Some(r) = a.regexes.read().unwrap().get(&at) {
                return r.as_ref().is_some_and(|r| r.is_match(u));
            }
            let r = Regex::new(self.text, !has(CASE));
            let hit = r.as_ref().is_some_and(|r| r.is_match(u));
            a.regexes.write().unwrap().insert(at, r);
            return hit;
        }
        let (p, b) = (self.text.as_bytes(), u.as_bytes());
        if !has(HOST) {
            return pattern(p, b, has(START), has(END));
        }
        suffixes(&u[a.host.0..a.host.1]).any(|h| pattern(p, &b[a.host.1 - h.len()..], true, has(END)))
    }
}

/// Takes the steps of a rule to the address that is in another: `?name` is a parameter, `&2` the name of the
/// second one, `/(…)/` a part of it, and the rest says how that is written there.
fn follow(u: &Url, rule: &str) -> Option<String> {
    let mut s = u.without_fragment().to_string();
    let mut left = rule.trim();
    while !left.is_empty() {
        let end = if left.starts_with('/') {
            // To the slash that ends it.
            let end = left[1..].char_indices().find(|(i, c)| *c == '/' && !left[1..1 + i].ends_with('\\') && left[i + 2..].chars().next().is_none_or(|c| c == ' '))?.0 + 1;
            let re = Regex::new(&left[1..end], false)?;
            let g = re.find(&s)?;
            let (a, b) = g.get(1).copied().flatten().or(g[0])?;
            s = s.get(a..b)?.to_string();
            end + 1
        } else {
            let end = left.find(' ').unwrap_or(left.len());
            let q = || Url::parse(&s).and_then(|u| u.query).unwrap_or_default();
            let text = |t: &str| String::from_utf8(percent_decode(t)).ok();
            s = match &left[..end] {
                "-base64" | "-safebase64" => String::from_utf8(crate::net::base64_decode(s.replace('-', "+").replace('_', "/").as_bytes())).ok()?,
                "-uricomponent" => text(&s)?,
                "+https" => format!("https://{}", s.trim_start_matches("https://").trim_start_matches("http://")),
                "#" => s.split_once('#')?.1.into(),
                p if p.starts_with('?') => q().split('&').filter_map(|x| x.split_once('=')).find(|x| x.0 == &p[1..]).and_then(|x| text(&x.1.replace('+', " ")))?,
                p if p.starts_with('&') => q().split('&').nth(p[1..].parse::<usize>().ok()?.checked_sub(1)?).and_then(|x| text(x.split('=').next()?))?,
                // What nobody here knows, as `-blocked`.
                _ => return None,
            };
            end
        };
        left = left[end..].trim_start();
    }
    let to = Url::parse(s.trim()).filter(|t| t.is_http() && t.host.contains('.') && t.username.is_empty())?;
    (to.without_fragment() != u.without_fragment()).then(|| to.to_string())
}

/// Something filed under a site.
struct Entry<'a> {
    kind: u8,
    text: &'a str,
}

pub struct Engine {
    bytes: Bytes,
    parts: [(usize, usize); SECTIONS],
    /// Regular expressions that were needed, by the place of their text.
    regexes: RwLock<HashMap<usize, Option<Regex>>>,
    /// The last page asked about, with the exceptions that apply to it.
    page: Mutex<(String, u16)>,
}

impl Engine {
    /// `None` if these are not the rules marked with `stamp`.
    pub fn open(bytes: Bytes, stamp: u64) -> Option<Engine> {
        if u64_at(&bytes, 0)? != MAGIC || u64_at(&bytes, 8)? != stamp {
            return None;
        }
        let mut parts = [(0, 0); SECTIONS];
        for (i, p) in parts.iter_mut().enumerate() {
            let (at, n) = (u32_at(&bytes, 24 + i * 8)? as usize, u32_at(&bytes, 28 + i * 8)? as usize);
            bytes.get(at..at + n)?;
            *p = (at, at + n);
        }
        Some(Engine { bytes, parts, regexes: Default::default(), page: Default::default() })
    }
    #[cfg(test)]
    fn of(text: &str) -> Engine {
        let mut b = Builder::default();
        b.add(text);
        Engine::open(Bytes::Own(b.finish(0)), 0).unwrap()
    }

    pub fn rules(&self) -> usize {
        u64_at(&self.bytes, 16).unwrap_or(0) as usize
    }

    fn part(&self, i: usize) -> &[u8] {
        &self.bytes[self.parts[i].0..self.parts[i].1]
    }
    /// Whether the sorted hashes of section `i` contain `h`.
    fn listed(&self, i: usize, h: u64) -> bool {
        let p = self.part(i);
        let (mut a, mut b) = (0, p.len() / 8);
        while a < b {
            let m = (a + b) / 2;
            match u64_at(p, m * 8).unwrap_or(0) {
                x if x == h => return true,
                x if x < h => a = m + 1,
                _ => b = m,
            }
        }
        false
    }
    /// Offsets of the records that section `i` files under `k`.
    fn filed(&self, i: usize, k: u32) -> impl Iterator<Item = u32> + '_ {
        let p = self.part(i);
        let (mut a, mut b) = (0, p.len() / 8);
        while a < b {
            let m = (a + b) / 2;
            if u32_at(p, m * 8).unwrap_or(0) < k { a = m + 1 } else { b = m }
        }
        (a..p.len() / 8).map_while(move |j| (u32_at(p, j * 8)? == k).then(|| u32_at(p, j * 8 + 4))?)
    }

    /// Calls `f` with the rules that match a request until it returns `true`.
    fn each<'a>(&'a self, a: &Ask, keys: &[u32], want: u8, f: &mut dyn FnMut(&Rule<'a>) -> bool) -> bool {
        let d = self.part(2);
        keys.iter().flat_map(|k| self.filed(1, *k)).any(|at| {
            // The set it belongs to can be seen without reading all of it.
            d.get(at as usize).is_some_and(|x| x & (ALLOW | INSTEAD) == want) && Rule::read(d, at).is_some_and(|r| r.test(a) && f(&r))
        })
    }

    /// Exceptions for a whole page.
    fn page_flags(&self, page: &Url) -> u16 {
        let raw = page.without_fragment().to_string();
        let mut last = self.page.lock().unwrap();
        if last.0 != raw {
            let mut r = 0;
            for t in [DOCUMENT, GENERIC, HIDING, SPECIFIC] {
                self.ask(page, t, Some(page), |a, keys, _| r |= if self.each(a, keys, ALLOW, &mut |_| true) { t } else { 0 });
            }
            *last = (raw, r);
        }
        last.1
    }

    fn ask(&self, u: &Url, types: u16, page: Option<&Url>, f: impl FnOnce(&Ask, &[u32], &str)) {
        let raw = u.without_fragment().to_string();
        let low = raw.to_ascii_lowercase();
        let Some(at) = low.find(&u.host) else { return };
        let host = page.map_or("", |p| p.host.as_str());
        let (page, to) = (names(host), names(&u.host));
        let mut keys: Vec<u32> = suffixes(&u.host).map(host_key).collect();
        keys.extend(low.as_bytes().split(|c| !word(*c)).filter(|w| w.len() > 1).map(key));
        keys.extend(page.iter().map(|p| page_key(*p)));
        keys.push(0);
        keys.sort_unstable();
        keys.dedup();
        let third = !host.is_empty() && site_of(host) != site_of(&u.host);
        f(&Ask { raw: &raw, low: &low, host: (at, at + u.host.len()), types, third, same: host.is_empty() || host == u.host, page: &page, to: &to, more: false, regexes: &self.regexes }, &keys, &u.host)
    }

    fn judge(&self, u: &Url, types: u16, page: Option<&Url>) -> Verdict {
        let mut out = Verdict::Pass;
        self.ask(u, types, page, |a, keys, host| {
            let known = |third| suffixes(host).any(|h| self.listed(0, host_hash(h, third)));
            let mut stub = 0;
            // Rules for third parties are about what is part of a page. A new tab is not.
            let hit = known(false) || a.third && types & POPUP == 0 && known(true) || self.each(a, keys, 0, &mut |r| {
                stub = r.gives;
                true
            });
            if !hit || self.each(a, keys, ALLOW, &mut |_| true) && !self.each(a, keys, 0, &mut |r| r.flags & IMPORTANT != 0) || page.is_some_and(|p| self.page_flags(p) & DOCUMENT != 0) {
                return;
            }
            // Often one rule blocks the whole host, and another knows what the page needs instead.
            for set in [0, INSTEAD] {
                _ = stub != 0 || self.each(a, keys, set, &mut |r| {
                    stub = r.gives;
                    stub != 0
                });
            }
            if stub != 0 && self.each(a, keys, ALLOW | INSTEAD, &mut |r| [0, stub].contains(&r.gives)) {
                stub = 0;
            }
            out = if stub == 0 {
                Verdict::Block
            } else {
                let (mime, body) = instead::get(stub, types);
                Verdict::Give(mime, body)
            };
        });
        out
    }

    pub fn request(&self, u: &Url, kind: Kind, page: Option<&Url>) -> Verdict {
        let ty = match kind {
            Kind::Document => return self.document(u),
            Kind::Script => SCRIPT,
            Kind::Style => STYLE,
            Kind::Image => IMAGE,
            Kind::Font => FONT,
            Kind::Media => MEDIA,
            Kind::Frame => FRAME,
            Kind::Fetch if u.scheme.starts_with("ws") => SOCKET,
            Kind::Fetch => FETCH,
        };
        match self.judge(u, ty, page) {
            Verdict::Pass if ty & (FRAME | FETCH) != 0 => self.cleaned(u, ty, page).map_or(Verdict::Pass, Verdict::To),
            v => v,
        }
    }
    /// A page of its own. Lists warn of some, and others are reached by another address.
    fn document(&self, u: &Url) -> Verdict {
        let mut listed = false;
        self.ask(u, DOCUMENT, Some(u), |a, keys, _| {
            // Only rules that say themselves that they are about pages.
            listed = self.each(a, keys, 0, &mut |_| true) && (!self.each(a, keys, ALLOW, &mut |_| true) || self.each(a, keys, 0, &mut |r| r.flags & IMPORTANT != 0));
        });
        if listed {
            return Verdict::Warn;
        }
        self.led(u).or_else(|| self.cleaned(u, DOCUMENT, Some(u))).map_or(Verdict::Pass, Verdict::To)
    }

    /// The rules of the kind `what` that are for a request, and the exceptions from them, without that sign.
    fn changes<'a>(&'a self, a: &Ask, keys: &[u32], what: char) -> (Vec<&'a str>, Vec<&'a str>) {
        let find = |want: u8| {
            let mut l = vec![];
            self.each(a, keys, want, &mut |r| {
                l.extend(r.more.strip_prefix(what));
                false
            });
            l
        };
        let yes = find(0);
        let no = if yes.is_empty() { vec![] } else { find(ALLOW) };
        (yes, no)
    }

    /// The address without the parameters that only say where somebody comes from, if it has any.
    fn cleaned(&self, u: &Url, types: u16, page: Option<&Url>) -> Option<String> {
        let q = u.query.as_deref().filter(|q| !q.is_empty())?;
        let name = |p: &str| String::from_utf8_lossy(&percent_decode(p.split('=').next().unwrap_or(""))).into_owned();
        let mut out = None;
        self.ask(u, types, page, |a, keys, _| {
            // Rules are filed under the name that they are about.
            let mut keys = keys.to_vec();
            keys.push(key(b"?"));
            keys.extend(q.split('&').map(|p| key(format!("?{}", name(p)).as_bytes())));
            keys.sort_unstable();
            keys.dedup();
            let (yes, no) = self.changes(&Ask { more: true, ..*a }, &keys, PARAM);
            if yes.is_empty() || no.contains(&"") || page.is_some_and(|p| self.page_flags(p) & DOCUMENT != 0) {
                return;
            }
            let rules: Vec<(bool, &str, bool, Option<Regex>)> = yes.into_iter().filter(|r| !no.contains(r)).map(|r| {
                let (not, r) = r.strip_prefix('~').map_or((false, r), |r| (true, r));
                let (body, fold) = r.strip_suffix("/i").map_or((r, false), |r| (r, true));
                let body = if fold { Some(body) } else { body.strip_suffix('/') };
                (not, r, fold, r.strip_prefix('/').and(body).and_then(|b| b.get(1..)).and_then(|b| Regex::new(b, fold)))
            }).collect();
            let goes = |p: &str| {
                let (n, all) = (name(p), String::from_utf8_lossy(&percent_decode(p)).into_owned());
                rules.iter().any(|(not, r, fold, x)| {
                    let hit = r.is_empty() || x.as_ref().map_or(*r == n, |x| if *fold { x.is_match(&all.to_ascii_lowercase()) } else { x.is_match(&all) });
                    hit != *not
                })
            };
            let left: Vec<&str> = q.split('&').filter(|p| !goes(p)).collect();
            if left.len() < q.split('&').count() {
                out = Some(Url { query: Some(left.join("&")).filter(|q| !q.is_empty()), ..u.clone() }.to_string());
            }
        });
        out
    }

    /// Where an address leads that only counts a click and then sends the visitor on.
    fn led(&self, u: &Url) -> Option<String> {
        let mut out = None;
        self.ask(u, DOCUMENT, Some(u), |a, keys, _| {
            let (yes, no) = self.changes(&Ask { more: true, ..*a }, keys, LEAD);
            out = yes.into_iter().filter(|r| !no.contains(r) && !no.contains(&"")).find_map(|r| follow(u, r));
        });
        out
    }
    /// Whether script on `page` must not open `u` in a new tab.
    pub fn popup(&self, u: &Url, page: &Url) -> bool {
        !matches!(self.judge(u, POPUP | DOCUMENT, Some(page)), Verdict::Pass)
    }

    fn entry(&self, at: u32, page: &[u32]) -> Option<Entry<'_>> {
        let (d, at) = (self.part(2), at as usize);
        let (kind, n) = (*d.get(at)?, *d.get(at + 1)? as usize);
        let i = at + 2 + n * 4;
        if !page.is_empty() && !listed((&[], d.get(at + 2..i)?), page) {
            return None;
        }
        Some(Entry { kind, text: std::str::from_utf8(d.get(i + 2..i + 2 + u16_at(d, i)? as usize)?).ok()? })
    }

    /// What to do on a page: hide elements and run scripts.
    pub fn shield(self: &Arc<Self>, u: &Url, hide: bool) -> Shield {
        let (page, off) = (names(&u.host), self.page_flags(u));
        let mut s = Shield::default();
        if off & DOCUMENT != 0 {
            return s;
        }
        let mut found: Vec<Entry> = page.iter().flat_map(|p| self.filed(6, *p)).filter_map(|at| self.entry(at, &page)).collect();
        let mut seen = HashSet::default();
        found.retain(|e| seen.insert((e.kind, e.text)));
        let not = |k: u8| found.iter().filter(|e| e.kind == k).map(|e| hash(e.text.as_bytes())).collect::<HashSet<u64>>();
        let (show, skip) = (not(SHOW), not(SKIP));
        found.iter().filter(|e| hide && off & (HIDING | SPECIFIC) == 0 && e.kind == FIND && !show.contains(&hash(e.text.as_bytes()))).for_each(|e| s.find += &format!("{}\n", e.text));
        if !skip.contains(&hash(b"")) {
            found.iter().filter(|e| e.kind == RUN && !skip.contains(&hash(e.text.as_bytes()))).for_each(|e| s.run += &format!("{}\n", e.text));
        }
        if !hide || off & HIDING != 0 {
            return s;
        }
        // One rule each: an unknown selector must not take the others with it.
        let rule = |out: &mut String, t: &str| {
            out.push_str(t);
            out.push_str(if t.ends_with('}') { "\n" } else { "{display:none!important}\n" });
        };
        if off & SPECIFIC == 0 {
            found.iter().filter(|e| matches!(e.kind, HIDE | CSS) && !show.contains(&hash(e.text.as_bytes()))).for_each(|e| rule(&mut s.css, e.text));
        }
        if off & GENERIC == 0 {
            let always = std::str::from_utf8(self.part(5)).unwrap_or("");
            always.lines().filter(|l| !show.contains(&hash(l.as_bytes()))).for_each(|l| rule(&mut s.css, l));
            let me = self.clone();
            s.names = Some(Box::new(move |name, out| {
                // Lists only have such names. Any other can at most have the hash of one, and would go into the sheet as it is.
                if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
                    return;
                }
                for c in [".", "#"] {
                    let n = [c, name].concat();
                    let h = hash(n.as_bytes());
                    if me.listed(3, h) && !show.contains(&h) {
                        rule(out, &n);
                    }
                    for e in me.filed(4, key(n.as_bytes())).filter_map(|at| me.entry(at, &[])) {
                        if !show.contains(&hash(e.text.as_bytes())) {
                            rule(out, e.text);
                        }
                    }
                }
            }));
        }
        s
    }
}

// ---------------------------------------------------------------- the active blocker

static ENGINE: RwLock<Option<Arc<Engine>>> = RwLock::new(None);
static ON: AtomicBool = AtomicBool::new(true);
static COSMETIC: AtomicBool = AtomicBool::new(true);
/// Sites where the user does not want it.
static SPARED: RwLock<Vec<String>> = RwLock::new(vec![]);
pub static BLOCKED: AtomicUsize = AtomicUsize::new(0);

/// What the user has set: whether to block at all, whether to hide ad slots, and where to do neither.
pub fn set(on: bool, hides: bool, spared: Vec<String>) {
    ON.store(on, Ordering::Relaxed);
    COSMETIC.store(hides, Ordering::Relaxed);
    *SPARED.write().unwrap() = spared;
}
/// Whether `host` is one of `sites` or below one.
fn within(host: &str, sites: &[String]) -> bool {
    !sites.is_empty() && suffixes(host).any(|h| sites.iter().any(|s| s == h))
}
/// The rules in use, unless the blocker is switched off, or is so for the page in the address bar.
/// That one decides for its frames too, or ads in there would still be missing.
fn engine(at: Option<&Url>) -> Option<Arc<Engine>> {
    if !ON.load(Ordering::Relaxed) || at.is_some_and(|u| within(u.page(), &SPARED.read().unwrap())) {
        return None;
    }
    ENGINE.read().unwrap().clone()
}
pub fn rules() -> usize {
    ENGINE.read().unwrap().as_ref().map_or(0, |e| e.rules())
}
fn count(hit: bool) -> bool {
    match crate::apart::inside::me() {
        Some(t) if hit => t.blocked(),
        _ => _ = BLOCKED.fetch_add(hit as usize, Ordering::Relaxed),
    }
    hit
}
/// Whether a page may not open this address in a new tab.
fn popup(u: &str, page: &Url) -> bool {
    let Some(u) = Url::parse(u) else { return false };
    count(engine(Some(page)).is_some_and(|e| e.popup(&u, page)))
}

/// Replaces the active rules and connects the blocker to networking and pages.
pub fn install(e: Engine) {
    *ENGINE.write().unwrap() = Some(Arc::new(e));
    *crate::net::net().filter.write().unwrap() = Some(Box::new(|u, kind, page| {
        // A page of its own is not in the one that leads to it.
        let v = engine(if kind == Kind::Document { Some(u) } else { page }).map_or(Verdict::Pass, |e| e.request(u, kind, page));
        count(!matches!(v, Verdict::Pass | Verdict::To(_)));
        v
    }));
    *crate::page::POPUP.lock().unwrap() = Some(popup);
    *crate::page::SHIELD.lock().unwrap() = Some(|u| engine(Some(u)).map_or(Shield::default(), |e| e.shield(u, COSMETIC.load(Ordering::Relaxed))));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(rules: &str, url: &str, kind: Kind, page: &str) -> bool {
        !matches!(Engine::of(rules).request(&Url::parse(url).unwrap(), kind, Url::parse(page).as_ref()), Verdict::Pass)
    }
    const P: &str = "https://news.example/";

    #[test]
    fn hosts_and_separators() {
        let r = "||ads.com^";
        assert!(hit(r, "https://ads.com/x.js", Kind::Script, P));
        assert!(hit(r, "https://a.b.ads.com:8080/", Kind::Image, P));
        assert!(!hit(r, "https://bads.com/x.js", Kind::Script, P));
        assert!(!hit(r, "https://ads.com.evil.org/", Kind::Script, P));
        assert!(!hit(r, "https://x.org/?u=ads.com", Kind::Script, P));
        assert!(!hit(r, "https://ads.com/", Kind::Document, P));
        assert!(hit("||x.org/pagead/", "https://www.x.org/pagead/1.gif", Kind::Image, P));
        assert!(!hit("||x.org/pagead/", "https://www.x.org/images/1.gif", Kind::Image, P));
        assert!(hit("||cdn.*/ad.js", "https://cdn.foo.org/ad.js", Kind::Script, P));
    }
    #[test]
    fn patterns() {
        assert!(hit("/adserver/", "https://x.org/adserver/a", Kind::Fetch, P));
        assert!(hit("/hotjar-$script", "https://x.org/c/hotjar-123.js", Kind::Script, P));
        assert!(!hit("/hotjar-$script", "https://x.org/c/hotjar-123.png", Kind::Image, P));
        assert!(hit("-banner-*.gif|", "https://x.org/a-banner-22.gif", Kind::Image, P));
        assert!(!hit("-banner-*.gif|", "https://x.org/a-banner-22.gif?x", Kind::Image, P));
        assert!(hit("|https://x.org/a", "https://x.org/abc", Kind::Image, P));
        assert!(!hit("|https://x.org/a", "https://y.org/?https://x.org/a", Kind::Image, P));
        assert!(hit("&ad_id=^", "https://x.org/?a=1&ad_id=/3", Kind::Image, P));
        assert!(hit("/ba(nne|d)r/", "https://x.org/banner", Kind::Image, P));
    }
    #[test]
    fn options_and_exceptions() {
        let third = "||t.com^$third-party";
        assert!(hit(third, "https://t.com/a.js", Kind::Script, P));
        assert!(!hit(third, "https://t.com/a.js", Kind::Script, "https://www.t.com/"));
        let dom = "||t.com^$domain=example.org|~shop.example.org";
        assert!(hit(dom, "https://t.com/a", Kind::Fetch, "https://www.example.org/"));
        assert!(!hit(dom, "https://t.com/a", Kind::Fetch, "https://shop.example.org/"));
        assert!(!hit(dom, "https://t.com/a", Kind::Fetch, P));
        assert!(!hit("||t.com^$~script", "https://t.com/a.js", Kind::Script, P));
        assert!(!hit("||t.com^$popup", "https://t.com/a.js", Kind::Script, P));
        assert!(!hit("||t.com^$removeparam=x", "https://t.com/a.js", Kind::Script, P));
        assert!(!hit("||t.com^\n@@||t.com/ok/$script", "https://t.com/ok/a.js", Kind::Script, P));
    }
    #[test]
    fn addresses_are_cleaned() {
        let go = |r: &str, u: &str, k| match Engine::of(r).request(&Url::parse(u).unwrap(), k, Some(&Url::parse(P).unwrap())) {
            Verdict::To(u) => u,
            Verdict::Pass => "pass".into(),
            _ => "other".into(),
        };
        let page = |r: &str, u: &str| go(r, u, Kind::Document);
        let r = "$removeparam=utm_source\n$removeparam=/^fb_[a-z]+=/\n||shop.org^$removeparam=ref\n@@||keep.org^$removeparam=utm_source";
        assert_eq!(page(r, "https://a.org/x?a=1&utm_source=b&c=%20d#e"), "https://a.org/x?a=1&c=%20d#e");
        assert_eq!(page(r, "https://a.org/x?utm_source=b"), "https://a.org/x");
        assert_eq!(page(r, "https://a.org/x?fb_id=2&ref=3&fbx=4"), "https://a.org/x?ref=3&fbx=4");
        assert_eq!((page(r, "https://shop.org/?ref=3"), page(r, "https://keep.org/?utm_source=3")), ("https://shop.org/".into(), "pass".into()));
        assert_eq!((page(r, "https://a.org/utm_source"), page(r, "https://a.org/?utm_sources=1"), page(r, "https://a.org/?")), ("pass".into(), "pass".into(), "pass".into()));
        // Pages, frames and what script asks for, unless the rule says something else.
        assert_eq!(go(r, "https://a.org/x?utm_source=b", Kind::Fetch), "https://a.org/x");
        assert_eq!((go(r, "https://a.org/x?utm_source=b", Kind::Image), go("$image,removeparam=a", "https://a.org/?a=1", Kind::Image)), ("pass".into(), "pass".into()));
        assert_eq!(page("||a.org^$removeparam=~keep", "https://a.org/?keep=1&b=2&c=3"), "https://a.org/?keep=1");
        assert_eq!((page("||a.org^$removeparam", "https://a.org/?keep=1&b=2"), page("$removeparam=a\n@@||a.org^$removeparam", "https://a.org/?a=1")), ("https://a.org/".into(), "pass".into()));
        // Such a rule blocks nothing.
        assert!(matches!(Engine::of("||a.org^$script,removeparam=x").request(&Url::parse("https://a.org/s.js?x=1").unwrap(), Kind::Script, Url::parse(P).as_ref()), Verdict::Pass));
    }
    #[test]
    fn links_lead_straight_there() {
        let go = |r: &str, u: &str| match Engine::of(&format!("||t.org/go$urlskip={r}")).request(&Url::parse(u).unwrap(), Kind::Document, None) {
            Verdict::To(u) => u,
            _ => "-".into(),
        };
        assert_eq!(go("?to", "https://t.org/go?a=1&to=https%3A%2F%2Fx.org%2Fa%3Fb"), "https://x.org/a?b");
        assert_eq!(go("?u -base64", "https://t.org/go?u=aHR0cHM6Ly94Lm9yZy8="), "https://x.org/");
        assert_eq!(go("/go\\/(http[^?]+)/ -uricomponent", "https://t.org/go/https%3A%2F%2Fx.org%2F?q"), "https://x.org/");
        assert_eq!((go("?to +https", "https://t.org/go?to=x.org/b"), go("&2 -base64", "https://t.org/go?a&aHR0cHM6Ly94Lm9yZy8")), ("https://x.org/b".into(), "https://x.org/".into()));
        // Only to a page of the web, and never by a step that is not known.
        for (r, to) in [("?to", "javascript:alert(1)"), ("?to", "file:///c:/x"), ("?to", "https://u:p@x.org/"), ("?to", "http://localhost/"), ("?to -blocked", "https://x.org/"), ("?no", "https://x.org/")] {
            assert_eq!(go(r, &format!("https://t.org/go?to={to}")), "-", "{r} {to}");
        }
    }
    #[test]
    fn pages_that_lists_warn_of() {
        let e = Engine::of("||bad.org^$document\n||all.org^$all\n||ads.org^\n||both.org^$doc\n@@||both.org^$doc\n||part.org/x/$doc");
        let warns = |u: &str| matches!(e.request(&Url::parse(u).unwrap(), Kind::Document, None), Verdict::Warn);
        assert!(warns("https://bad.org/") && warns("https://www.bad.org/a?b") && warns("https://all.org/") && warns("https://part.org/x/1"));
        assert!(!warns("https://ads.org/") && !warns("https://both.org/") && !warns("https://part.org/") && !warns("https://notbad.org/"));
        assert!(!hit("||bad.org^$document", "https://bad.org/a.js", Kind::Script, P));
    }
    #[test]
    fn calls_for_pages() {
        let r = "a.org##+js(rmnt, script, x)\na.org##^script:has-text(a,b):has-text(/c{1,2}/)\na.org#@#^script:has-text(no)\na.org##^script:has-text(no)\na.org##^meta[http-equiv=\"refresh\"]\na.org##+js(trusted-replace-node-text, script, a, b)\na.org##+js(rpnt, script, a, b)\n\
            a.org##.x:has-text(y)\n##.all:has-text(y)\na.org##.z:has-text(q):style(color: red)\na.org##.w:has-text(q):style(background: url(//e.org))\na.org##.gone:remove()\na.org##.kept:remove()\na.org#@#.kept:remove()\na.org##.plain\na.org##.s:shadow(b)";
        let s = Arc::new(Engine::of(r)).shield(&Url::parse("https://a.org/").unwrap(), true);
        let mut run: Vec<&str> = s.run.lines().collect();
        run.sort_unstable();
        assert_eq!(run, ["refresh-defuser", "rmnt, script, a\\,b, includes, /c{1\\,2}/", "rmnt, script, x"]);
        let mut find: Vec<&str> = s.find.lines().collect();
        find.sort_unstable();
        assert_eq!(find, [".gone:remove()", ".x:has-text(y)", ".z:has-text(q):style(color: red)"]);
        assert_eq!(s.css, ".plain{display:none!important}\n");
        assert_eq!(Arc::new(Engine::of(r)).shield(&Url::parse("https://a.org/").unwrap(), false).find, "");
    }
    #[test]
    fn more_options() {
        let js = |r: &str, u: &str, p: &str| hit(r, u, Kind::Script, p);
        // Named hosts, pages of a site in any country, order of exceptions.
        assert!(js("*$script,3p,denyallow=good.com,domain=p.org", "https://bad.com/a.js", "https://p.org/"));
        assert!(!js("*$script,3p,denyallow=good.com,domain=p.org", "https://cdn.good.com/a.js", "https://p.org/"));
        assert!(!js("*$script,3p,denyallow=good.com,domain=p.org", "https://bad.com/a.js", P));
        assert!(js("/x/$to=t.com|~ok.t.com", "https://t.com/x/", P) && !js("/x/$to=t.com|~ok.t.com", "https://ok.t.com/x/", P));
        assert!(js("||t.com^$domain=google.*", "https://t.com/", "https://www.google.co.uk/") && !js("||t.com^$domain=google.*", "https://t.com/", "https://google.evil.org/"));
        assert!(js("||t.com/a$important\n@@||t.com^", "https://t.com/a", P) && !js("||t.com/a\n@@||t.com^", "https://t.com/a", P));
        assert!(!js("||t.com/a$script\n||t.com/a$script,badfilter", "https://t.com/a", P) && !js("||t.com^\n||t.com^$badfilter", "https://t.com/a", P));
        assert!(!js("||t.com^\n@@||news.example^$document", "https://t.com/a", P));
        assert!(js("/\\/[0-9a-f]{8}\\.js$/$script,3p", "https://t.com/0123abcd.js", P) && !js("/\\/[0-9a-f]{8}\\.js$/$script,3p", "https://t.com/main.js", P));
        assert!(js("/Ad\\.js/$match-case", "https://t.com/Ad.js", P) && !js("/Ad\\.js/$match-case", "https://t.com/ad.js", P));
        assert!(js("0.0.0.0 t.com # ads", "https://t.com/", P) && js("!#if env_firefox\n||a.com^\n!#else\n||t.com^\n!#endif", "https://t.com/", P));
        assert!(!js("!#if ext_ublock\n!#if !ext_ublock\n||t.com^\n!#else\n||a.com^\n!#endif\n!#endif", "https://t.com/", P));
        let ask = |r: &str, k| Engine::of(r).request(&Url::parse("https://t.com/a.js").unwrap(), k, Url::parse(P).as_ref());
        assert!(matches!(ask("||t.com^$script,redirect=noopjs", Kind::Script), Verdict::Give("text/javascript", b"")));
        assert!(matches!(ask("||t.com^\n||t.com/a.js$image,redirect-rule=1x1.gif", Kind::Image), Verdict::Give("image/gif", _)));
        assert!(matches!(ask("||t.com/a.js$script,redirect-rule=noopjs", Kind::Script), Verdict::Pass));
        let pop = |r: &str| Engine::of(r).popup(&Url::parse("https://t.com/x").unwrap(), &Url::parse(P).unwrap());
        assert!(pop("||t.com^$popup") && pop("||t.com^") && !pop("||t.com^$script") && !pop("||t.com^$third-party"));
        let near = |r: &str| [P, "https://cdn.news.example/", "https://cdn.other.org/"].map(|h| js(r, &(h.to_string() + "abcdefgh.js"), P));
        assert_eq!(near(r"/\/[a-z]{8}\.js$/$script,1p,strict3p"), [false, true, false]);
        assert_eq!((near("/abc$strict1p"), near("/abc$strict3p"), near("/abc$1p,strict1p")), ([true, false, false], [false, true, true], [true, false, false]));
        // Frames, and what a page gets if the whole host is blocked.
        assert!(hit("||t.com^$subdocument,third-party", "https://t.com/", Kind::Frame, P) && !hit("||t.com^$subdocument", "https://t.com/", Kind::Script, P));
        assert!(matches!(ask("||t.com^\n||t.com/a.js$script,redirect=noopjs", Kind::Script), Verdict::Give(..)));
        assert!(matches!(ask("||t.com^$script,redirect=noopjs\n@@||t.com/a.js$redirect-rule", Kind::Script), Verdict::Block));
        assert!(matches!(ask("||t.com^$script,redirect=none:5", Kind::Script), Verdict::Block));
        assert!(matches!(ask("||t.com^$script\n||t.com/a.js$script,redirect-rule=hd-main.js:5", Kind::Script), Verdict::Block));
        assert!(matches!(ask("||t.com^$script\n||t.com/a.js$script,redirect-rule=google-ima.js:5", Kind::Script), Verdict::Give("text/javascript", b) if b.len() > 5000));
        assert!(matches!(ask("||t.com^$script,redirect=google-ima.js\n@@||t.com^$script,redirect-rule=google-ima.js", Kind::Script), Verdict::Block));
        // The same rule in other words.
        assert!(!js("||t.com/a$third-party,xmlhttprequest,script,domain=b.org|news.example\n||t.com/a$3p,script,xhr,from=news.example|b.org,badfilter", "https://t.com/a", P));
        assert!(matches!(ask("||t.com/a$script,redirect=noopjs\n||t.com/a$script,redirect=noop.txt,badfilter", Kind::Script), Verdict::Give(..)));
        assert!(!js("||t.com/Act?\n||t.com/act?$badfilter", "https://t.com/Act?", P) && js("||t.com/Act?$match-case\n||t.com/act?$match-case,badfilter", "https://t.com/Act?", P));
        // A list of hosts names the computer itself, too.
        let hosts = "127.0.0.1 localhost\n127.0.0.1\tlocalhost.localdomain\n0.0.0.0 0.0.0.0\n0.0.0.0\tt.com  a.com # ads";
        assert!(js(hosts, "https://a.com/x", P) && js(hosts, "https://t.com/", P) && !js(hosts, "http://localhost:3000/a.js", "http://localhost:3000/"));
    }
    #[test]
    fn hiding() {
        let e = Arc::new(Engine::of("##.ad\n##.promo\n##.box.promo > a\n##a[href^=\"//t.com\"]\na.com##.x > b\na.com#@#.promo\na.com,~sub.a.com##.z\n~b.com##.y\n##+js(foo)\na.com##+js(set, a.b, true)\na.com##i:style(color: red)\nc.com#?#div:-abp-has(a)\n@@||q.com^$generichide\nq.com##.w\n#@#.gone\n##.gone"));
        let sheet = |h: &str| {
            let s = e.shield(&Url::parse(&format!("https://{h}/")).unwrap(), true);
            let mut css = s.css.clone();
            if let Some(f) = s.names {
                ["ad", "y", "box", "promo", "gone", "other"].iter().for_each(|n| f(n, &mut css));
            }
            (css.lines().map(|l| l.replace("{display:none!important}", "")).collect::<Vec<_>>(), s.run)
        };
        let (css, run) = sheet("www.a.com");
        assert_eq!(css, [".x > b", ".z", "i{color: red}", "a[href^=\"//t.com\"]", ".ad", ".y", ".box.promo > a"]);
        assert_eq!(run, "set, a.b, true\n");
        assert!(!sheet("sub.a.com").0.contains(&".z".into()));
        assert_eq!(sheet("b.com").0, ["a[href^=\"//t.com\"]", ".ad", ".box.promo > a", ".promo"]);
        assert_eq!(sheet("c.com").0[0], "div:has(a)");
        assert_eq!(sheet("q.com").0, [".w"]);
        assert!(e.shield(&Url::parse("https://a.com/").unwrap(), false).css.is_empty());
    }
    #[test]
    fn rules_stay_rules() {
        // What a list gets into the style sheet of a page: selectors and declarations, nothing that fetches or goes on after its rule.
        let bad = ["b:style(background: URL(//t.com/a))", "b:style(background: image-set('//t.com/a' 1x))", "b:style(color: rgb()", "b:style(content: ')", "b{}@font-face{}i:style(color: red)", "@import '//t.com/a';", "-->@import '//t.com/a';", "+js(skip-player-ads, body, body, a)"];
        let list = bad.map(|b| format!("a.com##{b}\n")).concat() + "a.com##i:style(color: red)\na.com##p:style(content: \"(\" !important)\na.com##a[style*=\"url(\"]\na.com##+js(set, a, 1)\n##.ad";
        let s = Arc::new(Engine::of(&list)).shield(&Url::parse("https://a.com/").unwrap(), true);
        assert_eq!(s.css, "i{color: red}\np{content: \"(\" !important}\na[style*=\"url(\"]{display:none!important}\n");
        assert_eq!(s.run, "set, a, 1\n");
        // A name of a page is only ever written as a name.
        let (mut css, f) = (String::new(), s.names.unwrap());
        ["ad", "ad}*{color:red", "", "a d"].iter().for_each(|n| f(n, &mut css));
        assert_eq!(css, ".ad{display:none!important}\n");
    }
    #[test]
    fn spared_sites() {
        let l = ["news.example".to_string(), "127.0.0.1".into()];
        let at = |u: &str| within(Url::parse(u).unwrap().page(), &l);
        assert!(at(P) && at("https://www.news.example/a") && at("https://m.news.example:8080/") && at("http://127.0.0.1:8000/"));
        assert!(!at("https://example/") && !at("https://badnews.example/") && !at("https://news.example.org/") && !at("http://127.0.0.2/"));
        // In a frame it is the page around that counts, in both directions.
        let mut ad = Url::parse("https://ads.com/").unwrap();
        assert!(!within(ad.page(), &l));
        ad.around.page = Some("www.news.example".into());
        assert!(within(ad.page(), &l));
        let mut own = Url::parse(P).unwrap();
        own.around.page = Some("other.org".into());
        assert!(!within(own.page(), &l) && !within("news.example", &[]));
    }
    #[test]
    fn packed_rules() {
        let pack = |stamp| {
            let mut b = Builder::default();
            b.add("||ads.com^\n/banner/\n##.ad\nads.com##.x:has-text(y)\n||ads.com/banner/$script,redirect=noopjs\n||ads.com/banner/$urlskip=?to\n$removeparam=to");
            b.finish(stamp)
        };
        assert!(Engine::open(Bytes::Own(pack(7)), 8).is_none() && Engine::open(Bytes::Own(vec![1; 9]), 0).is_none());
        assert_eq!(Engine::open(Bytes::Own(pack(7)), 7).unwrap().rules(), 5);
        // Damage must not bring the browser down.
        let good = pack(7);
        for i in 24..good.len() {
            let mut b = good.clone();
            b[i] ^= 0xff;
            if let Some(e) = Engine::open(Bytes::Own(b), 7) {
                for k in [Kind::Image, Kind::Script, Kind::Document] {
                    e.request(&Url::parse("https://ads.com/banner/?to=https://a.org/").unwrap(), k, Url::parse(P).as_ref());
                }
                let mut css = String::new();
                Arc::new(e).shield(&Url::parse(P).unwrap(), true).names.iter().for_each(|f| f("ad", &mut css));
            }
        }
    }
    #[test]
    fn bundled_list() {
        let e = Arc::new(Engine::of(include_str!("../../filters/core.txt")));
        assert!(e.rules() > 250, "{}", e.rules());
        let b = |u: &str| !matches!(e.request(&Url::parse(u).unwrap(), Kind::Script, Url::parse(P).as_ref()), Verdict::Pass);
        assert!(b("https://www.googletagmanager.com/gtag/js?id=1") && b("https://sdkconfig.ad.xiaomi.com/x"));
        assert!(!b("https://cdn.jsdelivr.net/npm/vue"));
        assert!(e.shield(&Url::parse("https://www.youtube.com/watch?v=1").unwrap(), true).run.contains("adPlacements"));
        // Google's question about cookies: EasyPrivacy blocks the log that it waits for.
        let log = |more: &str, k| Engine::of(&(include_str!("../../filters/core.txt").to_string() + more)).request(&Url::parse("https://play.google.com/log?format=json&hasfast=true").unwrap(), k, Url::parse("https://consent.google.com/c/o").as_ref());
        assert!(matches!(log("", Kind::Fetch), Verdict::Pass) && matches!(log("\n/log?format=", Kind::Fetch), Verdict::Give("text/plain", b"")));
        assert!(matches!(log("\n/log?format=", Kind::Image), Verdict::Block));
    }
}
