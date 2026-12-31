//! Notices that pages show outside of the browser, and who may do that. The user is asked once for each origin, and what
//! they say is a setting. The system shows the notices: Windows as those of an icon next to the clock, Linux through the
//! service of the desktop, which only the helper can talk to.
use super::*;
use crate::page::wish::{Notice, Wish};
use crate::serve::Want;
use std::sync::RwLock;

/// So many of a tab can be there. The oldest one goes for the next one.
const MOST: usize = 10;
/// Those of service workers belong to no tab. The hub looks after them, and their tickets are its numbers.
const WORKER: u32 = 0;
/// A page can only ask so soon after the user has done something in it.
const SOON: Duration = Duration::from_secs(30);

/// What the user has said about an origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum May {
    Ask,
    Yes,
    No,
}
static SAID: RwLock<(Vec<String>, Vec<String>)> = RwLock::new((vec![], vec![]));
/// Without a window nobody can be asked, and the command line says it for all: 1 yes, 2 no.
pub static ALL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn may(origin: &str) -> May {
    let l = SAID.read().unwrap_or_else(|e| e.into_inner());
    match ALL.load(Ordering::Relaxed) {
        1 => May::Yes,
        2 => May::No,
        _ if l.1.iter().any(|o| o == origin) => May::No,
        _ if l.0.iter().any(|o| o == origin) => May::Yes,
        _ => May::Ask,
    }
}
/// How the page hears of it.
fn word(m: May) -> &'static str {
    match m {
        May::Ask => "ask",
        May::Yes => "yes",
        May::No => "no",
    }
}

/// What the system shows.
pub struct Card<'a> {
    /// The name of the notice, never 0.
    pub no: u16,
    /// Who shows it, in the browser's own words.
    pub from: &'a str,
    pub what: &'a Notice,
}
/// What becomes of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deed {
    Shown,
    Clicked,
    Closed,
    Failed,
}
struct Open {
    no: u16,
    tab: u32,
    ticket: u32,
    origin: String,
    tag: String,
}
#[derive(Default)]
pub struct Notices {
    list: Vec<Open>,
    next: u16,
    #[cfg(target_os = "linux")]
    desk: Option<desk::Desk>,
}

impl Browser {
    pub(super) fn set_rights(&self) {
        let l = |k| self.set.list(k).iter().filter_map(|o| o.as_str().map(str::to_string)).collect();
        *SAID.write().unwrap_or_else(|e| e.into_inner()) = (l("noticesOn"), l("noticesOff"));
    }
    /// A service worker wants something.
    pub(super) fn serve_wants(&mut self, w: Want) {
        match w {
            Want::Notice(no, origin, n) => self.wish(WORKER, no, origin, Wish::Notice(n)),
            Want::Hide(no) => self.wish(WORKER, no, String::new(), Wish::End),
            Want::Tab(url, from) => if self.may_open(&url.to_string(), Some(&from)) {
                let cat = self.get(self.active).map_or(String::new(), |t| t.category.clone());
                let new = self.add(&url.to_string(), &cat, None);
                self.get_mut(new).unwrap().from = Some(from);
                self.show_new(new, true);
                self.win.raise();
            },
        }
    }
    pub(super) fn wished(&self, tab: u32, ticket: u32, got: &str) {
        if let Some(p) = self.get(tab).and_then(|t| t.live.as_ref()) {
            p.send(Cmd::Wished { ticket, got: got.into() });
        }
    }
    /// A page of this origin wants something of the browser.
    pub(super) fn wish(&mut self, id: u32, ticket: u32, origin: String, what: Wish) {
        match what {
            Wish::Right => {
                let used = self.get(id).is_some_and(|t| t.told.used().is_some_and(|u| u.elapsed() < SOON) && t.coming.is_none());
                match may(&origin) {
                    May::Ask if used && self.ask_right(id, ticket, &origin) => {}
                    m => self.wished(id, ticket, word(m)),
                }
            }
            Wish::Front => if crate::serve::front(&origin) {
                self.activate(id);
                self.win.raise();
            },
            Wish::Notice(n) => {
                if may(&origin) != May::Yes {
                    return self.wished(id, ticket, "failed");
                }
                // One with the same tag takes the place of the other, whichever tab that is of.
                let same = |o: &Open| !n.tag.is_empty() && o.tag == n.tag && o.origin == origin;
                let old = self.notices.list.iter().find(|o| same(o)).map(|o| o.no);
                let many = || Some(self.notices.list.iter().filter(|o| o.tab == id && (id != WORKER || o.origin == origin))).filter(|l| l.clone().count() >= MOST).and_then(|mut l| l.next()).map(|o| o.no);
                if let Some(no) = old.or_else(many) {
                    self.end_notice(no);
                }
                let l = &self.notices.list;
                let no = (1..=u16::MAX).map(|i| self.notices.next.wrapping_add(i)).find(|n| *n != 0 && !l.iter().any(|o| o.no == *n)).unwrap_or(1);
                self.notices.next = no;
                let from = Url::parse(&origin).map_or(String::new(), |u| u.host_port());
                self.notices.list.push(Open { no, tab: id, ticket, origin, tag: n.tag.clone() });
                if !self.show_notice(&Card { no, from: &from, what: &n }) {
                    self.noticed(no, Deed::Failed);
                }
            }
            Wish::End => match self.notices.list.iter().find(|o| (o.tab, o.ticket) == (id, ticket)).map(|o| o.no) {
                Some(no) => self.end_notice(no),
                None if self.end_key(id, Some(ticket)) => {}
                None => self.wish_aloud(id, ticket, Wish::End),
            },
            Wish::Keys => self.wish_keys(id, ticket),
            Wish::Key(k) => self.wish_key(id, ticket, &origin, k),
            what => self.wish_aloud(id, ticket, what),
        }
    }
    /// The user has said whether an origin may show notices.
    pub(super) fn said_right(&mut self, tab: u32, ticket: u32, origin: &str, ok: bool) {
        let without = |k: &str| self.set.list(k).iter().filter(|o| o.as_str() != Some(origin)).cloned().collect::<Vec<Json>>();
        let (mut on, mut off) = (without("noticesOn"), without("noticesOff"));
        if ok { &mut on } else { &mut off }.push(origin.into());
        self.set.set(&obj! {"noticesOn": on, "noticesOff": off});
        self.set_rights();
        self.emit("ui:settings", self.set.v.clone());
        self.wished(tab, ticket, word(may(origin)));
    }

    /// The system tells what has become of a notice.
    pub(super) fn noticed(&mut self, no: u16, what: Deed) {
        let Some(i) = self.notices.list.iter().position(|o| o.no == no) else { return };
        let (tab, ticket) = (self.notices.list[i].tab, self.notices.list[i].ticket);
        if tab == WORKER {
            if matches!(what, Deed::Closed | Deed::Failed) {
                self.notices.list.remove(i);
            }
            return crate::serve::noticed(ticket, what);
        }
        match what {
            Deed::Shown => self.wished(tab, ticket, "shown"),
            Deed::Clicked => {
                self.activate(tab);
                self.win.raise();
                self.wished(tab, ticket, "clicked");
            }
            Deed::Closed | Deed::Failed => {
                self.notices.list.remove(i);
                self.wished(tab, ticket, if what == Deed::Closed { "closed" } else { "failed" });
            }
        }
    }
    fn end_notice(&mut self, no: u16) {
        self.hide_notice(no);
        self.noticed(no, Deed::Closed);
    }
    /// The page that has wished for something is not there any more.
    pub(super) fn end_wishes(&mut self, tab: u32) {
        self.end_aloud(tab);
        self.end_key(tab, None);
        let l: Vec<u16> = self.notices.list.iter().filter(|o| o.tab == tab).map(|o| o.no).collect();
        l.into_iter().for_each(|no| self.end_notice(no));
    }

    /// The browser ends.
    pub(super) fn end_notices(&mut self) {
        let l: Vec<u16> = self.notices.list.drain(..).map(|o| o.no).collect();
        l.into_iter().for_each(|no| self.hide_notice(no));
    }

    #[cfg(not(target_os = "linux"))]
    fn show_notice(&mut self, c: &Card) -> bool {
        self.win.notice(c)
    }
    #[cfg(not(target_os = "linux"))]
    fn hide_notice(&mut self, no: u16) {
        self.win.hide_notice(no);
    }
    #[cfg(target_os = "linux")]
    fn show_notice(&mut self, c: &Card) -> bool {
        if self.headless {
            return self.win.notice(c);
        }
        if self.notices.desk.as_ref().is_none_or(|d| d.over()) {
            // Those of before have gone with it.
            self.notices.desk = desk::Desk::open(self.tx.clone()).ok();
        }
        self.notices.desk.as_mut().is_some_and(|d| d.show(c))
    }
    #[cfg(target_os = "linux")]
    fn hide_notice(&mut self, no: u16) {
        self.win.hide_notice(no);
        if let Some(d) = &mut self.notices.desk {
            d.hide(no);
        }
    }
}

/// What the browser and its helper say to each other about notices: the browser sends the length of a message, the number
/// of the notice, and what it shows, or nothing to take it away. The helper sends the number and what has become of it.
#[cfg(target_os = "linux")]
pub mod desk {
    use super::*;
    use crate::apart::wire::Wire;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::AtomicBool;

    pub struct Desk {
        s: UnixStream,
        over: Arc<AtomicBool>,
    }
    impl Desk {
        pub fn open(tx: Sender<Ev>) -> std::io::Result<Desk> {
            let s = helper::ask(&["notices"])?;
            s.set_write_timeout(Some(Duration::from_secs(1)))?;
            let (mut r, over) = (s.try_clone()?, Arc::new(AtomicBool::new(false)));
            let o = over.clone();
            std::thread::Builder::new().name("notices".into()).stack_size(64 << 10).spawn(move || {
                let mut b = [0; 3];
                while r.read_exact(&mut b).is_ok() {
                    let what = match b[2] {
                        0 => Deed::Shown,
                        1 => Deed::Clicked,
                        2 => Deed::Closed,
                        _ => Deed::Failed,
                    };
                    if tx.send(Ev::Win(WinEv::Notice(u16::from_le_bytes([b[0], b[1]]), what))).is_err() {
                        break;
                    }
                }
                o.store(true, Ordering::Relaxed);
            })?;
            Ok(Desk { s, over })
        }
        pub fn over(&self) -> bool {
            self.over.load(Ordering::Relaxed)
        }
        fn send(&mut self, no: u16, b: &[u8]) -> bool {
            let mut m = (b.len() as u32).to_le_bytes().to_vec();
            m.extend(no.to_le_bytes());
            m.extend(b);
            self.s.write_all(&m).is_ok()
        }
        pub fn show(&mut self, c: &Card) -> bool {
            let mut b = vec![];
            c.from.to_string().put(&mut b);
            c.what.put(&mut b);
            self.send(c.no, &b)
        }
        pub fn hide(&mut self, no: u16) {
            self.send(no, &[]);
        }
    }
    /// The next message, as the helper gets it.
    pub fn next(s: &mut UnixStream) -> std::io::Result<(u16, Option<(String, Notice)>)> {
        let mut h = [0; 6];
        s.read_exact(&mut h)?;
        let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if n > 1 << 20 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut b = vec![0; n];
        s.read_exact(&mut b)?;
        let mut i = &b[..];
        let no = u16::from_le_bytes([h[4], h[5]]);
        Ok((no, if n == 0 { None } else { Some((Wire::get(&mut i).ok_or(std::io::ErrorKind::InvalidData)?, Wire::get(&mut i).ok_or(std::io::ErrorKind::InvalidData)?)) }))
    }
}
