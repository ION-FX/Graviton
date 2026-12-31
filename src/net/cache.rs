//! Responses that may be used again: on disk if the browser has a profile, in memory otherwise.
//!
//! Each site has a cache of its own. Otherwise one could find out what others have loaded, or
//! recognise somebody by what is cached.
//!
//! Files are written when nothing new has come for a moment, by a thread that steps back for others.
//! Until then an entry is in memory.
use super::{cookies, unpack, Kept, Kind, Packed, Request, Response};
use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MEMORY: u64 = 12 << 20;
const DISK: u64 = 250 << 20;
/// Larger responses are not kept, and neither is larger bytecode.
const LARGEST: usize = 8 << 20;
const LARGEST_CODE: usize = 48 << 20;
/// Counts up when what was kept before must not be used any more. 3: until then, answers of servers whose
/// certificate the user had let through were kept as well, with nothing to tell them by.
const MAGIC: &str = "graviton cache 3";
/// Compiled scripts can be used for as long as they are there.
const ALWAYS: u64 = u64::MAX >> 1;
/// How long it has to be quiet before files are written, and how much may wait for that.
const QUIET: Duration = Duration::from_millis(500);
const WAITING: u64 = 6 << 20;
const TAG: usize = 32;
/// How many seconds after it was loaded one can go back to a page without asking the server.
const RECENT: u64 = 1800;

#[derive(Clone)]
pub struct Entry {
    /// Without its body if there is a compressed one.
    resp: Response,
    packed: Option<Packed>,
    /// In seconds since 1970.
    expires: u64,
}
impl Entry {
    pub fn is_fresh(&self) -> bool {
        self.expires > now()
    }
    /// Whether it will do without asking the server.
    pub fn good(&self, kept: Kept) -> bool {
        match kept {
            Kept::Fresh => self.is_fresh(),
            // Somebody else may have logged in, or nobody be any more.
            Kept::Recent if self.resp.header("vary").is_some_and(|v| v.to_ascii_lowercase().contains("cookie")) => self.is_fresh(),
            Kept::Recent => self.is_fresh() || self.resp.header("date").and_then(cookies::parse_date).is_some_and(|t| now().abs_diff(t.max(0) as u64) < RECENT),
            Kept::Checked | Kept::Never => false,
        }
    }
    fn body(&self) -> &[u8] {
        self.packed.as_ref().map_or(&self.resp.body, |p| &p.0)
    }
    pub fn open(self) -> Result<Response, String> {
        let mut r = self.resp;
        r.times.packed = self.packed.as_ref().map_or(r.body.len(), |p| p.0.len()) as u64;
        if let Some((b, enc)) = self.packed {
            r.times.code = super::times::code(&enc);
            r.body = Arc::new(unpack(&enc, &b)?);
        }
        Ok(r)
    }
    /// Headers with which the server can say that nothing has changed.
    pub fn conditions(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [("If-None-Match", "etag"), ("If-Modified-Since", "last-modified")].into_iter().filter_map(|(k, h)| Some((k, self.resp.header(h)?)))
    }
    /// What comes before the body in a file.
    fn head(&self, key: &str) -> String {
        let r = &self.resp;
        let mut h = format!("{MAGIC}\n{key}\n{}\n{} {}\n{}\n{}\n", r.url.to_string(), r.status, r.status_text, self.body().len(), self.packed.as_ref().map_or("-", |p| &p.1));
        r.headers.iter().for_each(|(k, v)| h += &format!("{k}: {v}\n"));
        h + "\n"
    }
    fn read(key: &str, expires: u64, mut b: Vec<u8>) -> Option<Entry> {
        let end = b.windows(2).position(|w| w == b"\n\n")?;
        let head = std::str::from_utf8(&b[..end]).ok()?.to_string();
        let mut l = head.split('\n');
        if l.next()? != MAGIC || l.next()? != key {
            return None;
        }
        b.drain(..end + 2);
        let body = Arc::new(b);
        let url = super::Url::parse(l.next()?)?;
        let (status, text) = l.next()?.split_once(' ')?;
        // The end may be missing if the computer went down while it was written.
        l.next()?.parse().ok().filter(|n: &usize| *n == body.len())?;
        let enc = l.next()?.to_string();
        let headers = l.map(|l| l.split_once(": ").map(|(k, v)| (k.to_string(), v.to_string()))).collect::<Option<_>>()?;
        let mut resp = Response { url, status: status.parse().ok()?, status_text: text.into(), headers, body: Default::default(), redirected: false, times: Default::default() };
        let packed = if enc == "-" {
            resp.body = body;
            None
        } else {
            Some((body, enc))
        };
        Some(Entry { resp, packed, expires })
    }
}

/// The bytecode of a script: just made, or a file.
pub enum Code {
    New(Vec<u8>),
    Kept(Vec<u8>),
    /// In the process of a tab: the browser has made it for all of them.
    #[cfg(windows)]
    Shared(&'static [u8]),
}
impl Deref for Code {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Code::New(b) => b,
            Code::Kept(b) => &b[..b.len() - TAG],
            #[cfg(windows)]
            Code::Shared(b) => b,
        }
    }
}

impl Code {
    /// What was kept in a file. It is only used exactly as it was written, since the script engine
    /// trusts it.
    fn read(file: &Path, key: &str) -> Option<Code> {
        // Not mapped: what is run has to be what has been checked, whatever happens to the file.
        std::fs::read(file).ok().filter(|b| b.len() > TAG && b[b.len() - TAG..] == tag(key, &b[..b.len() - TAG])).map(Code::Kept)
    }
    /// The bytecode of a script of the browser itself, from `dir` if it is there already.
    pub fn own(dir: &Path, name: &str, make: impl FnOnce() -> Option<Vec<u8>>) -> Option<Code> {
        // The name of the build stands for the text.
        let key = format!("code {} {name}", build());
        let file = dir.join(name.replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
        if let Some(c) = Code::read(&file, &key) {
            return Some(c);
        }
        let c = make()?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&tmp, [&c[..], &tag(&key, &c)].concat()).and_then(|_| std::fs::rename(&tmp, &file));
        Some(Code::New(c))
    }
}

/// What is in memory: everything if there is no directory, otherwise what still has to be written.
#[derive(Clone)]
enum Held {
    Entry(Arc<Entry>),
    Code(Arc<Code>),
}
impl Held {
    fn size(&self) -> u64 {
        match self {
            Held::Entry(e) => e.body().len() as u64,
            Held::Code(c) => c.len() as u64,
        }
    }
}

/// The first half of the digest of a key.
type Name = [u8; 16];

struct Slot {
    expires: u64,
    /// In milliseconds since 1970.
    used: u64,
    size: u32,
    held: Option<Held>,
}

#[derive(Default)]
struct State {
    dir: Option<PathBuf>,
    slots: HashMap<Name, Slot>,
    size: u64,
    /// What has to be written, with its key, how much that is, and when the first and last came.
    todo: Vec<(Name, String)>,
    waiting: u64,
    since: Option<(Instant, Instant)>,
    writing: bool,
}

#[derive(Default)]
pub struct Cache(Mutex<State>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn key(req: &Request) -> String {
    // A page belongs to its own site, whoever has linked to it.
    // An origin that is not the address's own, a locked-away one or whatever a process says it is, is no
    // key to what the real one has kept, nor to that of another address.
    let whose = |u: &super::Url| match &u.around.origin {
        Some(o) => format!("{o}@{}", u.server()),
        None => u.origin(),
    };
    let from = if req.kind == Kind::Document { "page ".into() } else { req.initiator.as_ref().map_or(String::new(), whose) };
    // What a process asks for in the name of others is kept for its site only.
    let from = match &req.bound {
        Some(b) if req.kind != Kind::Document && req.initiator.as_ref().is_none_or(|u| u.site() != **b) => format!("{b}^{from}"),
        _ => from,
    };
    // What a server says to who comes with cookies is not for who asks without: that one is let read more.
    let mut key = format!("{from}{}{}{}", if req.cors { "+" } else { " " }, if req.credentials { "" } else { "-" }, req.url.without_fragment().to_string());
    // Servers may answer the same address with a page, a part of it or its data, depending on
    // what a script says about itself (`Vary`).
    // What is asked for in advance is the same as what is asked for then.
    let mut own: Vec<String> = req.headers.iter().filter(|h| h.0 != "Sec-Purpose").map(|(k, v)| format!(" {}:{}", k.to_ascii_lowercase(), v.replace(['\r', '\n'], " "))).collect();
    own.sort();
    own.iter().for_each(|h| key += h);
    key
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut c = ring::digest::Context::new(&ring::digest::SHA256);
    parts.iter().for_each(|p| c.update(p));
    c.finish().as_ref().try_into().unwrap()
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> Option<Name> {
    let mut n = Name::default();
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    for (i, b) in n.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(n)
}

/// Entries are named after a digest of their key.
fn name(key: &str) -> Name {
    digest(&[key.as_bytes()])[..16].try_into().unwrap()
}

/// What bytecode has to match to be used.
fn tag(key: &str, code: &[u8]) -> [u8; TAG] {
    digest(&[key.as_bytes(), code])
}

/// Tells builds of the browser apart: bytecode is only good for the engine that made it.
pub fn build() -> &'static str {
    BUILD.get_or_init(|| {
        let m = std::env::current_exe().and_then(|p| p.metadata());
        m.map_or(String::new(), |m| format!("{}.{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())))
    })
}

static BUILD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// The process of a tab cannot look at the program, but is told.
#[cfg(windows)]
pub fn built(b: String) {
    let _ = BUILD.set(b);
}

/// Whether the cache may answer a request at all.
fn eligible(req: &Request) -> bool {
    let special = |k: &str| ["if-", "range", "authorization"].iter().any(|p| k.get(..p.len()).is_some_and(|k| k.eq_ignore_ascii_case(p)));
    req.method == "GET" && req.kind != Kind::Media && !req.headers.iter().any(|(k, _)| special(k))
}

/// Until when a response can be used without asking, or `None` if it must not be kept.
fn lifetime(req: &Request, r: &Response) -> Option<u64> {
    // Several of the same count together.
    let all = |n: &str| r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.to_ascii_lowercase()).collect::<Vec<_>>().join(",");
    let (cc, vary) = (all("cache-control"), all("vary"));
    let page = req.kind == Kind::Document;
    if cc.contains("no-store") || vary.contains('*') || vary.contains("cookie") && !page {
        return None;
    }
    let date = |h| r.header(h).and_then(cookies::parse_date).map(|t| t.max(0) as u64);
    let number = |s: &str| s.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u64>().ok();
    let age = if cc.contains("no-cache") || all("pragma").contains("no-cache") || page && vary.contains("cookie") {
        0
    } else if let Some(n) = cc.split("max-age=").nth(1).and_then(number) {
        n.saturating_sub(r.header("age").and_then(number).unwrap_or(0))
    } else if r.header("expires").is_some() {
        // Something like "0" is long ago.
        date("expires").map_or(0, |e| e.saturating_sub(date("date").unwrap_or_else(now)))
    } else if page {
        0
    } else {
        // What has not changed for long is not likely to change right now.
        date("last-modified").map_or(0, |t| now().saturating_sub(t) / 10).min(86400)
    };
    let known = r.header("etag").is_some() || r.header("last-modified").is_some();
    (age > 0 || page || known && req.kind != Kind::Fetch).then(|| now() + age.min(365 * 86400))
}

impl Cache {
    /// Keeps everything in a directory from now on.
    pub fn open(&'static self, dir: PathBuf) {
        // What somebody reads is nobody else's business.
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        let _ = b.create(&dir);
        self.0.lock().unwrap().dir = Some(dir.clone());
        // There may be thousands of files; nothing has to wait for them.
        let _ = std::thread::Builder::new().name("cache".into()).stack_size(256 << 10).spawn(move || {
            let mut found = vec![];
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                match (n.split_once('-').and_then(|(n, e)| Some((unhex(n)?, u64::from_str_radix(e, 16).ok()?))), f.metadata()) {
                    (Some((n, expires)), Ok(m)) => found.push((n, Slot { expires, size: m.len().min(u32::MAX as u64) as u32, used: m.modified().map_or(0, millis), held: None })),
                    // Left behind when the browser was killed.
                    _ => drop(std::fs::remove_file(f.path())),
                }
            }
            let mut st = self.0.lock().unwrap();
            st.slots.reserve(found.len());
            for (n, s) in found {
                if !st.slots.contains_key(&n) {
                    st.size += s.size as u64;
                    st.slots.insert(n, s);
                }
            }
            st.trim();
        });
    }

    /// Name for the bytecode of a script that a page of the site `from` uses.
    pub fn code_key(&self, from: &str, url: &str, module: bool, text: &str) -> String {
        format!("code {} {from} {module} {} {url}", build(), hex(&digest(&[text.as_bytes()])))
    }

    /// Bytecode that was kept earlier.
    pub fn code(&self, key: &str) -> Option<Arc<Code>> {
        if let Some(t) = crate::apart::inside::me() {
            return t.code(key);
        }
        let n = name(key);
        let file = {
            let mut st = self.0.lock().unwrap();
            let dir = st.dir.clone()?;
            let s = st.slots.get_mut(&n)?;
            s.used = millis(SystemTime::now());
            match &s.held {
                Some(Held::Code(c)) => return Some(c.clone()),
                Some(_) => return None,
                None => path(&dir, &n, s.expires),
            }
        };
        match Code::read(&file, key) {
            Some(c) => {
                touch(&file);
                Some(Arc::new(c))
            }
            None => {
                self.0.lock().unwrap().remove(&n);
                None
            }
        }
    }

    /// Only for a cache on disk: in memory it would cost more than it is worth.
    pub fn keep_code(&'static self, key: &str, code: &Arc<Code>) {
        if let Some(t) = crate::apart::inside::me() {
            return if code.len() <= LARGEST_CODE { t.keep_code(key, code) };
        }
        if code.len() <= LARGEST_CODE && self.0.lock().unwrap().dir.is_some() {
            self.keep(key, ALWAYS, Held::Code(code.clone()));
        }
    }

    pub fn has_fresh(&self, req: &Request) -> bool {
        eligible(req) && req.kept == Kept::Fresh && self.0.lock().unwrap().slots.get(&name(&key(req))).is_some_and(|s| s.expires > now())
    }

    /// What is known about a request, fresh or not.
    pub fn get(&self, req: &Request) -> Option<Entry> {
        if !eligible(req) || req.kept == Kept::Never {
            return None;
        }
        let key = key(req);
        let n = name(&key);
        let (file, expires) = {
            let mut st = self.0.lock().unwrap();
            let dir = st.dir.clone();
            let s = st.slots.get_mut(&n)?;
            s.used = millis(SystemTime::now());
            match &s.held {
                Some(Held::Entry(e)) => return Some((**e).clone()),
                Some(_) => return None,
                None => (path(&dir?, &n, s.expires), s.expires),
            }
        };
        let e = std::fs::read(&file).ok().and_then(|b| Entry::read(&key, expires, b));
        match &e {
            // Its date tells what was used last after a restart.
            Some(_) => touch(&file),
            None => self.0.lock().unwrap().remove(&n),
        }
        e
    }

    pub fn put(&'static self, req: &Request, r: &Response, packed: Option<Packed>) {
        if !eligible(req) || r.status != 200 || packed.as_ref().map_or(r.body.len(), |p| p.0.len()) > LARGEST {
            return;
        }
        let Some(expires) = lifetime(req, r) else { return };
        let mut resp = r.clone();
        resp.redirected = false;
        resp.headers.retain(|h| h.0 != "set-cookie");
        if packed.is_some() {
            resp.body = Default::default();
        }
        self.keep_entry(req, Entry { resp, packed, expires });
    }

    /// The server says that an old entry is still right. Returns what to answer.
    pub fn renew(&'static self, req: &Request, mut e: Entry, new: &Response) -> Entry {
        for (k, v) in new.headers.iter().filter(|h| !matches!(h.0.as_str(), "set-cookie" | "content-length" | "content-type" | "content-encoding")) {
            e.resp.headers.retain(|h| h.0 != *k);
            e.resp.headers.push((k.clone(), v.clone()));
        }
        match lifetime(req, &e.resp) {
            Some(t) => {
                e.expires = t;
                self.keep_entry(req, e.clone());
            }
            None => self.0.lock().unwrap().remove(&name(&key(req))),
        }
        e
    }

    /// This request has changed something at its address, so what is known about that is old.
    pub fn changed(&self, req: &Request) {
        let mut st = self.0.lock().unwrap();
        for (kind, cors, own) in [(Kind::Document, false, false), (Kind::Fetch, false, false), (Kind::Fetch, true, false), (Kind::Fetch, false, true), (Kind::Fetch, true, true)] {
            let mut r = Request { cors, bound: req.bound.clone(), ..Request::get(req.url.clone(), kind, req.initiator.clone()) };
            r.headers.extend(req.headers.iter().filter(|h| own && !h.0.eq_ignore_ascii_case("content-type")).cloned());
            // With cookies and without.
            for credentials in [true, false] {
                r.credentials = credentials;
                st.remove(&name(&key(&r)));
            }
        }
    }

    fn keep_entry(&'static self, req: &Request, e: Entry) {
        self.keep(&key(req), e.expires, Held::Entry(Arc::new(e)));
    }

    /// Holds on to an entry, for good or until it has been written.
    fn keep(&'static self, key: &str, expires: u64, held: Held) {
        let n = name(key);
        let size = held.size();
        let mut st = self.0.lock().unwrap();
        st.remove(&n);
        st.size += size;
        st.slots.insert(n, Slot { expires, size: size as u32, used: millis(SystemTime::now()), held: Some(held) });
        if st.dir.is_none() {
            return st.trim();
        }
        st.todo.push((n, key.into()));
        st.waiting += size;
        let t = Instant::now();
        st.since = Some((st.since.map_or(t, |s| s.0), t));
        if !st.writing {
            st.writing = std::thread::Builder::new().name("cache".into()).stack_size(256 << 10).spawn(|| self.write()).is_ok();
        }
    }

    /// Writes what is waiting, once it is quiet.
    fn write(&self) {
        crate::util::step_back();
        loop {
            let quiet = {
                let st = self.0.lock().unwrap();
                st.waiting > WAITING || st.since.is_none_or(|(a, z)| z.elapsed() >= QUIET || a.elapsed() >= QUIET * 6)
            };
            if !quiet {
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            if !self.write_one() {
                return;
            }
        }
    }

    /// Writes one of the entries that are waiting. Returns false if there is none.
    fn write_one(&self) -> bool {
        let (n, key, dir, held, expires) = {
            let mut st = self.0.lock().unwrap();
            let Some((n, key)) = st.todo.pop() else {
                (st.writing, st.waiting, st.since, st.todo) = (false, 0, None, vec![]);
                return false;
            };
            let dir = st.dir.clone();
            let Some((held, expires)) = st.slots.get(&n).and_then(|s| Some((s.held.clone()?, s.expires))) else { return true };
            st.waiting = st.waiting.saturating_sub(held.size());
            (n, key, dir.unwrap_or_default(), held, expires)
        };
        // Never a file with only half of it under the right name.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let tmp = dir.join(format!("{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let (head, tail);
        let parts: [&[u8]; 2] = match &held {
            Held::Entry(e) => {
                head = e.head(&key);
                [head.as_bytes(), e.body()]
            }
            Held::Code(c) => {
                tail = tag(&key, c);
                [c, &tail]
            }
        };
        let done = std::fs::File::create(&tmp).and_then(|mut f| parts.iter().try_for_each(|p| std::io::Write::write_all(&mut f, p)));
        let mut st = self.0.lock().unwrap();
        // It may have been replaced or thrown away in the meantime.
        let same = |s: &&mut Slot| match (&s.held, &held) {
            (Some(Held::Entry(a)), Held::Entry(b)) => Arc::ptr_eq(a, b),
            (Some(Held::Code(a)), Held::Code(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        let size = parts.iter().map(|p| p.len()).sum::<usize>() as u32;
        let Some(s) = st.slots.get_mut(&n).filter(same) else {
            let _ = std::fs::remove_file(&tmp);
            return true;
        };
        let old = std::mem::replace(&mut s.size, size);
        s.held = None;
        st.size = st.size + size as u64 - old as u64;
        if done.and_then(|_| std::fs::rename(&tmp, path(&dir, &n, expires))).is_err() {
            let _ = std::fs::remove_file(&tmp);
            st.forget(&n);
        }
        st.trim();
        true
    }

    /// Writes everything that is waiting, for at most as long as this: the browser is about to end.
    pub fn flush(&self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end && self.write_one() {}
    }

    pub fn clear(&self) {
        let mut st = self.0.lock().unwrap();
        let all: Vec<Name> = st.slots.keys().copied().collect();
        all.iter().for_each(|n| st.remove(n));
    }

    /// Bytes in memory.
    pub fn bytes(&self) -> usize {
        self.0.lock().unwrap().slots.values().filter_map(|s| s.held.as_ref()).map(|h| h.size() as usize).sum()
    }
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn touch(file: &Path) {
    let _ = std::fs::File::open(file).and_then(|f| f.set_modified(SystemTime::now()));
}

fn path(dir: &Path, n: &Name, expires: u64) -> PathBuf {
    dir.join(format!("{}-{expires:x}", hex(n)))
}

impl State {
    fn forget(&mut self, n: &Name) -> Option<Slot> {
        let s = self.slots.remove(n)?;
        self.size -= s.size as u64;
        Some(s)
    }
    fn remove(&mut self, n: &Name) {
        if let (Some(s), Some(d)) = (self.forget(n), &self.dir) {
            if s.held.is_none() {
                let _ = std::fs::remove_file(path(d, n, s.expires));
            }
        }
    }
    /// Lets go of what has not been used for the longest time.
    fn trim(&mut self) {
        let max = if self.dir.is_some() { DISK } else { MEMORY };
        if self.size > max {
            let mut all: Vec<(u64, Name)> = self.slots.iter().map(|(n, s)| (s.used, *n)).collect();
            all.sort_unstable();
            for (_, n) in all {
                if self.size <= max / 5 * 4 {
                    break;
                }
                self.remove(&n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Url;
    use std::time::Duration;

    fn req(from: &str, url: &str, kind: Kind) -> Request {
        Request::get(Url::parse(url).unwrap(), kind, Url::parse(from))
    }
    fn resp(headers: &[(&str, &str)], body: &[u8]) -> Response {
        Response { url: Url::parse("https://cdn.example/a.js").unwrap(), status: 200, status_text: "OK".into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: Arc::new(body.to_vec()), redirected: false, times: Default::default() }
    }
    fn at(t: u64) -> String {
        // Days to date, after Howard Hinnant.
        let (days, s) = ((t / 86400) as i64, t % 86400);
        let z = days + 719468;
        let (era, doe) = (z.div_euclid(146097), z.rem_euclid(146097));
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
        let y = yoe + era * 400 + (m <= 2) as i64;
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m as usize - 1];
        let r = format!("Mon, {d:02} {month} {y} {:02}:{:02}:{:02} GMT", s / 3600, s / 60 % 60, s % 60);
        assert_eq!(cookies::parse_date(&r), Some(t as i64));
        r
    }

    #[test]
    fn whose_it_is_kept_for() {
        let k = |from: &str, origin: Option<&str>| {
            let mut r = req(from, "https://bank.example/api", Kind::Fetch);
            r.initiator.as_mut().unwrap().around.origin = origin.map(Into::into);
            key(&r)
        };
        let own = k("https://bank.example/", None);
        assert_eq!(k("https://bank.example/x", None), own);
        // Neither what a process says its origin is nor a document that is locked away shares with the real one.
        assert_ne!(k("https://evil.example/", Some("https://bank.example")), own);
        assert_ne!(k("https://bank.example/", Some("null")), own);
        assert_ne!(k("https://bank.example/", Some("null")), k("https://evil.example/", Some("null")));
    }

    #[test]
    fn variants_of_an_address() {
        let of = |h: &[(&str, &str)]| {
            let mut r = req("https://a.example/", "https://a.example/list", Kind::Fetch);
            r.headers.extend(h.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            key(&r)
        };
        let page = of(&[]);
        assert_ne!(page, of(&[("Accept", "application/json")]));
        assert_eq!(of(&[("Accept", "a/b"), ("X-Part", "1")]), of(&[("x-part", "1"), ("accept", "a/b")]));
        assert_ne!(of(&[("X-Part", "1")]), of(&[("X-Part", "2")]));
        assert_eq!(page, of(&[("Sec-Purpose", "prefetch")]), "what a link has asked for in advance");
        assert!(!of(&[("A", "1\r\nb: 2")]).contains('\n'));
    }

    #[test]
    fn with_cookies_and_without() {
        let c: &'static Cache = Box::leak(Box::default());
        let with = req("https://a.example/", "https://b.example/me", Kind::Fetch);
        let without = Request { credentials: false, ..with.clone() };
        c.put(&with, &resp(&[("cache-control", "max-age=60")], b"alice"), None);
        // Who asks without cookies is not told what was said to who came with them.
        assert!(c.has_fresh(&with) && !c.has_fresh(&without) && c.get(&without).is_none());
        c.put(&without, &resp(&[("cache-control", "max-age=60")], b"nobody"), None);
        assert_eq!(*c.get(&with).unwrap().open().unwrap().body, b"alice");
        c.changed(&with);
        assert!(c.get(&with).is_none() && c.get(&without).is_none());
    }

    #[test]
    fn lifetimes() {
        let r = req("https://a.example/", "https://cdn.example/a.js", Kind::Script);
        let left = |h: &[(&str, &str)]| lifetime(&r, &resp(h, b"")).map(|t| (t - now() + 5) / 10 * 10);
        assert_eq!(left(&[("cache-control", "public, max-age=600"), ("age", "100")]), Some(500));
        assert_eq!(left(&[("cache-control", "max-age=600, no-store")]), None);
        assert_eq!(left(&[("cache-control", "no-cache"), ("etag", "\"1\"")]), Some(0));
        assert_eq!(left(&[("cache-control", "no-cache")]), None);
        assert_eq!(left(&[("cache-control", "max-age=60"), ("vary", "Accept-Encoding, Cookie")]), None);
        let n = now();
        assert_eq!(left(&[("expires", &at(n + 1000)), ("date", &at(n))]), Some(1000));
        assert_eq!(left(&[("last-modified", &at(n - 5000))]), Some(500));
        assert_eq!(left(&[]), None);
        assert_eq!(left(&[("last-modified", &at(n - 5000)), ("expires", "0")]), Some(0));
        assert_eq!(left(&[("last-modified", &at(n - 5000)), ("pragma", "no-cache")]), Some(0));
        // The same header more than once.
        assert_eq!(left(&[("cache-control", "max-age=60"), ("cache-control", "no-store")]), None);
        assert_eq!(left(&[("vary", "Accept-Encoding"), ("vary", "Cookie"), ("cache-control", "max-age=60")]), None);
    }

    #[test]
    fn on_disk() {
        let dir = std::env::temp_dir().join(format!("graviton-cache-{}", std::process::id()));
        let open = || -> &'static Cache {
            let c: &'static Cache = Box::leak(Box::default());
            c.open(dir.clone());
            std::thread::sleep(Duration::from_millis(200));
            c
        };
        let files = || std::fs::read_dir(&dir).unwrap().flatten().count();
        let c = open();
        let r = req("https://a.example/", "https://cdn.example/a.js", Kind::Script);
        let body = b"\n\nlet a;\0\xff".to_vec();
        let answer = resp(&[("content-type", "text/javascript"), ("set-cookie", "x=1"), ("cache-control", "max-age=900"), ("etag", "\"v1\"")], &body);
        assert!(c.get(&r).is_none() && !c.has_fresh(&r));
        c.put(&r, &answer, None);
        let zipped = req("https://a.example/", "https://cdn.example/b.js", Kind::Script);
        let gz = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &miniz_oxide::deflate::compress_to_vec(b"packed", 6), &[0; 8]].concat();
        c.put(&zipped, &resp(&[("cache-control", "max-age=0"), ("etag", "\"v2\"")], b"packed"), Some((Arc::new(gz), "gzip".into())));
        // Until they are written, both can be used all the same.
        assert!(c.bytes() > 0 && files() == 0 && c.has_fresh(&r));
        assert_eq!(*c.get(&r).unwrap().open().unwrap().body, body);
        c.flush(Duration::from_secs(9));
        assert_eq!((c.bytes(), files()), (0, 2));

        // It outlives the browser, but other sites cannot see it.
        let c = open();
        assert!(c.has_fresh(&r) && !c.has_fresh(&req("https://b.example/", "https://cdn.example/a.js", Kind::Script)));
        let got = c.get(&r).unwrap().open().unwrap();
        assert_eq!((*got.body == body, got.status, got.header("content-type"), got.header("set-cookie")), (true, 200, Some("text/javascript"), None));
        assert!(c.get(&Request { headers: vec![("Range".into(), "bytes=0-1".into())], ..r.clone() }).is_none());

        // An old one is renewed when the server says so.
        let e = c.get(&zipped).unwrap();
        assert!(!e.is_fresh() && !c.has_fresh(&zipped));
        assert_eq!(e.conditions().collect::<Vec<_>>(), [("If-None-Match", "\"v2\"")]);
        let e = c.renew(&zipped, e, &Response { status: 304, ..resp(&[("cache-control", "max-age=50")], b"") });
        assert_eq!(*e.open().unwrap().body, b"packed");
        assert!(c.has_fresh(&zipped));
        c.flush(Duration::from_secs(9));
        assert_eq!(files(), 2);

        // Bytecode, for one site and one text only.
        let code = Arc::new(Code::New(b"bytecode".to_vec()));
        let is = |c: Option<Arc<Code>>| c.is_some_and(|c| **c == b"bytecode"[..]);
        let key = c.code_key("https://a.example", "https://cdn.example/a.js", true, "let a");
        c.keep_code(&key, &code);
        assert!(is(c.code(&key)));
        c.flush(Duration::from_secs(9));
        let c = open();
        assert!(is(c.code(&key)));
        assert!(c.code(&c.code_key("https://b.example", "https://cdn.example/a.js", true, "let a")).is_none());
        assert!(c.code(&c.code_key("https://a.example", "https://cdn.example/a.js", true, "let b")).is_none());
        let file = path(&dir, &name(&key), ALWAYS);
        let mut b = std::fs::read(&file).unwrap();
        *b.last_mut().unwrap() ^= 1;
        std::fs::write(&file, b).unwrap();
        assert!(c.code(&key).is_none() && !file.exists());
        c.keep_code(&key, &code);
        c.flush(Duration::from_secs(9));

        // Files that were cut off when the computer went down.
        c.put(&r, &answer, None);
        c.flush(Duration::from_secs(9));
        let file = path(&dir, &name(&super::key(&r)), c.0.lock().unwrap().slots[&name(&super::key(&r))].expires);
        let b = std::fs::read(&file).unwrap();
        std::fs::write(&file, &b[..b.len() - 1]).unwrap();
        assert!(c.get(&r).is_none());
        c.put(&r, &answer, None);
        c.flush(Duration::from_secs(9));

        // Damaged files are ignored.
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            std::fs::write(f.path(), b"graviton cache 1\nnonsense").unwrap();
        }
        assert!(c.get(&r).is_none() && c.code(&key).is_none());
        c.put(&r, &answer, None);
        c.flush(Duration::from_secs(9));
        assert_eq!(files(), 2);
        c.clear();
        assert_eq!(files(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn going_back() {
        let c: &'static Cache = Box::leak(Box::default());
        let page = |vary: &str| {
            let r = req("https://a.example/", &format!("https://a.example/{}", vary.len()), Kind::Document);
            c.put(&r, &resp(&[("cache-control", "private, max-age=0"), ("vary", vary), ("date", &at(now()))], b"alice"), None);
            c.get(&r).map(|e| (e.good(Kept::Fresh), e.good(Kept::Recent), e.good(Kept::Checked)))
        };
        assert_eq!(page("Accept-Encoding"), Some((false, true, false)));
        // After logging out, what the page looked like before is over.
        assert_eq!(page("Accept-Encoding, Cookie"), Some((false, false, false)));
    }

    #[test]
    fn makes_room() {
        let c: &'static Cache = Box::leak(Box::default());
        let big = vec![0; 3 << 20];
        for i in 0..10 {
            c.put(&req("https://a.example/", &format!("https://cdn.example/{i}"), Kind::Image), &resp(&[("cache-control", "max-age=900")], &big), None);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(c.bytes() as u64 <= MEMORY);
        assert!(c.has_fresh(&req("https://a.example/", "https://cdn.example/9", Kind::Image)));
        assert!(!c.has_fresh(&req("https://a.example/", "https://cdn.example/0", Kind::Image)));
    }
}
