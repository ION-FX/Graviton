//! Repeatable measurements: `GRAVITON_TAPE=record:DIR` keeps every answer of the servers in a
//! folder, `GRAVITON_TAPE=play:DIR` answers from there without using the network, 20 ms later.
//! With `GRAVITON_LINK=RTT,MBIT,THINK` answers take as long as over a line with that round trip time
//! in milliseconds and that many megabits per second, from servers that need THINK milliseconds
//! for a page; other things that scripts ask for take them a third of it, and files a tenth.
use super::{Job, Kind, Net, Raw, Way};
use crate::util::Fast;
use std::collections::HashMap;
use std::hash::Hasher;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub struct Tape {
    dir: PathBuf,
    /// For playing: files by request, by address, and by address without its parameters.
    files: Option<[HashMap<String, PathBuf>; 3]>,
    link: Option<Link>,
    /// Answers on their way.
    flows: Mutex<Vec<Flow>>,
    news: Condvar,
}

struct Link {
    rtt: Duration,
    /// Bytes in a millisecond.
    speed: usize,
    think: Duration,
}

struct Flow {
    /// When its first byte arrives.
    at: Instant,
    job: Job,
    raw: Raw,
    /// How much of the body has arrived.
    here: usize,
    /// The connection has been made for it.
    first: bool,
}

fn hash(b: &[u8]) -> u64 {
    let mut h = Fast::default();
    h.write(b);
    h.finish()
}
fn keys(method: &str, url: &str, body: u64) -> [String; 3] {
    let url = url.split('#').next().unwrap();
    [format!("{method} {url} {body:x}"), format!("{method} {url}"), format!("{method} {}", url.split('?').next().unwrap())]
}

/// The folder of the tape.
pub fn dir() -> Option<PathBuf> {
    let v = std::env::var("GRAVITON_TAPE").ok()?;
    let d = std::path::absolute(v.split_once(':')?.1).ok()?;
    std::fs::create_dir_all(&d).ok().map(|_| d)
}

/// The tape, if there is one.
pub fn tape() -> Option<&'static Tape> {
    static TAPE: OnceLock<Option<Tape>> = OnceLock::new();
    TAPE.get_or_init(|| {
        let v = std::env::var("GRAVITON_TAPE").ok()?;
        let (how, dir) = v.split_once(':')?;
        let n: Vec<u64> = std::env::var("GRAVITON_LINK").unwrap_or_default().split(',').filter_map(|n| n.parse().ok()).collect();
        let link = n.first().map(|&rtt| Link { rtt: Duration::from_millis(rtt), speed: n.get(1).map_or(6250, |m| *m as usize * 125), think: Duration::from_millis(n.get(2).copied().unwrap_or(0)) });
        let mut t = Tape { dir: dir.into(), files: None, link, flows: Mutex::default(), news: Condvar::new() };
        if how == "record" {
            std::fs::create_dir_all(dir).ok()?;
            return Some(t);
        }
        let mut files: [HashMap<String, PathBuf>; 3] = Default::default();
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            let Ok(b) = std::fs::read(&p) else { continue };
            let head = String::from_utf8_lossy(b.split(|c| *c == b'\n').next().unwrap_or(&[])).into_owned();
            let mut w = head.split(' ');
            let (Some(m), Some(u), Some(h)) = (w.next(), w.next(), w.next()) else { continue };
            for (i, k) in keys(m, u, u64::from_str_radix(h, 16).unwrap_or(0)).into_iter().enumerate() {
                files[i].entry(k).or_insert_with(|| p.clone());
            }
        }
        t.files = Some(files);
        Some(t)
    })
    .as_ref()
}

impl Tape {
    pub(super) fn record(&self, job: &Job, raw: &Raw) {
        if self.files.is_some() {
            return;
        }
        let (url, body) = (job.req.url.to_string(), hash(&job.req.body.whole().unwrap_or_default()));
        let mut b = format!("{} {} {body:x}\n{} {}\n", job.req.method, url.split('#').next().unwrap(), raw.status, raw.text).into_bytes();
        raw.headers.iter().for_each(|(k, v)| b.extend(format!("{k}: {v}\n").bytes()));
        b.push(b'\n');
        b.extend(&raw.body);
        let f = self.dir.join(format!("{:016x}", hash(keys(&job.req.method, &url, body)[0].as_bytes())));
        if !f.exists() {
            let _ = std::fs::File::create(f).and_then(|mut f| f.write_all(&b));
        }
    }

    pub(super) fn plays(&self) -> bool {
        self.files.is_some()
    }

    /// The recorded answer. What was never asked for before is not found.
    fn find(&self, job: &Job) -> Option<Raw> {
        let files = self.files.as_ref()?;
        let k = keys(&job.req.method, &job.req.url.to_string(), hash(&job.req.body.whole().unwrap_or_default()));
        let b = (0..3).find_map(|i| files[i].get(&k[i])).and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| b"\n404 Not on tape\n\n".to_vec());
        let at = b.windows(2).position(|w| w == b"\n\n")?;
        let head = String::from_utf8_lossy(&b[..at]).into_owned();
        let mut l = head.split('\n').skip(1);
        let (status, text) = l.next()?.split_once(' ')?;
        let headers = l.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.into(), v.into())).collect();
        Some(Raw { status: status.parse().ok()?, text: text.into(), headers, body: b[at + 2..].to_vec(), ..Raw::default() })
    }

    /// Answers a request from the tape after a while.
    pub(super) fn play(&'static self, net: &'static Net, job: Job, first: bool) {
        let raw = self.find(&job).unwrap_or_default();
        let wait = match &self.link {
            None => Duration::from_millis(20),
            Some(l) => {
                let think = match job.req.kind {
                    Kind::Document | Kind::Frame => l.think,
                    Kind::Fetch => l.think / 3,
                    _ => l.think / 10,
                };
                l.rtt + think
            }
        };
        static RUN: OnceLock<()> = OnceLock::new();
        RUN.get_or_init(|| drop(std::thread::Builder::new().name("tape".into()).stack_size(512 << 10).spawn(move || self.run(net))));
        if first && self.link.is_some() {
            // Others can use the connection as soon as it is there.
            std::thread::sleep(self.link.as_ref().unwrap().rtt * Self::hello(&job));
            net.release(&job.key, Some(Way::Tape));
        }
        self.flows.lock().unwrap().push(Flow { at: Instant::now() + wait, job, raw, here: 0, first });
        self.news.notify_one();
    }

    /// Round trips before a request can be sent: name, connection, encryption.
    fn hello(job: &Job) -> u32 {
        2 + (job.req.url.scheme == "https") as u32
    }

    fn run(&self, net: &'static Net) {
        const TICK: Duration = Duration::from_millis(1);
        let (mut l, mut last) = (self.flows.lock().unwrap(), Instant::now());
        loop {
            let now = Instant::now();
            let next = l.iter().map(|f| f.at).min();
            let wait = next.map_or(Duration::from_secs(3600), |n| n.saturating_duration_since(now));
            if !wait.is_zero() {
                l = self.news.wait_timeout(l, wait).unwrap().0;
                last = Instant::now();
                continue;
            }
            // Servers send what is needed soonest first, and all of that gets an equal part of the line.
            let mut top: HashMap<String, &str> = HashMap::new();
            for f in l.iter().filter(|f| f.at <= now) {
                let (t, u) = (top.entry(f.job.key.clone()).or_insert("u=9"), &f.job.req.urgency()[..3]);
                *t = u.min(*t);
            }
            let goes = |f: &Flow| f.at <= now && top[&f.job.key] == &f.job.req.urgency()[..3];
            let n = l.iter().filter(|f| goes(f)).count();
            let part = self.link.as_ref().map_or(usize::MAX, |k| (k.speed * now.duration_since(last).as_micros().max(1) as usize / 1000 / n).max(1));
            last = now;
            let (mut done, mut pieces) = (vec![], vec![]);
            for i in (0..l.len()).rev() {
                let f = &mut l[i];
                if !goes(f) {
                    continue;
                }
                let (from, req) = (f.here, &f.job.req);
                f.here = f.here.saturating_add(part).min(f.raw.body.len());
                if let Some(p) = req.pieces.clone().filter(|_| f.here > from) {
                    let head = (from == 0).then(|| (req.clone(), f.raw.status, f.raw.text.clone(), f.raw.headers.clone(), f.job.clock.with(&f.raw)));
                    pieces.push((p, head, f.raw.body[from..f.here].to_vec()));
                }
                if f.here == f.raw.body.len() {
                    done.push(l.swap_remove(i));
                }
            }
            drop(l);
            for (p, head, b) in pieces {
                if let Some((req, status, text, headers, clock)) = head {
                    p.head(net, &req, status, &text, &headers, clock);
                }
                p.body(&b);
            }
            for Flow { mut job, raw, first, .. } in done.into_iter().rev() {
                let way = (first && self.link.is_none()).then_some(Way::One);
                if self.link.is_none() || !first {
                    net.release(&job.key, way);
                }
                job.got = Some(Ok(raw));
                net.push(job, true);
            }
            if self.link.is_some() {
                std::thread::sleep(TICK);
            }
            l = self.flows.lock().unwrap();
        }
    }
}
