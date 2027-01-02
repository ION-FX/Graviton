//! One thread per tab: navigation, history and the event loop around a document.
use super::ask::{self, Kind as Asked};
use super::doc::{env_for, Doc, Painted, Want};
use super::drag;
use super::early::Early;
use super::files;
use super::frames::{self, Open, Within};
use super::host::{Due, Host, Nav, Sessions};
use super::input;
use super::js::{self, call, fire, Js};
use super::serve::Seat;
use super::wish::Wish;
use super::{local, windows, Cmd, Frame, Look, Msg, Out, Sink};
use crate::gfx::font::Fonts;
use crate::gfx::{Canvas, Rect};
use crate::dom::escape;
use crate::ext::traffic;
use crate::given::Body;
use crate::html::Parser;
use crate::net::csp::{self, Broken, Csp, Dir, Guard, Live, Trust};
use crate::net::url::Url;
use crate::apart::{inside, ELSEWHERE, SAVED};
use crate::shell::downloads::{self, Saver, Source};
use crate::serve::talk;
use crate::util::timed;
use crate::net::pieces::Took;
use crate::net::times::{Note, Tally};
use crate::net::{net, Kept, Kind, Request, Response, BLOCKED};
use rquickjs::Ctx;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Config {
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub look: Look,
    pub visible: bool,
    pub screen: (f32, f32),
    /// The size of the whole window.
    pub outer: (f32, f32),
    /// Browser chrome: transparent background and access to the `graviton` bridge.
    pub privileged: bool,
    pub headless: bool,
    /// Its place, if this is a frame.
    pub within: Option<Arc<Within>>,
    /// How many places other processes have in the history of this tab, before this one and after it.
    pub around: (usize, usize),
    pub sessions: Sessions,
}

/// The sending side of a tab. Dropping it ends the thread.
pub struct Handle {
    pub tx: Sender<Msg>,
    /// Interrupts running script.
    stop: Arc<AtomicBool>,
    /// The time when somebody wanted to leave the page, until it has heard that.
    away: Arc<AtomicU64>,
}
/// Whether this is the wish to leave the page, or to have it stopped.
fn leaves(c: &Cmd) -> bool {
    matches!(c, Cmd::Navigate(_) | Cmd::Reload(_) | Cmd::Go(_) | Cmd::Stop)
}
impl Handle {
    pub fn send(&self, c: Cmd) {
        let now = clock().as_nanos() as u64 | 1;
        // 1 only says that the next page is there.
        let first = leaves(&c) && [0, 1].iter().any(|a| self.away.compare_exchange(*a, now, Ordering::SeqCst, Ordering::SeqCst).is_ok());
        // Its thread may be waiting for the user.
        if ask::hear(&self.stop, &c) || super::wish::hear(&c) {
            return;
        }
        let _ = self.tx.send(Msg::Cmd(c));
        if first {
            // A script that does not end must not hold anybody.
            let (stop, away) = (self.stop.clone(), self.away.clone());
            let _ = std::thread::Builder::new().name("patience".into()).stack_size(64 << 10).spawn(move || {
                std::thread::sleep(PATIENCE);
                if away.load(Ordering::SeqCst) == now {
                    stop.store(true, Ordering::SeqCst);
                    if away.load(Ordering::SeqCst) != now {
                        stop.store(false, Ordering::SeqCst);
                    }
                }
            });
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.send(Cmd::Close);
    }
}

pub fn spawn(cfg: Config, out: Sink) -> Handle {
    spawn_until(cfg, out, || ())
}
/// The same, and does something at the end.
pub fn spawn_until(cfg: Config, out: Sink, end: impl FnOnce() + Send + 'static) -> Handle {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let away = Arc::new(AtomicU64::new(0));
    let (t, s, a) = (tx.clone(), stop.clone(), away.clone());
    let (crash, who) = (out.clone(), traffic::me());
    std::thread::Builder::new()
        .name("tab".into())
        .stack_size(16 << 20)
        .spawn(move || {
            traffic::be(who);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Tab::new(cfg, out, t, rx, s, a).run()));
            if let Err(e) = r {
                let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                crash(Out::Crashed(why));
            }
            super::webgl::end();
            // Give the tab's memory back to the system.
            super::trim_heap();
            end();
        })
        .expect("tab thread");
    Handle { tx, stop, away }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub state: String,
    pub doc: u32,
    pub scroll: (f32, f32),
    pub post: Option<(String, Body)>,
    /// The policies that a page without a server of its own has inherited.
    pub rules: Csp,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    Push,
    Replace,
    /// Traversal to a history entry.
    To(usize),
}
/// Who wants the tab to go somewhere.
enum By {
    /// The user, or the browser for them.
    User,
    /// The page itself: whether with a link that the user has clicked on just now.
    Page(bool),
    /// A frame in it, whose document has this address if anybody has said so.
    Frame(Option<Url>),
}
pub struct Load {
    id: u32,
    how: How,
    kept: Kept,
    post: Option<(String, Body)>,
    referrer: String,
    /// Address that was requested, before redirects.
    asked: String,
    /// For frames: who wants it, and what links in a text without an address are relative to.
    from: Option<Url>,
    base: Option<Url>,
    /// The policies of who wants it, for a page that has no server to give it some.
    rules: Csp,
    stop: Arc<AtomicBool>,
    early: Option<Arc<Early>>,
    /// Hears of it, and of all that the page asks for then.
    tally: Arc<Tally>,
    /// The place that it will have among those that can have a service worker.
    seat: Option<Arc<Seat>>,
}
impl Load {
    /// Whether a server has to be asked for it. All else is there in a moment.
    fn is_http(&self) -> bool {
        Url::parse(&self.asked).is_some_and(|u| u.is_http())
    }
}
pub struct Page {
    pub js: Js,
    pub host: Rc<Host>,
    doc: u32,
    /// It is empty, and only stands in for one that a server has not sent yet, see `stand_in`.
    first: bool,
    since: Instant,
    painted: bool,
    /// Whether fonts were on their way at the last look.
    fonts: bool,
    title: String,
    icon: Option<String>,
    /// Scroll position to restore once the page is tall enough.
    restore: Option<(f32, f32)>,
    media: bool,
    resized: bool,
    loaded: Option<Instant>,
    /// It has heard `beforeunload`, and nobody has done anything with it since then.
    warned: std::cell::Cell<bool>,
    /// What it has answered then: it would rather be kept.
    objects: std::cell::Cell<bool>,
    /// Belongs to another site than the page around it.
    foreign: bool,
    swept: Instant,
    tidy: bool,
    /// Texts of scripts are being compressed.
    packing: bool,
    /// Bytes of bytecode that are unpacked, and since when it is that many.
    unpacked: (usize, Instant),
    /// How many detached trees the last sweep found to be in use, and what it took.
    kept: usize,
    /// How many nodes there were after it.
    nodes: usize,
    sweeping: Duration,
}

/// Returns freed memory to the system now and then: pages that never navigate, only replacing
/// their content, leave holes in the heap too.
#[derive(Default)]
struct Trim {
    at: Option<Instant>,
    cost: Duration,
    /// What stayed resident besides the heap in use, mostly program code.
    rest: usize,
}
impl Trim {
    fn run(&mut self) {
        let due = |t: Instant| t.elapsed() > Duration::from_secs(8).max(self.cost * 200) && super::heap_slack() > self.rest + (4 << 20);
        if self.at.is_none_or(due) {
            let t = Instant::now();
            super::trim_heap();
            (self.at, self.cost, self.rest) = (Some(Instant::now()), t.elapsed(), super::heap_slack());
        }
    }
}

pub struct Tab {
    cfg: Config,
    out: Sink,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    away: Arc<AtomicU64>,
    pub hist: Vec<Entry>,
    pub at: usize,
    pub page: Option<Page>,
    pub load: Option<Load>,
    /// This is a frame, and the script that has made it, or comes right behind it, may still be busy with it. What the server says until
    /// then waits here.
    fresh: bool,
    held: Option<Msg>,
    /// The first address, if the user did not wait for it.
    asked: Option<String>,
    /// Where a video was before the page was put to sleep, for the document that comes next.
    pub film: String,
    /// What the browser knows about sound and videos.
    media: u8,
    /// When it was looked last whether something was typed.
    looked: Instant,
    next: u32,
    focused: bool,
    pub sessions: Sessions,
    /// The windows in other tabs that its pages have to do with.
    far: Rc<windows::Far>,
    last_frame: Instant,
    /// When the page itself put a new picture into a video.
    last_film: Instant,
    /// When the last frame was due. Counting from here keeps the rhythm even if each one starts a
    /// little late.
    beat: Instant,
    /// How long it took.
    cost: Duration,
    /// Frames in a row that changed nothing on screen.
    still: u32,
    /// Where the pointer is, or (-1, -1): the next page starts out with it.
    pointer: (f32, f32),
    /// Geometry sent with the last frame of the browser page.
    geo: Geo,
    /// The window is made for the page, which has said that it wants to be so large.
    fit: Option<(f32, f32)>,
    /// The browser page, while the tab's page fills the window.
    bare: bool,
    blink: Instant,
    /// How often the caret has blinked since somebody did something.
    blinks: u32,
    /// When freed memory was last given back.
    trimmed: Trim,
    closing: bool,
    detached: bool,
    /// The page before, until there is time to take it apart.
    old: Option<Page>,
    /// The page that has been asked for, if a script engine for it is still to be made, and the engine.
    ahead: Option<Url>,
    spare: Option<Js>,
    /// What the latest frames cost, for `mem:` in the test driver.
    costs: VecDeque<Cost>,
    /// Messages to the interface that came before it was ready to listen.
    early: Vec<Cmd>,
    /// The number of the window.
    win: u32,
    /// Bridge inbox of this tab's window, shared by its pages, and its sender.
    bridge_rx: super::frame_doc::Inbox,
    bridge_tx: std::sync::mpsc::Sender<super::frame_doc::BridgeMsg>,
    /// Not so for frames that are out of sight.
    seen: bool,
    calm: Calm,
    /// The address of the link in the certificate warning that is shown. Only the user's click on it leads there.
    cert: Option<String>,
    /// `navigate` has seen that click, for the load that `start` begins next.
    agreed: bool,
    /// Who hears of the load that `start` begins next: the page around, if this is a frame.
    note: Option<Note>,
}
impl Drop for Tab {
    fn drop(&mut self) {
        frames::end_window(self.win);
        senders(|s| s.remove(&self.win));
    }
}

impl Page {
    /// What survived a sweep is alive; it is looked at again when more has been detached.
    fn swept_now(&mut self) {
        let d = self.host.doc.borrow();
        (self.kept, self.nodes) = (self.host.s.borrow().orphans.len(), d.d.nodes.len() - d.d.free.len());
    }
}

/// What a page does less of while nobody sees it.
struct Calm {
    /// Since when, for tabs in the background and for frames.
    since: Instant,
    /// The seconds of `clock` in which timers ran last: any of them, and all.
    ran: (u64, u64),
    /// Until when timers, and messages, have to wait because they took so long.
    hold: Instant,
    pause: Instant,
    /// The time that messages have taken, less what they may take.
    spent: Duration,
    /// How often memory has been given back.
    packed: usize,
}
/// When a page that went out of sight gives back memory.
const PACK: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(60), Duration::from_secs(600)];
/// From then on timers that start each other again and again run once a minute.
const LONG: Duration = Duration::from_secs(300);

/// Time since the start of the program. Pages out of sight run their timers when a second of it
/// begins: all at the same moment, so that the processor can sleep in between.
fn clock() -> Duration {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// Milliseconds: since the frame before, script and style, layout, finding what changed, drawing.
struct Cost([f32; 5], usize);

const FRAME: Duration = Duration::from_micros(16_667);
/// The least time between two pictures of a video.
const FILM: Duration = Duration::from_millis(11);
const BLINK: Duration = Duration::from_millis(530);
/// How long unpacked bytecode stays after the last function was made from it.
const UNPACKED: Duration = Duration::from_secs(1);
const CALM: Duration = Duration::from_millis(10);
/// So long may a page take to store what it has when somebody leaves.
const FAREWELL: Duration = Duration::from_secs(1);
/// So long may a script go on when somebody wants to leave its page.
const PATIENCE: Duration = Duration::from_secs(2);
/// Two large pages at once would be too much.
const LARGE: usize = 600 << 20;
/// Then the caret stays, as in programs made with GTK: nothing has to wake up for it.
const BLINKS: u32 = 20;
/// So long has a certificate warning been there before a click on its link counts. One that comes sooner was meant
/// for the page before, like the second half of a double click.
const MEANT: Duration = Duration::from_millis(500);
/// What a frame says instead of showing a page that came without encryption.
const MIXED: &str = "The page around this frame is encrypted, and this address is not.";

/// Who has asked for what a frame passes on with `Out::Leave`: by the numbers of the frames' windows, and in the
/// order of those messages, which do not say it themselves. The page around a frame must not take such a wish for
/// its own, or its cookies go along with what a stranger has asked for.
static SENDERS: Mutex<Option<HashMap<u32, VecDeque<Option<Url>>>>> = Mutex::new(None);

fn senders<R>(f: impl FnOnce(&mut HashMap<u32, VecDeque<Option<Url>>>) -> R) -> R {
    f(SENDERS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// Whether an encrypted page around a frame keeps this address out of it.
fn mixed_frame(above: &[(u32, Url)], u: &Url) -> bool {
    above.iter().any(|a| super::fetch::mixed(&a.1, u))
}
/// Whether two addresses have the same scheme, host and port.
fn same_place(a: &str, b: &str) -> bool {
    matches!((Url::parse(a), Url::parse(b)), (Some(a), Some(b)) if a.scheme == b.scheme && a.host == b.host && a.port == b.port)
}
/// Whether the address of a load that failed may stand in the history. From there it is asked for again as if the
/// user had typed it, so not what the page that wanted it must not open, see `start`.
fn stands(l: &Load, framed: bool) -> bool {
    let Some(f) = &l.from else { return true };
    Url::parse(&l.asked).is_some_and(|u| u.is_http() || matches!(u.scheme.as_str(), "about" | "blob") || if u.scheme == "data" { framed } else { u.scheme == f.scheme })
}

impl Page {
    fn new(js: Js, doc: u32) -> Page {
        let host = js.host.clone();
        let foreign = !host.part().is_empty();
        Page { js, host, doc, first: false, since: Instant::now(), painted: false, fonts: false, title: "\0".into(), icon: None, restore: None, media: false, resized: false, loaded: None, warned: false.into(), objects: false.into(), foreign, swept: Instant::now(), kept: 0, nodes: 0, sweeping: Duration::ZERO, tidy: false, packing: false, unpacked: (0, Instant::now()) }
    }
    /// Puts another document in the place of the empty one, in the same window.
    fn turn(self, d: Doc) -> Js {
        let h = &self.host;
        self.js.cx.with(|cx| call::<_, ()>(&cx, h, "turn", ()));
        h.turn(d);
        h.asks.mute.set(false);
        h.deadline.set(None);
        self.js
    }
}

impl Tab {
    fn new(cfg: Config, out: Sink, tx: Sender<Msg>, rx: Receiver<Msg>, stop: Arc<AtomicBool>, away: Arc<AtomicU64>) -> Tab {
        let (win, sessions) = cfg.within.as_ref().map_or_else(|| (frames::new_window(&tx), cfg.sessions.clone()), |w| (w.win, w.sessions.clone()));
        let (bridge_tx, bridge_rx) = super::frame_doc::channels();
        let above = cfg.within.as_ref().map_or_else(Vec::new, |w| w.above.iter().map(|a| a.0).collect());
        super::frame_doc::register(win, above, &bridge_tx, &tx);
        let focused = cfg.within.is_none();
        let calm = Calm { since: Instant::now(), ran: (0, 0), hold: Instant::now(), pause: Instant::now(), spent: Duration::ZERO, packed: 0 };
        Tab { win, bridge_rx, bridge_tx, calm, seen: true, fresh: cfg.within.is_some(), held: None, cfg, out, tx, rx, stop, away, hist: vec![], at: 0, page: None, load: None, asked: None, film: String::new(), media: 0, looked: Instant::now(), next: 1, focused, sessions, far: Default::default(), last_frame: Instant::now(), last_film: Instant::now(), beat: Instant::now(), cost: Duration::ZERO, still: 0, pointer: (-1., -1.), geo: (None, vec![], 0.), fit: None, bare: false, blink: Instant::now(), blinks: 0, trimmed: Trim::default(), closing: false, detached: false, old: None, ahead: None, spare: None, costs: VecDeque::new(), early: vec![], cert: None, agreed: false, note: None }
    }

    fn run(mut self) {
        let mut more = false;
        while !self.closing {
            let wait = if more { Duration::ZERO } else { self.wait() };
            // A moment without anything to do, once the new page can be seen.
            let calm = self.old.is_some() && self.page.as_ref().is_none_or(|p| p.painted && wait >= CALM || !self.cfg.visible || p.since.elapsed() > Duration::from_secs(3));
            let wait = if self.old.is_some() { wait.min(CALM) } else { wait };
            // What is blocked or there already is known by then.
            let wait = if self.ahead.is_some() { wait.min(Duration::from_millis(3)) } else { wait };
            let mut got = match self.rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(u) = self.ahead.take().filter(|_| self.load.is_some()) {
                        self.spare = self.engine(Doc::new(u, self.env(), self.tx.clone(), 0)).ok();
                    } else if calm {
                        self.clear_up();
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let t = Instant::now();
            while let Some(m) = got {
                let next = self.rx.try_recv().ok();
                // One event stands for all the places that the pointer was at since the last one.
                match (&m, &next) {
                    (Msg::Cmd(Cmd::Mouse(a)), Some(Msg::Cmd(Cmd::Mouse(b)))) if a.kind == input::MouseKind::Move && b.kind == input::MouseKind::Move => {
                        if let Some(p) = &self.page {
                            p.host.ui.borrow_mut().passed(*a);
                        }
                    }
                    _ => self.message(m),
                }
                if self.closing {
                    return;
                }
                got = next;
                if t.elapsed() > Duration::from_millis(30) {
                    if let Some(m) = got.take() {
                        self.message(m);
                    }
                }
            }
            if self.detached && self.page.is_some() {
                return self.retire();
            }
            more = self.step();
            inside::me().inspect(|t| t.sweep());
        }
    }

    /// A removed frame has no event loop of its own. Stop loads and timers, but answer
    /// synchronous requests from a page holding the old window, even during startup.
    fn retire(&mut self) {
        self.halt();
        self.clear_up();
        let Some(p) = &self.page else { return };
        p.host.asks.mute.set(true);
        {
            let mut d = p.host.doc.borrow_mut();
            d.cancel_all();
            d.visible = false;
            d.stage.clear();
        }
        p.host.close();
        self.message(Msg::Bridge);
        while let Ok(m) = self.rx.recv() {
            match m {
                Msg::Bridge => self.message(m),
                Msg::Cmd(Cmd::Close) => break,
                _ => {}
            }
        }
    }

    /// How long the loop may sleep.
    fn wait(&self) -> Duration {
        let long = Duration::from_secs(3600);
        let Some(p) = &self.page else { return long };
        let mut w = if self.slow(p) { self.slow_wait(p) } else { p.host.next_timer(Due::All) }.unwrap_or(long);
        if let Some(t) = self.pack_in(p) {
            w = w.min(t);
        }
        if let Some(t) = p.host.ext.borrow().due() {
            w = w.min(t);
        }
        if let Some(t) = p.host.post_due() {
            w = w.min(t);
        }
        if self.cfg.visible {
            if let Some(f) = self.frame_due(p) {
                w = w.min(f);
            }
            if p.host.doc.borrow().need_film && p.painted {
                w = w.min(FILM.saturating_sub(self.last_film.elapsed()));
            }
            if let Some(t) = p.host.doc.borrow().imgs.next_move().filter(|_| p.painted && self.seen && !self.cfg.privileged) {
                w = w.min(t.saturating_duration_since(Instant::now()));
            }
            if self.blinking(p) {
                w = w.min(BLINK.saturating_sub(self.blink.elapsed()));
            }
        }
        if p.packing {
            w = w.min(Duration::from_millis(10));
        } else if p.unpacked.0 > 0 {
            w = w.min(UNPACKED.saturating_sub(p.unpacked.1.elapsed()));
        }
        if let Some(after) = Self::sweep_after(p).filter(|_| p.host.s.borrow().ready == 3) {
            w = w.min(after.saturating_sub(p.swept.elapsed()).max(Duration::from_millis(50)));
        }
        w
    }
    /// Whether timers run only once a second: in the background, and in frames from other sites that
    /// are out of sight and have been left alone for a while.
    fn slow(&self, p: &Page) -> bool {
        !self.cfg.visible || self.unseen(p)
    }
    fn unseen(&self, p: &Page) -> bool {
        !self.seen && p.foreign && p.loaded.is_some_and(|t| t.max(self.calm.since).elapsed() > Duration::from_secs(5))
    }
    /// Whether most timers run only once a minute. Not if somebody listens, or is connected to
    /// a server that wants to hear from the page, or if it looks out for a window that it has opened.
    fn slower(&self, p: &Page) -> bool {
        !self.cfg.visible && self.calm.since.elapsed() > LONG && !self.needed(p) && !self.far.waits()
    }
    /// Whether somebody listens to the page, or a server wants to hear from it.
    fn needed(&self, p: &Page) -> bool {
        self.media & super::rest::HEARD != 0 || !p.host.sockets.borrow().is_empty() || p.host.peers.any()
    }
    /// How long until a page that nobody sees may run something.
    fn slow_wait(&self, p: &Page) -> Option<Duration> {
        let task = p.host.next_timer(Due::Tasks).map(|n| n.max(self.calm.pause.saturating_duration_since(Instant::now())));
        [task, self.timer_wait(p)].into_iter().flatten().min()
    }
    fn timer_wait(&self, p: &Page) -> Option<Duration> {
        let now = clock();
        let turn = |every: u64, ran: u64| Duration::from_secs((ran / every + 1) * every).saturating_sub(now);
        let one = |which: Due, t: Duration| p.host.next_timer(which).map(|n| n.max(t));
        let (second, hold) = (turn(1, self.calm.ran.0), self.calm.hold.saturating_duration_since(Instant::now()));
        let w = if self.slower(p) { [one(Due::Single, second), one(Due::All, second.max(turn(60, self.calm.ran.1)))].into_iter().flatten().min() } else { one(Due::All, second) };
        w.map(|w| w.max(hold))
    }
    /// Runs what is due while nobody sees the page.
    fn slow_timers(&mut self) {
        let Some(p) = &self.page else { return };
        let (t, zero) = (Instant::now(), |w: Option<Duration>| w.is_some_and(|w| w.is_zero()));
        let run = |which: Due| timed("timers", || p.js.cx.with(|cx| p.host.run_timers(&cx, which)));
        if zero(self.timer_wait(p)) {
            let sec = clock().as_secs();
            let all = !self.slower(p) || sec / 60 > self.calm.ran.1 / 60;
            if !run(if all { Due::All } else { Due::Single }) {
                self.calm.ran = (sec, if all { sec } else { self.calm.ran.1 });
            }
            // Not more than a hundredth of a processor, except for pages that are connected.
            if !self.needed(p) && p.loaded.is_some() && self.calm.since.elapsed() > Duration::from_secs(10) {
                self.calm.hold = Instant::now() + (t.elapsed() * 100).min(Duration::from_secs(60));
            }
        } else if t >= self.calm.pause && zero(p.host.next_timer(Due::Tasks)) {
            run(Due::Tasks);
            // Whole frameworks run on messages to themselves: half a processor while the page comes
            // into being, then a quarter for a while.
            let (took, needed) = (t.elapsed(), self.needed(p));
            let young = p.loaded.is_none_or(|t| t.elapsed() < Duration::from_secs(30));
            self.calm.spent = if young { Duration::ZERO } else { self.calm.spent.saturating_sub((t - self.calm.pause) / 50) + took };
            let share = if young { 1 } else if needed || self.calm.spent < Duration::from_secs(2) { 3 } else { 100 };
            self.calm.pause = Instant::now() + took * share;
        }
    }
    /// How long until a page in the background gives back memory, if it has not yet.
    fn pack_in(&self, p: &Page) -> Option<Duration> {
        if self.cfg.visible || p.host.s.borrow().ready < 3 {
            return None;
        }
        let since = p.loaded.unwrap_or_else(Instant::now).max(self.calm.since);
        PACK.get(self.calm.packed).map(|t| t.saturating_sub(since.elapsed()))
    }
    fn pack(&mut self) {
        if self.page.as_ref().and_then(|p| self.pack_in(p)).is_some_and(|t| t.is_zero()) {
            self.calm.packed += 1;
            timed("pack", || self.shed());
            super::storage::save();
        }
    }
    /// Gives back memory that the page can do without.
    fn shed(&mut self) {
        if let Some(p) = &mut self.page {
            let mut d = p.host.doc.borrow_mut();
            d.rest(false);
            if !d.visible {
                // Decoded pictures come back when the tab is shown again.
                d.imgs.drop_pixels();
                d.fonts.drop_glyphs();
            }
            drop(d);
            p.host.arm();
            if !p.js.cx.with(|cx| p.host.sweep(&cx)) {
                p.js.rt.run_gc();
            }
            p.js.cx.with(|cx| {
                super::compile::rest_functions(&cx);
                super::compile::pack_texts(&cx, usize::MAX);
                super::compile::trim(&cx);
            });
            crate::css::parse::pack_texts();
            p.swept_now();
            (p.swept, p.tidy) = (Instant::now(), true);
            super::worker::tell(&p.host, &Cmd::Trim);
        }
        super::trim_heap();
    }
    fn blinking(&self, p: &Page) -> bool {
        let d = p.host.doc.borrow();
        self.focused && d.typing() && (self.blinks < BLINKS || !d.caret_on)
    }
    /// Time until the next frame, if one is needed.
    fn frame_due(&self, p: &Page) -> Option<Duration> {
        let gap = self.frame_gap(p)?;
        if !p.painted && !self.may_paint(p, &p.host.doc.borrow()) {
            return Some(Duration::from_millis(100));
        }
        Some(gap.saturating_sub(self.beat.elapsed()))
    }
    /// Time between the last frame and the next.
    fn frame_gap(&self, p: &Page) -> Option<Duration> {
        self.usual_gap(p).map(|t| if self.seen { t } else { t.max(Duration::from_millis(if self.unseen(p) { 1000 } else { 100 })) })
    }
    fn usual_gap(&self, p: &Page) -> Option<Duration> {
        let d = p.host.doc.borrow();
        // Animations that nobody can see, usually further down the page, run slower.
        // Beside a film they may be waiting for its next words.
        let film = self.still > 100 && super::media::watched(&p.host);
        let pace = |t: Duration| t.max(Duration::from_millis(match self.still {
            0..=30 => 0,
            31..=100 => 100,
            _ if film => 100,
            101..=340 => 250,
            _ => 1000,
        }));
        Some(if d.wants_frame() || p.media || p.resized {
            // While a page loads, costly frames would mostly hold up the scripts that change it again.
            let (loading, touched) = (p.painted && p.host.s.borrow().ready < 3, p.host.ui.borrow().last_input.is_some_and(|t| t.elapsed() < Duration::from_secs(1)));
            if loading && !touched { FRAME.max(self.cost * if p.host.s.borrow().raf { 1 } else { 3 }).min(Duration::from_millis(700)) } else { FRAME }
        } else if p.host.s.borrow().raf {
            pace(FRAME)
        } else if d.animating() {
            pace(Duration::from_secs_f64(d.frame_interval().max(0.0166)))
        } else {
            return p.host.ui.borrow().look_in().map(|_| Duration::from_millis(100));
        })
    }
    /// The first paint waits for stylesheets, but not forever.
    fn may_paint(&self, p: &Page, d: &Doc) -> bool {
        // The browser's own pages are made by their scripts, which are there at once.
        let whole = d.url.scheme != "graviton" || p.host.s.borrow().ready > 0;
        whole && d.d.body() != 0 && !p.host.blank(d) && !d.sheets_pending() || p.since.elapsed() > Duration::from_secs(4)
    }

    // ---------------------------------------------------------------- one turn

    fn step(&mut self) -> bool {
        let mut more = false;
        let slow = self.page.as_ref().is_some_and(|p| self.slow(p));
        if let Some(p) = &self.page {
            let h = &p.host;
            let timers = !slow && h.next_timer(Due::All).is_some_and(|t| t.is_zero());
            timed("extensions", || super::ext::run(&p.js));
            more = p.js.cx.with(|cx| {
                h.arm();
                super::frame_doc::pump(&cx, h);
                timed("answers", || h.deliver(&cx));
                let more = h.progress(&cx);
                if timers {
                    timed("timers", || h.run_timers(&cx, Due::All));
                }
                more || h.chose() || h.waits() || h.breached()
            });
            if h.s.borrow().ready == 3 {
                self.page.as_mut().unwrap().loaded.get_or_insert_with(Instant::now);
            }
        }
        if slow {
            self.slow_timers();
            self.pack();
        }
        if !self.early.is_empty() && self.listening() {
            std::mem::take(&mut self.early).into_iter().for_each(|c| self.command(c));
        }
        timed("tidy", || self.tidy());
        if self.cfg.visible {
            if let Some(p) = self.page.as_ref().filter(|p| p.painted && self.seen && !self.cfg.privileged) {
                let mut d = p.host.doc.borrow_mut();
                if d.imgs.next_move().is_some_and(|t| t <= Instant::now()) {
                    d.move_pictures();
                }
            }
            let (t, before) = (Instant::now(), self.last_frame);
            self.frame();
            if self.last_frame != before {
                self.cost = t.elapsed();
            }
        }
        self.films();
        if let Some(p) = &mut self.page {
            let busy = p.host.doc.borrow().fonts_busy();
            if busy != p.fonts {
                p.fonts = busy;
                let h = &p.host;
                p.js.cx.with(|cx| {
                    h.arm();
                    h.worlds.each(&cx, |cx| _ = call::<_, ()>(cx, h, "fonts", (busy,)));
                    js::checkpoint(&cx, h);
                });
            }
        }
        if let Some(p) = &self.page {
            frames::look(&p.host);
            if p.host.frames.borrow().crowded() {
                p.js.rt.run_gc();
                p.js.cx.with(|cx| {
                    p.host.arm();
                    js::checkpoint(&cx, &p.host);
                });
                p.host.frames.borrow_mut().counted();
            }
        }
        // Going through a long text for every frame would cost something.
        let look = !self.cfg.visible || self.looked.elapsed() > Duration::from_secs(1);
        if look {
            self.looked = Instant::now();
        }
        let media = self.page.as_ref().map_or(0, |p| super::media::kinds(&p.host) | if look { super::rest::typed(&p.host) } else { self.media & super::rest::TYPED } | super::rest::guards(&p.host));
        if media != std::mem::replace(&mut self.media, media) {
            (self.out)(Out::Media(media));
        }
        // After everything that runs script, so that nothing it asked for waits for the next turn.
        self.requests();
        self.labels();
        // A new address for a video, or a picture that is here already. Nothing else may follow.
        more |= self.page.as_ref().is_some_and(|p| { let d = p.host.doc.borrow(); !d.media.is_empty() || !slow && !d.img_events.is_empty() });
        more && !self.closing
    }

    /// Whether the page's own scripts have run.
    fn listening(&self) -> bool {
        self.page.as_ref().is_some_and(|p| !p.first && p.host.s.borrow().ready >= 2)
    }

    /// Navigation and history changes requested by script or default actions.
    fn requests(&mut self) {
        let Some(p) = &self.page else { return };
        let (nav, go, reload, close, pushes) = {
            let mut s = p.host.s.borrow_mut();
            (s.nav.take(), std::mem::take(&mut s.go), std::mem::take(&mut s.reload), s.close, std::mem::take(&mut s.pushes))
        };
        // Whether the user has clicked on a link to where the page goes now, see `input::follow`.
        let clicked = p.host.ui.borrow_mut().clicked.take().is_some_and(|u| nav.as_ref().is_some_and(|n| n.url == u));
        let doc = p.doc;
        for super::host::Push { url, replace, state, scroll } in pushes {
            // The places that script adds are of its own page. What stands in the history is asked for again as if
            // the user had typed it, so nothing else gets in, and the page is told how long the history really is.
            if !self.here(&url) {
                self.nav_state();
                continue;
            }
            if replace || self.hist.is_empty() {
                if let Some(e) = self.hist.get_mut(self.at) {
                    (e.url, e.state) = (url.clone(), state);
                }
            } else {
                // As it was then: many scroll to the top right after this.
                if let Some(e) = self.hist.get_mut(self.at) {
                    e.scroll = scroll;
                }
                let rules = self.rules_here();
                self.hist.truncate(self.at + 1);
                self.push(Entry { url: url.clone(), title: String::new(), state, doc, scroll: (0., 0.), post: None, rules });
            }
            self.moved(&url);
            (self.out)(Out::Url(url));
            self.nav_state();
        }
        if close {
            (self.out)(Out::Closed);
        }
        if let Some(n) = nav {
            let to = n.target.to_ascii_lowercase();
            let framed = self.cfg.within.is_some();
            if self.page.as_ref().is_some_and(|p| frames::go_named(&p.host, &n)) {
            } else if framed && matches!(to.as_str(), "_top" | "_parent") {
                if let Some(p) = &self.page {
                    frames::leave_to(&p.host, n, to == "_top");
                }
            } else if self.page.as_ref().is_some_and(|p| frames::is_name(&p.host, &n.target)) {
                self.navigate(n, How::Push, By::Page(false));
            } else if !to.is_empty() && !to.starts_with('_') && self.page.as_ref().is_some_and(|p| frames::kin(&p.host) && p.host.allow.get().is_none()) {
                // Not out of a sandbox: what is in one does not send the frames beside it anywhere.
                let by = self.page.as_ref().map(|p| p.host.site());
                self.pass_on(Box::new(n), false, by);
            } else if !matches!(to.as_str(), "" | "_self" | "_top" | "_parent") {
                let way = windows::Way { link: !to.starts_with('_'), quiet: false, asked: false };
                if let Some(p) = &self.page {
                    windows::open(&p.host, n, way);
                }
            } else {
                // Redirects during load do not leave an entry behind.
                let how = if n.replace || self.page.as_ref().is_some_and(|p| p.host.hasty()) { How::Replace } else { How::Push };
                self.navigate(n, how, By::Page(clicked));
            }
        }
        if reload {
            self.reload(false, true);
        }
        go.into_iter().for_each(|n| self.go(n));
    }
    /// Whether an address is at the place where the page stands in the history: only such a one is added to it
    /// without a load, whatever the document says its own address is.
    fn here(&self, url: &str) -> bool {
        self.hist.get(self.at).is_some_and(|e| same_place(&e.url, url))
    }
    /// Passes on to the page around what a frame wants of it, and notes for whom, see `SENDERS`.
    fn pass_on(&self, nav: Box<Nav>, top: bool, by: Option<Url>) {
        if self.cfg.within.is_some() {
            senders(|s| s.entry(self.win).or_default().push_back(by));
        }
        (self.out)(Out::Leave { nav, top });
    }

    fn labels(&mut self) {
        let Some(p) = &mut self.page else { return };
        let (title, icon, done) = {
            let d = p.host.doc.borrow();
            (d.title(), d.icon.clone(), p.host.s.borrow().ready >= 2)
        };
        if title != p.title {
            p.title = title.clone();
            if let Some(e) = self.hist.get_mut(self.at) {
                e.title = title.clone();
            }
            (self.out)(Out::Title(title));
        }
        if done && !self.cfg.privileged && self.cfg.within.is_none() {
            let icon = icon.or_else(|| p.host.doc.borrow().url.join("/favicon.ico").filter(|u| u.is_http()).map(|u| u.to_string()));
            if icon != p.icon {
                p.icon = icon.clone();
                if let Some(u) = icon {
                    p.host.doc.borrow_mut().get(&u, Kind::Image, Want::Icon);
                }
            }
        }
    }

    fn report_memory(&mut self) {
        let n = self.costs.len().max(1);
        if self.costs.len() > 1 {
            let col = |i: usize| {
                let mut v: Vec<f32> = self.costs.iter().skip(1).map(|c| c.0[i]).collect();
                v.sort_by(f32::total_cmp);
                format!("{:.1}/{:.1}", v[v.len() / 2], v[v.len() * 95 / 100])
            };
            eprintln!("{} frames, median/95% ms: interval {}, events {}, layout {}, diff {}, draw {}; {} kpx each", n, col(0), col(1), col(2), col(3), col(4), self.costs.iter().map(|c| c.1).sum::<usize>() / n / 1000);
        }
        self.costs.clear();
        let moves = self.page.as_ref().map(|p| std::mem::take(&mut p.host.doc.borrow().stage.lock().moves));
        if let Some((n, t)) = moves.filter(|f| f.0 > 0) {
            eprintln!("{n} changes of moving pictures, {:.2} ms each", t.as_secs_f32() * 1e3 / n as f32);
        }
        let films = self.page.as_ref().map(|p| std::mem::take(&mut p.host.doc.borrow().stage.lock().count));
        if let Some((n, t)) = films.filter(|f| f.0 > 0) {
            eprintln!("{n} pictures of videos, {:.2} ms each", t.as_secs_f32() * 1e3 / n as f32);
        }
        let mb = |n: usize| n as f32 / (1 << 20) as f32;
        let (used, free, mapped) = super::heap_use();
        eprintln!("heap: {:.1} MB in use, {:.1} free, {:.1} mapped; network cache {:.1}", mb(used), mb(free), mb(mapped), mb(crate::net::net().cache.bytes()));
        let Some(p) = &self.page else { return };
        let u = p.js.rt.memory_usage();
        let (parts, texts, code) = p.js.cx.with(|cx| (super::compile::heap_parts(&cx), super::compile::text_bytes(&cx), super::compile::code_bytes(&cx)));
        let mut rest = u.malloc_size as usize - texts;
        let counted = ["objects", "arrays", "functions", "others", "variables", "shapes", "codes"].iter().zip(parts).map(|(name, [n, size])| (format!("{n} {name}"), size));
        let sized = [("codes at rest", code as i64), ("properties", u.prop_size), ("elements", u.fast_array_elements * 8), ("strings", u.str_size), ("atoms", u.atom_size)].map(|(name, size)| (name.to_string(), size as usize));
        let l: Vec<_> = counted.chain(sized).map(|(name, size)| (rest = rest.saturating_sub(size), format!("{name} {:.1}", mb(size))).1).collect();
        eprintln!("  scripts {:.1} MB: {}, texts {:.1}, rest {:.1}", mb(u.malloc_size as usize), l.join(", "), mb(texts), mb(rest));
        eprintln!("  {}", p.host.doc.borrow().memory());
    }

    /// How long after the last sweep the next one is due, if there is anything new to sweep.
    /// A sweep includes a full garbage collection, so it may take a fortieth of the time at most.
    fn sweep_after(p: &Page) -> Option<Duration> {
        let (new, d) = (p.host.s.borrow().orphans.len().saturating_sub(p.kept), p.host.doc.borrow());
        let few = new < 2000 && d.d.nodes.len() - d.d.free.len() < p.nodes + 2000;
        match new {
            0 if p.tidy => None,
            20_001.. => Some(Duration::from_secs(1).max(p.sweeping * 10)),
            // There is no hurry in the background, or for the few that a clock takes.
            _ if p.tidy && (few || !d.visible) => Some(Duration::from_secs(60).max(p.sweeping * 40)),
            _ => Some(Duration::from_secs(if p.tidy { 8 } else { 4 }).max(p.sweeping * 40)),
        }
    }

    /// Frees detached nodes now and then, and gives memory back to the system.
    fn tidy(&mut self) {
        let still = self.last_frame.elapsed() > Duration::from_secs(3);
        let Some(p) = &mut self.page else { return };
        let n = p.js.cx.with(|cx| super::compile::unpacked_bytes(&cx));
        if n != p.unpacked.0 {
            p.unpacked = (n, Instant::now());
        }
        p.packing |= n > 0 && p.unpacked.1.elapsed() >= UNPACKED;
        if p.packing {
            // Bit by bit, as a page can have large scripts of its own.
            p.packing = p.js.cx.with(|cx| {
                let more = super::compile::pack_texts(&cx, 512 << 10);
                if !more {
                    super::compile::trim(&cx);
                }
                more
            });
            if !p.packing {
                // What did not go, or comes back at once, has to wait as well.
                p.unpacked = (0, Instant::now());
                self.trimmed.run();
            }
        }
        let (n, loaded) = (p.host.s.borrow().orphans.len(), p.host.s.borrow().ready == 3);
        if !loaded || Self::sweep_after(p).is_none_or(|after| p.swept.elapsed() < after) {
            return;
        }
        p.swept = Instant::now();
        if still {
            p.host.doc.borrow_mut().rest(true);
        }
        let first = !std::mem::replace(&mut p.tidy, true);
        if n > 0 {
            // Must not be cut short: it takes wrappers away and gives those in use back.
            p.host.arm();
            p.js.cx.with(|cx| p.host.sweep(&cx));
            p.swept_now();
            p.sweeping = p.swept.elapsed();
        } else if first {
            p.js.rt.run_gc();
        }
        p.js.cx.with(|cx| {
            super::compile::rest_functions(&cx);
            if first {
                // Most of what has run so far was only needed to load the page.
                super::compile::rest_functions(&cx);
            }
        });
        p.packing = true;
        crate::css::parse::pack_texts();
        if first {
            super::storage::save();
        }
        if first {
            self.trimmed.at = None;
        }
    }

    fn frame(&mut self) {
        let Some(p) = &mut self.page else { return };
        if self.focused && self.blink.elapsed() >= BLINK {
            self.blink = Instant::now();
            let mut d = p.host.doc.borrow_mut();
            if d.typing() && (self.blinks < BLINKS || !d.caret_on) {
                self.blinks += 1;
                d.caret_on = !d.caret_on;
                d.need_paint = true;
            }
        }
        let p = self.page.as_ref().unwrap();
        if !self.frame_due(p).is_some_and(|d| d.is_zero()) || !p.painted && !self.may_paint(p, &p.host.doc.borrow()) {
            return;
        }
        let since = self.last_frame.elapsed();
        self.last_frame = Instant::now();
        let due = self.beat + self.frame_gap(p).unwrap_or_default();
        self.beat = if due.elapsed() < Duration::from_millis(5) { due } else { self.last_frame };
        let p = self.page.as_mut().unwrap();
        let h = p.host.clone();
        let (media, resized) = (std::mem::take(&mut p.media), std::mem::take(&mut p.resized));
        timed("frame events", || p.js.cx.with(|cx| Self::frame_events(&cx, &h, media, resized)));
        let events = self.last_frame.elapsed();
        let mut d = h.doc.borrow_mut();
        if let Some((x, y)) = p.restore {
            let ready = h.s.borrow().ready;
            if ready > 0 {
                d.set_scroll(0, x, y);
                if (d.scroll(0).1 - y).abs() < 2. || ready == 3 {
                    p.restore = None;
                }
            }
        }
        {
            let mut s = h.s.borrow_mut();
            for (n, c) in s.canvases.iter_mut() {
                if std::mem::take(&mut c.dirty) && d.d.connected(*n) {
                    let (w, k) = (c.c.bm.w as f32, c.c.bm.h as f32);
                    d.imgs.canvas.insert(*n, (Arc::new(c.c.bm.clone()), (w, k)));
                    d.need_paint = true;
                }
            }
        }
        if self.fit.is_some() && !d.l.fit {
            (d.l.fit, d.d.relayout) = (true, true);
        }
        d.flush();
        if self.fit.is_some_and(|s| s != d.l.needs) {
            // Before the picture, which may be of the wrong size.
            self.fit = Some(d.l.needs);
            (self.out)(Out::Size(d.l.needs.0, d.l.needs.1));
        }
        let layout = self.last_frame.elapsed();
        // What scripts of the page want to know about that.
        let (tx, gen) = (self.tx.clone(), p.doc);
        let tell = |seen| if h.clock.painted(seen) { drop(tx.send(Msg::Timed { gen })) };
        if !d.need_paint {
            self.still += 1;
            return tell((false, false));
        }
        p.painted = true;
        let (ui, k) = (h.ui.borrow(), d.scale);
        let geo = if self.cfg.privileged { overlays(&d) } else { (None, vec![], 0.) };
        let (out, last) = (&self.out, &mut self.geo);
        let open = self.cfg.privileged.then(|| super::Open::new(last, &geo, d.pixels(), k, self.bare));
        let (mut still, mut px) = (true, 0);
        let extra = |c: &mut Canvas, fonts: &mut Fonts| {
            if let Some(pop) = &ui.popup {
                pop.paint(c, fonts, k);
            }
        };
        timed("paint", || d.paint(&extra, open.as_ref(), &mut |Painted { size, film, full, moved, parts }| {
            still = parts.is_empty() && moved.is_none();
            px = parts.iter().map(|p| p.bm.px.len()).sum();
            // The shell waits for a full one even if nothing is on it.
            if !still || full || geo != *last {
                *last = geo.clone();
                let (hole, over, dim) = geo.clone();
                out(Out::Frame(Frame { size, full, moved, parts, hole, over, dim, film }));
            }
        }));
        tell(d.first);
        let (rec, all) = (d.recorded.saturating_duration_since(self.last_frame), self.last_frame.elapsed());
        drop(d);
        let ms = |d: Duration| d.as_secs_f32() * 1e3;
        self.costs.push_back(Cost([ms(since), ms(events), ms(layout - events), ms(rec.saturating_sub(layout)), ms(all.saturating_sub(rec))], px));
        self.costs.truncate(600);
        self.still = if still { self.still + 1 } else { 0 };
        drop(ui);
        if !still {
            h.ui.borrow_mut().stale = true;
        }
    }

    /// Shows new pictures of videos, and tells the players what can be seen.
    fn films(&mut self) {
        let Some(p) = &self.page else { return };
        let h = &p.host;
        for n in super::media::look(h, self.cfg.visible) {
            p.js.cx.with(|cx| {
                h.arm();
                call::<_, ()>(&cx, h, "mediaEvent", (n, "gone", 0., ""));
                js::checkpoint(&cx, h);
            });
        }
        let mut d = h.doc.borrow_mut();
        // A frame of the whole page is about to come and brings them along.
        if !d.need_film || !self.cfg.visible || !p.painted || d.wants_frame() || self.last_film.elapsed() < FILM {
            return;
        }
        self.last_film = Instant::now();
        d.need_film = false;
        let all = d.imgs.film.values().filter(|f| f.seen).all(|f| f.newest().is_none_or(|n| d.stage.show_late(f.no, &n)));
        d.need_paint |= !all;
    }

    fn frame_events(cx: &Ctx, h: &Host, media: bool, resized: bool) {
        h.arm();
        let now = h.now();
        let (scrolls, ends, anims) = {
            let mut d = h.doc.borrow_mut();
            d.flush_style();
            d.tick(now / 1000.);
            (std::mem::take(&mut d.scroll_events), std::mem::take(&mut d.scroll_ends), std::mem::take(&mut d.st.events))
        };
        if resized {
            fire(cx, h, -1, "UIEvent", "resize", false, false, None);
        }
        if media {
            h.worlds.each(cx, |cx| _ = call::<_, ()>(cx, h, "media", ()));
        }
        let lost = {
            let d = h.doc.borrow();
            d.d.full.iter().any(|&n| d.d.el(n).is_none() || !d.d.connected(n))
        };
        if lost {
            call::<_, ()>(cx, h, "fullLost", ());
        }
        let moved = !scrolls.is_empty();
        for (n, what) in scrolls.into_iter().map(|n| (n, "scroll")).chain(ends.into_iter().map(|n| (n, "scrollend"))) {
            let (root, doc) = {
                let d = h.doc.borrow();
                (n == d.d.html(), d.d.root)
            };
            fire(cx, h, if root { doc } else { n } as i64, "Event", what, root, false, None);
        }
        for e in anims {
            if h.doc.borrow().d.el(e.node).is_none() {
                continue;
            }
            if e.id == 0 {
                if !e.kind.ends_with("end") && !e.kind.ends_with("cancel") && !h.s.borrow().listens.contains(e.kind) {
                    continue;
                }
                let o = rquickjs::Object::new(cx.clone()).unwrap();
                let tr = e.kind.starts_with("transition");
                let _ = o.set(if tr { "propertyName" } else { "animationName" }, e.name.as_str());
                let _ = o.set("elapsedTime", e.elapsed);
                let _ = o.set("no", e.no);
                let _ = o.set("pseudoElement", e.pseudo.map_or(String::new(), |p| format!("::{}", format!("{p:?}").to_lowercase())));
                fire(cx, h, e.node as i64, if tr { "TransitionEvent" } else { "AnimationEvent" }, e.kind, true, false, Some(o));
            } else {
                h.worlds.each(cx, |cx| _ = call::<_, ()>(cx, h, "anim", (e.id,)));
                js::checkpoint(cx, h);
            }
        }
        if std::mem::take(&mut h.s.borrow_mut().raf) {
            h.worlds.each(cx, |cx| {
                if call::<_, bool>(cx, h, "raf", (now,)) == Some(true) {
                    h.s.borrow_mut().raf = true;
                }
            });
            js::checkpoint(cx, h);
        }
        if std::mem::take(&mut h.s.borrow_mut().show) {
            h.worlds.each(cx, |cx| _ = call::<_, ()>(cx, h, "glShow", ()));
        }
        for _ in 0..4 {
            // Boxes only move when something needs painting: frames without that have nothing to observe.
            let same = {
                let mut d = h.doc.borrow_mut();
                d.flush();
                !d.need_paint && !d.animating() && !moved && !resized
            };
            if !std::mem::take(&mut h.s.borrow_mut().watch) && same {
                break;
            }
            let mut more = false;
            h.worlds.each(cx, |cx| more |= call::<_, bool>(cx, h, "observe", ()) == Some(true));
            if !more {
                break;
            }
            js::checkpoint(cx, h);
        }
        h.doc.borrow_mut().l.settled();
        input::auto_focus(cx, h);
        input::fix_focus(cx, h);
        // Content that moved under a still pointer gets hover updates.
        if moved || h.ui.borrow().look_in().is_some_and(|t| t.is_zero()) {
            let (x, y) = h.ui.borrow().at;
            if x >= 0. {
                let t = {
                    let mut d = h.doc.borrow_mut();
                    d.flush();
                    let b = d.l.hit(&d.d, x, y);
                    d.l.owner(&d.d, b)
                };
                input::hover(cx, h, t);
            }
        }
    }

    // ---------------------------------------------------------------- messages

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Cmd(c) => self.command(c),
            // Whoever asks until then gets the empty page, however fast the server is, see `stand_in`.
            Msg::Net { gen: 0, id, .. } if self.fresh && self.load.as_ref().is_some_and(|l| l.id == id && l.is_http()) => self.held = Some(m),
            Msg::Net { gen: 0, id, res } => {
                let _ = self.away.compare_exchange(1, 0, Ordering::SeqCst, Ordering::SeqCst);
                self.taken();
                if self.load.as_ref().is_some_and(|l| l.id == id) {
                    let l = self.load.take().unwrap();
                    if let Some(saved) = res.as_ref().err().filter(|e| *e == ELSEWHERE || *e == SAVED).map(|e| e == SAVED) {
                        // This one stays until that is there, and has nothing to do with it any more.
                        (self.ahead, self.spare) = (None, None);
                        (self.out)(Out::Url(self.hist.get(self.at).map(|e| e.url.clone()).unwrap_or_default()));
                        (self.out)(Out::Loading(false));
                        return if saved { self.saved() };
                    }
                    timed("new page", || self.commit(l, res));
                }
            }
            Msg::Part { gen, .. } | Msg::Socket { gen, .. } | Msg::Rtc { gen, .. } | Msg::Worker { gen, .. } | Msg::Port { gen, .. } | Msg::Timed { gen } | Msg::Sound { gen } | Msg::Stored { gen, .. } | Msg::Cast { gen, .. } | Msg::Crypto { gen, .. } | Msg::Idb { gen, .. } | Msg::Own { gen, .. } | Msg::Wished { gen, .. } | Msg::Served { gen, .. } | Msg::Files { gen, .. } | Msg::Ext { gen, .. } => self.arrived(gen, m),
            Msg::Net { gen, id, .. } if self.page.as_ref().is_some_and(|p| matches!(p.host.doc.borrow().wants.get(&id), Some((Want::Js(_), _)))) => self.arrived(gen, m),
            Msg::Net { gen, id, res } => {
                let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) else { return };
                let h = &p.host;
                let Some((w, _)) = h.doc.borrow_mut().wants.remove(&id) else { return };
                let res = h.doc.borrow_mut().answered(id, res, super::serve::led);
                let body = |r: Result<Response, String>| r.ok().filter(|r| r.status < 400);
                match w {
                    Want::Sheet(n, how, sums) => {
                        let e = h.doc.borrow_mut().sheet_done(n, how.as_deref(), &sums, res);
                        e.into_iter().for_each(|e| h.log("error", e));
                    }
                    Want::Import(u, layer) => h.doc.borrow_mut().import_done(u, layer, res),
                    // Some servers send a picture that says "not found", with that status.
                    Want::Image(u) => {
                        let mut d = h.doc.borrow_mut();
                        if let Some(i) = d.imgs.map.get_mut(&u) {
                            i.off = matches!(&res, Err(e) if e == BLOCKED);
                        }
                        d.image_done(&u, res.ok());
                    }
                    Want::Font(u) => {
                        let page = h.site();
                        let may = |r: &Response| super::serve::open(r).unwrap_or_else(|| !r.url.is_http() || super::fetch::same(&page, &r.url) || super::fetch::allowed(r, &page.origin(), false));
                        let f = body(res).filter(may).and_then(|r| crate::gfx::woff::to_sfnt(&r.body));
                        h.doc.borrow_mut().font_done(&u, f)
                    }
                    Want::Icon => {
                        if let Some(r) = body(res) {
                            if let Some(png) = crate::gfx::image::icon_png(&r.body, 32) {
                                (self.out)(Out::Favicon(format!("data:image/png;base64,{}", js::base64(&png))));
                            }
                        }
                    }
                    Want::Ahead(n, k, sums) => h.doc.borrow_mut().ahead_done(n, k, &sums, res),
                    Want::Js(_) | Want::Module(_) => {}
                }
            }
            Msg::Script { gen, id, res } => {
                if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
                    script_came(&p.host, id, res);
                }
            }
            Msg::More { gen } => {
                if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
                    p.host.more_text();
                    p.host.doc.borrow().early.iter().for_each(|e| films(e));
                }
            }
            Msg::Post(_) => {}
            Msg::Detached => {
                self.detached = true;
                // Nothing comes any more, and what is there is no document of the site now.
                if let Some(l) = self.load.take() {
                    l.stop.store(true, Ordering::Relaxed);
                    l.seat.iter().for_each(|s| s.leave());
                }
                if let Some(p) = &self.page {
                    p.host.aloud.end_all();
                    p.host.doc.borrow().seat.iter().for_each(|s| s.leave());
                }
            }
            Msg::Bridge => {
                self.stand_in();
                if let Some(p) = &self.page {
                    p.js.cx.with(|cx| {
                        p.host.arm();
                        super::frame_doc::pump(&cx, &p.host);
                        js::checkpoint(&cx, &p.host);
                    });
                }
                self.taken();
            }
            // Of a frame that may not be there any more.
            Msg::Kid { ev: ev @ Out::Wish { what: Wish::End, .. }, .. } => (self.out)(ev),
            Msg::Kid { gen, node, win, ev } => {
                // Who has asked, if a frame wants this page to go somewhere: one for each such message, see `SENDERS`.
                let by = if matches!(ev, Out::Leave { .. }) { senders(|s| s.get_mut(&win).and_then(|q| q.pop_front())).flatten() } else { None };
                let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) else { return };
                if p.host.frames.borrow().kids.get(&node).is_none_or(|k| k.win != win) {
                    return;
                }
                match ev {
                    Out::Leave { nav, top: true } if self.cfg.within.is_some() => self.pass_on(nav, true, by),
                    // For a frame with that name here or further out, or a new tab.
                    Out::Leave { nav, .. } if !nav.target.is_empty() && !nav.target.starts_with('_') => {
                        if frames::go_named(&p.host, &nav) {
                        } else if frames::kin(&p.host) {
                            self.pass_on(nav, false, by);
                        } else {
                            windows::open(&p.host, *nav, windows::Way { link: true, quiet: false, asked: false });
                        }
                    }
                    // The frame asks, and not this page: its cookies for others do not go along.
                    Out::Leave { nav, .. } => self.navigate(Nav { target: String::new(), ..*nav }, How::Push, By::Frame(by)),
                    ev => p.js.cx.with(|cx| {
                        frames::news(&cx, &p.host, node, win, ev);
                        js::checkpoint(&cx, &p.host);
                    }),
                }
            }
            Msg::Mail { from, origin, to, data } => {
                if let Some(p) = &self.page {
                    p.js.cx.with(|cx| {
                        frames::mail_came(&cx, &p.host, from, origin, &to, &data);
                        js::checkpoint(&cx, &p.host);
                    });
                }
            }
            Msg::Media { gen, node, no, ev } => {
                if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
                    p.js.cx.with(|cx| {
                        p.host.arm();
                        super::media::event(&cx, &p.host, node, no, ev);
                        js::checkpoint(&cx, &p.host);
                    });
                }
            }
            Msg::Decoded { gen, url, w, h, bm } => {
                if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
                    let mut d = p.host.doc.borrow_mut();
                    d.imgs.decoded(&url, w, h, bm);
                    d.need_paint = true;
                }
            }
            Msg::Moved { gen, done } => {
                if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
                    let mut d = p.host.doc.borrow_mut();
                    d.need_paint |= d.imgs.came(done);
                    d.need_paint |= d.visible && d.imgs.look_ahead();
                }
            }
        }
    }

    fn arrived(&self, gen: u32, m: Msg) {
        if let Some(p) = self.page.as_ref().filter(|p| p.doc == gen) {
            p.js.cx.with(|cx| super::worker::arrived(&cx, &p.host, m));
        }
    }

    /// The page went out of sight, or came back.
    fn rest_from_now(&mut self) {
        let sec = clock().as_secs();
        self.calm = Calm { since: Instant::now(), ran: (sec, sec), hold: Instant::now(), pause: Instant::now(), spent: Duration::ZERO, packed: 0 };
    }

    fn env(&self) -> crate::css::cascade::Env {
        env_for(self.cfg.w, self.cfg.h, self.cfg.scale, self.cfg.look.dark)
    }

    fn command(&mut self, c: Cmd) {
        if let Cmd::Ext { end, text } = c {
            return super::ext::pass(end, text);
        }
        if let Cmd::Inject(s) = c {
            return match self.page.as_ref().filter(|p| !p.first) {
                Some(p) => super::ext::inject(&p.js, *s),
                None => (self.out)(Out::Ran { no: s.no, frame: 0, kids: 0, what: None }),
            };
        }
        if let Cmd::Kin { win, .. } | Cmd::Said { win, .. } = c {
            if win != 0 && win != self.win {
                return frames::tell_window(win, c);
            }
            return windows::told(self.page.as_ref(), &self.far, &self.out, c);
        }
        self.still = 0;
        if let Cmd::Mouse(m) = &c {
            self.pointer = if m.kind == input::MouseKind::Leave { (-1., -1.) } else { (m.x, m.y) };
        }
        if leaves(&c) && self.away.swap(0, Ordering::SeqCst) != 0 && self.stop.swap(false, Ordering::SeqCst) {
            // It would do that again.
            self.page.iter().for_each(|p| p.host.limit.set(FAREWELL));
        }
        if matches!(c, Cmd::Emit { .. }) && !self.listening() {
            return self.early.push(c);
        }
        match c {
            Cmd::Navigate(url) => return self.navigate(Nav { url, ..Default::default() }, How::Push, By::User),
            Cmd::Reload(hard) => return self.reload(hard, false),
            Cmd::Open(o) => return self.open(*o),
            Cmd::Come => {
                self.fresh = false;
                return self.held.take().into_iter().for_each(|m| self.message(m));
            }
            Cmd::Seen(on) => {
                self.seen = on;
                self.rest_from_now();
                if let Some(p) = &self.page {
                    p.host.frames.borrow_mut().hidden = !on;
                }
                return;
            }
            Cmd::Ground(dark) => {
                let Some(w) = &self.cfg.within else { return };
                w.dark.store(dark, Ordering::Relaxed);
                if let Some(p) = &self.page {
                    let mut d = p.host.doc.borrow_mut();
                    (d.framed, d.need_paint) = (Some(dark), true);
                }
                return;
            }
            Cmd::Go(n) => return self.go(n),
            Cmd::Around(before, after) => {
                self.cfg.around = (before, after);
                return self.nav_state();
            }
            Cmd::Stop => {
                self.halt();
                if let Some(p) = &self.page {
                    p.host.doc.borrow_mut().cancel_all();
                    p.host.no_more_text();
                }
                self.no_refresh();
                return;
            }
            Cmd::Close => {
                // Frames that are taken out of a page do not hear it.
                if self.cfg.within.is_none() {
                    self.warn();
                }
                self.load.iter().flat_map(|l| &l.seat).for_each(|s| s.leave());
                self.leave();
                self.closing = true;
                return;
            }
            Cmd::Resize { w, h, scale, outer } => {
                if outer != self.cfg.outer {
                    self.cfg.outer = outer;
                    self.page.iter().for_each(|p| frames::resized(&p.host, outer));
                }
                if (self.cfg.w, self.cfg.h, self.cfg.scale) == (w, h, scale) {
                    return;
                }
                let dpr = scale != self.cfg.scale;
                (self.cfg.w, self.cfg.h, self.cfg.scale) = (w, h, scale);
                let env = self.env();
                if let Some(p) = &mut self.page {
                    let mut d = p.host.doc.borrow_mut();
                    if dpr {
                        d.imgs.drop_pixels();
                    }
                    d.resize(env);
                    drop(d);
                    (p.media, p.resized) = (true, true);
                }
                return;
            }
            Cmd::Sleep(force) => {
                let r = self.rest(force);
                return (self.out)(Out::Slept(r.map(Box::new)));
            }
            Cmd::Trim => {
                if let Some(p) = &self.page {
                    frames::tell(&p.host, Cmd::Trim);
                }
                return self.shed();
            }
            Cmd::Restore(r) => return self.restore(*r),
            Cmd::Fit => return self.fit = Some((0., 0.)),
            Cmd::Leaving => return (self.out)(Out::Object(self.warn())),
            Cmd::Redraw => {
                if let Some(p) = &self.page {
                    let mut d = p.host.doc.borrow_mut();
                    d.stage.clear();
                    d.need_paint = true;
                }
                return;
            }
            Cmd::Look(l) => {
                self.cfg.look = l;
                let env = self.env();
                if let Some(p) = &mut self.page {
                    let force = self.cfg.look.forces(&p.host.doc.borrow().url, self.cfg.within.is_some());
                    let look = self.cfg.look.frames(force);
                    p.host.frames.borrow_mut().look = look.clone();
                    frames::tell(&p.host, Cmd::Look(look));
                    let mut d = p.host.doc.borrow_mut();
                    if d.force_dark != force {
                        d.force_dark = force;
                        d.need_paint = true;
                    }
                    d.resize(env);
                    drop(d);
                    p.media = true;
                }
                return;
            }
            Cmd::Show(on) => {
                if on == self.cfg.visible {
                    return;
                }
                self.cfg.visible = on;
                self.rest_from_now();
                if !on {
                    crate::apart::shared::rest();
                }
                if let Some(p) = &self.page {
                    frames::tell(&p.host, Cmd::Show(on));
                    super::worker::tell(&p.host, &Cmd::Show(on));
                    p.host.ui.borrow_mut().look_again(self.pointer);
                    {
                        let mut d = p.host.doc.borrow_mut();
                        d.visible = on;
                        d.need_paint = true;
                        d.painted = false;
                        d.stage.clear();
                        d.seat.iter().for_each(|s| s.seen(on, self.focused));
                    }
                    let root = p.host.doc.borrow().d.root;
                    p.js.cx.with(|cx| {
                        if !on {
                            input::unlock_pointer(&cx, &p.host);
                        }
                        fire(&cx, &p.host, root as i64, "Event", "visibilitychange", true, false, None);
                    });
                }
                return;
            }
            _ => {}
        }
        if let Cmd::Mem = c {
            if let Some(p) = &self.page {
                frames::tell(&p.host, Cmd::Mem);
            }
            return self.report_memory();
        }
        if let (Cmd::Bare(on), Some(p)) = (&c, &self.page) {
            self.bare = *on;
            let mut d = p.host.doc.borrow_mut();
            d.stage.clear();
            d.need_paint = true;
            return;
        }
        if let (Cmd::Verify, Some(p)) = (&c, &self.page) {
            return println!("{}", p.host.doc.borrow_mut().verify());
        }
        if let Cmd::Focus(on) = c {
            self.focused = on;
            self.page.iter().for_each(|p| p.host.doc.borrow().seat.iter().for_each(|s| s.seen(self.cfg.visible, on)));
        }
        (self.blink, self.blinks) = (Instant::now(), 0);
        let scrolls = match &c {
            Cmd::Wheel { .. } => true,
            Cmd::Key(k) => k.down && (k.key.starts_with("Page") || matches!(k.key.as_str(), "ArrowDown" | "ArrowUp" | "Home" | "End" | " ")),
            _ => false,
        };
        if let Some(p) = self.page.as_mut().filter(|_| scrolls) {
            // Somebody who scrolls while the page loads must not be taken back.
            p.restore = None;
            p.host.s.borrow_mut().fragment = false;
        }
        let Some(p) = &self.page else { return };
        let h = &p.host;
        if matches!(c, Cmd::Key(_) | Cmd::Paste(_) | Cmd::PasteFiles { .. }) || matches!(c, Cmd::Mouse(m) if m.kind == input::MouseKind::Down) {
            h.ui.borrow_mut().last_input = Some(Instant::now());
            p.warned.set(false);
        }
        p.js.cx.with(|cx| match c {
            Cmd::Fullscreen(on) => {
                if !on {
                    input::unlock_pointer(&cx, h);
                }
                frames::fullscreen(h, on);
                call::<_, ()>(&cx, h, "fullDone", (on,));
            }
            Cmd::Focus(on) => {
                // A frame that was clicked on has taken it already.
                if h.within.is_none() || on != h.doc.borrow().focused {
                    input::window_focus(&cx, h, on);
                }
            }
            Cmd::Mouse(m) => input::mouse(&cx, h, m),
            Cmd::Wheel { x, y, dx, dy, mods, smooth } => input::wheel(&cx, h, x, y, dx, dy, mods, smooth),
            Cmd::Key(k) => input::key(&cx, h, k),
            Cmd::Paste(_) | Cmd::PasteFiles { .. } | Cmd::Copy | Cmd::Cut | Cmd::SelectAll | Cmd::AskLogins if frames::focused(h, c.clone()) => {}
            Cmd::Logins { ticket, .. } if frames::asked(h, ticket, c.clone()) => {}
            Cmd::Fill(ref f) if frames::asked(h, f.ticket, c.clone()) => {}
            Cmd::TabIn(back) => {
                h.doc.borrow_mut().d.focus = 0;
                h.ui.borrow_mut().start = 0;
                input::tab(&cx, h, back);
            }
            Cmd::Paste(t) => input::paste(&cx, h, &t, &[]),
            Cmd::Copy => input::copy(&cx, h, false),
            Cmd::Cut => input::copy(&cx, h, true),
            Cmd::SelectAll => input::select_all(h),
            Cmd::AskLogins => input::ask_logins(h, true),
            Cmd::Logins { ticket, head, rows } => input::show_logins(h, ticket, head, rows),
            Cmd::Fill(f) => input::fill(&cx, h, &f),
            Cmd::Chosen { ticket, .. } if frames::chose(h, ticket, c.clone()) => {}
            Cmd::Drag(m) => drag::drag(&cx, h, m),
            Cmd::PasteFiles { text, files } => input::paste(&cx, h, &text, &files),
            Cmd::Chosen { ticket, files } => files::chosen(&cx, h, ticket, files.as_ref().map(|l| &l[..])),
            Cmd::Find { text, step } => {
                let (n, at) = h.doc.borrow_mut().find(&text, step);
                h.send(Out::Found { count: n, at });
            }
            // `@part-of-address code` is for the frame with that address.
            Cmd::Eval(s) if s.starts_with('@') => {
                let (part, code) = s[1..].split_once(' ').unwrap_or(("", ""));
                if h.within.is_some() && h.doc.borrow().url.to_string().contains(part) {
                    let _ = self.tx.send(Msg::Cmd(Cmd::Eval(code.into())));
                } else {
                    frames::tell(h, Cmd::Eval(s.clone()));
                }
            }
            Cmd::Eval(s) => {
                h.arm();
                let r = js::eval_text(&cx, &s);
                js::checkpoint(&cx, h);
                h.log("eval", r);
            }
            Cmd::Report => {
                h.arm();
                h.send(Out::Report(super::report::report(&cx, h)));
            }
            Cmd::Emit { chan, args } => {
                h.arm();
                call::<_, ()>(&cx, h, "emit", (chan, args));
                js::checkpoint(&cx, h);
            }
            Cmd::Reply { id, ok, json } => {
                h.arm();
                call::<_, ()>(&cx, h, "reply", (id, ok, json));
                js::checkpoint(&cx, h);
            }
            _ => {}
        });
    }

    // ---------------------------------------------------------------- navigation

    pub fn save_scroll(&mut self) {
        if let (Some(p), Some(e)) = (&self.page, self.hist.get_mut(self.at)) {
            e.scroll = if p.host.s.borrow().manual { (0., 0.) } else { p.host.doc.borrow().scroll(0) };
        }
    }
    fn nav_state(&self) {
        let (before, after) = self.cfg.around;
        (self.out)(Out::Nav { back: self.at + before > 0, forward: self.at + 1 < self.hist.len() + after });
        if let Some(p) = &self.page {
            p.host.s.borrow_mut().hist_len = (before + self.hist.len() + after).max(1);
        }
    }

    /// The policies that the place in the history has where the tab is.
    fn rules_here(&self) -> Csp {
        self.hist.get(self.at).map_or(Default::default(), |e| e.rules.clone())
    }
    /// Adds to the end of the history, which holds so and so many places.
    fn push(&mut self, e: Entry) {
        self.hist.push(e);
        if self.hist.len() > 60 {
            self.hist.remove(0);
        }
        self.at = self.hist.len() - 1;
        if std::mem::take(&mut self.cfg.around.1) > 0 {
            (self.out)(Out::Anew);
        }
    }

    fn navigate(&mut self, n: Nav, how: How, by: By) {
        let Some(u) = Url::parse(&n.url) else {
            return (self.out)(Out::Notify(format!("Not a valid address: {}", n.url)));
        };
        let from_page = !matches!(by, By::User);
        let cur = self.page.as_ref().map(|p| p.host.doc.borrow().site());
        // A new fragment on the same document only scrolls.
        if let (Some(c), None, true) = (&cur, &n.post, u.fragment.is_some()) {
            if c.without_fragment() == u.without_fragment() && self.load.is_none() && self.here(&n.url) {
                return self.jump(u, how);
            }
        }
        if u.scheme == "javascript" {
            return;
        }
        if external_url_ok(&u.to_string()) {
            return self.open_external(&u, from_page);
        }
        // Who asks. A frame is not this page, and its place among the frames is not the one of what it asks for.
        let (from, clicked) = match by {
            By::User => (None, false),
            By::Page(clicked) => (cur, clicked),
            By::Frame(f) => {
                let around = cur.map(|c| c.around).unwrap_or_default();
                (f.or_else(|| Url::parse("about:blank")).map(|f| Url { around: crate::net::url::Around { origin: f.around.origin.clone(), ..around }, ..f }), false)
            }
        };
        // The way on from a certificate warning is for the user alone: a click on the link of the warning that is
        // shown here, and not one that was on its way to the page before.
        let agreed = clicked && n.post.is_none() && self.cfg.within.is_none() && self.cert.as_ref().is_some_and(|c| *c == u.to_string()) && self.page.as_ref().is_some_and(|p| p.since.elapsed() >= MEANT);
        // What cannot be shown must not cost the user the page.
        if let (Some(p), Some(c)) = (&self.page, &from) {
            let ok = u.is_http() || u.is_ext() || u.scheme == c.scheme || matches!(u.scheme.as_str(), "about" | "blob") || u.scheme == "data" && self.cfg.within.is_some() || agreed;
            if !ok {
                p.host.log("error", format!("Web pages cannot open this address: {:.200}", n.url));
                if !matches!(u.scheme.as_str(), "data" | "file" | "graviton" | "graviton-cert") && p.host.ui.borrow().last_input.is_some() {
                    (self.out)(Out::Notify(format!("This link is for another program: {:.200}", n.url)));
                }
                return;
            }
        }
        let referrer = match &from {
            Some(c) if c.is_http() && !(c.scheme == "https" && u.scheme == "http") => {
                if c.origin() == u.origin() { c.without_fragment().to_string() } else { format!("{}/", c.origin()) }
            }
            _ => String::new(),
        };
        if let Some(p) = &self.page {
            p.js.cx.with(|cx| input::unlock_pointer(&cx, &p.host));
        }
        self.agreed = agreed;
        self.start(u, how, n.post, referrer, from, Kept::Fresh, (n.rules, n.form));
    }

    /// Where a frame goes is decided outside.
    fn open(&mut self, o: Open) {
        let Open { nav, from, text, note } = o;
        let Some(u) = Url::parse(&nav.url).filter(|u| u.scheme != "javascript") else { return };
        let how = if nav.replace || self.hist.is_empty() { How::Replace } else { How::Push };
        let same = self.page.as_ref().is_some_and(|p| p.host.doc.borrow().url.without_fragment() == u.without_fragment());
        if same && text.is_none() && u.fragment.is_some() && self.load.is_none() && self.here(&nav.url) {
            return self.jump(u, how);
        }
        let referrer = if !from.is_http() || from.scheme == "https" && u.scheme == "http" { String::new() } else if from.origin() == u.origin() { from.without_fragment().to_string() } else { format!("{}/", from.origin()) };
        let Some((text, base)) = text else {
            self.note = note;
            return self.start(u, how, nav.post, referrer, Some(from), Kept::Fresh, (nav.rules, nav.form));
        };
        let r = Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), "text/html;charset=utf-8".into())], body: Arc::new(text.into_bytes()), redirected: false, times: Default::default() };
        self.start(u, how, None, referrer, Some(from), Kept::Fresh, (nav.rules, false));
        if let Some(l) = &mut self.load {
            // Not the empty page that `start` has found.
            l.base = Some(base);
            l.id = self.next;
            self.next += 1;
            let _ = self.tx.send(Msg::Net { gen: 0, id: l.id, res: Ok(r) });
        }
    }

    /// Offers a link for another program to the window, which asks the user. The page stays as it is.
    /// Pages that mint an auth ticket first (like Roblox's several sequential fetches) can take more
    /// than 5 s after the click; the window's confirmation dialog is the boundary before anything runs.
    fn open_external(&self, u: &Url, from_page: bool) {
        let recent = self.page.as_ref().is_some_and(|p| p.host.ui.borrow().last_input.is_some_and(|t| t.elapsed() < EXTERNAL_WINDOW));
        // `cfg.headless` is also set in `--ui` tests, which do have a window; real headless ignores this.
        if !from_page || recent {
            (self.out)(Out::OpenExternal(u.to_string()));
        }
    }

    /// `rules`: the policies of who wants it, and whether that is a form.
    pub fn start(&mut self, u: Url, how: How, post: Option<(String, Body)>, referrer: String, from: Option<Url>, kept: Kept, (rules, form): (Csp, bool)) {
        // Only `navigate` says so, and for this one load: frames, other windows and the history never do.
        let agreed = std::mem::take(&mut self.agreed);
        let note = self.note.take();
        if external_url_ok(&u.to_string()) {
            return self.open_external(&u, from.is_some());
        }
        let around = self.cfg.within.as_ref().map(|w| w.csp.get());
        // A page that wants a safe line wants it for its frames, forms and links to itself.
        let upgrade = around.as_ref().is_some_and(|c| c.upgrades()) || rules.upgrades() && (form || from.as_ref().is_some_and(|f| f.host == u.host));
        let u = if upgrade { csp::safer(&u) } else { u };
        if let Some(l) = self.load.take() {
            l.stop.store(true, Ordering::Relaxed);
        }
        (self.ahead, self.spare) = (None, None);
        if self.stays() {
            if let Some(e) = self.hist.get(self.at).filter(|_| self.cfg.within.is_none()) {
                (self.out)(Out::Url(e.url.clone()));
                (self.out)(Out::Loading(false));
            }
            return;
        }
        let id = self.next;
        self.next += 1;
        let (stop, tally) = (Arc::new(AtomicBool::new(false)), Arc::new(Tally::default()));
        if self.cfg.within.is_none() && u.is_http() {
            crate::util::mark(|| "go".into());
        }
        (self.out)(Out::Loading(true));
        (self.out)(Out::Url(u.to_string()));
        let first = self.page.as_ref().is_none_or(|p| p.first);
        if first && u.is_http() {
            super::frame_doc::is_from(self.win, u.origin());
        }
        // Nobody goes back to the empty page.
        let how = if first && how == How::Push && self.page.is_some() { How::Replace } else { how };
        self.load = Some(Load { id, how, kept, post: post.clone(), referrer, asked: u.to_string(), from: from.clone(), base: None, rules: rules.clone(), stop: stop.clone(), early: None, tally: tally.clone(), seat: None });
        let (tx, halt, away) = (self.tx.clone(), self.stop.clone(), self.away.clone());
        let send = move |res| {
            // The page that is there may have asked something. It is over, and must not hold the next one.
            let _ = away.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
            ask::end(&halt);
            let _ = tx.send(Msg::Net { gen: 0, id, res });
        };
        let framed = self.cfg.within.as_ref();
        // What the page around says about its frames goes for whoever sends them somewhere.
        if let (Some(w), Some(c)) = (framed, around.as_ref().filter(|_| u.scheme != "about")) {
            let l = c.request(w.dir, &u, false, &Trust::default());
            w.csp.tell(c.clone(), l.clone(), csp::told_around(&u, w.above.first().map(|a| &a.1)));
            if c.stops(&l) {
                return send(Err(csp::error(&l)));
            }
        }
        let blobs = framed.map(|w| w.blobs.clone()).or_else(|| Some(self.page.as_ref()?.host.doc.borrow().blobs.clone()));
        if let Some(l) = blobs.filter(|_| u.scheme == "blob") {
            let b = l.lock().unwrap().get(&u.to_string()).cloned();
            // A page around a picture would not find it.
            let save = |m: &str| framed.is_none() && ["image/", "video/", "audio/"].iter().any(|t| m.starts_with(t));
            return send(b.and_then(|(b, mime)| Some((b.whole().ok()?, mime))).map(|(body, mime)| Response { url: u, status: 200, status_text: "OK".into(), headers: [save(&mime).then(|| ("content-disposition".into(), "attachment".into())), Some(("content-type".into(), mime))].into_iter().flatten().collect(), body, redirected: false, times: Default::default() }).ok_or("The address does not exist any more.".into()));
        }
        if !u.is_http() && !u.is_ext() && u.scheme != "data" && !(u.scheme == "graviton-cert" && agreed && framed.is_none() && post.is_none()) {
            // Web pages must not open local files.
            let ok = from.as_ref().is_none_or(|f| f.scheme == u.scheme) || u.scheme == "about";
            return send(if ok { local(&u) } else { Err("Web pages cannot open this address.".into()) });
        }
        if u.scheme == "data" && from.is_some() && framed.is_none() {
            return send(Err("Web pages cannot open data: addresses.".into()));
        }
        // An encrypted page shows nothing in its frames that came without encryption.
        if framed.is_some_and(|w| mixed_frame(&w.above, &u)) {
            return send(Err(MIXED.into()));
        }
        let mut to = u.clone();
        let mut r = Request::get(u, if framed.is_some() { Kind::Frame } else { Kind::Document }, from);
        if let Some((ct, body)) = post {
            r.method = "POST".into();
            r.headers.push(("Content-Type".into(), ct));
            r.body = body;
        }
        (r.kept, r.replace) = (kept, how != How::Push || self.hist.is_empty());
        (r.cancel, r.note) = (Some(stop), note);
        // The page that is there now, or the one around it, is who wants it.
        let seat = r.url.is_http().then(|| Seat::new(kept == Kept::Never));
        let maker = self.page.as_ref().and_then(|p| Some(p.host.doc.borrow().seat.as_ref()?.no));
        r.by = seat.as_ref().and_then(|s| s.first(&r, maker.unwrap_or(0)));
        let guard = |rules: Csp, dir, also| Guard { rules, dir, trust: Trust::default(), upgrade, also };
        let dir = self.cfg.within.as_ref().map_or(Dir::Frame, |w| w.dir);
        let of_frame = around.filter(|c| !c.is_empty()).map(|c| guard(c, dir, None));
        r.guard = if form && !rules.is_empty() { Some(guard(rules, Dir::Form, of_frame.map(Box::new))) } else { of_frame.or_else(|| upgrade.then(|| guard(Csp::default(), Dir::Frame, None))) }.map(Arc::new);
        if let Some(l) = &mut self.load {
            let (begin, within) = (send.clone(), self.cfg.within.clone());
            let (away, out, from, saved) = (send.clone(), self.out.clone(), Source { url: r.url.to_string(), page: r.initiator.clone(), again: r.method == "GET" }, Arc::new(Mutex::new(None)));
            let saver: Arc<Mutex<Option<Saver>>> = saved.clone();
            // In a process of its own, the other side does this.
            let save = move |r: &Response| {
                if !downloads::on() || !r.for_saving() {
                    return None;
                }
                let l = downloads::Load::new(from.clone(), "");
                let s = l.sink();
                *saved.lock().unwrap() = Some(s.clone());
                away(Err(SAVED.into()));
                out(Out::Load(l));
                Some(Took::File(Box::new(s)))
            };
            let e = Early::follow(&mut r, tally.clone(), seat.clone(), self.cfg.within.clone(), save, move |r| begin(Ok(r)));
            (l.early, l.seat) = (Some(e.clone()), seat);
            tally.ask();
            net().fetch(r, move |res| {
                if let Some(s) = saver.lock().unwrap().take() {
                    return s.end(res);
                }
                res.iter().for_each(|r| tally.came(r, true));
                // Some of the page is better than none.
                if !e.finish() {
                    if let Ok(r) = &res {
                        e.whole(r, within.as_deref());
                    }
                    send(res);
                }
            });
        }
        if let Some(w) = framed {
            w.around(&mut to);
        }
        self.ahead = Some(to);
    }

    /// A script engine for a page of this tab.
    fn engine(&self, d: Doc) -> Result<Js, String> {
        let asker = Arc::new(Mutex::new(Some(d.site())));
        let out: Sink = match &self.cfg.within {
            None => self.out.clone(),
            // What a frame asks of the page around it comes from the frame's document, see `SENDERS`.
            Some(_) => {
                let (win, asker, up) = (self.win, asker.clone(), self.out.clone());
                Arc::new(move |ev: Out| {
                    if matches!(ev, Out::Leave { .. }) {
                        senders(|s| s.entry(win).or_default().push_back(asker.lock().unwrap().clone()));
                    }
                    up(ev)
                })
            }
        };
        let mut host = Host::new(d, None, out, self.sessions.clone(), self.cfg.privileged, self.cfg.headless, self.cfg.screen, self.stop.clone());
        host.outer.set(self.cfg.outer);
        host.asker = asker;
        (host.win, host.within, host.asks.away, host.far) = (self.win, self.cfg.within.clone(), self.away.clone(), self.far.clone());
        host.bridge_rx = self.bridge_rx.clone();
        host.bridge_tx = self.bridge_tx.clone();
        timed("script engine", || Js::new(Rc::new(host)))
    }

    fn jump(&mut self, u: Url, how: How) {
        self.save_scroll();
        let Some(p) = &self.page else { return };
        let old = p.host.doc.borrow().url.to_string();
        let new = u.to_string();
        let doc = p.doc;
        match how {
            How::Push if old != new => {
                self.hist.truncate(self.at + 1);
                let title = p.title.clone();
                let rules = self.rules_here();
                self.push(Entry { url: new.clone(), title, state: "null".into(), doc, scroll: (0., 0.), post: None, rules });
            }
            How::To(i) => self.at = i,
            _ => {
                if let Some(e) = self.hist.get_mut(self.at) {
                    e.url = new.clone();
                }
            }
        }
        let to = self.hist.get(self.at).map(|e| (e.state.clone(), e.scroll));
        let Some(p) = &self.page else { return };
        let h = p.host.clone();
        h.doc.borrow_mut().move_to(u.clone());
        if !matches!(how, How::To(_)) {
            let mut d = h.doc.borrow_mut();
            d.st.now = h.now() / 1000.;
            scroll_to_fragment(&mut d, &u, h.s.borrow().ready == 3);
        }
        p.js.cx.with(|cx| {
            // Another place can have the same address, only with another state.
            if old != new || matches!(how, How::To(_)) {
                call::<_, ()>(&cx, &h, "popstate", (to.as_ref().map_or("null", |t| &t.0),));
                js::checkpoint(&cx, &h);
            }
            // Many pages have drawn what belongs there only now.
            if let (How::To(_), Some((_, (x, y))), false) = (how, to, h.s.borrow().manual) {
                let mut d = h.doc.borrow_mut();
                d.flush();
                d.set_scroll(0, x, y);
            }
            let part = |u: &str| u.split_once('#').map_or(String::new(), |x| x.1.into());
            if part(&old) != part(&new) {
                call::<_, ()>(&cx, &h, "hashchange", (old.as_str(), new.as_str()));
                js::checkpoint(&cx, &h);
            }
        });
        self.moved(&new);
        (self.out)(Out::Url(new));
        self.nav_state();
    }

    /// Tells other windows that the page has another address.
    fn moved(&self, url: &str) {
        if self.cfg.within.is_none() {
            self.far.moved(url, &self.out);
        }
    }

    /// Whatever is on its way does not come any more: the page that is there stays.
    fn halt(&mut self) {
        if let Some(l) = self.load.take() {
            l.stop.store(true, Ordering::Relaxed);
            if let Some((p, e)) = self.page.as_ref().zip(self.hist.get(self.at)) {
                p.warned.set(false);
                (self.out)(Out::Url(e.url.clone()));
            } else if stands(&l, self.cfg.within.is_some()) {
                // Asked for again, it is as if the user had typed it.
                self.asked = Some(l.asked);
            }
        }
        (self.ahead, self.spare) = (None, None);
        (self.out)(Out::Loading(false));
    }
    fn go(&mut self, n: i32) {
        // Somebody who goes back twice in a row does not wait for the first page to arrive.
        let at = if let Some(Load { how: How::To(i), .. }) = self.load { i } else { self.at };
        let (to, len) = (at as i32 + n, self.hist.len() as i32);
        let past = if to < 0 { to } else { (to - len + 1).max(0) };
        if past != 0 {
            let (before, after) = self.cfg.around;
            if past.unsigned_abs() as usize <= if past < 0 { before } else { after } {
                (self.out)(Out::Past(past));
            }
            return;
        }
        if n == 0 {
            return;
        }
        let to = to as usize;
        let (url, doc, post, rules) = {
            let e = &self.hist[to];
            (e.url.clone(), e.doc, e.post.clone(), e.rules.clone())
        };
        let Some(u) = Url::parse(&url) else { return };
        if self.page.as_ref().is_some_and(|p| p.doc == doc) {
            if self.load.is_some() {
                self.halt();
            }
            if to != self.at {
                self.jump(u, How::To(to));
            }
            return;
        }
        self.start(u, How::To(to), post, String::new(), None, Kept::Recent, (rules, false));
    }

    /// `own`: the page has asked for it itself.
    fn reload(&mut self, hard: bool, own: bool) {
        let Some(e) = self.hist.get(self.at) else {
            return self.asked.take().map_or((), |u| self.navigate(Nav { url: u, ..Default::default() }, How::Push, By::User));
        };
        let (Some(u), post, rules) = (Url::parse(&e.url), e.post.clone(), e.rules.clone()) else { return };
        self.save_scroll();
        let referrer = self.page.as_ref().map_or(String::new(), |p| {
            let d = p.host.doc.borrow();
            if own && d.url.is_http() { d.url.without_fragment().to_string() } else { d.referrer.clone() }
        });
        self.start(u, How::To(self.at), post, referrer, None, if hard { Kept::Never } else { Kept::Checked }, (rules, false));
    }

    /// The page does not load itself again any more (`<meta http-equiv=refresh>`).
    fn no_refresh(&self) {
        let Some(p) = &self.page else { return };
        if p.host.doc.borrow_mut().refresh.take().is_some() {
            p.js.cx.with(|cx| call::<_, ()>(&cx, &p.host, "refresh", (-1., "")));
        }
    }
    /// Tells the page that somebody wants to leave it. Many save what has been written then. Returns whether it
    /// would rather be kept, which counts only if somebody has used it.
    pub fn warn(&self) -> bool {
        self.no_refresh();
        let Some(p) = self.page.as_ref() else { return false };
        if p.warned.replace(true) {
            return p.objects.get();
        }
        // Whoever closes the tab has stopped what was running, but this may still run for a while.
        self.stop.store(false, Ordering::Relaxed);
        p.host.deadline.set(Some(Instant::now() + FAREWELL));
        p.host.asks.mute.set(true);
        let fine = p.js.cx.with(|cx| fire(&cx, &p.host, -1, "BeforeUnloadEvent", "beforeunload", false, true, None));
        p.host.asks.mute.set(false);
        p.objects.set(!fine && !p.host.asks.hushed.get() && p.host.ui.borrow().last_input.is_some());
        // It cannot go somewhere else instead.
        let mut s = p.host.s.borrow_mut();
        (s.nav, s.go, s.reload) = (None, vec![], false);
        p.objects.get()
    }
    /// The same, and lets the user decide. Returns whether the page stays.
    fn stays(&self) -> bool {
        let Some(p) = self.page.as_ref().filter(|_| self.warn()) else { return false };
        // Without an answer somebody wants to go elsewhere by now, and is asked again.
        let stay = !ask::ask(&p.host, Asked::Leave, "", "").is_some_and(|a| a.0);
        p.warned.set(!stay);
        p.objects.set(false);
        stay
    }
    /// Tells the current page that it is going away and drops it.
    fn leave(&mut self) {
        self.save_scroll();
        let Some(p) = self.page.take() else { return };
        self.farewell(&p, false);
        self.clear_up();
        // It is only a picture from here on.
        p.host.doc.borrow().seat.iter().for_each(|s| s.leave());
        self.old = Some(p);
        if super::heap_use().0 > LARGE {
            self.clear_up();
        }
        super::storage::save();
    }
    /// `stays`: only the document goes, and the window is there for the next one.
    fn farewell(&self, p: &Page, stays: bool) {
        self.stop.store(false, Ordering::Relaxed);
        p.host.asks.mute.set(true);
        p.host.deadline.set(Some(Instant::now() + FAREWELL));
        p.js.cx.with(|cx| {
            fire(&cx, &p.host, -1, "PageTransitionEvent", "pagehide", false, false, None);
            call::<_, ()>(&cx, &p.host, "silence", (!stays,));
            if !stays {
                // Other windows keep what they know of its objects.
                call::<_, ()>(&cx, &p.host, "bequeath", ());
            }
            let (root, seen) = { let mut d = p.host.doc.borrow_mut(); (d.d.root, std::mem::replace(&mut d.visible, false)) };
            if seen {
                fire(&cx, &p.host, root as i64, "Event", "visibilitychange", true, false, None);
            }
        });
        // Beacons sent just now must survive; everything else is cancelled.
        p.host.doc.borrow_mut().cancel_loads();
        p.host.doc.borrow().stage.close();
        p.host.close();
    }

    /// Somebody asks for something in a frame that has no page yet, as its server takes its time. Until then there is an
    /// empty one of whoever has made the frame, so that nobody stands still. What scripts leave in its window is still
    /// there when the page has come, if that is of the same origin.
    fn stand_in(&mut self) {
        let Some(w) = self.cfg.within.clone().filter(|_| self.page.is_none() && self.load.as_ref().is_none_or(Load::is_http)) else { return };
        let mut from = w.above[0].1.clone();
        let base = from.without_fragment();
        w.around(&mut from);
        // Whoever has made a frame for a page of another origin is not let in before that has come either. The question
        // may have been on its way here before this was known. In a sandbox the page is nobody's, and refuses them all.
        let own = from.origin();
        if own != "null" && super::frame_doc::foreign(self.win, &own) {
            return;
        }
        self.next += 1;
        let doc = self.next;
        let mut d = Doc::new(Url::parse("about:blank").unwrap(), self.env(), self.tx.clone(), doc);
        Parser::new(String::new()).run(&mut d.d);
        d.d.fresh.clear();
        (d.imgs.base, d.base, d.from) = (base.clone(), base, Some(from));
        let rules = w.csp.get();
        d.csp = Live::new(rules.clone().within(&rules));
        if d.site().origin() != "null" {
            (d.blobs, d.lent.to) = (w.blobs.clone(), w.blobs.clone());
        }
        let site = d.site();
        if w.seat > 0 && Seat::fits(&site) {
            let s = Seat::new(false);
            s.open(self.tx.clone(), doc, &d.url, talk::Kind::Frame, w.seat);
            d.seat = Some(s);
        }
        d.framed = Some(w.dark.load(Ordering::Relaxed));
        (d.d.no_scroll, d.d.aside) = (w.no_scroll, !self.focused);
        (d.visible, d.focused, d.transparent) = (self.cfg.visible, self.focused, true);
        d.stage.open(self.out.clone());
        self.ahead = None;
        // No script of a page has seen the one that was made for what comes.
        let js = match self.spare.take().filter(|j| j.host.origin() == d.site().origin()) {
            Some(j) => {
                *j.host.doc.borrow_mut() = d;
                Ok(j)
            }
            None => self.engine(d),
        };
        let Ok(js) = js else { return };
        js.host.allow.set(w.allow);
        js.host.s.borrow_mut().ready = 3;
        if self.hist.is_empty() {
            self.at = 0;
            self.push(Entry { url: "about:blank".into(), title: String::new(), state: "null".into(), doc, scroll: (0., 0.), post: None, rules });
        }
        self.page = Some(Page { first: true, ..Page::new(js, doc) });
    }
    /// A script that writes a page of its own into the empty one keeps it: what was on its way there does not come any more.
    fn taken(&mut self) {
        let Some(p) = self.page.as_mut().filter(|p| p.first && p.host.s.borrow().opened) else { return };
        p.first = false;
        if let Some(l) = self.load.take() {
            l.stop.store(true, Ordering::Relaxed);
        }
    }
    /// Taking a large page apart takes longer than showing the beginning of the next one.
    fn clear_up(&mut self) {
        if let Some(p) = self.old.take() {
            timed("end of the old page", || {
                drop(p);
                super::trim_heap();
            });
        }
    }

    /// What was to be shown here was a download. A tab that was opened only for that is not needed any more.
    fn saved(&self) {
        if self.hist.is_empty() && self.cfg.within.is_none() {
            (self.out)(Out::Closed);
        }
    }

    fn commit(&mut self, l: Load, res: Result<Response, String>) {
        self.ahead = None;
        let within = self.cfg.within.clone();
        if let Some((name, no)) = res.as_ref().err().and_then(|e| csp::told(e)) {
            let asked = Url::parse(&l.asked);
            let blocked = asked.as_ref().map_or(String::new(), csp::told_as);
            let broken = |dir| no.iter().map(|no| Broken { no: *no, dir, sample: false }).collect::<Vec<_>>();
            if name == Dir::Form.name() {
                // The server has sent the form on to where it may not go, and the page is still there.
                if let Some(p) = &self.page {
                    p.host.doc.borrow_mut().broken(&l.rules, &broken(Dir::Form), 0, &blocked, "");
                }
                self.spare = None;
                (self.out)(Out::Url(self.hist.get(self.at).map(|e| e.url.clone()).unwrap_or_default()));
                return (self.out)(Out::Loading(false));
            }
            // What was wrong from the start has been told then.
            if let (Some(w), Some(u)) = (&within, &asked) {
                let c = w.csp.get();
                if !c.stops(&c.request(w.dir, u, false, &Trust::default())) {
                    w.csp.tell(c, broken(w.dir), csp::told_around(u, w.above.first().map(|a| &a.1)));
                }
            }
        }
        let res = res.and_then(|r| if within.as_ref().is_none_or(|w| frames::may_show(&r, w)) { Ok(r) } else { Err(format!("{} does not want to be shown inside of other pages.", r.url.host)) });
        // The server may have sent the frame on to an address without encryption.
        let res = res.and_then(|r| if within.as_ref().is_some_and(|w| mixed_frame(&w.above, &r.url)) { Err(MIXED.into()) } else { Ok(r) });
        // Nothing at all would look as if the browser did not work.
        let res = res.and_then(|r| if r.status >= 400 && r.body.is_empty() && within.is_none() && l.early.as_ref().is_none_or(|e| e.empty()) { Err(format!("The server has answered with error {} and nothing else.", r.status)) } else { Ok(r) });
        let url_of = |s: &Self| s.hist.get(s.at).map(|e| e.url.clone()).unwrap_or_default();
        let mut failed = false;
        // The link of a certificate warning, if that is what this tab shows next.
        let mut cert = None;
        let r = match res {
            Ok(r) => r,
            Err(e) => {
                failed = true;
                let u = Url::parse("about:blank").unwrap();
                let (body, token) = if within.is_some() && (e == BLOCKED || csp::told(&e).is_some()) { (String::new(), None) } else { error_page(&e) };
                cert = token.filter(|_| within.is_none()).and_then(|t| Url::parse(&format!("graviton-cert:{t}"))).map(|u| u.to_string());
                Response { url: u, status: 0, status_text: String::new(), headers: vec![("content-type".into(), "text/html;charset=utf-8".into())], body: Arc::new(body.into_bytes()), redirected: false, times: Default::default() }
            }
        };
        let mime = r.mime();
        let html = matches!(mime.as_str(), "text/html" | "application/xhtml+xml" | "");
        let img = mime.starts_with("image/");
        let film = mime.starts_with("video/") || mime.starts_with("audio/");
        let text = mime.starts_with("text/") || matches!(mime.as_str(), "application/json" | "application/javascript" | "application/xml") || mime.ends_with("+json") || mime.ends_with("+xml");
        if matches!(r.status, 204 | 205) || r.attached() || !(html || img || text || film && super::media::can(&mime) > 0) {
            if !matches!(r.status, 204 | 205) {
                let name = r.file_name("");
                (self.out)(Out::Download { url: r.url.to_string(), name, body: Some(r.body.clone()) });
            }
            (self.out)(Out::Url(url_of(self)));
            self.page.iter().for_each(|p| p.warned.set(false));
            self.spare = None;
            (self.out)(Out::Loading(false));
            return if !matches!(r.status, 204 | 205) { self.saved() };
        }
        let touched = self.page.as_ref().is_some_and(|p| {
            let u = p.host.ui.borrow();
            (u.touched || u.last_input.is_some()) && p.host.doc.borrow().url.site() == r.url.site()
        });
        // What such an address stands for is only known here.
        let blobs = self.page.as_ref().filter(|_| r.url.scheme == "blob" && within.is_none()).map(|p| p.host.doc.borrow().blobs.clone());
        let first = self.page.take_if(|p| p.first);
        self.leave();
        // Every other page forgets the warning that was there.
        self.cert = cert;
        // A page without a server of its own has the policies of the one that wanted it, and what the browser
        // has written around a picture or a text needs none.
        let own_none = matches!(r.url.scheme.as_str(), "about" | "blob" | "data");
        let rules = if failed || !html { Csp::default() } else if own_none { l.rules.clone() } else { Csp::of(&r) };
        let handed = if own_none { rules.clone() } else { Csp::default() };
        // The address bar keeps showing what failed, but the history does not keep what the page before must not open.
        let shown = if !failed { r.url.to_string() } else if stands(&l, within.is_some()) { l.asked.clone() } else { "about:blank".into() };
        self.next += 1;
        let doc = self.next;
        let old = match l.how {
            How::To(i) => Some(i),
            How::Replace if !self.hist.is_empty() => Some(self.at),
            _ => None,
        };
        let (mut restore, mut state) = (None, String::new());
        // Whether the document is of the origin that the place in the history was made for.
        let mut mine = false;
        match old {
            Some(i) => {
                self.at = i;
                let was = self.hist[i].doc;
                if matches!(l.how, How::To(_)) && !failed && self.hist[i].url == shown {
                    // Places that this page has made itself belong to it again, and it hears `popstate` there.
                    self.hist.iter_mut().filter(|e| e.doc == was && was != 0).for_each(|e| e.doc = doc);
                }
                let e = &mut self.hist[i];
                if let How::To(_) = l.how {
                    // What a page has left there is not for another that the server sends the tab on to.
                    mine = failed || Url::parse(&e.url).is_some_and(|u| u.origin() == r.url.origin());
                    if !mine {
                        (e.state, e.scroll) = ("null".into(), (0., 0.));
                    }
                    restore = Some(e.scroll).filter(|s| *s != (0., 0.));
                    state = e.state.clone();
                } else {
                    e.state = "null".into();
                }
                (e.url, e.doc, e.post, e.rules) = (shown.clone(), doc, l.post.clone(), handed);
            }
            None => {
                self.hist.truncate(self.at + 1);
                if self.hist.is_empty() {
                    self.at = 0;
                }
                self.push(Entry { url: shown.clone(), title: String::new(), state: "null".into(), doc, scroll: (0., 0.), post: l.post.clone(), rules: handed });
            }
        }
        // Of one that a server still sends the rest follows, if it is not there already.
        if l.is_http() || l.tally.page().is_none() {
            l.tally.came(&r, !l.is_http());
        }
        let early = l.early.clone().filter(|_| !failed).unwrap_or_else(|| Arc::new(Early::new(l.tally.clone())));
        let known = html && early.knows();
        let mut open = false;
        let src = if known {
            let (t, ended) = early.take();
            open = !ended;
            t
        } else if html {
            crate::html::lines(r.text(), &mut false)
        } else if img {
            let mut u = String::new();
            escape(&r.url.to_string(), true, &mut u);
            format!("<!doctype html><title>{}</title><style>html,body{{height:100%;margin:0;background:#0e0e12}}body{{display:grid;place-items:center}}img{{max-width:100%;max-height:100vh}}</style><img src=\"{u}\">", r.file_name(""))
        } else if film {
            let mut u = String::new();
            escape(&r.url.to_string(), true, &mut u);
            format!("<!doctype html><title>{}</title><style>html,body{{height:100%;margin:0;background:#0e0e12}}body{{display:grid;place-items:center}}video{{max-width:100%;max-height:100vh}}</style><video controls autoplay src=\"{u}\"></video>", r.file_name(""))
        } else {
            let mut t = String::new();
            escape(&r.text(), false, &mut t);
            format!("<!doctype html><meta name=color-scheme content=\"light dark\"><style>pre{{white-space:pre-wrap;overflow-wrap:break-word;font:13px monospace;margin:8px}}</style><pre>\n{t}</pre>")
        };
        let mut url = r.url.clone();
        // A page without an address of its own belongs to the one that made it.
        let mut from = l.from.clone().filter(|_| within.is_some() && url.scheme == "about" && !failed);
        if let Some(w) = &within {
            w.around(from.as_mut().unwrap_or(&mut url));
        }
        let allow = frames::Allow::of(&r, within.as_ref().and_then(|w| w.allow));
        if allow.is_some_and(|a| !a.origin) {
            from.as_mut().unwrap_or(&mut url).around.origin = Some("null".into());
        }
        let mut d = Doc::new(url, self.env(), self.tx.clone(), doc);
        blobs.into_iter().for_each(|b| d.blobs = b);
        d.framed = within.as_ref().map(|w| w.dark.load(Ordering::Relaxed));
        d.d.no_scroll = within.as_ref().is_some_and(|w| w.no_scroll);
        d.d.aside = within.is_some() && !self.focused;
        d.from = from;
        d.csp = Live::new(match &within {
            Some(w) => rules.within(&w.csp.get()),
            None => rules,
        });
        d.status = r.status;
        // A page without an address of its own has the service worker of the one that made it.
        let site = d.site();
        d.seat = l.seat.clone().or_else(|| within.as_ref().filter(|w| w.seat > 0 && d.from.is_some()).map(|_| Seat::new(false))).filter(|_| !failed && Seat::fits(&site));
        if let Some(s) = &d.seat {
            let kind = if within.is_some() { talk::Kind::Frame } else { talk::Kind::Page };
            s.open(self.tx.clone(), doc, &d.url, kind, within.as_ref().map_or(0, |w| w.seat));
            s.seen(self.cfg.visible, self.focused);
        }
        let own = site.origin();
        if let Some(w) = within.as_ref().filter(|w| own != "null" && w.above[0].1.origin() == own) {
            // Pages of one origin can use each other's blobs.
            (d.blobs, d.lent.to) = (w.blobs.clone(), w.blobs.clone());
        }
        if let Some(b) = l.base {
            d.imgs.base = b.clone();
            d.base = b;
        }
        if within.is_none() {
            let policy = if failed { Default::default() } else { windows::Policy::of(&r, own) };
            if self.far.turn(policy, if failed { "about:error" } else { &shown }, &self.out) {
                // It has been told the name of the window.
                self.spare = None;
            }
        }
        d.referrer = l.referrer.clone();
        d.opened = match l.kept {
            Kept::Fresh => 0,
            Kept::Recent => 2,
            _ => 1,
        };
        if !known {
            early.read(&src, &d.base);
        }
        if html && !known {
            d.charset = crate::net::page_charset(&r.body, r.header("content-type"));
        }
        (d.early, d.tally) = (Some(early.clone()), l.tally.clone());
        d.stop = l.stop.clone();
        (d.visible, d.focused, d.transparent) = (self.cfg.visible, self.focused, self.cfg.privileged || within.is_some());
        d.force_dark = self.cfg.look.forces(&r.url, within.is_some());
        let look = self.cfg.look.frames(d.force_dark);
        d.stage.open(self.out.clone());
        self.stop.store(false, Ordering::Relaxed);
        // They have no business where the browser itself says something.
        let ext = if failed || self.cfg.privileged {
            Default::default()
        } else {
            super::ext::puts(&d.site(), within.is_some(), d.from.is_some())
        };
        let (ext, css) = super::ext::Here::new(ext);
        css.iter().for_each(|c| d.st.add("", c));
        let mut shield = super::Shield::default();
        if r.url.is_http() {
            if let Some(f) = *super::SHIELD.lock().unwrap() {
                shield = f(&Url { around: d.site().around, ..r.url.clone() });
                d.st.hide(&shield.css, shield.names.take());
                // Pages that load themselves again for more ads.
                d.stays = shield.run.lines().any(|l| l.starts_with("refresh-defuser") || l.starts_with("prevent-refresh"));
            }
        }
        if let Some(v) = r.header("refresh") {
            d.refresh_from(v);
        }
        if !failed {
            d.linked(&r);
        }
        // The window stays if its page has only been a stand-in: scripts may have left something there for this one.
        let own = d.site().origin();
        let first = first.filter(|p| {
            let stays = own != "null" && p.host.origin() == own && p.host.allow.get() == allow;
            self.farewell(p, stays);
            stays
        });
        // What the engine has seen of the address must be right.
        let js = match self.spare.take().filter(|j| j.host.doc.borrow().url == d.url && j.host.origin() == own) {
            _ if first.is_some() => Ok(first.unwrap().turn(d)),
            Some(j) => {
                *j.host.doc.borrow_mut() = d;
                Ok(j)
            }
            None => self.engine(d),
        };
        let js = match js {
            Ok(j) => j,
            Err(e) => {
                return (self.out)(Out::Crashed(format!("script engine: {e}")));
            }
        };
        let host = js.host.clone();
        host.clock.turn(&l.tally);
        host.doc.borrow_mut().t0 = l.tally.zero;
        host.allow.set(allow);
        {
            let blank = !failed && src.is_empty() && r.url.to_string() == "about:blank";
            let (mut s, mut parser) = (host.s.borrow_mut(), Parser::new(src).with_shades().modern(r.url.scheme == "about" && r.url.path == "srcdoc"));
            if ext.early() {
                parser = parser.root_first();
            }
            *host.ext.borrow_mut() = ext;
            (s.parser, s.blank) = (Some(if open { parser.open() } else { parser }), blank);
            s.fragment = !matches!(l.how, How::To(_)) && r.url.fragment.is_some();
        }
        {
            let mut f = host.frames.borrow_mut();
            (f.look, f.hidden) = (look, !self.seen);
        }
        host.ui.borrow_mut().touched = touched || super::input::AT_ONCE.load(Ordering::Relaxed);
        js.scriptlets(&shield.run, &shield.find);
        host.ui.borrow_mut().look_again(self.pointer);
        // What script left for this place in the history, and where a video was.
        let film = std::mem::take(&mut self.film);
        for (what, v) in [("state", state), ("back", if mine { film } else { String::new() })] {
            if !v.is_empty() && v != "null" {
                js.cx.with(|cx| call::<_, ()>(&cx, &host, what, (v,)));
            }
        }
        self.calm.packed = 0;
        super::frame_doc::is_from(self.win, host.origin());
        super::frame_doc::frames_are(self.win, vec![]);
        // As many files as `performance` has room for.
        super::timing::wake(&host, 250);
        self.page = Some(Page { restore, ..Page::new(js, doc) });
        if self.cfg.within.is_none() {
            crate::util::mark(|| "committed".into());
        }
        if open {
            early.listen(&self.tx, doc);
        }
        films(&early);
        (self.out)(Out::Committed);
        // Before anything in there speaks: it is asked where it is.
        (self.out)(Out::Url(shown));
        if let Some(p) = &self.page {
            super::ext::own_page(&p.js);
        }
        self.nav_state();
    }
}

/// Looking for the libraries takes long enough to do it before a video wants them. It is not done
/// even earlier because new threads and the start of a page have to wait for the end of it.
fn films(e: &Early) {
    if e.film() {
        crate::pool::run(|| {
            crate::media::av::plays(crate::media::Codec::Vp9);
        });
    }
}

/// A script file has arrived.
pub fn script_came(h: &Host, id: u32, res: Result<Box<super::compile::Loaded>, String>) {
    let w = h.doc.borrow_mut().wants.remove(&id);
    if let Some((Want::Module(u), _)) = w {
        let res = h.doc.borrow_mut().answered(id, res, |l| Url::parse(&l.url).filter(|_| l.turned));
        h.src_done(u, res);
    }
}

/// Geometry of the browser page: the place of the tab's page (`#content`) and everything marked
/// `data-over` that is drawn above it.
pub type Geo = (Option<Rect>, Vec<(Rect, f32)>, f32);

fn overlays(d: &Doc) -> Geo {
    let c = d.d.by_id("content");
    let hole = Some(d.l.bounding(&d.d, c)).filter(|r| c != 0 && r.w > 0.);
    let (mut over, mut dim) = (vec![], 0f32);
    let mut n = d.d.root;
    while n != 0 {
        let b = d.l.box_of(n);
        if b != 0 {
            if d.d.attr(n, "data-over").is_some() && d.l.b[b as usize].style.visible {
                let r = d.l.bounding(&d.d, n);
                over.push((r, d.l.b[b as usize].style.radius[0].0.px(r.w)));
            }
            if let Some(v) = d.d.attr(n, "data-dim") {
                dim = dim.max(v.parse().unwrap_or(0.5));
            }
        }
        n = d.d.next_in(n, d.d.root);
    }
    (hole, over, dim)
}

/// While the page is not all there, it goes there at once.
pub fn scroll_to_fragment(d: &mut Doc, u: &Url, ready: bool) {
    let f = u.fragment.clone().unwrap_or_default();
    let id = String::from_utf8_lossy(&crate::net::url::percent_decode(&f)).into_owned();
    let mut n = d.d.by_id(&id);
    if n == 0 && !id.is_empty() {
        let mut a = d.d.next_in(d.d.root, d.d.root);
        while a != 0 && !(d.d.is_html(a, "a") && d.d.attr(a, "name") == Some(&id)) {
            a = d.d.next_in(a, d.d.root);
        }
        n = a;
    }
    let old = std::mem::replace(&mut d.d.target, n);
    for x in [old, n] {
        if x != 0 {
            d.d.touch(x);
        }
    }
    if n != 0 {
        d.scroll_into_view(n, "start", "nearest", if ready { None } else { Some(false) });
    } else if id.is_empty() || id.eq_ignore_ascii_case("top") {
        d.flush();
        d.scroll_to(0, 0., 0., if ready { None } else { Some(false) });
    }
}

/// Long enough for Roblox's percent-encoded ticket and launch URL, and well inside the helper's
/// 64 KiB packet limit.
pub const EXTERNAL_URL_MAX: usize = 32 << 10;
/// How long after a real input in a page or window an external protocol link may still be offered.
/// Also keeps unsolicited timers from asking long after the user left.
pub const EXTERNAL_WINDOW: Duration = Duration::from_secs(30);

/// Whether an address belongs to another program on this computer (such as `roblox-player:`, `steam:` or
/// `mailto:`) and may be offered to the desktop after the user agrees. Never web, local files, scripts,
/// or pages of our own. Also checks the text itself so nothing hidden is cleaned up by the URL parser.
pub fn external_url_ok(s: &str) -> bool {
    if s.is_empty() || s.len() > EXTERNAL_URL_MAX || s.chars().any(char::is_control) || s.trim() != s {
        return false;
    }
    let Some((scheme, rest)) = s.split_once(':') else { return false };
    let b = scheme.as_bytes();
    let letters = b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'+' | b'.' | b'-'));
    if !(2..=32).contains(&b.len()) || !b[0].is_ascii_lowercase() || !letters || rest.is_empty() {
        return false;
    }
    if scheme.starts_with("graviton") || matches!(scheme, "http" | "https" | "ws" | "wss" | "file" | "javascript" | "data" | "blob" | "about" | "view-source" | "chrome" | "resource" | crate::ext::store::SCHEME) {
        return false;
    }
    Url::parse(s).is_some_and(|u| u.scheme == scheme)
}

/// The page for a load that failed, and the token of the link if that page is a warning.
fn error_page(e: &str) -> (String, Option<&str>) {
    if let Some((token, target)) = e.strip_prefix(crate::net::LISTED_ERR).and_then(|r| r.split_once('\t')) {
        if let (true, Some(u)) = (crate::net::valid_token(token), Url::parse(target).filter(|u| u.is_http())) {
            let mut host = String::new();
            escape(&u.host_port(), false, &mut host);
            let page = format!(
                "<!doctype html><title>Page blocked</title><meta name=color-scheme content=\"light dark\"><style>body{{font:15px/1.6 sans-serif;margin:0;height:100vh;display:grid;place-items:center;background:#0d0d14;color:#d8d8e4}}main{{width:560px;max-width:86vw;padding:24px 28px;background:#151520;border:1px solid #2c2c3c;border-radius:10px;overflow-wrap:anywhere}}h1{{font-size:21px;margin:0 0 10px}}p{{margin:0 0 14px;color:#b8b8cc}}a{{display:block;padding:10px;text-align:center;border-radius:6px;text-decoration:none;background:#4a3418;color:#ffd28a;border:1px solid #7a5828}}</style><main><h1>{host} is on a list of harmful pages</h1><p>One of the ad blocker's filter lists warns of this page. Such pages often ask for passwords or money under a false name, or offer unwanted programs. Nothing has been loaded from it.</p><p>The best is to close this tab or to go back. Lists can be wrong, too: if you know the page, you can open it.</p><a href=\"graviton-cert:{token}\">Open {host} anyway (until the browser closes)</a></main>"
            );
            return (page, Some(token));
        }
    }
    // Only a well-formed warning from `net` with a random token and an `https:` target gets a proceed link.
    if let Some(rest) = e.strip_prefix("cert-error\t") {
        let parts: Vec<&str> = rest.splitn(3, '\t').collect();
        if let [token, target, reason] = parts.as_slice() {
            let good_tok = token.len() == 64 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if let (true, Some(u)) = (good_tok, Url::parse(target).filter(|u| u.scheme == "https" && !u.host.is_empty())) {
                let mut why = (*reason).to_string();
                if let Some(first) = why.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                let mut host = String::new();
                escape(&u.host_port(), false, &mut host);
                let mut why_esc = String::new();
                escape(&why, false, &mut why_esc);
                let mut target_esc = String::new();
                escape(target, true, &mut target_esc);
                let page = format!(
                    "<!doctype html><title>Connection not private</title><meta name=color-scheme content=\"light dark\"><style>body{{margin:0;background:#0d0d14}}main{{position:fixed;left:40px;top:32px;width:640px;padding:24px 28px;font:15px/1.6 sans-serif;background:#151520;color:#d8d8e4;border:1px solid #2c2c3c;border-radius:10px}}h1{{font-size:21px;margin:0 0 10px}}p{{margin:0 0 12px;color:#b8b8cc}}.warn{{color:#e8b86d;font-size:13px}}.btns{{height:232px}}a.btn{{position:fixed;left:68px;width:440px;height:44px;line-height:44px;text-align:center;border-radius:6px;text-decoration:none;font-weight:600}}a.try{{top:206px;background:#2a2a3d;color:#e8e8f2}}a.go{{top:262px;background:#4a3418;color:#ffd28a;border:1px solid #7a5828}}</style><main><h1>Connection to {host} is not private</h1><p>{why_esc}.</p><div class=btns><a class=\"btn try\" href=\"{target_esc}\">Try again</a><a class=\"btn go\" href=\"graviton-cert:{token}\">Continue to {host} anyway (this session)</a></div><p class=warn>Warning: anyone on the network between you and this server could read or change everything you send or receive. Only continue if you trust this server and the network. This permission applies only to this exact certificate on this address and lasts until the browser closes.</p></main>"
                );
                return (page, Some(*token));
            }
        }
    }
    let mut t = String::new();
    escape(e, false, &mut t);
    let page = format!(
        "<!doctype html><title>Page not loaded</title><meta name=color-scheme content=\"light dark\"><style>body{{font:15px/1.6 sans-serif;margin:0;height:100vh;display:grid;place-items:center;background:#0d0d14;color:#d8d8e4}}main{{max-width:30em;padding:2em}}h1{{font-size:22px;margin:0 0 .5em}}p{{margin:0 0 1em;color:#9a9ab0}}code{{font-size:13px}}</style><main><h1>This page could not be loaded</h1><p><code>{t}</code></p><p>Check the address and your connection, then reload.</p></main>"
    );
    (page, None)
}

#[cfg(test)]
mod tests {
    use super::{error_page, mixed_frame, same_place, EXTERNAL_URL_MAX, external_url_ok};
    use crate::net::url::Url;

    #[test]
    fn only_a_certificate_warning_has_a_token() {
        let token = "0123456789abcdef".repeat(4);
        let (e, link) = (format!("cert-error\t{token}\thttps://a.test/x\tthe certificate has expired"), format!("graviton-cert:{token}"));
        let (page, t) = error_page(&e);
        assert!(t == Some(token.as_str()) && page.contains(&format!("href=\"{link}\"")));
        // The tab compares the address of a click on that link with this.
        assert_eq!(Url::parse("about:blank").unwrap().join(&link).unwrap().to_string(), link);
        for e in ["connection refused".to_string(), format!("cert-error\t{token}\thttp://a.test/\tx"), "cert-error\tabc\thttps://a.test/\tx".to_string()] {
            let (page, t) = error_page(&e);
            assert!(t.is_none() && !page.contains("href="), "{e}");
        }
    }
    #[test]
    fn a_listed_page_has_a_way_on() {
        let token = "0123456789abcdef".repeat(4);
        let e = format!("{}{token}\thttp://<b>.test/x", crate::net::LISTED_ERR);
        let of = |t: &str, u: &str| format!("{}{t}\t{u}", crate::net::LISTED_ERR);
        let warning = of(&token, "http://bad.test:81/x\"><script>");
        let (page, t) = error_page(&warning);
        assert!(t == Some(token.as_str()) && page.contains(&format!("href=\"graviton-cert:{token}\"")) && page.contains("bad.test:81 is on a list") && !page.contains("<script"));
        for e in [e, of("abc", "http://bad.test/"), of(&token, "javascript:alert(1)"), of(&token, "file:///c:/x")] {
            assert!(error_page(&e).1.is_none(), "{e}");
        }
    }
    #[test]
    fn encrypted_pages_keep_plain_frames_out() {
        let u = |s: &str| Url::parse(s).unwrap();
        let above = [(2u32, u("http://b.test/")), (1u32, u("https://a.test/"))];
        assert!(mixed_frame(&above, &u("http://c.test/")) && mixed_frame(&above[1..], &u("http://a.test/")));
        assert!(!mixed_frame(&above, &u("https://c.test/")) && !mixed_frame(&above, &u("http://localhost:8080/")) && !mixed_frame(&above, &u("about:blank")));
        assert!(!mixed_frame(&above[..1], &u("http://c.test/")));
    }
    #[test]
    fn places_of_a_page_are_at_its_own_address() {
        assert!(same_place("https://a.test/x?y#z", "https://a.test/other") && same_place("about:blank", "about:blank#x"));
        for other in ["https://b.test/x", "http://a.test/x", "https://a.test:8443/x", "file:///etc/passwd", "graviton-cert:0", "not an address"] {
            assert!(!same_place("https://a.test/x", other), "{other}");
        }
    }

    #[test]
    fn external_links_are_only_for_other_programs() {
        for good in [
            "roblox-player://1/places/123?a=1&b=2",
            "roblox-player://place/1/?token=\"x;y'$(touch no)`z`",
            "mailto:someone@example.com?subject=Hi",
            "steam://rungameid/440",
            "spotify:track:0e7wfFJEGwoLBaHNtwzOis",
            "ms-teams:chat/1",
            "a1:go",
            "a.b+c-1:x",
        ] {
            assert!(external_url_ok(good), "{good}");
        }
        for bad in [
            "",
            "a:x",
            "http://example.com/",
            "https://example.com/",
            "ws://example.com/",
            "wss://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "blob:https://example.com/1234",
            "about:blank",
            "view-source:https://example.com",
            "graviton:settings",
            "graviton-cert:0123456789abcdef",
            "chrome://settings",
            "resource://x",
            "ROBLOX-PLAYER://1",
            "1steam:run",
            "-steam:run",
            "steam:",
            "file\n:///etc/passwd",
            "roblox-player://1\r\nX-Injected: 1",
            " steam:run",
            "steam:run ",
            "steam:run\0",
            "steam:\u{7f}",
            &format!("steam://{}", "x".repeat(EXTERNAL_URL_MAX - 7)),
        ] {
            assert!(!external_url_ok(bad), "{bad:?}");
        }
        assert!(external_url_ok(&format!("steam://{}", "x".repeat(EXTERNAL_URL_MAX - 8))));
        assert!(external_url_ok("roblox-player://1/places/123?a=1&b=2;touch_X"));
        assert!(external_url_ok("mailto:me@example.com?body='; rm -rf ~ & $HOME"));
    }

    #[test]
    fn external_links_fit_real_roblox_protocol_urls() {
        use crate::net::url::Url;
        // What Roblox's GameLaunch.js builds: `roblox-player:1+launchmode:play+gameinfo:<ticket>+...`.
        let ticket = format!("{}{}", "A".repeat(2400), "%2B%2F%3D".repeat(80));
        let launch = "https://www.roblox.com/Game/PlaceLauncher.ashx?requestType=RequestGame&placeId=2753915549";
        let pl = launch.bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let opaque = format!("roblox-player:1+launchmode:play+gameinfo:{ticket}+launchtime:1798359000000+placelauncherurl:{pl}+robloxLocale:en_us");
        let hier = format!("roblox-player://1/places/2753915549?ticket={ticket}");
        for s in [opaque, hier, format!("roblox-studio:1+launchmode:edit+gameinfo:{ticket}")] {
            assert!(s.len() > 2048 && s.len() < 32768);
            assert!(external_url_ok(&s), "len {}", s.len());
            let u = Url::parse(&s).unwrap();
            assert_eq!(u.scheme.as_str(), if s.starts_with("roblox-studio") { "roblox-studio" } else { "roblox-player" });
            assert_eq!(u.to_string(), s, "round-trip must not change the link passed to xdg-open");
        }
    }
}
