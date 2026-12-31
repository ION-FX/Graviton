//! Asks for what a page will need while the page is still arriving, before the parser gets there.
//! This runs on threads of the network; the document picks up the answers when it wants them.
use super::compile::Loaded;
use super::doc::{font_request, style_request};
use super::frames::{may_show, Within};
use super::host::script_request;
use super::serve::Seat;
use super::Msg;
use crate::html::{lines, Scan, TWICE};
use crate::net::csp::{self, Csp, Dir, Guard, Trust};
use crate::net::pieces::{Piece, Pieces, Took, Utf8};
use crate::net::times::{Note, Tally};
use crate::net::url::Url;
use crate::net::{charset, decode_as, decode_text, net, old_charset, page_charset, unsaid, Kept, Kind, Request, Response};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// Address, kind and whether it is asked for across origins.
type Key = (String, Kind, bool, bool, String);
/// Makes the message once it is known who wants it.
type Make = Box<dyn FnOnce(u32, u32) -> Msg + Send>;

enum Slot {
    Coming,
    Here(Make),
    Wanted(Sender<Msg>, u32, u32),
}

/// A script, module or import map that the text of the page has.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// The address, whether it is a module, and why it may be trusted.
    Script(String, bool, Trust),
    /// A module that a link asks for in advance.
    Ahead(String, Trust),
    /// Its text, what addresses in it are relative to, and its nonce.
    Map(String, Url, String),
    /// A policy, and where `'self'` is.
    Rules(String, Url),
}

#[derive(Default)]
struct Text {
    /// The beginning, until it is known how it is written, or everything if it is not UTF-8.
    raw: Vec<u8>,
    old: bool,
    tail: Utf8,
    cr: bool,
    /// It does not say how it is written, and so far any encoding would do.
    guess: bool,
    /// It turned out to be in this one.
    legacy: Option<String>,
    /// The encoding, by the name for scripts.
    charset: Option<&'static str>,
    /// What the document has not taken yet.
    text: String,
    /// What has not been looked at, and where in the text of the page it starts.
    new: String,
    at: usize,
    ended: bool,
    begun: bool,
    /// The document knows that there is something for it.
    told: bool,
    head: Option<Response>,
    /// Gets the head as soon as there is something to show.
    begin: Option<Box<dyn FnOnce(Response) + Send>>,
    /// The document that wants to know about more.
    to: Option<(Sender<Msg>, u32)>,
    scan: Scan,
    base: Option<Url>,
    found: Vec<(usize, Found)>,
    /// There is a video.
    film: bool,
    ct: Option<String>,
}

impl Text {
    fn tell(&mut self) {
        if let Some((tx, gen)) = self.to.as_ref().filter(|_| !self.told) {
            self.told = tx.send(Msg::More { gen: *gen }).is_ok();
        }
    }
}

#[derive(Default)]
pub struct Early {
    slots: Mutex<HashMap<Key, (Slot, Arc<AtomicBool>)>>,
    text: Mutex<Text>,
    /// How many servers have been connected to in advance.
    warm: AtomicUsize,
    /// Who asks. Nothing is asked for without one.
    site: Mutex<Option<(Url, bool)>>,
    /// The policies of the page, as far as it has come. The document asks them again and tells the page.
    rules: Mutex<Csp>,
    /// Hears of what is asked for.
    tally: Arc<Tally>,
    /// The place of the page among those that can have a service worker.
    seat: Option<Arc<Seat>>,
}

impl Early {
    pub fn new(tally: Arc<Tally>) -> Early {
        let mut e = Early::default();
        e.tally = tally;
        e
    }
    /// Reads along while the answer to `r` arrives.
    /// `save` may take it for a file.
    pub fn follow(r: &mut Request, tally: Arc<Tally>, seat: Option<Arc<Seat>>, within: Option<Arc<Within>>, mut save: impl FnMut(&Response) -> Option<Took> + Send + 'static, begin: impl FnOnce(Response) + Send + 'static) -> Arc<Early> {
        let mut e = Early::new(tally);
        e.seat = seat;
        let e = Arc::new(e);
        e.text.lock().unwrap().begin = Some(Box::new(begin));
        let me = Arc::downgrade(&e);
        r.pieces = Some(Pieces::new(move |p| {
            let Some(e) = me.upgrade() else { return Took::Pieces };
            match p {
                Piece::Head(r) => save(&r).unwrap_or_else(|| e.head(&r, within.as_deref()).into()),
                Piece::Body(b) => {
                    e.body(b);
                    Took::Pieces
                }
            }
        }));
        e
    }

    fn head(self: &Arc<Self>, r: &Response, within: Option<&Within>) -> bool {
        // Text in an address is there at once, and has the policy of whoever has given it, which is not known here.
        if !matches!(r.mime().as_str(), "text/html" | "application/xhtml+xml") || r.attached() || r.url.scheme == "data" {
            return false;
        }
        let mut site = r.url.clone();
        let mut scripts = true;
        if let Some(w) = within {
            if !may_show(r, w) {
                return false;
            }
            w.around(&mut site);
            scripts = w.allow.is_none_or(|a| a.scripts);
        }
        let mut t = self.text.lock().unwrap();
        (t.ct, t.base, t.head) = (r.header("content-type").map(str::to_string), Some(site.clone()), Some(r.clone()));
        drop(t);
        *self.site.lock().unwrap() = Some((site, scripts));
        let rules = Csp::of(r);
        *self.rules.lock().unwrap() = match within {
            Some(w) => rules.within(&w.csp.get()),
            None => rules,
        };
        for (_, v) in r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("link")) {
            for (href, attrs) in links(v) {
                let a = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
                self.link(&href, a, &r.url);
            }
        }
        true
    }

    fn body(self: &Arc<Self>, b: Vec<u8>) {
        let mut t = self.text.lock().unwrap();
        if t.begun {
            return self.add(&mut t, b);
        }
        t.raw.extend(b);
        // The page itself may say in its first part how it is written.
        if !t.old && t.raw.len() >= 1024 {
            t.old = old_charset(&t.raw, t.ct.as_deref());
            if !t.old {
                let b = std::mem::take(&mut t.raw);
                t.charset = Some(page_charset(&b, t.ct.as_deref()));
                t.guess = !b.starts_with(&[0xef, 0xbb, 0xbf]) && charset(&b, t.ct.as_deref()).is_none();
                let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).map(<[u8]>::to_vec).unwrap_or(b);
                self.add(&mut t, b);
            }
        }
    }
    fn add(self: &Arc<Self>, t: &mut Text, b: Vec<u8>) {
        let b = if t.raw.is_empty() { b } else { [std::mem::take(&mut t.raw), b].concat() };
        if t.guess {
            match unsaid(&b) {
                // It ends within the first letter that is not ASCII.
                None if !b.is_ascii() => return t.raw = b,
                None => {}
                old => {
                    t.guess = false;
                    t.charset = Some(page_charset(&b, None));
                    t.legacy = old.filter(|o| *o).map(|_| charset(&b, None).unwrap_or_else(|| "windows-1252".into()));
                }
            }
        }
        let s = match t.legacy.as_ref().and_then(|l| decode_as(&b, l)) {
            Some(s) => s,
            None => t.tail.add(b),
        };
        let s = lines(s, &mut t.cr);
        t.text.push_str(&s);
        t.new.push_str(&s);
        self.look(t);
        if !std::mem::replace(&mut t.begun, true) {
            if let (Some(f), Some(r)) = (t.begin.take(), t.head.take()) {
                f(r);
            }
        }
        t.tell();
    }

    /// Goes through what has been added to the text.
    fn look(self: &Arc<Self>, t: &mut Text) {
        let Text { new, at: start, scan, base, found, film, .. } = t;
        let Some(base) = base else { return };
        scan.run(new, |at, name, attrs, inside| {
            let at = *start + at;
            let a = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
            match name {
                "meta" => {
                    if a("http-equiv").is_some_and(|k| k.trim().eq_ignore_ascii_case("content-security-policy")) {
                        let text = a("content").unwrap_or("");
                        self.rules.lock().unwrap().meta(text, base);
                        found.push((at, Found::Rules(text.into(), base.clone())));
                    }
                }
                "base" => {
                    let may = |u: &Url| { let c = self.rules.lock().unwrap(); !c.stops(&c.request(Dir::Base, u, false, &Trust::default())) };
                    if let Some(u) = a("href").and_then(|h| base.join(h)).filter(may) {
                        *base = Url { around: base.around.clone(), ..u };
                    }
                }
                "link" => {
                    if let Some(f) = self.link(a("href").unwrap_or(""), a, base) {
                        found.push((at, f));
                    }
                }
                "video" => *film |= a("preload") != Some("none"),
                _ if a("nomodule").is_some() => {}
                _ => {
                    let ty = a("type").unwrap_or("").trim().to_ascii_lowercase();
                    let trust = || {
                        let t = trust(a);
                        if csp::torn(attrs.iter().map(|a| (a.0.as_str(), a.1.as_str()))) { Trust { nonce: String::new(), ..t } } else { t }
                    };
                    match (a("src").filter(|s| !s.trim().is_empty()), ty.as_str()) {
                        (_, "importmap") if a("src").is_none() => found.push((at, Found::Map(inside.into(), base.clone(), trust().nonce))),
                        (Some(s), "" | "module" | "text/javascript" | "application/javascript") => {
                            if let Some(u) = base.join(s.trim()) {
                                let t = trust();
                                found.push((at, Found::Script(u.to_string(), ty == "module", t.clone())));
                                self.script(u, ty == "module", a("async").or(a("defer")).is_some(), t, "script");
                            }
                        }
                        _ => {}
                    }
                }
            }
        });
        let n = scan.cut();
        new.drain(..n);
        *start += n;
    }

    fn link<'a>(self: &Arc<Self>, href: &str, a: impl Fn(&str) -> Option<&'a str>, base: &Url) -> Option<Found> {
        let rel = a("rel")?.to_ascii_lowercase();
        let has = |k: &str| rel.split_ascii_whitespace().any(|t| t == k);
        let u = base.join(href.trim()).filter(|_| !href.trim().is_empty())?;
        if has("modulepreload") {
            let t = trust(a);
            self.script(u.clone(), true, true, t.clone(), "other");
            return Some(Found::Ahead(u.to_string(), t));
        }
        if has("preconnect") {
            if let Some((site, _)) = self.site.lock().unwrap().as_ref().filter(|_| self.warm.fetch_add(1, Ordering::Relaxed) < 8) {
                net().warm(u, site);
            }
        } else if has("stylesheet") && !has("alternate") && a("disabled").is_none() {
            let late = a("media").is_some_and(|m| m.trim().eq_ignore_ascii_case("print"));
            self.style(u, a("crossorigin"), late, !late, trust(a));
        } else if has("preload") && a("media").is_none_or(|m| matches!(m.trim(), "" | "all" | "screen")) {
            match a("as").unwrap_or("").to_ascii_lowercase().as_str() {
                "script" => self.script(u, false, false, trust(a), "link"),
                "style" => self.style(u, a("crossorigin"), false, false, trust(a)),
                "font" if a("type").is_none_or(|t| t.is_empty() || t.contains("woff") || t.contains("ttf") || t.contains("otf")) => self.file(false, false, Trust::default(), |site| font_request(u, site)),
                _ => {}
            }
        }
        None
    }

    fn script(self: &Arc<Self>, u: Url, module: bool, late: bool, t: Trust, by: &'static str) {
        let Some((site, true)) = self.site.lock().unwrap().clone() else { return };
        let (name, from, how, sums) = (u.to_string(), site.origin(), t.cross, t.sums.clone());
        let r = Request { sums: t.sums.clone(), ..script_request(u, module, how, &site) };
        let note = self.note(by, by == "script" && !module && !late);
        self.ask(Request { late: late || r.late, note, ..r }, t, move |res| {
            let res = Loaded::new(res, &name, module, how, &sums, &from).map(Box::new);
            Box::new(move |gen, id| Msg::Script { gen, id, res })
        });
    }
    fn style(self: &Arc<Self>, u: Url, how: Option<&str>, late: bool, held: bool, t: Trust) {
        let sums = t.sums.clone();
        self.file(late, held, t, |site| Request { sums, ..style_request(u, how, site) });
    }
    fn note(&self, by: &'static str, held: bool) -> Option<Note> {
        Some(Note { to: self.tally.clone(), by, held })
    }
    /// `held`: the page is not painted without it.
    fn file(self: &Arc<Self>, late: bool, held: bool, t: Trust, make: impl FnOnce(Url) -> Request) {
        let Some((site, _)) = self.site.lock().unwrap().clone() else { return };
        self.ask(Request { late, note: self.note("link", held), ..make(site) }, t, |res| Box::new(move |gen, id| Msg::Net { gen, id, res }));
    }
    fn ask(self: &Arc<Self>, mut req: Request, t: Trust, make: impl FnOnce(Result<Response, String>) -> Make + Send + 'static) {
        // What a secure page runs or is styled by is not asked for over an open line, as in `Doc::request_as`.
        let (page, kind) = (req.initiator.clone(), req.kind);
        let rules = self.rules.lock().unwrap().clone();
        let upgrade = rules.upgrades();
        if upgrade {
            req.url = csp::safer(&req.url);
        }
        // What the policy of the page does not allow is not asked for either: whoever has slipped it into the page
        // may only want to hear that. And what is trusted for what is in it is looked at by the document.
        let dir = super::doc::dir_of(kind);
        if rules.stops(&rules.request(dir, &req.url, false, &t)) || rules.by_sum(dir, &req.url, &t) {
            return;
        }
        if upgrade || !rules.is_empty() {
            req.guard = Some(Arc::new(Guard { rules, dir, trust: t, upgrade, also: None }));
        }
        if !req.url.is_http() || page.as_ref().is_some_and(|p| super::fetch::mixed_load(p, &req.url, kind)) {
            return;
        }
        let k = key(&req);
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut l = self.slots.lock().unwrap();
            if l.contains_key(&k) || l.len() >= 300 {
                return;
            }
            l.insert(k.clone(), (Slot::Coming, stop.clone()));
        }
        req.cancel = Some(stop.clone());
        req.by = self.seat.as_ref().and_then(|s| s.by(&req));
        let me = Arc::downgrade(self);
        net().fetch(req, move |res| {
            // Whoever wants it has the document, which has this.
            let Some(e) = me.upgrade().filter(|_| !stop.load(Ordering::Relaxed)) else { return };
            let m = make(match &page {
                Some(p) => super::fetch::unmixed(res, p, kind),
                None => res,
            });
            let mut l = e.slots.lock().unwrap();
            match l.remove(&k) {
                Some((Slot::Wanted(tx, gen, id), _)) => drop(tx.send(m(gen, id))),
                Some((_, stop)) => drop(l.insert(k, (Slot::Here(m), stop))),
                None => {}
            }
        });
    }

    /// Has the answer to a request sent to `tx` if it has been asked for already. Returns what stops it.
    pub fn claim(&self, req: &Request, tx: &Sender<Msg>, gen: u32, id: u32) -> Option<Arc<AtomicBool>> {
        if !req.url.is_http() || req.method != "GET" || req.kept != Kept::Fresh || !req.headers.is_empty() {
            return None;
        }
        let k = key(req);
        let mut l = self.slots.lock().unwrap();
        match l.remove(&k)? {
            (Slot::Here(m), stop) => {
                let _ = tx.send(m(gen, id));
                Some(stop)
            }
            (Slot::Coming, stop) => {
                l.insert(k, (Slot::Wanted(tx.clone(), gen, id), stop.clone()));
                Some(stop)
            }
            // It is wanted for the second time.
            was => {
                l.insert(k, was);
                None
            }
        }
    }

    /// The answer is complete, or there will not be more of it. Returns false if the document has
    /// not been begun because it cannot be read in parts; it may still be able to take the whole.
    pub fn finish(self: &Arc<Self>) -> bool {
        let mut t = self.text.lock().unwrap();
        t.ended = true;
        if t.begun {
            let end = t.tail.end() + &decode_as(&std::mem::take(&mut t.raw), "windows-1252").unwrap_or_default();
            t.text.push_str(&end);
            t.new.push_str(&end);
            t.tell();
        } else if t.ct.is_some() {
            t.charset = Some(page_charset(&t.raw, t.ct.as_deref()));
            t.text = lines(decode_text(&std::mem::take(&mut t.raw), t.ct.as_deref()), &mut false);
            t.new = t.text.clone();
        }
        self.look(&mut t);
        t.begun
    }
    /// Goes through an answer that has come as a whole after all.
    pub fn whole(self: &Arc<Self>, r: &Response, within: Option<&Within>) {
        if r.status == 200 && !self.knows() && self.head(r, within) {
            let mut t = self.text.lock().unwrap();
            t.charset = Some(page_charset(&r.body, t.ct.as_deref()));
            t.text = lines(r.text(), &mut false);
            t.new = t.text.clone();
            t.ended = true;
            self.look(&mut t);
        }
    }
    /// What has arrived since the last time, and whether that is the end.
    pub fn take(&self) -> (String, bool) {
        let mut t = self.text.lock().unwrap();
        t.told = false;
        (std::mem::take(&mut t.text), t.ended)
    }
    /// The encoding that the page is in, as far as that is known.
    pub fn charset(&self) -> Option<&'static str> {
        self.text.lock().unwrap().charset
    }
    /// Whether there has been a video since the last time.
    pub fn film(&self) -> bool {
        std::mem::take(&mut self.text.lock().unwrap().film)
    }
    /// Has `Msg::More` sent when there is more to take.
    pub fn listen(&self, tx: &Sender<Msg>, gen: u32) {
        let mut t = self.text.lock().unwrap();
        t.to = Some((tx.clone(), gen));
        if t.ended || !t.text.is_empty() {
            t.tell();
        }
    }
    /// Whether the text of the page has gone through here.
    pub fn knows(&self) -> bool {
        self.text.lock().unwrap().ct.is_some()
    }
    /// Whether no text has come so far.
    pub fn empty(&self) -> bool {
        self.text.lock().unwrap().text.is_empty()
    }
    /// Only looks at a text that is there as a whole; the answers are left to the document.
    pub fn read(self: &Arc<Self>, text: &str, base: &Url) {
        let mut t = self.text.lock().unwrap();
        (t.new, t.base) = (text.into(), Some(base.clone()));
        self.look(&mut t);
        t.new = String::new();
    }
    /// The scripts from there on.
    pub fn scripts(&self, from: usize) -> Vec<Found> {
        std::mem::take(&mut self.text.lock().unwrap().found).into_iter().filter(|f| f.0 >= from).map(|f| f.1).collect()
    }

    /// Whatever nobody has wanted is not going to be.
    pub fn end(&self) {
        let l = &mut *self.slots.lock().unwrap();
        l.retain(|_, (s, stop)| {
            let wanted = matches!(s, Slot::Wanted(..));
            if !wanted {
                stop.store(true, Ordering::Relaxed);
            }
            wanted
        });
    }
}
impl Drop for Early {
    fn drop(&mut self) {
        self.end();
    }
}

/// Why an element may be trusted that has these attributes, see `Doc::trust`.
pub fn trust<'a>(a: impl Fn(&str) -> Option<&'a str>) -> Trust {
    let nonce = if a(TWICE).is_some() { "" } else { a("nonce").unwrap_or("") };
    Trust { nonce: nonce.into(), parsed: true, sums: a("integrity").unwrap_or("").into(), free: false, cross: a("crossorigin").map(csp::cookies) }
}
fn key(r: &Request) -> Key {
    // What was asked for with cookies is not for a script that says it wants none.
    (Url { fragment: None, ..r.url.clone() }.to_string(), r.kind, r.cors, matches!(r.kind, Kind::Style | Kind::Script) && r.credentials, r.sums.clone())
}

/// Addresses and attributes in a `Link:` header.
pub fn links(v: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut l = vec![];
    let mut rest = v;
    while let Some((_, r)) = rest.split_once('<') {
        let Some((href, r)) = r.split_once('>') else { break };
        // Up to the next comma that is not within quotes.
        let mut quoted = false;
        let end = r.find(|c| {
            quoted ^= c == '"';
            c == ',' && !quoted
        });
        let (mine, next) = r.split_at(end.unwrap_or(r.len()));
        let attrs = mine.split(';').filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').to_string())).filter(|a| !a.0.is_empty())
        });
        l.push((href.to_string(), attrs.collect()));
        rest = next;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        let html = "text/html";
        for (b, ct, want) in [
            (&b"\xef\xf0\xe8\xe2\xe5\xf2"[..], "text/html; charset=windows-1251", "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}"),
            (&b"<meta charset='KOI8-R'>\xf0"[..], html, "<meta charset='KOI8-R'>\u{41f}"),
            (&b"<!-- <meta charset=x> --><meta http-equiv=Content-Type content=\"text/html; charset=Shift_JIS\">\x82\xa0\x82"[..], html, "<!-- <meta charset=x> --><meta http-equiv=Content-Type content=\"text/html; charset=Shift_JIS\">\u{3042}\u{fffd}"),
            (&b"<script charset=big5></script>\xe9"[..], html, "<script charset=big5></script>\u{e9}"),
            (&b"<meta charset=windows-1251>\xef"[..], "text/html; charset=none", "<meta charset=windows-1251>\u{43f}"),
            (&b"\xe9"[..], "text/css", "\u{fffd}"),
            (&b"\xc3\xa9\xe9"[..], html, "\u{e9}\u{fffd}"),
            (&b"\xc4\xe3\xba\xc3"[..], "text/plain;charset=\"GB2312\"", "\u{4f60}\u{597d}"),
            (&b"a\0b\0"[..], "text/html; charset=utf-16le", "ab"),
        ] {
            assert_eq!(decode_text(b, Some(ct)), want);
        }
        assert_eq!(decode_as(b"\xc3\xa9", "latin1").unwrap(), "\u{c3}\u{a9}");
        assert_eq!(decode_as(b"", "nope"), None);
    }
    #[test]
    fn link_headers() {
        let l = links("<https://a.org/x,y.js>; rel=\"preload\"; as=\"script\"; crossorigin, </b.css>;rel=preload;as=style;title=\"a, b\",<c>");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].0, "https://a.org/x,y.js");
        assert_eq!(l[0].1, [("rel", "preload"), ("as", "script"), ("crossorigin", "")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!((l[1].0.as_str(), l[1].1[2].1.as_str(), l[2].0.as_str()), ("/b.css", "a, b", "c"));
    }

    #[test]
    fn scripts_of_a_page() {
        let e: Arc<Early> = Arc::default();
        let html = "<script src=a.js></script><base href=/d/><script type=module src=b.js></script><script nomodule src=c.js></script><script type=importmap>{}</script><link rel=modulepreload href=e.js><script>inline</script><script type=text/plain src=f></script>";
        e.read(html, &Url::parse("https://x.org/p/q").unwrap());
        let l = e.scripts(html.find("<base").unwrap());
        let d = |f: &str| format!("https://x.org/d/{f}");
        let parsed = Trust { parsed: true, ..Default::default() };
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l[0], Found::Script(d("b.js"), true, parsed.clone()));
        assert!(matches!(&l[1], Found::Map(t, u, _) if t == "{}" && u.to_string() == d("")));
        assert_eq!(l[2], Found::Ahead(d("e.js"), parsed));
        assert!(e.scripts(0).is_empty());
    }

    #[test]
    fn text_in_parts() {
        for (raw, ct) in [("<p>\u{e9}\u{20ac}</p>".repeat(300).into_bytes(), "text/html"), (b"\xef\xbb\xbfab".repeat(1).to_vec(), "text/html; charset=utf-8"), (b"caf\xe9 ".repeat(400), "text/html; charset=iso-8859-1"), (b"caf\xe9 ".repeat(400), "text/html"), ([&b"<p>".repeat(500)[..], b"\xe9"].concat(), "text/html"), (b"\xef\xf0\xe8 <p>".repeat(400), "text/html; charset=windows-1251"), (vec![], "text/html"), ("<meta charset=latin1>caf\u{e9}".into(), "text/html")] {
            for step in [1, 500, 1 << 20] {
                let e: Arc<Early> = Arc::default();
                let r = Response { url: Url::parse("https://x.org/").unwrap(), status: 200, status_text: String::new(), headers: vec![("content-type".into(), ct.into())], body: Default::default(), redirected: false, times: Default::default() };
                assert!(e.head(&r, None));
                raw.chunks(step).for_each(|c| e.body(c.to_vec()));
                let begun = e.text.lock().unwrap().begun;
                assert!(e.finish() == begun && (!begun || raw.len() >= 1024));
                assert_eq!(e.take(), (decode_text(&raw, Some(ct)), true));
            }
        }
    }

    #[test]
    fn claiming() {
        let e: Arc<Early> = Arc::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let u = |s: &str| Request::get(Url::parse(s).unwrap(), Kind::Style, None);
        let put = |s: &str, slot| drop(e.slots.lock().unwrap().insert(key(&u(s)), (slot, Arc::default())));
        put("https://x.org/a", Slot::Here(Box::new(|gen, id| Msg::Net { gen, id, res: Err("x".into()) })));
        put("https://x.org/b", Slot::Coming);
        put("https://x.org/c", Slot::Coming);
        assert!(e.claim(&u("https://x.org/z"), &tx, 1, 2).is_none() && rx.try_recv().is_err());
        assert!(e.claim(&u("https://x.org/a#f"), &tx, 1, 3).is_some());
        assert!(matches!(rx.try_recv(), Ok(Msg::Net { gen: 1, id: 3, .. })));
        assert!(e.claim(&u("https://x.org/a"), &tx, 1, 4).is_none());
        let stop = e.claim(&u("https://x.org/b"), &tx, 1, 5).unwrap();
        assert!(e.claim(&u("https://x.org/b"), &tx, 1, 6).is_none());
        let c = e.slots.lock().unwrap()[&key(&u("https://x.org/c"))].1.clone();
        e.end();
        assert!(c.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed));
    }
}
