//! Turns filter lists (EasyList syntax with uBlock Origin's extensions) into one compact block of
//! bytes. The block is written to disk and mapped, so only the parts in use take up memory.
//!
//! Sections, each with its offset and length at the start of the block:
//! hosts (u64 hashes with flags), rule index (u32 key, u32 offset), records, class and id names to
//! hide (u64 hashes), selectors to hide by a name in them (index), style sheet for every page, and
//! rules of single sites (index). Indexes are sorted.
use super::regex::Regex;
use crate::util::{HashMap, HashSet};

pub const DOCUMENT: u16 = 1;
pub const SCRIPT: u16 = 2;
pub const STYLE: u16 = 4;
pub const IMAGE: u16 = 8;
pub const FONT: u16 = 16;
pub const FETCH: u16 = 32;
pub const MEDIA: u16 = 64;
pub const PING: u16 = 128;
pub const SOCKET: u16 = 256;
pub const FRAME: u16 = 512;
pub const POPUP: u16 = 1024;
/// Exceptions for pages: no rules for every site, no element hiding at all, no rules for single sites.
pub const GENERIC: u16 = 2048;
pub const HIDING: u16 = 4096;
pub const SPECIFIC: u16 = 8192;
/// What a rule without type options applies to.
const SUBRESOURCES: u16 = SCRIPT | STYLE | IMAGE | FONT | FETCH | MEDIA | PING | SOCKET | FRAME;

/// Flags of a record.
pub const ALLOW: u8 = 1;
/// Only says what a request gets that another rule blocks.
pub const INSTEAD: u8 = 2;
pub const START: u8 = 4;
pub const END: u8 = 8;
pub const HOST: u8 = 16;
pub const CASE: u8 = 32;
pub const REGEX: u8 = 64;
pub const IMPORTANT: u8 = 128;

pub const THIRD: u8 = 1;
pub const FIRST: u8 = 2;
/// Another host than that of the page, or the same.
pub const OTHER: u8 = 4;
pub const SAME: u8 = 32;
/// The record says after its types what a request gets instead, as the number of a stand-in.
pub const GIVES: u8 = 64;
/// It blocks nothing, but changes addresses. How is said after its pattern: `PARAM` or `LEAD` and what else belongs to it.
pub const MORE: u8 = 128;
/// Takes parameters out of an address.
pub const PARAM: char = '-';
/// Goes to the address that is in an address.
pub const LEAD: char = '>';

/// Kinds of site records.
pub const HIDE: u8 = 0;
pub const SHOW: u8 = 1;
pub const CSS: u8 = 2;
pub const RUN: u8 = 3;
pub const SKIP: u8 = 4;
/// Hides or changes what CSS cannot describe, see `hide.js`.
pub const FIND: u8 = 5;

pub const SECTIONS: usize = 7;
/// Start of a block; changes with the format, and with what a list may put into one: a block that was packed
/// before is then made again.
pub const MAGIC: u64 = 0x3430_7466_7276_6147;

pub fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, c| (h ^ *c as u64).wrapping_mul(0x100_0000_01b3))
}
fn fold(h: u64) -> u32 {
    (h ^ h >> 32) as u32
}
/// Key of something in an index: a word of an address, `|host`, `@page`, `.class` or `#id`.
pub fn key(b: &[u8]) -> u32 {
    fold(hash(b))
}
pub fn host_key(h: &str) -> u32 {
    fold(h.bytes().fold(hash(b"|"), |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3)))
}
pub fn page_key(d: u32) -> u32 {
    d.rotate_left(7) ^ 0x5bd1_e995
}
/// Hash of a host rule; the lowest bit tells rules for third-party requests apart.
pub fn host_hash(h: &str, third: bool) -> u64 {
    hash(h.as_bytes()) & !1 | third as u64
}
pub fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'%'
}

/// Graviton's own list. `skip-player-ads` clicks on what its rule names, so no other list gets to use it.
const OWN: &str = include_str!("../../filters/core.txt");
/// Scriptlets that `scriptlets.js` knows, by all their names.
const KNOWN: &str = " set set-constant json-prune json-prune-fetch-response json-prune-xhr-response aopr abort-on-property-read aopw abort-on-property-write acs abort-current-script abort-current-inline-script acis nostif prevent-setTimeout no-setTimeout-if nosiif prevent-setInterval no-setInterval-if nano-stb adjust-setTimeout nano-sib adjust-setInterval aeld prevent-addEventListener addEventListener-defuser no-fetch-if prevent-fetch no-xhr-if prevent-xhr nowoif prevent-window-open window.open-defuser noeval noeval-if prevent-eval-if ra remove-attr rc remove-class set-local-storage-item set-session-storage-item skip-player-ads \
    aost abort-on-stack-trace rmnt remove-node-text href-sanitizer set-cookie set-cookie-reload remove-cookie cookie-remover norafif prevent-requestAnimationFrame no-requestAnimationFrame-if \
    json-edit json-edit-fetch-response json-edit-xhr-response json-edit-fetch-request jsonl-edit-fetch-response jsonl-edit-xhr-response edit-object-on-setter xml-prune m3u-prune \
    set-attr spoof-css prevent-innerHTML prevent-clipboard-write prevent-canvas disable-newtab-links window-close-if close-window alert-buster \
    nofab prevent-fab nobab prevent-bab popads-dummy popads.net nowebrtc refresh-defuser prevent-refresh ";
/// Selectors that `hide.js` knows, and what it can do with what it has found.
const FINDS: [&str; 23] = ["has-text", "contains", "-abp-contains", "upward", "nth-ancestor", "xpath", "matches-css", "matches-css-before", "matches-css-after", "matches-attr", "matches-prop", "matches-path", "matches-media", "min-text-length", "watch-attr", "others", "if", "if-not", "remove", "style", "remove-attr", "remove-class", "-abp-has"];
/// Those that nothing here knows.
const UNKNOWN: [&str; 3] = [":-abp-properties(", ":shadow(", ":matches-media-query("];

#[derive(Default)]
struct Options {
    types: u16,
    party: u8,
    /// Pages and requested hosts, with and without the rule.
    pages: (Vec<u32>, Vec<u32>),
    hosts: (Vec<u32>, Vec<u32>),
    flags: u8,
    stub: u8,
    /// What belongs to `MORE`.
    more: Option<String>,
    bad: bool,
}

/// At the commas between options. One in a regular expression has a `\` before it.
fn parts(o: &str) -> impl Iterator<Item = &str> {
    let mut last = 0;
    o.split(move |c: char| {
        let is = c == ',' && last != b'\\';
        last = if c.is_ascii() { c as u8 } else { 0 };
        is
    }).map(str::trim).filter(|o| !o.is_empty())
}

/// Parses `$options`; `None` when the rule needs something this blocker cannot do.
fn options(o: &str) -> Option<Options> {
    let mut r = Options::default();
    let (mut only, mut not) = (0, 0);
    let list = |v: &str, l: &mut (Vec<u32>, Vec<u32>), turn: bool| {
        for d in v.split('|').filter(|d| !d.is_empty() && !d.starts_with(['/', '['])) {
            let (no, d) = d.strip_prefix('~').map_or((turn, d), |d| (!turn, d));
            if no { &mut l.1 } else { &mut l.0 }.push(key(d.to_ascii_lowercase().as_bytes()));
        }
        !v.contains('/') || !l.0.is_empty()
    };
    for o in parts(o) {
        let (neg, name) = o.strip_prefix('~').map_or((false, o), |n| (true, n));
        let (name, val) = name.split_once('=').unwrap_or((name, ""));
        let ty = match name.to_ascii_lowercase().as_str() {
            "script" => SCRIPT,
            "stylesheet" | "css" => STYLE,
            "image" | "img" => IMAGE,
            "font" => FONT,
            "xmlhttprequest" | "xhr" => FETCH,
            "media" => MEDIA,
            "ping" | "beacon" => PING,
            "websocket" => SOCKET,
            "document" | "doc" => DOCUMENT,
            "subdocument" | "frame" => FRAME,
            "popup" | "popunder" => POPUP,
            // Never requested.
            "object" | "other" | "webrtc" | "object-subrequest" => 1 << 15,
            "all" => SUBRESOURCES | DOCUMENT | POPUP,
            "generichide" | "ghide" => GENERIC,
            "elemhide" | "ehide" => HIDING,
            "specifichide" | "shide" => SPECIFIC,
            n @ ("third-party" | "3p" | "strict3p" | "first-party" | "1p" | "strict1p") => {
                // `1p,strict3p` is another host of the same site.
                r.party |= match (n.starts_with('s'), (n.contains('3') || n.starts_with('t')) != neg) {
                    (false, true) => THIRD,
                    (false, false) => FIRST,
                    (true, true) => OTHER,
                    (true, false) => SAME,
                };
                continue;
            }
            "domain" | "from" => {
                if !list(val, &mut r.pages, false) {
                    return None;
                }
                continue;
            }
            "to" => {
                if !list(val, &mut r.hosts, false) {
                    return None;
                }
                continue;
            }
            "denyallow" => {
                list(val, &mut r.hosts, true);
                continue;
            }
            "important" => {
                r.flags |= IMPORTANT;
                continue;
            }
            "match-case" => {
                r.flags |= CASE;
                continue;
            }
            "badfilter" => {
                r.bad = true;
                continue;
            }
            n @ ("redirect" | "redirect-rule" | "rewrite") => {
                // Without a stand-in it is only blocked. Players cope with an error, but not with an empty script.
                r.stub = super::instead::named(val);
                if n == "redirect-rule" {
                    r.flags |= INSTEAD;
                }
                continue;
            }
            "removeparam" | "urlskip" if !neg && r.more.is_none() => {
                r.more = Some(format!("{}{}", if name.starts_with('r') { PARAM } else { LEAD }, val.replace("\\,", ",")));
                continue;
            }
            n if n.bytes().all(|c| c == b'_') => continue,
            _ => return None,
        };
        if neg { not |= ty } else { only |= ty }
    }
    // Addresses are cleaned where they can be seen, or where they ask for something.
    let usual = match &r.more {
        Some(m) if m.starts_with(LEAD) => DOCUMENT,
        Some(_) => DOCUMENT | FRAME | FETCH,
        None => SUBRESOURCES,
    };
    r.types = if only != 0 { only } else { usual } & !not;
    Some(r)
}

/// The complete words that every address matching `p` contains.
pub fn words(p: &str, start: bool, end: bool) -> Vec<&str> {
    let c = p.as_bytes();
    let mut v = vec![];
    let mut i = 0;
    while i < c.len() {
        let mut j = i;
        while j < c.len() && word(c[j]) {
            j += 1;
        }
        let left = i > 0 && c[i - 1] != b'*' || i == 0 && start;
        let right = j < c.len() && c[j] != b'*' || j == c.len() && end;
        if left && right && j - i > 1 && !matches!(&p[i..j], "http" | "https" | "www" | "com" | "js") {
            v.push(&p[i..j]);
        }
        i = j + 1;
    }
    v
}

struct Draft {
    at: u32,
    /// Range in `keys` of the words it could be filed under.
    words: (u32, u32),
    id: u64,
    /// Filed under the pages it is for if there is no word.
    pages: Vec<u32>,
}

#[derive(Default)]
pub struct Builder {
    hosts: Vec<(u64, u64)>,
    drafts: Vec<Draft>,
    keys: Vec<u32>,
    data: Vec<u8>,
    /// Rules that a list takes back.
    bad: HashSet<u64>,
    names: Vec<u64>,
    by_name: Vec<(u32, u32, u64)>,
    always: Vec<(u64, String)>,
    /// Selectors that are not to be hidden after all.
    never: HashSet<u64>,
    sites: Vec<(u32, u32)>,
    seen: HashSet<u64>,
    /// Whether the list that is being added is `OWN`.
    own: bool,
}

fn put_list(d: &mut Vec<u8>, l: &(Vec<u32>, Vec<u32>)) {
    for v in [&l.0, &l.1] {
        d.extend((v.len() as u16).to_le_bytes());
    }
    l.0.iter().chain(&l.1).for_each(|h| d.extend(h.to_le_bytes()));
}

/// Conditions of `!#if` that hold for this browser.
fn condition(c: &str) -> bool {
    c.split("||").any(|c| c.split("&&").all(|c| {
        let c = c.trim().trim_matches(['(', ')']);
        c.strip_prefix('!').map_or(c == "ext_ublock" || c == "true", |c| c != "ext_ublock" && c != "true")
    }))
}

impl Builder {
    pub fn add(&mut self, text: &str) {
        self.own = text == OWN;
        // For each open `!#if`: whether its lines count, and whether those around it do.
        let mut ifs: Vec<(bool, bool)> = vec![];
        for line in text.lines().map(str::trim) {
            if let Some(d) = line.strip_prefix("!#") {
                let on = ifs.last().is_none_or(|i| i.0);
                if let Some(c) = d.strip_prefix("if ") {
                    ifs.push((on && condition(c), on));
                } else if d.starts_with("else") {
                    ifs.last_mut().into_iter().for_each(|i| i.0 = i.1 && !i.0);
                } else if d.starts_with("endif") {
                    ifs.pop();
                }
                continue;
            }
            if line.is_empty() || line.starts_with(['!', '[']) || ifs.last().is_some_and(|i| !i.0) {
                continue;
            }
            // Lines of a hosts file. They also name the computer itself.
            let mut words = line.split_whitespace();
            if matches!(words.next(), Some("0.0.0.0" | "127.0.0.1")) && line.contains([' ', '\t']) {
                words.take_while(|h| !h.starts_with('#')).filter(|h| h.contains('.') && !matches!(*h, "0.0.0.0" | "localhost.localdomain")).for_each(|h| self.net(&format!("||{h}^")));
            } else if !line.starts_with("# ") && !self.element(line) {
                self.net(line);
            }
        }
    }

    /// A rule about elements or scripts; `false` if it is about requests.
    fn element(&mut self, line: &str) -> bool {
        let Some(i) = line.find('#') else { return false };
        let (sites, rest) = line.split_at(i);
        let (rest, not) = match rest.strip_prefix("#@") {
            Some(r) => (r, true),
            None => (&rest[1..], false),
        };
        let (body, js) = match (rest.strip_prefix("#+js("), rest.strip_prefix('#').or_else(|| rest.strip_prefix("?#"))) {
            (Some(b), _) => (b.strip_suffix(')').unwrap_or(b).trim(), true),
            (_, Some(b)) => (b.trim(), false),
            // Other blockers' ways of changing pages.
            _ => return rest.starts_with(['$', '%']) && rest.contains('#'),
        };
        if js {
            let name = body.split(',').next().unwrap_or("").trim().trim_end_matches(".js");
            if name.is_empty() && not || KNOWN.contains(&format!(" {name} ")) && (self.own || not || name != "skip-player-ads") {
                self.site(sites, if not { SKIP } else { RUN }, body);
            }
            return true;
        }
        if let Some(b) = body.strip_prefix('^') {
            if let Some(call) = emptied(b) {
                self.site(sites, if not { SKIP } else { RUN }, &call);
            }
            return true;
        }
        if body.is_empty() {
            return true;
        }
        let mut sel = body.replace(":-abp-has(", ":has(");
        let mut kind = if not { SHOW } else { HIDE };
        let calls = |s: &str| FINDS.iter().any(|f| s.match_indices(f).any(|(i, _)| s[..i].ends_with(':') && s[i + f.len()..].starts_with('(')));
        if UNKNOWN.iter().any(|u| sel.contains(u)) {
            return true;
        }
        // On all sites this would take too long.
        if !sites.is_empty() && calls(sel.rsplit_once(":style(").filter(|s| s.1.ends_with(')')).map_or(&sel, |s| s.0)) {
            if sel.len() < 65535 && sel.rsplit_once(":style(").is_none_or(|(_, css)| css.strip_suffix(')').is_some_and(harmless)) {
                self.site(sites, if not { SHOW } else { FIND }, &sel);
            }
            return true;
        }
        if let Some(s) = sel.strip_suffix(":remove()") {
            sel = s.into();
        } else if let Some((s, css)) = sel.strip_suffix(')').and_then(|s| s.split_once(":style(")) {
            if !harmless(css) || s.contains(['{', '}']) || not {
                return true;
            }
            (sel, kind) = (format!("{s}{{{css}}}"), CSS);
        }
        // What would begin a rule of another kind, as `@import`, and what `record` would cut off in the middle.
        if sel.starts_with('@') || sel.contains("<!--") || sel.contains("-->") || sel.len() > 65535 {
            return true;
        }
        // Selectors only other blockers understand.
        if kind != CSS && sel.contains(['{', '}']) || sel.contains("/*") || calls(&sel) || sel.contains("-abp-") {
            return true;
        }
        self.site(sites, kind, &sel);
        true
    }

    /// Files something under the sites it is for, or for all of them.
    fn site(&mut self, sites: &str, kind: u8, text: &str) {
        let (mut yes, mut no) = (vec![], vec![]);
        for d in sites.split(',').map(|d| d.trim().to_ascii_lowercase()).filter(|d| !d.is_empty() && d != "*" && !d.starts_with('/')) {
            match d.strip_prefix('~') {
                Some(d) => no.push(key(d.as_bytes())),
                None => yes.push(key(d.as_bytes())),
            }
        }
        let h = hash(text.as_bytes());
        if !yes.is_empty() {
            let at = self.record(kind, &no, text);
            self.sites.extend(yes.into_iter().map(|d| (d, at)));
        } else if sites.starts_with('/') {
        } else if kind == SHOW {
            self.never.insert(h);
        } else if kind == HIDE || kind == CSS {
            if !no.is_empty() {
                let at = self.record(SHOW, &[], text);
                self.sites.extend(no.into_iter().map(|d| (d, at)));
            }
            if !self.seen.insert(h) {
                return;
            }
            let name = text.strip_prefix(['.', '#']).filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
            if kind == HIDE && name.is_some() {
                self.names.push(h);
            } else if let Some(k) = needs(text).filter(|_| kind == HIDE) {
                let at = self.record(HIDE, &[], text);
                self.by_name.push((key(k.as_bytes()), at, h));
            } else {
                self.always.push((h, text.into()));
            }
        }
    }

    fn record(&mut self, kind: u8, no: &[u32], text: &str) -> u32 {
        let at = self.data.len() as u32;
        self.data.extend([kind, no.len().min(255) as u8]);
        no.iter().take(255).for_each(|h| self.data.extend(h.to_le_bytes()));
        self.data.extend((text.len().min(65535) as u16).to_le_bytes());
        self.data.extend(&text.as_bytes()[..text.len().min(65535)]);
        at
    }

    fn net(&mut self, line: &str) {
        let (body, allow) = line.strip_prefix("@@").map_or((line, false), |b| (b, true));
        let is_regex = |b: &str| b.len() > 2 && b.starts_with('/') && b.ends_with('/') && b.contains(['\\', '[', '(', '{', '+', '|', '$', '^']);
        // Options begin at the first `$` that is followed by the name of one.
        let named = |o: &str| {
            let n = o.split([',', '=']).next().unwrap_or("").trim_start_matches('~');
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) && (o.len() == n.len() || !n.starts_with(|c: char| c.is_ascii_digit()) || n.ends_with('p'))
        };
        let at = body.match_indices('$').map(|m| m.0).find(|i| named(&body[i + 1..]));
        let (body, opts) = at.map_or((body, ""), |i| (&body[..i], &body[i + 1..]));
        let Some(mut o) = options(opts) else { return };
        // Rules are the same if they mean the same: `$3p,xhr` and `$xmlhttprequest,third-party`.
        [&mut o.pages.0, &mut o.pages.1, &mut o.hosts.0, &mut o.hosts.1].into_iter().for_each(|l| l.sort_unstable());
        let gives: Vec<&str> = parts(opts).filter(|o| o.starts_with("re") || o.starts_with("urlskip")).collect();
        let same = if is_regex(body) || o.flags & CASE != 0 { body.to_string() } else { body.to_ascii_lowercase() };
        let id = hash(format!("{allow}{same}${gives:?}{} {} {} {:?}{:?}", o.types, o.party, o.flags, o.pages, o.hosts).as_bytes());
        if o.bad {
            self.bad.insert(id);
            return;
        }
        // What it is about is never requested.
        if !allow && o.types & !(1 << 15) == 0 {
            return;
        }
        // The name of the parameter, if it is one that can be looked up.
        let param = o.more.as_deref().and_then(|m| m.strip_prefix(PARAM)).map(|n| if !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')) { key(format!("?{n}").as_bytes()) } else { key(b"?") });
        let mut flags = o.flags | if allow { ALLOW } else { 0 };
        let mut b = body;
        let mut texts = vec![];
        if is_regex(b) {
            b = &b[1..b.len() - 1];
            flags |= REGEX;
            match Regex::new(b, flags & CASE == 0) {
                Some(r) => texts = r.literals(),
                None => return,
            }
        } else {
            if let Some(x) = b.strip_prefix("||") {
                (b, flags) = (x, flags | HOST);
            } else if let Some(x) = b.strip_prefix('|') {
                (b, flags) = (x, flags | START);
            }
            if let Some(x) = b.strip_suffix('|') {
                (b, flags) = (x, flags | END);
            }
            if flags & (HOST | START) == 0 {
                b = b.trim_start_matches('*');
            }
            if flags & END == 0 {
                b = b.trim_end_matches('*');
            }
            if b.is_empty() && o.pages.0.is_empty() && o.hosts.0.is_empty() && param.is_none() || b.len() > 2000 {
                return;
            }
        }
        let p = if flags & (CASE | REGEX) == 0 { b.to_ascii_lowercase() } else { b.to_string() };
        let end = p.find(['/', '^', '*', ':', '?']).unwrap_or(p.len());
        let plain = |s: &(Vec<u32>, Vec<u32>)| s.0.is_empty() && s.1.is_empty();
        // `||example.com^`, by far the most common kind.
        if flags == HOST && &p[end..] == "^" && p.contains('.') && o.types == SUBRESOURCES && o.party & !THIRD == 0 && o.stub == 0 && o.more.is_none() && plain(&o.pages) && plain(&o.hosts) {
            self.hosts.push((host_hash(&p[..end], o.party == THIRD), id));
            return;
        }
        let first = self.keys.len() as u32;
        self.keys.extend(param);
        if flags & REGEX == 0 {
            // `||example.com/…`, but not `||example.` or `||ads.*`.
            if flags & HOST != 0 && p[..end].contains('.') && !p[..end].ends_with('.') && !p[end..].starts_with('*') && end < p.len() {
                self.keys.push(host_key(&p[..end]));
            }
            let low = p.to_ascii_lowercase();
            self.keys.extend(words(&low, flags & (START | HOST) != 0, flags & END != 0).iter().map(|w| key(w.as_bytes())));
        }
        for t in texts {
            self.keys.extend(words(&t.to_ascii_lowercase(), false, false).iter().map(|w| key(w.as_bytes())));
        }
        let at = self.data.len() as u32;
        let d = &mut self.data;
        let (pages, hosts) = (!plain(&o.pages), !plain(&o.hosts));
        d.extend([flags, o.party | if pages { 8 } else { 0 } | if hosts { 16 } else { 0 } | if o.stub != 0 { GIVES } else { 0 } | if o.more.is_some() { MORE } else { 0 }]);
        d.extend(o.types.to_le_bytes());
        if o.stub != 0 {
            d.push(o.stub);
        }
        for (on, l) in [(pages, &o.pages), (hosts, &o.hosts)] {
            if on {
                put_list(d, l);
            }
        }
        d.extend((p.len() as u16).to_le_bytes());
        d.extend(p.as_bytes());
        if let Some(m) = &o.more {
            d.extend((m.len().min(65535) as u16).to_le_bytes());
            d.extend(&m.as_bytes()[..m.len().min(65535)]);
        }
        self.drafts.push(Draft { at, words: (first, self.keys.len() as u32), id, pages: o.pages.0 });
    }

    /// The finished block. `stamp` tells later whether it still belongs to the same lists.
    pub fn finish(mut self, stamp: u64) -> Vec<u8> {
        let mut hosts: Vec<u64> = self.hosts.iter().filter(|h| !self.bad.contains(&h.1)).map(|h| h.0).collect();
        hosts.sort_unstable();
        hosts.dedup();
        let mut count: HashMap<u32, u32> = HashMap::default();
        self.keys.iter().for_each(|k| *count.entry(*k).or_default() += 1);
        let mut index: Vec<(u32, u32)> = vec![];
        let (mut seen, mut rules) = (HashSet::default(), hosts.len());
        for d in &self.drafts {
            if self.bad.contains(&d.id) || !seen.insert(d.id) {
                continue;
            }
            rules += 1;
            // The word that the fewest others are filed under.
            match self.keys[d.words.0 as usize..d.words.1 as usize].iter().min_by_key(|k| count[k]) {
                Some(k) => index.push((*k, d.at)),
                None if !d.pages.is_empty() => index.extend(d.pages.iter().map(|p| (page_key(*p), d.at))),
                None => index.push((0, d.at)),
            }
        }
        index.sort_unstable();
        self.names.retain(|n| !self.never.contains(n));
        self.names.sort_unstable();
        self.by_name.retain(|n| !self.never.contains(&n.2));
        self.by_name.sort_unstable();
        self.sites.sort_unstable();
        self.sites.dedup();
        let always: String = self.always.iter().filter(|a| !self.never.contains(&a.0)).map(|a| a.1.clone() + "\n").collect();
        let wide = |v: &[u64]| v.iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<u8>>();
        let pairs = |v: &mut dyn Iterator<Item = (u32, u32)>| v.flat_map(|(a, b)| [a.to_le_bytes(), b.to_le_bytes()].concat()).collect::<Vec<u8>>();
        let parts: [Vec<u8>; SECTIONS] = [wide(&hosts), pairs(&mut index.into_iter()), self.data, wide(&self.names), pairs(&mut self.by_name.iter().map(|n| (n.0, n.1))), always.into_bytes(), pairs(&mut self.sites.into_iter())];
        let mut out = vec![];
        out.extend(MAGIC.to_le_bytes());
        out.extend(stamp.to_le_bytes());
        out.extend((rules as u64).to_le_bytes());
        let mut at = 24 + SECTIONS * 8;
        for p in &parts {
            out.extend((at as u32).to_le_bytes());
            out.extend((p.len() as u32).to_le_bytes());
            at += p.len();
        }
        parts.iter().for_each(|p| out.extend(p));
        out
    }
}

/// The call that does the same as a rule about the HTML before it is parsed: `script:has-text(…)` empties scripts.
fn emptied(rule: &str) -> Option<String> {
    if rule.starts_with("meta[http-equiv=\"refresh\"") || rule == "responseheader(refresh)" {
        return Some("refresh-defuser".into());
    }
    let mut l = rule.strip_prefix("script:has-text(")?.strip_suffix(')')?.split("):has-text(");
    let arg = |s: &str| if s.starts_with(['"', '\'', '`']) { s.to_string() } else { s.replace("\\,", ",").replace(',', "\\,") };
    let (a, b) = (l.next()?, l.next());
    if l.next().is_some() || a.contains(":not(") {
        return None;
    }
    Some(format!("rmnt, script, {}{}", arg(a), b.map_or(String::new(), |b| format!(", includes, {}", arg(b)))))
}
/// Declarations that end in their rule, and none that fetches: next to a selector for an attribute, an
/// address would tell its server what is on the page.
fn harmless(css: &str) -> bool {
    let low = css.to_ascii_lowercase();
    !css.contains(['{', '}', '\\', '@']) && closed(css) && !low.contains("url(") && !low.contains("image-set(")
}
/// Whether the strings and brackets that begin in `s` also end in it, so that it takes in nothing of what follows
/// it in a style sheet.
fn closed(s: &str) -> bool {
    let (mut open, mut quote) = (vec![], 0);
    for c in s.bytes() {
        match c {
            _ if quote != 0 => quote = if c == quote { 0 } else { quote },
            b'"' | b'\'' => quote = c,
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b')' | b']' => {
                if open.pop() != Some(c) {
                    return false;
                }
            }
            _ => {}
        }
    }
    open.is_empty() && quote == 0
}

/// A class or id that every element matching `s` has, so that the rule can wait until it turns up.
fn needs(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if s.contains([',', '\\']) {
        return None;
    }
    let mut i = b.iter().position(|c| matches!(c, b'.' | b'#' | b'[' | b'('))?;
    if matches!(b[i], b'[' | b'(') {
        // Not inside of brackets, but maybe after them: `div[style].ad`.
        i = b.iter().rposition(|c| matches!(c, b']' | b')'))? + 1;
        i += b[i..].iter().position(|c| matches!(c, b'.' | b'#'))?;
    }
    let n = b[i + 1..].iter().position(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))).unwrap_or(b.len() - i - 1);
    (n > 0).then(|| &s[i..i + 1 + n])
}
