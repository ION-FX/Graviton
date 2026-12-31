//! The browser around the pages: window, tabs, session and the interface page.
//!
//! The interface (`ui/`) is an ordinary page rendered by the same engine. It fills the window and
//! reports with every frame where the active tab belongs; `compose` puts the two together.
pub mod adblock;
mod ask;
pub mod downloads;
pub mod exts;
mod pop;
mod unpacked;
pub mod filters;
mod give;
pub mod helper;
pub mod notice;
pub mod speech;
pub mod passkey;
mod instead;
#[cfg(target_os = "linux")]
mod icon;
pub mod links;
pub mod pass;
#[cfg(target_os = "linux")]
mod portal;
pub mod regex;
mod screen;
pub mod secinfo;
pub mod settings;
mod suggest;
pub mod test;
pub mod update;
#[cfg(target_os = "linux")]
pub mod x11;
#[cfg(windows)]
mod choose;
#[cfg(windows)]
pub mod win32;

use crate::apart::outside::{self, Peer};
use crate::css::style::Cursor;
use crate::gfx::{IRect, Rect};
use crate::json::{self, Json};
use crate::net::csp::Csp;
use crate::net::login::Asker;
use crate::net::url::Url;
use crate::net::{net, Kind, Request};
use crate::obj;
use crate::page::input::{Key, Mods, Mouse, MouseKind};
use crate::page::frames::Open;
use crate::page::host::Nav;
use crate::page::storage::Map;
use crate::page::tab::{spawn, Config, Handle};
use crate::page::rest::{self, Rest};
use crate::page::windows::At;
use crate::page::{Cmd, Look, Out, Sink};
use crate::util::Bytes;
use adblock::Engine;
use ask::Then;
use filters::Builder;
use links::{Act, Links};
use screen::Screen;
use settings::{address, History, Settings};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the window reports. Positions are device pixels.
#[derive(Clone, Debug)]
pub enum WinEv {
    Size(i32, i32),
    /// The window is on a screen with other pixels. `Size` follows.
    #[cfg_attr(not(windows), allow(dead_code))]
    Scale(f32),
    Focus(bool),
    /// Minimised, or fully covered.
    Hidden(bool),
    Maximized(bool),
    Fullscreen(bool),
    Mouse { kind: MouseKind, x: f32, y: f32, button: u8, mods: Mods },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, mods: Mods },
    Key(Key),
    Paste(String),
    /// The clipboard has more than text: files, by their addresses, or a picture.
    Clip { text: String, uris: Vec<String>, png: Option<Vec<u8>> },
    /// Something has happened to a notice.
    Notice(u16, notice::Deed),
    /// Files from another program are dragged across the window.
    Drag(give::Guest),
    Expose,
    Close,
}

/// How often the number of blocked requests changes on the screen at most.
const COUNT: Duration = Duration::from_millis(300);
/// How long the window manager may take to fill the screen.
const PATIENCE: Duration = Duration::from_millis(400);

/// Directions for resizing, in the order of `_NET_WM_MOVERESIZE`; 8 moves the window.
pub type Edge = u8;

pub trait Window {
    /// Memory of a frame to be shown, `w * h` pixels. Keeps its contents between frames.
    fn buffer(&mut self, w: i32, h: i32) -> &mut [u32];
    /// Shows parts of the buffer.
    fn present(&mut self, parts: &[IRect]);
    fn title(&mut self, t: &str);
    /// What other programs call it, for their dialogs.
    #[cfg(target_os = "linux")]
    fn name(&self) -> String {
        String::new()
    }
    /// The same on Windows; 0 if there is no real one.
    #[cfg(windows)]
    fn handle(&self) -> usize {
        0
    }
    fn cursor(&mut self, c: Cursor, edge: Option<Edge>);
    fn minimize(&mut self);
    fn toggle_max(&mut self);
    /// Asks for the whole screen; `WinEv::Fullscreen` tells when it is there.
    fn fullscreen(&mut self, on: bool);
    /// Hides and confines the cursor and reports relative motion, for Pointer Lock.
    fn mouse_lock(&mut self, _on: bool) {}
    fn raise(&mut self);
    /// Lets the window manager move or resize the window with the pressed button.
    fn grab(&mut self, e: Edge);
    fn copy(&mut self, text: &str);
    /// Asks for the clipboard; it arrives as `WinEv::Paste` or `WinEv::Clip`.
    fn paste(&mut self);
    /// Tells the other program whether its files can be dropped here; asked for by each `Guest::Over`.
    fn dragged(&mut self, _ok: bool) {}
    /// They have been taken, or not.
    fn dropped(&mut self, _ok: bool) {}
    /// Shows a notice of a page outside of the window; `WinEv::Notice` tells what becomes of it. False if that does not work.
    fn notice(&mut self, _: &notice::Card) -> bool {
        false
    }
    fn hide_notice(&mut self, _no: u16) {}
}

pub enum Ev {
    /// Output of the page with this instance number.
    Page(u32, Out),
    Win(WinEv),
    /// Addresses from another start of the program; empty only raises the window.
    Open(Vec<String>),
    /// Filter lists were loaded: their contents by id, for the request to answer.
    Lists(Vec<(String, Result<(), String>)>, Option<u32>),
    Pass(pass::Note),
    /// What has become of looking for a new version.
    Update(Result<String, String>),
    /// Not from the process of a page.
    Login(crate::net::login::Login),
    /// Something has happened to a download.
    Load,
    /// From the dialog for files with this number.
    Give(u32, give::Note),
    /// From the folder of an extension.
    Exts(exts::Note),
    /// Whether `xdg-open` could open a confirmed link for another program, and its scheme for a failure hint.
    ExtOpened(bool, String),
    /// From the one who reads aloud.
    Said(speech::Said),
    /// What the system says about the passkey with this number.
    Key(u32, String),
    /// What a service worker wants.
    Serve(crate::serve::Want),
}

/// What runs the page of a tab: a process of its own, or a thread if Graviton is not locked in.
enum Page {
    Thread(Handle),
    Process(Peer),
}
impl Page {
    fn send(&self, c: Cmd) {
        match self {
            Page::Thread(h) => h.send(c),
            Page::Process(p) => p.send(c),
        }
    }
    /// Something that it said is taken care of now.
    fn heard(&self) {
        if let Page::Process(p) = self {
            p.heard();
        }
    }
}

impl Tab {
    /// For what the next page has to know as well.
    fn tell(&self, c: Cmd) {
        self.coming.iter().for_each(|n| n.page.send(c.clone()));
        self.live.iter().for_each(|h| h.send(c.clone()));
    }
}
struct Tab {
    id: u32,
    /// Changes whenever the page thread is replaced, so that late output is ignored.
    inst: u32,
    url: String,
    /// The address of the page that is there. `url` is already that of the next one while it is on its way.
    here: String,
    /// What the process has said last about its address, and whether that is where it wants to go.
    said: (String, bool),
    /// Of which document there is a whole picture, as `docs` counts them.
    drawn: Option<u32>,
    title: String,
    icon: String,
    /// Hash of the icon that the interface knows.
    shown: Option<u64>,
    category: String,
    parked: bool,
    loading: bool,
    crashed: bool,
    back: bool,
    forward: bool,
    zoom: f32,
    seen: Instant,
    live: Option<Page>,
    /// The process that takes over as soon as it has a page.
    coming: Option<Coming>,
    /// The places in the history that other processes have had, before those of this one and after them.
    past: Vec<Rest>,
    future: Vec<Rest>,
    /// What all of them have left in `sessionStorage`.
    sessions: HashMap<String, Map>,
    /// Since when the page has been asked to go to sleep, and whether somebody wanted that now.
    asleep: Option<(Instant, bool)>,
    /// What it was like before.
    rest: Option<Box<Rest>>,
    /// The page that has opened it, until its own page is asked for.
    from: Option<Url>,
    /// A form that goes there.
    post: Option<(String, Vec<u8>)>,
    /// What the policies of that page say, and whether it is a form.
    rules: (Csp, bool),
    /// The tab with that page, and whether nothing has been shown here since then.
    by: Option<(u32, bool)>,
    /// What plays, as bits from `rest.rs`.
    media: u8,
    /// How many documents it has had.
    docs: u32,
    told: ask::Told,
}

/// A process that is going to show a page of another site than the one before.
struct Coming {
    inst: u32,
    page: Page,
    way: Way,
    /// Where the page is that can be seen until then, and what it has said about its history.
    was: String,
    rest: Option<Box<Rest>>,
    /// What it has said about where it is, for other windows.
    here: Option<Out>,
    /// The page of another tab wants it, not the one that can be seen until then.
    pushed: bool,
    /// How many places it is before or after those of the page that can be seen, if somebody goes back or forward.
    far: i32,
    /// Where it goes, if a page wants that and not the user: until it is there, the address of the tab stays
    /// that of the page that can be seen.
    to: Option<String>,
    /// How often the page that can be seen has said what remains of it. It is asked once, or once more if
    /// somebody wanted it to sleep just before.
    slept: u8,
}
/// What becomes of the history then.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Push,
    Replace,
    /// To one of its parts, counted from the beginning.
    To(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Ui,
    Page,
    /// The page of an extension above that one.
    Pop,
}

/// Whether two addresses are of the same origin.
fn same(a: &str, b: &str) -> bool {
    crate::ext::hub::origin(a) == crate::ext::hub::origin(b)
}
/// How many places there are.
fn places(l: &[Rest]) -> usize {
    l.iter().map(|r| r.hist.len()).sum()
}
/// Whether `helper::allow` gives no more for this address than the file and what is next to it. A page
/// can say that it is at a folder, and next to a folder is everything around it.
fn plain_file(url: &str) -> bool {
    // Nowhere else does it give anything.
    if !cfg!(windows) {
        return true;
    }
    let Some(u) = Url::parse(url).filter(|u| u.scheme == "file") else { return false };
    let p = String::from_utf8_lossy(&crate::net::url::percent_decode(&u.path)).into_owned();
    crate::net::url::windows_path(&p).is_some_and(|p| std::path::Path::new(&p).is_file())
}
/// Takes out of a history what a new process must not get from the one before. A page that is all in its
/// address (`data:`) would run there before the process belongs to any site, so it only stays where the
/// process is for nothing else, see `Peer::send`.
fn sift(r: &mut Rest) {
    let data = |u: &str| Url::parse(u).is_some_and(|u| u.scheme == "data");
    if data(r.url()) {
        return;
    }
    let (at, mut i) = (r.at, 0);
    r.hist.retain(|e| {
        i += 1;
        let ok = !data(&e.url);
        r.at -= (!ok && i <= at) as usize;
        ok
    });
}
/// Gives a process what the sites it might belong to have in `sessionStorage`.
fn hand_on(l: &HashMap<String, Map>, to: &Page) {
    if let Page::Process(p) = to {
        p.sessions(l.clone());
    }
}
/// The parts of a history before and after the one of a new process, which `old` was before.
fn divide(mut past: Vec<Rest>, mut old: Rest, mut future: Vec<Rest>, way: Way) -> (Vec<Rest>, Vec<Rest>) {
    old.sessions.clear();
    match way {
        Way::Push => {
            old.hist.truncate(old.at + 1);
            past.push(old);
            future.clear();
        }
        Way::Replace => {
            let after = old.hist.split_off((old.at + 1).min(old.hist.len()));
            old.hist.truncate(old.at);
            old.at = old.at.saturating_sub(1);
            if !after.is_empty() {
                future.insert(0, Rest { hist: after, ..Default::default() });
            }
            if !old.hist.is_empty() {
                past.push(old);
            }
        }
        Way::To(i) => {
            past.push(old);
            past.append(&mut future);
            future = past.split_off((i + 1).min(past.len()));
            past.pop();
        }
    }
    // As many as a single page may have.
    while places(&past) > 60 {
        past.remove(0);
    }
    (past, future)
}

const CORE_LIST: &str = include_str!("../../filters/core.txt");
/// The filter lists in the form that is mapped, in the profile.
const PACKED: &str = "filters/rules.bin";
/// Lists are fetched again after this many days.
const LIST_DAYS: f64 = 4.;
/// How long one list may take. Nothing else about the lists takes effect until it is there.
const LIST_WAIT: Duration = Duration::from_secs(120);

/// An enabled filter list.
struct List {
    id: String,
    url: String,
    /// The one in the binary.
    core: bool,
    fetch: bool,
    file: PathBuf,
}

impl List {
    /// Fetches the list into its file.
    fn get(&self) -> Result<(), String> {
        let u = Url::parse(&self.url).filter(|u| u.is_http()).ok_or("not a web address")?;
        // The server sets the pace of every read, so the whole has a limit of its own.
        let (stop, (tx, rx)) = (Arc::new(std::sync::atomic::AtomicBool::new(false)), channel());
        net().fetch(Request { cancel: Some(stop.clone()), ..Request::get(u, Kind::Fetch, None) }, move |r| {
            let _ = tx.send(r);
        });
        let r = rx.recv_timeout(LIST_WAIT).map_err(|_| {
            stop.store(true, Ordering::Relaxed);
            "the server takes too long".to_string()
        })??;
        let t = r.text();
        if r.status != 200 || t.trim().is_empty() || t.trim_start().starts_with('<') {
            return Err(format!("the server did not send a list (HTTP {})", r.status));
        }
        let _ = std::fs::create_dir_all(self.file.parent().unwrap());
        settings::write(&self.file, &t);
        Ok(())
    }
}

/// Tells one state of the lists from another.
fn stamp(on: &[List]) -> u64 {
    let mut s = CORE_LIST.to_string();
    for l in on {
        let m = std::fs::metadata(&l.file).ok();
        let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        s += &format!("\n{} {} {} {t}", l.id, l.core, m.map_or(0, |m| m.len()));
    }
    filters::hash(s.as_bytes())
}
const NEW_TAB: &str = "graviton://newtab/";
const UI: u32 = 0;

/// The window without the interface, for a video or for everything.
#[derive(Default)]
struct Full {
    /// The tab whose page wants it.
    tab: Option<u32>,
    /// F11.
    all: bool,
    /// What the window manager was asked for last, and when. It answers late or never.
    asked: bool,
    since: Option<Instant>,
    /// What it says, and since when. The new size comes at about the same time.
    is: bool,
    heard: Option<Instant>,
    from: (i32, i32),
    /// Only the page can be seen.
    bare: bool,
    /// The tab that was told that it fills the screen, and those that wait for an answer.
    told: Option<u32>,
    wait: Vec<u32>,
}

pub struct Browser {
    win: Box<dyn Window>,
    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    dir: PathBuf,
    set: Settings,
    hist: History,
    /// Hash of the cookies that were saved last.
    cookies: u64,
    tabs: Vec<Tab>,
    links: Links,
    active: u32,
    next: u32,
    ui: Handle,
    scr: Screen,
    /// The interface's hole for the page, and what lies above that.
    geo: (Option<Rect>, Vec<(Rect, f32)>, f32),
    /// The tab whose page can be seen.
    page: Option<u32>,
    /// When to stop showing the previous tab while the new one has nothing to show.
    blank: Option<Instant>,
    size: (i32, i32),
    scale: f32,
    /// Size of the monitor.
    screen: (i32, i32),
    visible: bool,
    focus: Side,
    /// The tab whose page gets the keyboard back when its menu is closed.
    lent: Option<u32>,
    focused: bool,
    /// The tab holding pointer lock in this window, if any.
    locked_tab: Option<u32>,
    maximized: bool,
    full: Full,
    /// Side that got the button press; it receives everything until the release.
    grab: Option<Side>,
    over: Side,
    pointer: (f32, f32),
    cursors: [Cursor; 3],
    edge: Option<Edge>,
    /// Parts of the window to put together again.
    dirty: Vec<IRect>,
    tabs_dirty: bool,
    nav_dirty: bool,
    unsaved: bool,
    ticked: Instant,
    /// When the storage of pages was last written.
    stored: Instant,
    /// When the filter lists were last looked at, whether that is still going on, and whether they changed since.
    lists_at: Instant,
    lists_busy: bool,
    lists_again: bool,
    /// Logins from Proton Pass.
    pass: pass::Pass,
    /// Files that pages ask for.
    give: give::Give,
    /// The number of blocked requests that the interface shows, and since when.
    blocked: usize,
    counted: Instant,
    mem: Json,
    saved_mb: f64,
    /// Memory in use before tabs were suspended.
    before: Option<f64>,
    find: String,
    quit: bool,
    apart: bool,
    pub headless: bool,
    update: update::Update,
    /// Pictures of videos that go to the screen next, for `GRAVITON_LOG=film`.
    films: Option<Vec<(i64, Instant)>>,
    /// When somebody last did something.
    touched: Instant,
    /// How many tabs pages have opened since the last click or key.
    opened: u32,
    /// Tabs that went to sleep by themselves since the last notice.
    slept: usize,
    /// How full memory was at the last look (1 is the limit), whether that has been announced, and
    /// when pages were last asked to give back what they can do without.
    fill: f64,
    warned: bool,
    trimmed: Option<Instant>,
    /// Until when the page may take to write the report that was asked for.
    report: Option<Instant>,
    /// How long the last picture of a page that wakes up in front may stay.
    veil: Option<Instant>,
    asks: ask::Asks,
    notices: notice::Notices,
    talk: speech::Talk,
    keys: passkey::Keys,
    loads: downloads::Loads,
    exts: exts::Exts,
}

pub struct Options {
    pub dir: PathBuf,
    pub size: (i32, i32),
    pub scale: f32,
    /// Size of the monitor.
    pub screen: (i32, i32),
    pub urls: Vec<String>,
    pub headless: bool,
    /// Every tab gets a process.
    pub apart: bool,
    pub guests: Vec<exts::Guest>,
}

/// Memory of Graviton and its tabs.
fn used_mb() -> f64 {
    crate::system::memory().0 as f64 / 1048576. + outside::memory_mb()
}

/// From here on memory counts as nearly full, and down to here tabs are put to sleep.
const TIGHT: f64 = 0.9;
const ROOMY: f64 = 0.8;

impl Browser {
    pub fn new(win: Box<dyn Window>, tx: Sender<Ev>, rx: Receiver<Ev>, o: Options) -> Browser {
        let set = Settings::load(o.dir.join("settings.json"));
        let hist = History::load(o.dir.join("history.json"));
        let t = std::fs::read_to_string(o.dir.join("cookies.tsv")).unwrap_or_default();
        let cookies = filters::hash(t.as_bytes());
        *net().jar.lock().unwrap() = crate::net::cookies::Jar::deserialize(&t);
        let _ = crate::gfx::font::LIST.set(o.dir.join("fonts.tsv"));
        let _ = crate::page::compile::OWN.set(o.dir.join("code"));
        crate::page::storage::set_dir(o.dir.join("storage"));
        crate::idb::set_dir(o.dir.join("databases"));
        crate::serve::set_dir(o.dir.join("workers"));
        crate::serve::APART.store(o.apart, std::sync::atomic::Ordering::Relaxed);
        let t = tx.clone();
        crate::serve::set_shell(Box::new(move |w| drop(t.send(Ev::Serve(w)))));
        net().cache.open(o.dir.join("cache"));
        let (w, h) = (o.size.0 as f32 / o.scale, o.size.1 as f32 / o.scale);
        let t = tx.clone();
        let cfg = Config { w, h, scale: o.scale, look: Look { dark: true, ..Default::default() }, visible: true, screen: (o.screen.0 as f32 / o.scale, o.screen.1 as f32 / o.scale), outer: (w, h), privileged: true, headless: o.headless, within: None, around: (0, 0), sessions: Default::default() };
        let ui = spawn(cfg, Arc::new(move |x| {
            let _ = t.send(Ev::Page(UI, x));
        }));
        ui.send(Cmd::Navigate("graviton://chrome/index.html".into()));
        let now = Instant::now();
        let mut b = Browser {
            win,
            tx,
            rx,
            dir: o.dir,
            set,
            hist,
            cookies,
            tabs: vec![],
            links: Links::default(),
            active: 0,
            next: 1,
            ui,
            scr: Screen::default(),
            geo: (None, vec![], 0.),
            page: None,
            blank: None,
            size: o.size,
            scale: o.scale,
            screen: o.screen,
            visible: true,
            focus: Side::Page,
            lent: None,
            focused: true,
            locked_tab: None,
            maximized: false,
            full: Full::default(),
            grab: None,
            over: Side::Ui,
            pointer: (-1., -1.),
            cursors: [Cursor::Default; 3],
            edge: None,
            dirty: vec![],
            tabs_dirty: true,
            nav_dirty: true,
            unsaved: false,
            ticked: now,
            stored: now,
            blocked: usize::MAX,
            counted: now.checked_sub(COUNT).unwrap_or(now),
            mem: Json::Null,
            saved_mb: 0.,
            before: None,
            find: String::new(),
            quit: false,
            apart: o.apart,
            headless: o.headless,
            update: Default::default(),
            pass: Default::default(),
            give: Default::default(),
            lists_at: Instant::now(),
            lists_busy: false,
            lists_again: false,
            touched: Instant::now(),
            opened: 0,
            slept: 0,
            fill: 0.,
            warned: false,
            trimmed: None,
            report: None,
            veil: None,
            asks: Default::default(),
            notices: Default::default(),
            talk: Default::default(),
            keys: Default::default(),
            loads: Default::default(),
            exts: Default::default(),
            films: crate::util::logs("film").then(Vec::new),
        };
        if !b.apart {
            let tx = b.tx.clone();
            *net().logins.asker.write().unwrap() = Some(Asker(Arc::new(move |l| drop(tx.send(Ev::Login(l))))));
        }
        b.loads_start();
        b.apply_settings();
        b.pass_start();
        b.load_lists(false, None);
        // The pages that were open have to have their scripts in them.
        b.exts_start(o.guests);
        b.restore();
        o.urls.iter().for_each(|u| b.from_outside(u));
        b.focus_side(if b.tab().is_some_and(|t| b.is_new(&t.url)) { Side::Ui } else { Side::Page });
        b
    }

    /// Runs until the window is closed, or until `end`.
    pub fn run(&mut self, end: Option<Instant>) {
        while !self.quit {
            if end.is_some_and(|e| Instant::now() >= e) {
                return;
            }
            let mut wait = Duration::from_secs(5).saturating_sub(self.ticked.elapsed());
            if self.tabs_dirty || self.nav_dirty {
                wait = Duration::ZERO;
            }
            if self.scr.ui.0 > 0 && adblock::BLOCKED.load(Ordering::Relaxed) != self.blocked {
                wait = wait.min(COUNT.saturating_sub(self.counted.elapsed()).max(Duration::from_millis(20)));
            }
            for t in [self.blank, end, self.veil, self.report, self.ask_due(), self.loads.due(), self.exts_due(), self.full.since.map(|t| self.full.heard.map_or(t + PATIENCE, |h| h + PATIENCE / 4))].into_iter().flatten() {
                wait = wait.min(t.saturating_duration_since(Instant::now()));
            }
            match self.rx.recv_timeout(wait) {
                Ok(e) => {
                    self.event(e);
                    // Everything that is waiting is handled before painting once.
                    let t = Instant::now();
                    while t.elapsed() < Duration::from_millis(20) {
                        match self.rx.try_recv() {
                            Ok(e) => self.event(e),
                            Err(_) => break,
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.turn();
        }
    }

    fn turn(&mut self) {
        self.fill();
        if self.blank.is_some_and(|t| Instant::now() >= t) {
            self.blank = None;
            if self.page.is_some_and(|p| p != self.active) {
                self.no_page();
            }
        }
        if self.veil.is_some_and(|v| Instant::now() >= v) {
            self.lift_veil();
        }
        if self.report.take_if(|r| Instant::now() >= *r).is_some() {
            let text = self.tab().map(|t| {
                let why = if t.crashed { "The tab has stopped working." } else if t.live.is_none() { "The tab is asleep." } else { "The page does not answer." };
                crate::page::report::without(&t.url, why)
            });
            text.into_iter().for_each(|t| self.reported(t));
        }
        self.loads_turn();
        self.exts_turn();
        self.ask_turn();
        if self.ticked.elapsed() >= Duration::from_secs(5) {
            self.tick();
        }
        let n = adblock::BLOCKED.load(Ordering::Relaxed);
        // While a page loads this goes up all the time.
        if n != self.blocked && self.scr.ui.0 > 0 && self.counted.elapsed() >= COUNT {
            (self.blocked, self.counted) = (n, Instant::now());
            self.emit("ui:adblock", obj! {"blocked": n, "rules": adblock::rules()});
        }
        if std::mem::take(&mut self.tabs_dirty) {
            let v = self.snapshot();
            self.emit("ui:tabs", v);
        }
        if std::mem::take(&mut self.nav_dirty) {
            self.nav();
        }
        if !self.dirty.is_empty() && self.visible {
            self.compose();
        }
    }

    // ---------------------------------------------------------------- talking to the interface

    fn emit(&self, chan: &str, v: Json) {
        self.ui.send(Cmd::Emit { chan: chan.into(), args: Json::Arr(vec![v]).to_string() });
    }
    fn toast(&self, kind: &str, msg: &str) {
        self.emit("ui:notice", obj! {"kind": kind, "msg": msg});
    }

    fn snapshot(&mut self) -> Json {
        let asks: Vec<u32> = self.tabs.iter().map(|t| t.id).filter(|id| self.asking(*id)).collect();
        let tabs: Vec<Json> = self
            .tabs
            .iter_mut()
            .map(|t| {
                let mut v = obj! {
                    "id": t.id.to_string(), "url": t.url.as_str(), "title": t.title.as_str(), "category": t.category.as_str(),
                    "live": t.live.is_some(), "loading": t.loading, "crashed": t.crashed, "audible": t.media & rest::HEARD != 0 || self.talk.heard(t.id), "parked": t.parked, "asks": asks.contains(&t.id),
                };
                // The interface keeps the icons that it knows.
                let k = Some(filters::hash(t.icon.as_bytes()));
                if std::mem::replace(&mut t.shown, k) != k {
                    v.set("favicon", t.icon.as_str().into());
                }
                v
            })
            .collect();
        let order: Vec<Json> = self.tabs.iter().map(|t| t.id.to_string().into()).collect();
        obj! {"activeId": self.active.to_string(), "order": order, "tabs": tabs}
    }

    fn nav(&mut self) {
        let Some(t) = self.tab() else { return };
        // No lock for a certificate that was let through: nobody has verified who answers there.
        let secure = Url::parse(&t.url).is_some_and(|u| u.scheme == "https" && !net().is_cert_bypassed(&u.host, u.port.unwrap_or(443)));
        let v = obj! {
            "activeId": self.active.to_string(), "id": t.id.to_string(), "url": t.url.as_str(), "title": t.title.as_str(), "loading": t.loading,
            "canBack": t.back, "canFwd": t.forward, "favicon": t.icon.as_str(), "secure": secure, "isNtp": t.url.starts_with(NEW_TAB) || self.is_new(&t.url),
        };
        let title = if t.title.is_empty() { "Graviton".to_string() } else { format!("{} — Graviton", t.title) };
        self.win.title(&title);
        self.emit("ui:nav", v);
    }

    fn invoke(&mut self, id: u32, chan: &str, args: &str) {
        let args = json::parse(args).unwrap_or(Json::Null);
        let p = args.as_arr().first().cloned().unwrap_or(Json::Null);
        let tab = p.s("id").parse::<u32>().unwrap_or(0);
        let mut out = Json::Bool(true);
        match chan {
            "win:minimize" => self.win.minimize(),
            "win:maximize" | "win:toggleMax" => self.win.toggle_max(),
            "win:close" | "app:quit" => self.want_quit(),
            "ask:answer" => self.answered(&p),
            "load:pause" | "load:go" | "load:cancel" | "load:clear" => self.load_do(&chan[5..], p.n("id") as u32),
            "win:isMaximized" => out = self.maximized.into(),
            "files:say" | "files:cancel" => self.give_say(&chan[6..], &p),

            "tabs:create" => {
                // The address is a link of a page or from the history, not one that the user has typed: no file
                // becomes one that the user has opened by it, and only a page from a file leads to a file.
                let url = if p.s("url").is_empty() { NEW_TAB.to_string() } else { address(p.s("url"), &self.set) };
                let files = |t: &Tab| match &t.live {
                    Some(Page::Process(k)) => k.site() == Some("file:"),
                    _ => t.url.starts_with("file:"),
                };
                if Url::parse(&url).is_some_and(|u| u.scheme == "file") && !self.tab().is_some_and(files) {
                    self.toast("toast", "Web pages cannot open files on this computer.");
                } else {
                    let id = self.create(&url, Some(p.s("category")).filter(|c| !c.is_empty()), None, true);
                    out = id.to_string().into();
                }
            }
            "tabs:activate" => self.activate(tab),
            "tabs:close" => self.close_asking(tab),
            "tabs:closeOthers" => {
                let cat = self.get(tab).map(|t| t.category.clone());
                let l: Vec<u32> = self.tabs.iter().filter(|t| t.id != tab && Some(&t.category) == cat.as_ref()).map(|t| t.id).collect();
                // Or each of them would be woken up, only to be closed next.
                if l.contains(&self.active) {
                    self.activate(tab);
                }
                l.into_iter().for_each(|i| self.close_asking(i));
            }
            "tabs:duplicate" => self.duplicate(tab),
            "tabs:move" => self.move_tab(tab, p.s("category"), p.s("beforeId").parse().ok()),
            "tabs:suspend" => {
                // The active tab can only sleep when another one takes its place.
                if tab == self.active {
                    if let Some(o) = self.tabs.iter().find(|t| t.id != tab && t.live.is_some()).map(|t| t.id) {
                        self.activate(o);
                    }
                }
                out = self.suspend(tab, true).into();
            }
            "tabs:suspendAll" => {
                // Not those where something was typed: people do not think of them all.
                let l: Vec<u32> = self.tabs.iter().filter(|t| t.id != self.active && t.media & rest::TYPED == 0).map(|t| t.id).collect();
                out = l.into_iter().filter(|&i| self.suspend(i, true)).count().into();
            }
            "tabs:clearParked" => {
                // Tabs of other folders can be parked, too, if those are not restored at the start.
                let (a, set) = (self.active, &self.set);
                self.tabs.retain(|t| !t.parked || t.id == a || !set.is_waste(&t.category));
                let gone: Vec<u32> = self.links.tabs().filter(|i| self.get(*i).is_none()).collect();
                for id in gone {
                    let l = self.links.gone(id);
                    self.acts(l);
                }
                self.changed();
            }

            "nav:goto" => {
                // Some words hand what follows to an extension.
                let to = if self.exts.hub.is_empty() { None } else { self.exts(|h, b| h.entered(p.s("url"), false, b)) };
                if let Some(id) = to {
                    self.exts_used(id);
                } else {
                    let u = address(p.s("url"), &self.set);
                    helper::allow(&u);
                    self.goto(&u);
                }
                self.focus_side(Side::Page);
            }
            "nav:action" => self.action(p.s("action")),
            "nav:normalize" => out = address(p.s("text"), &self.set).into(),
            "find:query" => {
                let t = p.s("text").to_string();
                let same = t == self.find;
                self.find = t.clone();
                let step = if !same || !p.b("next") { 0 } else if p.b("forward") { 1 } else { -1 };
                self.send(Cmd::Find { text: t, step });
            }
            "find:stop" => {
                self.find.clear();
                self.send(Cmd::Find { text: String::new(), step: 0 });
            }

            // The interface has just started.
            // It may have missed the first one.
            "app:ready" if self.asks_again() => {}
            "app:ready" if self.focus == Side::Ui => self.emit("ui:omniboxFocus", Json::Null),
            "app:ready" => {}
            "settings:get" => out = self.set.v.clone(),
            "settings:engines" => {
                let e = settings::ENGINES.iter().map(|e| (e.0.to_string(), obj! {"name": e.1, "url": e.2})).collect();
                out = obj! {"engines": Json::Obj(e), "current": self.set.engine()};
            }
            "settings:set" => {
                self.set.set(&p);
                self.apply_settings();
                if p.get("webDark").is_some() || p.get("webDarkOff").is_some() {
                    let l = self.look();
                    self.tabs.iter().for_each(|t| t.tell(Cmd::Look(l.clone())));
                }
                if p.get("pageZoom").is_some() {
                    let z = self.default_zoom();
                    self.tabs.iter_mut().for_each(|t| t.zoom = z);
                    self.place();
                }
                if p.get("categories").is_some() {
                    let d = self.set.v.s("defaultCategory").to_string();
                    let set = &self.set;
                    self.tabs.iter_mut().filter(|t| !set.has_category(&t.category)).for_each(|t| t.category = d.clone());
                    self.changed();
                }
                out = self.set.v.clone();
            }

            "adblock:stats" => out = obj! {"blocked": adblock::BLOCKED.load(Ordering::Relaxed), "rules": adblock::rules()},
            "adblock:updateAll" => return self.load_lists(true, Some(id)),
            "adblock:setList" => {
                let on = p.b("enabled");
                self.edit_lists(|l| l.iter_mut().filter(|l| l.s("id") == p.s("id")).for_each(|l| l.set("enabled", on.into())));
            }
            "adblock:addList" => {
                let url = p.s("url").to_string();
                let name = Some(p.s("name")).filter(|n| !n.is_empty()).unwrap_or(&url).to_string();
                let new = obj! {"id": format!("l{:x}", settings::now_ms() as u64), "name": name, "url": url, "enabled": true};
                self.edit_lists(|l| l.push(new));
            }
            "adblock:removeList" => self.edit_lists(|l| l.retain(|l| l.s("id") != p.s("id") || l.b("builtin"))),

            "pass:state" => out = self.pass_state(),
            "pass:ask" => self.send(Cmd::AskLogins),
            _ if chan.starts_with("pass:") => self.pass_do(&chan[5..], &p),

            "palette:search" => {
                let q = p.s("q").to_lowercase();
                let row = |kind: &str, id: Json, title: &str, url: &str| obj! {"kind": kind, "id": id, "title": if title.is_empty() { url } else { title }, "sub": url};
                let mut v: Vec<Json> = self.tabs.iter().filter(|t| format!("{} {}", t.title, t.url).to_lowercase().contains(&q)).take(8).map(|t| row(if t.parked { "parked" } else { "tab" }, t.id.to_string().into(), &t.title, &t.url)).collect();
                v.extend(self.hist.search(&q, 10).into_iter().map(|(u, t)| row("history", Json::Null, t, u)));
                out = v.into();
            }
            "security:info" => out = secinfo::info(p.s("url")),
            "security:revokeCert" => out = secinfo::revoke(p.s("url")),
            "search:suggest" => {
                let q = p.s("q").to_string();
                let allow = suggest::online_enabled(&self.set.v);
                let hist: Vec<(String, String)> = self.hist.search(&q, 12).into_iter().map(|(u, t)| (t.to_string(), u.to_string())).collect();
                let local = suggest::local_from(self.tabs.iter().map(|t| (t.title.as_str(), t.url.as_str())), hist, &q);
                suggest::reply(self.ui.tx.clone(), id, &q, &self.set, allow, local);
                return;
            }
            "mem:stats" => out = self.mem_stats(),
            "clipboard:write" => self.win.copy(p.s("text")),
            "page:report" => {
                self.send(Cmd::Report);
                let live = self.tab().is_some_and(|t| t.live.is_some());
                self.report = Some(Instant::now() + if live { Duration::from_secs(3) } else { Duration::ZERO });
            }
            "page:focus" => self.give_back(),
            "app:version" => out = env!("CARGO_PKG_VERSION").into(),
            "update:state" => out = self.update_state(),
            _ if chan.starts_with("update:") => self.update_do(&chan[7..]),
            "app:openDataDir" => drop(helper::ask(&["show", "data"])),
            "app:openDownloads" => drop(helper::ask(&["show", "downloads"])),
            "app:lock" => out = crate::lock::state().into(),
            "data:clear" => self.clear(p.b("cache"), p.b("cookies"), p.b("history")),
            _ if chan.starts_with("ext:") => match self.exts_do(&chan[4..], &p) {
                Ok(v) => out = v,
                Err(e) => return self.ui.send(Cmd::Reply { id, ok: false, json: e }),
            },
            _ => return self.ui.send(Cmd::Reply { id, ok: false, json: format!("Unknown channel {chan}") }),
        }
        self.ui.send(Cmd::Reply { id, ok: true, json: out.to_string() });
    }

    // ---------------------------------------------------------------- settings and data

    fn default_zoom(&self) -> f32 {
        (self.set.v.n("pageZoom") as f32).clamp(0.3, 3.)
    }

    fn apply_settings(&mut self) {
        self.set_rights();
        let s = &self.set;
        let (blocks, hides) = (s.group("adblock", "enabled"), s.group("adblock", "cosmetic"));
        let spared: Vec<String> = s.v.get("adblock").and_then(|a| a.get("spared")).map_or(&[][..], Json::as_arr).iter().filter_map(|h| h.as_str().map(str::to_string)).collect();
        adblock::set(blocks, hides, spared.clone());
        net().strict_third_party.store(s.group("adblock", "strictTracking"), Ordering::Relaxed);
        crate::page::media::AVOID_AV1.store(s.v.b("avoidAv1"), Ordering::Relaxed);
        let data = obj! {
            "theme": s.v.s("theme"), "accent": s.v.s("accent"), "reduceMotion": s.v.b("reduceMotion"), "engineUrl": s.engine(),
            "quickLinks": s.list("quickLinks").to_vec(), "showClock": s.v.b("ntpShowClock"),
        };
        outside::settings(crate::apart::Settings { blocks, hides, spared, avoid_av1: s.v.b("avoidAv1"), exts: !crate::ext::store::live().is_empty() });
        // The text ends up inside a script element.
        let data = data.to_string().replace('<', "\\u003c");
        let old = std::mem::replace(&mut *crate::page::NEW_TAB.lock().unwrap(), data.clone());
        // Open ones start again, as they got the old state from the beginning.
        let open: Vec<u32> = self.tabs.iter().filter(|t| old != data && t.url == NEW_TAB && t.live.is_some() && t.coming.is_none()).map(|t| t.id).collect();
        for id in open {
            self.get_mut(id).unwrap().live = None;
            self.wake(id, self.visible && id == self.active);
        }
    }

    fn look(&self) -> Look {
        let k = self.set.v.s("webDark");
        Look { dark: k != "light", force: k == "force", except: Arc::new(self.set.list("webDarkOff").iter().filter_map(|h| h.as_str().map(str::to_string)).collect()) }
    }

    fn clear(&mut self, cache: bool, cookies: bool, history: bool) {
        if cache {
            net().cache.clear();
        }
        if cookies {
            net().jar.lock().unwrap().remove("explicit", |_| true);
            net().logins.clear();
            outside::cookies_changed();
            outside::cleared();
            // Also what sleeping pages have left of it, and what waits for a process to say where it belongs.
            // A page that is there still has its own.
            for t in &mut self.tabs {
                t.sessions.clear();
                t.rest.iter_mut().for_each(|r| r.sessions.clear());
                t.coming.iter().map(|c| &c.page).chain(&t.live).for_each(|p| hand_on(&t.sessions, p));
            }
        }
        if history {
            self.hist.clear();
            self.exts.closed.clear();
        }
    }

    fn edit_lists(&mut self, f: impl FnOnce(&mut Vec<Json>)) {
        let mut l = self.set.v.get("adblock").and_then(|a| a.get("lists")).map_or(vec![], |l| l.as_arr().to_vec());
        f(&mut l);
        self.set.set(&obj! {"adblock": obj! {"lists": l}});
        self.load_lists(false, None);
    }

    fn list_file(&self, id: &str) -> PathBuf {
        self.dir.join("filters").join(id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>() + ".txt")
    }

    /// The enabled filter lists. Those that are missing or old, or all if `fresh` is set, are to be fetched.
    fn lists(&self, fresh: bool) -> Vec<List> {
        let now = settings::now_ms();
        let all = self.set.v.get("adblock").and_then(|a| a.get("lists")).map_or(&[][..], Json::as_arr);
        let list = |l: &Json| {
            let (file, core) = (self.list_file(l.s("id")), l.b("builtin"));
            let old = fresh || now - l.n("updatedAt") > LIST_DAYS * 864e5 || !file.exists();
            List { id: l.s("id").into(), url: l.s("url").into(), core, fetch: old && !core, file }
        };
        all.iter().filter(|l| l.b("enabled")).map(list).collect()
    }

    /// Starts using what was packed from these lists. `false` if that is out of date.
    fn use_lists(&self, on: &[List]) -> bool {
        let Ok(f) = std::fs::File::open(self.dir.join(PACKED)) else { return false };
        let Some(e) = Bytes::of(&f).and_then(|b| Engine::open(b, stamp(on))) else { return false };
        adblock::install(e);
        outside::rules(f, stamp(on));
        true
    }

    /// Puts the enabled filter lists to use; fetches and packs them in the background if needed.
    fn load_lists(&mut self, fresh: bool, reply: Option<u32>) {
        self.lists_at = Instant::now();
        let on = self.lists(fresh);
        let ready = self.use_lists(&on);
        if !ready && adblock::rules() == 0 {
            // Until the others are there.
            let mut b = Builder::default();
            b.add(if on.iter().any(|l| l.core) { CORE_LIST } else { "" });
            adblock::install(Engine::open(Bytes::Own(b.finish(0)), 0).unwrap());
        }
        if ready && !on.iter().any(|l| l.fetch) {
            return self.lists_loaded(vec![], reply);
        }
        if std::mem::replace(&mut self.lists_busy, true) {
            self.lists_again = true;
            return reply.into_iter().for_each(|id| self.ui.send(Cmd::Reply { id, ok: true, json: "true".into() }));
        }
        let (tx, packed) = (self.tx.clone(), self.dir.join(PACKED));
        std::thread::spawn(move || {
            let got = on.iter().filter(|l| l.fetch).map(|l| (l.id.clone(), l.get())).collect();
            let mut b = Builder::default();
            for l in &on {
                match l.core {
                    true => b.add(CORE_LIST),
                    false => b.add(&std::fs::read_to_string(&l.file).unwrap_or_default()),
                }
            }
            let _ = std::fs::create_dir_all(packed.parent().unwrap());
            settings::write(&packed, b.finish(stamp(&on)));
            crate::page::trim_heap();
            let _ = tx.send(Ev::Lists(got, reply));
        });
    }

    /// `got`: the lists that were fetched, or why they were not.
    fn lists_loaded(&mut self, got: Vec<(String, Result<(), String>)>, reply: Option<u32>) {
        let mut lists = self.set.v.get("adblock").and_then(|a| a.get("lists")).map_or(vec![], |l| l.as_arr().to_vec());
        for (id, r) in &got {
            let Some(l) = lists.iter_mut().find(|l| l.s("id") == id) else { continue };
            match r {
                Ok(()) => l.set("updatedAt", settings::now_ms().into()),
                Err(e) if reply.is_some() => {
                    let t = format!("Filter list {}: {e}", l.s("name"));
                    self.toast("toast", &t);
                }
                // Nobody asked for it now; there is another try in an hour.
                Err(_) => {}
            }
        }
        if !got.is_empty() {
            self.set.set(&obj! {"adblock": obj! {"lists": lists}});
        }
        self.blocked = usize::MAX;
        if let Some(id) = reply {
            self.toast("toast", &format!("Filters updated — {} rules active", adblock::rules()));
            self.ui.send(Cmd::Reply { id, ok: true, json: "true".into() });
        }
    }

    fn mem_stats(&self) -> Json {
        let n = |f: &dyn Fn(&Tab) -> bool| self.tabs.iter().filter(|t| f(t)).count();
        obj! {
            "totalMB": used_mb().round(), "tabs": self.tabs.len(), "live": n(&|t| t.live.is_some()),
            "asleep": n(&|t| t.live.is_none() && !t.parked), "parked": n(&|t| t.parked), "savedMB": self.saved_mb.round(),
            "limitMB": self.set.v.n("memoryLimitMB"), "tight": self.fill >= TIGHT, "computerMB": crate::system::computer_mb().1.round(),
        }
    }

    /// Housekeeping every five seconds.
    fn tick(&mut self) {
        self.ticked = Instant::now();
        if self.lists_at.elapsed() > Duration::from_secs(3600) {
            self.load_lists(false, None);
        }
        if let Some(b) = self.before.take() {
            self.saved_mb += (b - used_mb()).max(0.);
        }
        self.update_look();
        self.sleep_all();
        self.make_room();
        let n = std::mem::take(&mut self.slept);
        if n > 0 && self.set.v.b("suspendToasts") {
            self.emit("ui:notice", obj! {"kind": "suspend", "count": n});
        }
        if self.visible {
            let m = self.mem_stats();
            if m != self.mem {
                self.mem = m.clone();
                self.emit("ui:mem", m);
            }
        }
        if std::mem::take(&mut self.unsaved) {
            self.save_session();
        }
        if self.stored.elapsed() > Duration::from_secs(60) {
            // Pages can stay open for days.
            self.stored = Instant::now();
            crate::page::storage::save();
        }
        self.set.save();
        self.hist.save();
        self.save_cookies();
    }

    /// Puts tabs to sleep that nobody has used for long enough.
    fn sleep_all(&mut self) {
        let (any, film, front) = (self.set.v.n("suspendAfterMin"), self.set.v.n("suspendVideoMin"), self.set.v.n("suspendFrontMin"));
        let (active, touched) = (self.active, self.touched);
        let mut old = vec![];
        let idle = self.set.v.s("suspendWhen") != "full";
        let asks: Vec<u32> = self.tabs.iter().map(|t| t.id).filter(|id| self.asking(*id)).collect();
        let awake: Vec<u32> = self.tabs.iter().filter(|t| t.live.is_some()).map(|t| t.id).collect();
        for t in self.tabs.iter_mut().filter(|t| t.live.is_some()) {
            if t.media & rest::HEARD != 0 || self.talk.heard(t.id) {
                // Somebody listens.
                t.seen = Instant::now();
            }
            let (since, mins) = if t.id == active {
                (t.seen.max(touched), if t.media & rest::PLAYS != 0 || !t.url.starts_with("http") || self.full.bare { 0. } else { front })
            } else if t.media & rest::FILM != 0 && film > 0. && (any == 0. || film < any) {
                (t.seen, film)
            } else {
                (t.seen, any)
            };
            // Sleep would end what goes on between a page and the windows that it has opened.
            let due = idle && mins > 0. && !t.loading && !asks.contains(&t.id) && !self.links.any(t.id, |b| awake.contains(&b)) && since.elapsed().as_secs_f64() > mins * 60.;
            if due || t.asleep.is_some() {
                old.push(t.id);
            }
        }
        for id in old {
            match self.get(id).unwrap().asleep {
                // It does not answer, perhaps because its scripts never end. What was typed there is worth more.
                Some((t, false)) if t.elapsed() > Duration::from_secs(4) && self.get(id).unwrap().media & rest::TYPED != 0 => {
                    let t = self.get_mut(id).unwrap();
                    (t.asleep, t.seen) = (None, Instant::now());
                }
                Some((t, _)) if t.elapsed() > Duration::from_secs(4) => self.laid(id, None),
                Some(_) => {}
                None => {
                    self.suspend(id, false);
                }
            }
        }
    }

    /// Keeps Graviton below the memory it may use: one tab after the other goes to sleep, starting
    /// with the one that has not been used for longest, until there is room again.
    fn make_room(&mut self) {
        let limit = self.set.v.n("memoryLimitMB");
        let mut fill = if limit > 0. { used_mb() / limit } else { 0. };
        if self.set.v.s("suspendWhen") == "full" {
            // Somebody who relies on this alone also wants it when the computer runs out.
            let (free, all) = crate::system::computer_mb();
            fill = fill.max(if all > 0. { 1. - free / all } else { 0. });
        }
        let was = std::mem::replace(&mut self.fill, fill);
        if fill < if was >= ROOMY { ROOMY } else { TIGHT } {
            self.warned &= fill >= ROOMY;
            return;
        }
        // Look again soon.
        self.ticked = Instant::now().checked_sub(Duration::from_secs(4)).unwrap_or(self.ticked);
        if self.tabs.iter().any(|t| t.asleep.is_some()) {
            return;
        }
        let wait = Duration::from_secs(if fill >= 1. { 3 } else { 20 });
        let can = |t: &&Tab| t.live.is_some() && t.id != self.active && !t.loading && !self.asking(t.id) && t.media & rest::HEARD == 0 && t.seen.elapsed() > wait && !self.links.any(t.id, |b| self.get(b).is_some_and(|b| b.live.is_some()));
        if let Some(id) = self.tabs.iter().filter(can).min_by_key(|t| t.seen).map(|t| t.id) {
            self.suspend(id, false);
            return;
        }
        if self.trimmed.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            self.trimmed = Some(Instant::now());
            for t in &self.tabs {
                if let Some(h) = &t.live {
                    h.send(Cmd::Trim);
                }
            }
        } else if fill >= 1. && self.trimmed.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) && !std::mem::replace(&mut self.warned, true) {
            self.emit("ui:notice", obj! {"kind": "full", "msg": if limit > 0. && used_mb() > limit { "Over the memory limit, and no other tab can sleep right now" } else { "Memory is full, and no other tab can sleep right now" }});
        }
    }

    /// Somebody is here. Returns whether the tab in front had been asleep.
    fn touch(&mut self) -> bool {
        self.touched = Instant::now();
        let id = self.active;
        let Some(t) = self.get_mut(id) else { return false };
        t.asleep = None;
        if t.live.is_some() || t.crashed || t.rest.is_none() {
            return false;
        }
        // What was there stays until the page is there again.
        self.sync();
        let there = self.page == Some(id) && self.scr.draw_veil(&mut *self.win);
        self.veil = there.then(|| Instant::now() + Duration::from_secs(6));
        self.wake(id, self.visible);
        self.changed();
        true
    }

    fn save_cookies(&mut self) {
        let t = net().jar.lock().unwrap().serialize();
        let k = filters::hash(t.as_bytes());
        if std::mem::replace(&mut self.cookies, k) != k {
            settings::write(&self.dir.join("cookies.tsv"), &t);
        }
    }

    // ---------------------------------------------------------------- session

    fn save_session(&self) {
        let lazy = self.set.v.b("lazyRestore");
        let tabs: Vec<Json> = self
            .tabs
            .iter()
            .map(|t| {
                // They are of the page that is there, and `url` may be that of the next one.
                let (title, icon) = if t.here.is_empty() || same(&t.here, &t.url) { (t.title.as_str(), t.icon.as_str()) } else { ("", "") };
                let mut v = obj! {"id": t.id.to_string(), "url": t.url.as_str(), "title": title, "favicon": icon, "category": t.category.as_str(), "parked": t.parked || t.live.is_none() && !lazy};
                // A page could say that it is some other file, or a folder, only to be let at that after the next
                // start: also one that is a thread now, for a start when pages are locked in.
                if t.url.starts_with("file:") && !(helper::allowed(&t.url) && plain_file(&t.url)) {
                    v.set("stray", true.into());
                }
                if let Some(r) = t.rest.as_ref().filter(|r| r.url() == t.url) {
                    v.set("scroll", (r.scroll().1 as f64).into());
                    v.set("film", r.film.as_str().into());
                }
                v
            })
            .collect();
        settings::write(&self.dir.join("session.json"), &obj! {"v": 1., "activeId": self.active.to_string(), "tabs": tabs}.to_string());
    }

    fn restore(&mut self) {
        let s = std::fs::read_to_string(self.dir.join("session.json")).ok().and_then(|t| json::parse(&t)).filter(|_| self.set.v.b("restoreSession"));
        let mut show = 0;
        if let Some(s) = s {
            let allow: Option<Vec<String>> = self.set.v.get("restoreCategories").filter(|c| **c != Json::Null).map(|c| c.as_arr().iter().filter_map(|c| c.as_str().map(String::from)).collect());
            for e in s.get("tabs").map_or(&[][..], Json::as_arr).iter().filter(|e| !e.s("url").is_empty()) {
                let mut cat = e.s("category").to_string();
                if !self.set.has_category(&cat) {
                    cat = self.set.v.s("defaultCategory").into();
                }
                // Tabs in Waste stay listed but never load by themselves.
                let parked = e.b("parked") || self.set.is_waste(&cat) || allow.as_ref().is_some_and(|a| !a.contains(&cat));
                // It was the user who has opened it, unless it is said there that it was not. A folder would
                // let pages at more than they had before.
                if !e.b("stray") && plain_file(e.s("url")) {
                    helper::allow(e.s("url"));
                }
                let id = self.add(e.s("url"), &cat, None);
                let was = e.s("id") == s.s("activeId");
                let t = self.get_mut(id).unwrap();
                (t.title, t.icon, t.parked) = (e.s("title").into(), e.s("favicon").into(), parked);
                if e.n("scroll") > 0. || !e.s("film").is_empty() {
                    t.rest = Some(Box::new(Rest::new(e.s("url"), e.s("title"), (0., e.n("scroll") as f32), e.s("film"))));
                }
                if !parked && (show == 0 || was) {
                    show = id;
                }
            }
        }
        if show != 0 {
            self.activate(show);
        } else {
            self.create(NEW_TAB, None, None, true);
        }
        if !self.set.v.b("lazyRestore") {
            let l: Vec<u32> = self.tabs.iter().filter(|t| !t.parked).map(|t| t.id).collect();
            l.into_iter().for_each(|i| self.wake(i, false));
        }
    }

    // ---------------------------------------------------------------- tabs

    fn get(&self, id: u32) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    fn get_mut(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    fn tab(&self) -> Option<&Tab> {
        self.get(self.active)
    }
    fn send(&self, c: Cmd) {
        if let Some(h) = self.tab().and_then(|t| t.live.as_ref()) {
            h.send(c);
        }
    }
    fn changed(&mut self) {
        (self.tabs_dirty, self.nav_dirty, self.unsaved) = (true, true, true);
    }

    fn add(&mut self, url: &str, category: &str, after: Option<u32>) -> u32 {
        let id = self.next;
        self.next += 1;
        let t = Tab {
            id,
            inst: 0,
            url: url.into(),
            here: url.into(),
            said: Default::default(),
            drawn: None,
            title: String::new(),
            icon: String::new(),
            shown: None,
            category: category.into(),
            parked: false,
            loading: false,
            crashed: false,
            back: false,
            forward: false,
            zoom: self.default_zoom(),
            seen: Instant::now(),
            asleep: None,
            rest: None,
            from: None,
            post: None,
            rules: Default::default(),
            by: None,
            media: 0,
            docs: 0,
            told: Default::default(),
            live: None,
            coming: None,
            past: vec![],
            future: vec![],
            sessions: HashMap::new(),
        };
        let at = after.and_then(|a| self.tabs.iter().position(|t| t.id == a)).map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, t);
        id
    }

    /// Whether this is what a new tab shows.
    fn is_new(&self, url: &str) -> bool {
        url == NEW_TAB || self.exts.new_tab.as_deref() == Some(url)
    }
    fn create(&mut self, url: &str, category: Option<&str>, after: Option<u32>, activate: bool) -> u32 {
        // An extension can have a page of its own for that.
        let own = self.exts.new_tab.clone().filter(|_| url == NEW_TAB);
        let url = own.as_deref().unwrap_or(url);
        let cat = self.set.category_for(category, self.tab().map(|t| t.category.as_str())).to_string();
        let id = self.add(url, &cat, after);
        self.show_new(id, activate);
        id
    }
    /// An address from the command line or another program. It has nothing to do with the active tab.
    fn from_outside(&mut self, url: &str) {
        let (url, cat) = (address(url, &self.set), self.set.v.s("defaultCategory").to_string());
        helper::allow(&url);
        self.create(&url, Some(&cat), None, true);
    }
    fn show_new(&mut self, id: u32, activate: bool) {
        if activate {
            self.activate(id);
            if self.get(id).is_some_and(|t| self.is_new(&t.url)) && self.scr.ui.0 > 0 {
                self.focus_side(Side::Ui);
                // The address of the tab before must be gone when somebody starts to type.
                self.nav();
                self.emit("ui:omniboxFocus", Json::Null);
            }
        } else {
            self.wake(id, false);
        }
        self.changed();
    }

    fn duplicate(&mut self, id: u32) {
        if let Some((u, c)) = self.get(id).map(|t| (t.url.clone(), t.category.clone())) {
            self.create(&u, Some(&c), Some(id), true);
        }
    }

    /// Brings the window in line with who wants to fill the screen. Everything changes in one
    /// step when the window has its new size, so that pages are laid out only once.
    fn fill(&mut self) {
        if self.full.tab.is_some_and(|t| t != self.active || self.get(t).is_none_or(|t| t.live.is_none())) {
            self.full.tab = None;
        }
        let want = self.full.tab.is_some() || self.full.all;
        if want != self.full.asked {
            (self.full.asked, self.full.since, self.full.heard, self.full.from) = (want, Some(Instant::now()), None, self.size);
            self.win.fullscreen(want);
        }
        if let Some(t) = self.full.since.map(|t| t + PATIENCE) {
            let t = if self.full.is != want { t } else if self.size == self.full.from { self.full.heard.map_or(t, |h| h + PATIENCE / 4) } else { Instant::now() };
            if t > Instant::now() {
                return;
            }
        }
        self.full.since = None;
        let bare = self.full.tab.is_some() || want && self.focus == Side::Page;
        if bare != self.full.bare {
            self.full.bare = bare;
            self.edge = None;
            self.emit("ui:bare", bare.into());
            // Other parts of it can be seen now. Nothing changes before those are there.
            self.scr.ui = (0, 0);
            self.ui.send(Cmd::Bare(bare));
            self.damage_all();
            self.place();
        }
        let tell = |id: u32, on: bool| {
            if let Some(h) = self.get(id).and_then(|t| t.live.as_ref()) {
                h.send(Cmd::Fullscreen(on));
            }
        };
        let (new, old) = (self.full.tab, self.full.told);
        if let Some(o) = old.filter(|_| old != new) {
            tell(o, false);
        }
        self.full.wait.iter().filter(|w| Some(**w) != old || new == old).for_each(|w| tell(*w, Some(*w) == new));
        self.full.wait.clear();
        if new.is_some() && new != old {
            self.toast("info", "Press Esc to leave fullscreen");
        }
        self.full.told = new;
    }

    /// Where the page goes, in device pixels.
    fn hole(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.room();
        let side = if self.full.bare { 0 } else { self.pop_takes(w) };
        (if self.set.v.s("sidebarSide") == "right" { x + side } else { x }, y, w - side, h)
    }
    /// The same with what a page of an extension at the side takes of it.
    fn room(&self) -> (i32, i32, i32, i32) {
        if self.full.bare {
            return (0, 0, self.size.0, self.size.1);
        }
        let k = self.scale;
        let r = match self.geo.0 {
            Some(r) => r,
            None => {
                // The interface has not been laid out yet; this is close to what it will say.
                let v = &self.set.v;
                let z = v.n("uiScale").max(0.5) as f32;
                let side = if v.b("tabLabels") { v.n("sidebarWidth") as f32 } else { 64. } * z + 14.;
                let top = if v.b("topBar") { 16. + 42. * z } else { 44. };
                let (w, h) = (self.size.0 as f32 / k, self.size.1 as f32 / k);
                if v.s("sidebarSide") == "top" {
                    let top = 20. + 84. * z;
                    return self.device(Rect::new(8., top, w - 16., h - top - 8.));
                }
                Rect::new(if v.s("sidebarSide") == "right" { 8. } else { side }, top, w - side - 8., h - top - 8.)
            }
        };
        self.device(r)
    }
    fn device(&self, r: Rect) -> (i32, i32, i32, i32) {
        let r = crate::page::device(&r, self.scale);
        (r.x0, r.y0, r.w(), r.h())
    }

    /// Starts what runs a page for a tab, with a new number. `home`: it shows the new-tab page.
    fn start(&mut self, id: u32, visible: bool, home: bool, sessions: Option<HashMap<String, Map>>) -> Option<(u32, Page)> {
        let (_, _, w, h) = self.hole();
        let k = self.scale * self.get(id)?.zoom;
        let r = self.start_sized((w as f32 / k, h as f32 / k, k), self.outer(), visible, home, sessions);
        r.iter().for_each(|p| crate::ext::traffic::seat(p.0, id));
        r
    }
    fn start_sized(&mut self, size: (f32, f32, f32), outer: (f32, f32), visible: bool, home: bool, sessions: Option<HashMap<String, Map>>) -> Option<(u32, Page)> {
        let inst = self.next;
        self.next += 1;
        let (screen, headless, look, tx) = ((self.screen.0 as f32 / self.scale, self.screen.1 as f32 / self.scale), self.headless, self.look(), self.tx.clone());
        let out: Sink = Arc::new(move |x| drop(tx.send(Ev::Page(inst, x))));
        if !self.apart {
            let cfg = Config { w: size.0, h: size.1, scale: size.2, look, visible, screen, outer, privileged: false, headless, within: None, around: (0, 0), sessions: Default::default() };
            // Its thread takes that over.
            crate::ext::traffic::be(inst);
            let h = spawn(cfg, out);
            crate::ext::traffic::be(0);
            return Some((inst, Page::Thread(h)));
        }
        let home = home.then(|| crate::page::NEW_TAB.lock().unwrap().clone());
        let p = outside::spawn(crate::apart::Start { size, look, visible, screen, outer, headless, around: (0, 0), home }, sessions, inst, out);
        p.inspect_err(|e| eprintln!("graviton: cannot start a process for a tab: {e}")).ok().map(|p| (inst, Page::Process(p)))
    }

    /// The user wants what is in the clipboard.
    fn paste(&mut self) {
        // Whatever comes now is meant, also if an extension has asked for it before.
        self.exts.late = None;
        self.win.paste();
    }

    /// Starts the page of a tab.
    fn wake(&mut self, id: u32, visible: bool) {
        let Some(t) = self.get_mut(id).filter(|t| t.live.is_none()) else { return };
        (t.coming, t.loading, t.parked, t.crashed) = (None, true, false, false);
        // The new process has nothing of what was here before, also if it never says so.
        if !same(&t.here, &t.url) {
            (t.title, t.icon) = Default::default();
        }
        (t.here, t.said, t.drawn) = Default::default();
        let (r, home) = (t.rest.take().filter(|r| r.url() == t.url), t.url.starts_with(NEW_TAB));
        let (post, (rules, form)) = (t.post.take(), std::mem::take(&mut t.rules));
        if let Some(r) = &r {
            t.sessions.extend(r.sessions.clone());
        }
        let sessions = t.sessions.clone();
        let new = self.start(id, visible, home, Some(sessions));
        let known = self.links.meet(id);
        let t = self.get_mut(id).unwrap();
        let Some((inst, h)) = new else {
            (t.crashed, t.loading) = (true, false);
            return self.toast("toast", "This tab cannot start. The computer may be out of memory.");
        };
        h.send(Cmd::Around(places(&t.past), places(&t.future)));
        known.into_iter().for_each(|c| h.send(c));
        h.send(match r {
            Some(mut r) => {
                if let Page::Process(p) = &h {
                    sift(&mut r);
                    // The address may lead to another site. What sites have stored comes when it is known
                    // which one the process is for, and only that one's (`Kid::bind`).
                    if p.site().is_none() && !r.url().starts_with("data:") {
                        r.sessions.clear();
                    }
                }
                Cmd::Restore(r)
            }
            None => match t.from.take() {
                Some(from) => Cmd::Open(Box::new(Open { nav: Nav { url: t.url.clone(), post: post.map(|(t, b)| (t, b.into())), rules, form, ..Default::default() }, from, text: None, note: None })),
                None => Cmd::Navigate(t.url.clone()),
            },
        });
        (t.inst, t.live) = (inst, Some(h));
        let l = self.links.moved(id);
        self.acts(l);
    }

    // ---------------------------------------------------------------- from one process to the next

    /// Lets a new process load a page. The one before stays until that is there.
    fn swap(&mut self, id: u32, url: &str, way: Way, c: Cmd) {
        self.swap_as(id, url, way, c, true);
    }
    /// `own`: the user wants to go there, and sees that address at once. Where a page wants to go is not
    /// shown before that page is there: it would stand above the one that can still be seen and used.
    fn swap_as(&mut self, id: u32, url: &str, way: Way, c: Cmd, own: bool) {
        self.unask(id);
        self.stay(id);
        let (home, visible) = (url.starts_with(NEW_TAB), self.visible && id == self.active);
        let Some((inst, page)) = self.start(id, visible, home, None) else { return self.toast("toast", "This page cannot start. The computer may be out of memory.") };
        self.links.meet(id).into_iter().for_each(|c| page.send(c));
        let t = self.get_mut(id).unwrap();
        let was = t.url.clone();
        page.send(c);
        match &t.live {
            Some(h) => h.send(Cmd::Sleep(true)),
            None => hand_on(&t.sessions, &page),
        }
        if own {
            let site = |u: &str| Url::parse(u).map(|u| u.host);
            if site(&t.url) != site(url) {
                t.icon.clear();
            }
            t.url = url.into();
        }
        (t.loading, t.coming) = (true, Some(Coming { inst, page, way, was, rest: None, here: None, pushed: false, far: 0, to: (!own).then(|| url.into()), slept: 0 }));
        self.changed();
    }
    /// Nothing comes of it: what is there stays.
    fn stay(&mut self, id: u32) {
        if let Some((t, c)) = self.get_mut(id).and_then(|t| t.coming.take().map(|c| (t, c))) {
            (t.url, t.loading) = (c.was, false);
            self.changed();
        }
    }
    /// The new page is there.
    fn arrive(&mut self, id: u32) {
        let Some(t) = self.get_mut(id) else { return };
        let Some(Coming { inst, page, way, was, rest, to, .. }) = t.coming.take() else { return };
        // Its history, if it is too busy to tell.
        let old = *rest.unwrap_or_else(|| Box::new(Rest::new(&was, &t.title, (0., 0.), "")));
        let before = std::mem::take(&mut t.past);
        (t.past, t.future) = divide(before, old, std::mem::take(&mut t.future), way);
        page.send(Cmd::Around(places(&t.past), places(&t.future)));
        (t.inst, t.live, t.media, t.asleep, t.crashed, t.rest) = (inst, Some(page), 0, None, false, None);
        // Now the address is that of the page that can be seen.
        if let Some(to) = to {
            let site = |u: &str| Url::parse(u).map(|u| u.host);
            if site(&t.url) != site(&to) {
                t.icon.clear();
            }
            t.url = to;
            self.changed();
        }
        if id == self.active {
            self.send(Cmd::Focus(self.focused && self.focus == Side::Page));
            self.cursors[1] = Cursor::Default;
            self.blank = Some(Instant::now() + Duration::from_millis(500));
            self.place();
        }
    }
    /// So many places before or after what the process has.
    fn travel(&mut self, id: u32, n: i32) {
        if !self.guard(id, Then::Travel(n)) {
            self.travel_now(id, n);
        }
    }
    fn travel_now(&mut self, id: u32, n: i32) {
        let Some(t) = self.get(id) else { return };
        let mut left = n.unsigned_abs() as usize;
        let mut l: Box<dyn Iterator<Item = (usize, &Rest)>> = if n < 0 { Box::new(t.past.iter().enumerate().rev()) } else { Box::new(t.future.iter().enumerate().map(|(i, r)| (t.past.len() + 1 + i, r))) };
        let found = l.find_map(|(i, r)| {
            let len = r.hist.len();
            if left <= len {
                return Some((i, Rest { at: if n < 0 { len - left } else { left - 1 }, back: true, ..r.clone() }));
            }
            left -= len;
            None
        });
        drop(l);
        if let Some((i, mut r)) = found {
            if self.apart {
                sift(&mut r);
            }
            // A page can ask for this as well as the user (`history.back()`), so the address waits for the page.
            self.swap_as(id, &r.url().to_string(), Way::To(i), Cmd::Restore(Box::new(r)), false);
            self.get_mut(id).and_then(|t| t.coming.as_mut()).into_iter().for_each(|c| c.far = n);
        }
    }
    /// One place back or forward. If the page there is still on its way, the one after that is meant.
    fn step(&mut self, n: i32) {
        let id = self.active;
        match self.get(id).and_then(|t| t.coming.as_ref()).map(|c| c.far) {
            Some(far) if far != 0 && far + n != 0 => return self.travel(id, far + n),
            Some(far) if far != 0 => return self.stay(id),
            Some(_) if self.get(id).is_some_and(|t| if n < 0 { t.back } else { t.forward }) => self.stay(id),
            _ => {}
        }
        self.unask(id);
        self.send(Cmd::Go(n));
    }

    /// What the process says that has not got a page yet.
    fn coming_out(&mut self, id: u32, o: Out) {
        let t = self.get_mut(id).unwrap();
        match o {
            Out::Here { .. } => if let Some(c) = &mut t.coming {
                c.here = Some(o);
            }
            Out::Committed => {
                let here = t.coming.as_mut().and_then(|c| c.here.take());
                self.arrive(id);
                let l = self.links.moved(id);
                self.acts(l);
                here.into_iter().chain([Out::Committed]).for_each(|o| self.page_out(id, o));
            }
            Out::Loading(false) => self.stay(id),
            Out::Url(u) => {
                if let Some(to) = t.coming.as_mut().and_then(|c| c.to.as_mut()) {
                    // Not shown before the page is there, see `swap_as`.
                    *to = u;
                } else if t.url != u {
                    t.url = u;
                    self.changed();
                }
            }
            Out::Crashed(e) => {
                eprintln!("graviton: a new page crashed: {e}");
                self.stay(id);
                self.toast("toast", "This page stopped working before it was there.");
            }
            Out::Beyond(_) | Out::Download { .. } | Out::Load(_) | Out::Notify(_) | Out::Advise(_) => self.page_out(id, o),
            // A script that asks before the page is there gets no.
            Out::Ask { .. } | Out::Wish { .. } | Out::Login(_) | Out::Object(_) => self.page_out(id, o),
            _ => {}
        }
    }

    fn activate(&mut self, id: u32) {
        if self.get(id).is_none() {
            return;
        }
        let old = self.active;
        if old != id {
            if self.locked_tab.is_some() {
                self.locked_tab = None;
                self.win.mouse_lock(false);
            }
            let found = !std::mem::take(&mut self.find).is_empty();
            if let Some(t) = self.get_mut(old) {
                t.seen = Instant::now();
                if let Some(h) = &t.live {
                    if found {
                        h.send(Cmd::Find { text: String::new(), step: 0 });
                    }
                    h.send(Cmd::Show(false));
                }
            }
            self.active = id;
            self.lift_veil();
            self.blank = Some(Instant::now() + Duration::from_millis(150));
        }
        if self.get(id).unwrap().live.is_none() {
            self.wake(id, self.visible);
        } else {
            self.send(Cmd::Show(self.visible));
            self.place();
        }
        // Whoever goes to a page wants to use it.
        let to = if old != id && !self.is_new(&self.get(id).unwrap().url) { Side::Page } else { self.focus };
        self.focus_side(to);
        let t = self.get_mut(id).unwrap();
        (t.seen, t.asleep) = (Instant::now(), None);
        self.cursors[1] = Cursor::Default;
        if self.over == Side::Page && self.grab.is_none() {
            // This tab has not heard where the pointer went in the meantime.
            let (x, y) = self.local(Side::Page, self.pointer.0, self.pointer.1);
            self.send(Cmd::Mouse(Mouse { kind: MouseKind::Move, x, y, on: self.local(Side::Ui, self.pointer.0, self.pointer.1), button: 0, mods: Mods::default() }));
        }
        self.changed();
    }

    fn close(&mut self, id: u32) {
        self.unask(id);
        self.end_wishes(id);
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        // From a window that a page has opened people get back to that page.
        let opener = self.links.opener(id).filter(|o| self.get(*o).is_some());
        let t = self.tabs.remove(i);
        self.exts_closed(&t);
        crate::ext::traffic::unseat(id);
        let l = self.links.gone(id);
        self.acts(l);
        if self.active == id {
            // The neighbour in the same category comes first.
            let near = |same: bool| self.tabs.iter().enumerate().filter(|(_, o)| !o.parked && (!same || o.category == t.category)).min_by_key(|(j, _)| if *j >= i { (*j - i) * 2 } else { (i - *j) * 2 - 1 }).map(|(_, o)| o.id);
            match opener.or_else(|| near(true)).or_else(|| near(false)) {
                Some(n) => self.activate(n),
                None => {
                    self.create(NEW_TAB, Some(&t.category), None, true);
                }
            }
        }
        self.changed();
    }

    /// Closes a tab without the user. Whoever looks at it gets back to the page that has opened it.
    fn close_for(&mut self, id: u32) {
        let by = self.get(id).and_then(|t| t.by).map(|b| b.0).filter(|b| id == self.active && self.get(*b).is_some());
        by.into_iter().for_each(|b| self.activate(b));
        self.close(id);
    }

    /// Does what follows for other windows from something that a page has said or that has become of it.
    fn acts(&mut self, l: Vec<Act>) {
        for a in l {
            match a {
                Act::Tell(id, c) => {
                    let Some(t) = self.get(id) else { continue };
                    if let (Cmd::Kin { at, .. }, Some(n)) = (&c, &t.coming) {
                        // It knows the others by other numbers.
                        self.links.meet(id).into_iter().for_each(|c| n.page.send(c));
                        if *at == At::Gone {
                            n.page.send(c.clone());
                        }
                    }
                    t.live.iter().for_each(|h| h.send(c.clone()));
                }
                Act::Open { by, nav, from, link } => {
                    let Some(cat) = self.get(by).map(|t| t.category.clone()) else { continue };
                    // Closed at once, if there cannot be one.
                    let new = self.may_open(&nav.url, from.as_ref()).then(|| self.add(&nav.url, &cat, Some(by)));
                    let id = new.unwrap_or(u32::MAX >> 2);
                    link.into_iter().for_each(|n| self.links.join(by, id, n));
                    let Some(t) = self.get_mut(id) else {
                        let l = self.links.gone(id);
                        self.acts(l);
                        continue;
                    };
                    (t.from, t.rules, t.post, t.by) = (from, (nav.rules, nav.form), nav.post.and_then(|(t, b)| b.whole().ok().map(|v| (t, v.as_ref().clone()))), Some((by, true)));
                    // In front only if the user has just asked for it there.
                    self.show_new(id, self.used(by));
                }
                Act::Go(id, nav, from) => self.send_to(id, *nav, from),
                Act::Reload(id) => self.get(id).and_then(|t| t.live.as_ref()).into_iter().for_each(|h| h.send(Cmd::Reload(false))),
                Act::Close(id) => self.close_for(id),
                // Not out of the blue.
                Act::Show(by, id) => if by == self.active && self.opened == 0 && self.touched.elapsed() < Duration::from_secs(5) {
                    self.activate(id);
                }
            }
        }
    }
    /// Pages may open web pages, those of extensions also others of the same one, and not without end: the count of
    /// clicks that they keep themselves may be a lie.
    fn may_open(&mut self, url: &str, from: Option<&Url>) -> bool {
        let own = |u: &Url| u.is_ext() && from.is_some_and(|f| f.origin() == u.origin());
        let ok = (Url::parse(url).is_some_and(|u| u.is_http() || own(&u)) || url == "about:blank") && self.opened < 8;
        self.opened += ok as u32;
        ok
    }
    /// Whether the user has just clicked or typed in the page of this tab, which is the one in front.
    /// What a page says about that itself may be a lie.
    fn used(&self, id: u32) -> bool {
        let inst = self.get(id).map(|t| t.inst);
        id == self.active && self.give.used.get().is_some_and(|u| Some(u.0) == inst && u.1.elapsed() < Duration::from_secs(6))
    }
    /// The page of another tab sends this one somewhere.
    fn send_to(&mut self, id: u32, nav: Nav, from: Option<Url>) {
        let own = |u: &Url| u.is_ext() && from.as_ref().is_some_and(|f| f.origin() == u.origin());
        let Some(u) = Url::parse(&nav.url).filter(|u| u.is_http() || own(u) || nav.url == "about:blank") else { return };
        let Some(t) = self.get_mut(id) else { return };
        let (url, from) = (nav.url.clone(), from.or_else(|| Url::parse("about:blank")));
        let (way, c) = (if nav.replace { Way::Replace } else { Way::Push }, |nav| Cmd::Open(Box::new(Open { nav, from: from.clone().unwrap(), text: None, note: None })));
        match &t.live {
            Some(Page::Process(p)) if p.site().is_some_and(|s| *s != *outside::site(&u)) => {
                self.swap_as(id, &url, way, c(nav), false);
                self.get_mut(id).and_then(|t| t.coming.as_mut()).into_iter().for_each(|c| c.pushed = true);
            }
            Some(_) => {
                self.stay(id);
                self.get(id).and_then(|t| t.live.as_ref()).into_iter().for_each(|h| h.send(c(nav.clone())));
            }
            None => {
                (t.url, t.from, t.rules, t.post, t.rest) = (url, from, (nav.rules, nav.form), nav.post.and_then(|(t, b)| b.whole().ok().map(|v| (t, v.as_ref().clone()))), None);
                self.wake(id, self.visible && id == self.active);
                self.changed();
            }
        }
    }

    fn move_tab(&mut self, id: u32, cat: &str, before: Option<u32>) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut t = self.tabs.remove(i);
        if self.set.has_category(cat) {
            t.category = cat.into();
        }
        let at = before.and_then(|b| self.tabs.iter().position(|t| t.id == b)).unwrap_or(self.tabs.len());
        self.tabs.insert(at, t);
        self.changed();
    }

    /// Ends the page of a background tab; its address, title and icon stay.
    /// The page describes itself first, and says no if it is needed unless somebody insists.
    fn suspend(&mut self, id: u32, insist: bool) -> bool {
        let Some(t) = self.get(id).filter(|t| t.coming.is_none()) else { return false };
        if t.live.is_none() || !insist && self.asking(id) {
            return false;
        }
        self.unask(id);
        let Some(t) = self.get_mut(id) else { return false };
        t.live.iter().for_each(|h| h.send(Cmd::Sleep(insist)));
        t.asleep = Some((Instant::now(), insist));
        true
    }

    /// A page is about to be dropped, and this is what remains.
    fn laid(&mut self, id: u32, r: Option<Box<Rest>>) {
        self.before.get_or_insert_with(used_mb);
        let Some(t) = self.get_mut(id) else { return };
        let insist = t.asleep.take().is_some_and(|a| a.1);
        let r = r.unwrap_or_else(|| Box::new(Rest::new(&t.url, &t.title, (0., 0.), "")));
        t.sessions.extend(r.sessions.clone());
        (t.live, t.loading, t.back, t.forward, t.media, t.rest) = (None, false, false, false, 0, Some(r));
        if !insist && id != self.active {
            self.slept += 1;
        }
        let l = self.links.slept(id);
        self.acts(l);
        self.changed();
    }

    /// Tabs in the order of the sidebar: category by category, waste last.
    fn listed(&self) -> Vec<&Tab> {
        let mut cats: Vec<&Json> = self.set.list("categories").iter().collect();
        cats.sort_by_key(|c| c.b("waste"));
        cats.iter().flat_map(|c| self.tabs.iter().filter(|t| t.category == c.s("id"))).collect()
    }
    fn cycle(&mut self, by: i32) {
        let ids: Vec<u32> = self.listed().iter().filter(|t| !t.parked || t.id == self.active).map(|t| t.id).collect();
        if let Some(i) = ids.iter().position(|&i| i == self.active) {
            self.activate(ids[(i as i32 + by).rem_euclid(ids.len() as i32) as usize]);
        }
    }

    // ---------------------------------------------------------------- navigation

    fn goto(&mut self, url: &str) {
        self.goto_in(self.active, url);
    }
    fn goto_in(&mut self, id: u32, url: &str) {
        let Some(t) = self.get_mut(id) else { return };
        let to = Url::parse(url).map(|u| outside::site(&u));
        // Somebody who goes somewhere else has done with what the page before was there for.
        if Url::parse(&t.url).map(|u| outside::site(&u)) != to {
            let l = self.links.gone(id);
            self.acts(l);
        }
        let Some(t) = self.get_mut(id) else { return };
        let other = matches!(&t.live, Some(Page::Process(p)) if p.site().is_some_and(|s| to.as_deref().is_some_and(|t| t != s)));
        if other && !t.crashed {
            if self.guard(id, Then::Go(url.into())) {
                return;
            }
            return self.swap(id, url, Way::Push, Cmd::Navigate(url.into()));
        }
        t.coming = None;
        let site = |u: &str| Url::parse(u).map(|u| u.host);
        if site(&t.url) != site(url) {
            t.icon.clear();
        }
        t.url = url.into();
        self.unask(id);
        let t = self.get_mut(id).unwrap();
        match &t.live {
            Some(h) if !t.crashed => h.send(Cmd::Navigate(url.into())),
            _ => {
                t.live = None;
                self.wake(id, self.visible && id == self.active);
            }
        }
        self.changed();
    }

    fn reload(&mut self, id: u32, hard: bool) {
        let Some(t) = self.get(id) else { return };
        if t.crashed {
            let u = t.url.clone();
            return self.goto_in(id, &u);
        }
        self.unask(id);
        self.get(id).and_then(|t| t.live.as_ref()).into_iter().for_each(|h| h.send(Cmd::Reload(hard)));
    }
    fn action(&mut self, a: &str) {
        let id = self.active;
        match a {
            "back" => self.step(-1),
            "forward" | "fwd" => self.step(1),
            "reload" | "reloadHard" => self.reload(id, a == "reloadHard"),
            "stop" => {
                self.unask(id);
                self.stay(id);
                self.send(Cmd::Stop)
            }
            "home" => {
                let u = address("", &self.set);
                self.goto(&u);
            }
            "copySelection" | "cut" | "selectAll" | "paste" => {
                self.focus_side(Side::Page);
                if a == "copySelection" || a == "cut" {
                    // What the user picks here counts like a click in the page, which may then write to the clipboard.
                    self.give.used.set(self.tab().map(|t| (t.inst, Instant::now())));
                }
                match a {
                    "cut" => self.send(Cmd::Cut),
                    "selectAll" => self.send(Cmd::SelectAll),
                    // The text arrives later, for whichever side has the focus.
                    "paste" => self.paste(),
                    _ => self.send(Cmd::Copy),
                }
            }
            "zoomIn" | "zoomOut" | "zoomReset" => {
                let base = self.default_zoom();
                if let Some(t) = self.get_mut(id) {
                    // The steps other browsers use.
                    const STEPS: [f32; 15] = [0.3, 0.5, 0.67, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4., 5.];
                    t.zoom = match a {
                        "zoomIn" => STEPS.iter().copied().find(|z| *z > t.zoom + 0.01).unwrap_or(5.),
                        "zoomOut" => STEPS.iter().rev().copied().find(|z| *z < t.zoom - 0.01).unwrap_or(0.3),
                        _ => base,
                    };
                }
                self.place();
            }
            _ => {}
        }
    }

    /// Whether the interface has been painted at the size of the window. Until then nobody knows
    /// where the page will be.
    fn fits(&self) -> bool {
        let near = |a: i32, b: i32| (a - b).abs() <= 2;
        self.scr.ui.0 == 0 || near(self.scr.ui.0, self.size.0) && near(self.scr.ui.1, self.size.1)
    }

    /// The size of the window, as pages know it.
    fn outer(&self) -> (f32, f32) {
        (self.size.0 as f32 / self.scale, self.size.1 as f32 / self.scale)
    }

    /// Tells the active page its size.
    fn place(&mut self) {
        if !self.full.bare && !self.fits() {
            return;
        }
        let ((_, _, w, h), outer) = (self.hole(), self.outer());
        if let Some(t) = self.tab() {
            let k = self.scale * t.zoom;
            t.tell(Cmd::Resize { w: w as f32 / k, h: h as f32 / k, scale: k, outer });
        }
        self.pop_place();
    }

    // ---------------------------------------------------------------- events

    fn event(&mut self, e: Ev) {
        self.give_look();
        match e {
            Ev::Page(UI, o) => self.ui_out(o),
            Ev::Page(i, o) => {
                let Some(o) = self.exts_out(i, o) else { return };
                if let Some(id) = self.tabs.iter().find(|t| t.inst == i && t.live.is_some()).map(|t| (t.live.iter().for_each(Page::heard), t.id).1) {
                    self.page_out(id, o);
                } else if let Some(id) = self.tabs.iter().find(|t| t.coming.as_ref().filter(|c| c.inst == i).map(|c| c.page.heard()).is_some()).map(|t| t.id) {
                    self.coming_out(id, o);
                } else {
                    // Downloads may outlive their tab.
                    match o {
                        Out::Download { url, name, body } => self.download(0, url, name, body),
                        Out::Load(l) => self.saving(0, l),
                        Out::Notify(s) => self.toast("toast", &crate::page::ask::short(&s, 300)),
                        _ => {}
                    }
                }
            }
            Ev::Win(w) => self.window(w),
            Ev::Open(urls) => {
                urls.iter().for_each(|u| self.from_outside(u));
                self.win.raise();
            }
            Ev::Lists(got, reply) => {
                self.lists_busy = false;
                self.use_lists(&self.lists(false));
                self.lists_loaded(got, reply);
                if std::mem::take(&mut self.lists_again) {
                    self.load_lists(false, None);
                }
            }
            Ev::Pass(n) => self.pass_note(n),
            Ev::Update(r) => self.updated(r),
            Ev::Login(l) => self.some_server_asks(l),
            Ev::Load => self.loads.news(),
            Ev::Serve(w) => self.serve_wants(w),
            Ev::Give(no, n) => self.give_note(no, n),
            Ev::Exts(n) => self.exts_note(n),
            Ev::ExtOpened(false, scheme) if scheme.starts_with("roblox") => self.toast("toast", &format!("No program for this link was found on this computer — nothing handles {scheme}: links. For Roblox on Linux, install Sober or Vinegar and associate x-scheme-handler/{scheme}")),
            Ev::ExtOpened(false, scheme) => self.toast("toast", &format!("No program for this link was found on this computer — nothing handles {scheme}: links on this computer")),
            Ev::ExtOpened(true, _) => {}
            Ev::Said(s) => self.heard_voice(s),
            Ev::Key(no, got) => self.had_key(no, &got),
        }
    }

    fn ui_out(&mut self, o: Out) {
        match o {
            Out::Frame(f) => {
                if self.scr.ui.0 == 0 && !f.full {
                    return;
                }
                let late = !self.fits();
                let old = std::mem::replace(&mut self.geo, (f.hole, f.over.clone(), f.dim));
                self.sync();
                let v = self.scr.ui(&mut *self.win, f, self.scale);
                v.into_iter().for_each(|r| self.damage(r));
                if old.0 != self.geo.0 || late {
                    self.place();
                }
            }
            Out::Invoke { id, chan, args } => self.invoke(id, &chan, &args),
            Out::DragWindow => {
                self.grab = None;
                self.win.grab(8);
                self.give_back();
            }
            Out::Cursor(c) => {
                self.cursors[0] = c;
                self.show_cursor();
            }
            Out::Copy(t) => self.win.copy(&t),
            Out::Console(l, t) if l != "log" && l != "debug" && l != "info" => eprintln!("graviton ui: {t}"),
            Out::Crashed(e) => {
                eprintln!("graviton: the interface stopped working: {e}");
                self.quit = true;
            }
            _ => {}
        }
    }

    fn page_out(&mut self, id: u32, o: Out) {
        // Links for programs on this computer are asked about, never loaded as a page or a tab.
        match &o {
            Out::OpenExternal(url) => return self.ask_external(id, url, None),
            Out::OpenTab { url, .. } if crate::page::tab::external_url_ok(url) => return self.ask_external(id, url, None),
            Out::OpenWin { nav, .. } if crate::page::tab::external_url_ok(&nav.url) => return self.ask_external(id, &nav.url, None),
            _ => {}
        }
        let active = id == self.active;
        if matches!(&o, Out::Committed) && self.locked_tab == Some(id) {
            self.locked_tab = None;
            self.win.mouse_lock(false);
        }
        let cat = self.get(id).unwrap().category.clone();
        let (menu, quiet) = (self.set.v.b("contextMenu"), self.headless);
        let t = self.get_mut(id).unwrap();
        // A process says where it goes after `Loading(true)`, and where it is after `Committed`.
        match &o {
            Out::Loading(true) => t.said.1 = true,
            Out::Loading(false) => if std::mem::take(&mut t.said.1) && same(&t.said.0, &t.here) {
                // It stays, and has said so before.
                t.here.clone_from(&t.said.0);
            }
            Out::Committed => {
                // The one before may have sent its picture when this one was already on its way.
                if !t.here.is_empty() && !same(&t.here, &t.url) {
                    t.icon.clear();
                }
                t.here.clear();
                t.said.1 = false;
            }
            Out::Url(u) => {
                t.said.0.clone_from(u);
                if !t.said.1 {
                    t.here.clone_from(u);
                }
            }
            Out::Frame(f) if f.full => t.drawn = Some(t.docs),
            _ => {}
        }
        match o {
            Out::Frame(f) => {
                if active {
                    if let (Some(l), Some(d)) = (&mut self.films, f.film) {
                        l.push(d);
                    }
                    if f.full || self.page == Some(id) {
                        self.sync();
                        let v = self.scr.page(&mut *self.win, f);
                        v.into_iter().for_each(|r| self.damage(r));
                        (self.page, self.blank) = (Some(id), None);
                    }
                }
            }
            Out::Title(s) => {
                // While another page is on its way, the address may be that one's already. The title is not.
                let u = t.coming.as_ref().map_or(&t.url, |c| &c.was).clone();
                let http = u.starts_with("http");
                t.title = s.clone();
                if http && !s.is_empty() {
                    self.hist.title(&u, &s);
                }
                self.changed();
            }
            Out::Favicon(s) => {
                t.icon = s;
                self.changed();
            }
            Out::Url(u) => {
                // While another page is on its way, the address of the tab may be that one's, see `swap_as`.
                let shown = t.coming.as_ref().is_none_or(|c| c.to.is_some());
                if let Some(c) = &mut t.coming {
                    c.was = u.clone();
                }
                if shown && t.url != u {
                    let site = |u: &str| Url::parse(u).map(|u| u.host);
                    if site(&t.url) != site(&u) {
                        t.icon.clear();
                    }
                    t.url = u;
                    self.changed();
                }
            }
            Out::Fullscreen(on) => {
                // Not out of the blue: a page that fills the screen can look like anything.
                if on && active && self.visible && (self.full.tab == Some(id) || self.used(id)) {
                    self.full.tab = Some(id);
                } else if self.full.tab == Some(id) {
                    self.full.tab = None;
                }
                self.full.wait.push(id);
            }
            Out::Committed => {
                t.by.iter_mut().for_each(|b| b.1 &= t.url == "about:blank");
                t.title.clear();
                t.docs = t.docs.wrapping_add(1);
                let inst = t.inst;
                if self.full.tab == Some(id) {
                    self.full.tab = None;
                }
                self.exts_moved(inst);
                self.new_page(id);
                self.unsaved = true;
                self.give_left(inst);
                if active {
                    self.emit("ui:newPage", Json::Null);
                }
            }
            Out::Slept(r) if t.coming.is_some() => {
                let c = t.coming.as_mut().unwrap();
                // What it says beyond what it was asked for would only pile up here.
                if c.slept < 2 {
                    c.slept += 1;
                    if let Some(r) = r {
                        t.sessions.extend(r.sessions.clone());
                        c.rest = Some(r);
                    }
                    hand_on(&t.sessions, &c.page);
                }
            }
            Out::Beyond(b) => {
                let crate::apart::Beyond { nav, from } = *b;
                let (url, way) = (nav.url.clone(), if nav.replace { Way::Replace } else { Way::Push });
                // One that has no page yet makes way for another.
                let way = t.coming.as_ref().map_or(way, |c| if way == Way::Push { way } else { c.way });
                // The new-tab page is the browser's own, and goes where the user has said there.
                let own = matches!(&t.live, Some(Page::Process(p)) if p.site() == Some("graviton:"));
                let c = match from {
                    Some(from) => Cmd::Open(Box::new(Open { nav, from, text: None, note: None })),
                    None => Cmd::Navigate(url.clone()),
                };
                self.swap_as(id, &url, way, c, own);
            }
            // It did not know that it was asked for the second time.
            Out::Past(n) => {
                let far = t.coming.as_ref().map_or(0, |c| c.far);
                self.travel(id, if far.signum() == n.signum() { far + n } else { n })
            }
            Out::Anew => t.future.clear(),
            Out::Slept(r) => {
                // Somebody may have come back in the meantime.
                if t.asleep.is_some() {
                    if r.is_some() {
                        return self.laid(id, r);
                    }
                    (t.asleep, t.seen) = (None, Instant::now());
                }
            }
            Out::Media(m) => {
                let heard = (t.media ^ m) & rest::HEARD != 0;
                t.media = m;
                self.tabs_dirty |= heard;
            }
            // The page goes somewhere else after all, or has made way for the next one.
            Out::Loading(true) if t.coming.as_ref().is_some_and(|c| c.pushed) => {}
            Out::Loading(true) if t.coming.is_some() => {
                self.stay(id);
                self.page_out(id, Out::Loading(true));
            }
            Out::Loading(false) if t.coming.is_some() => {}
            Out::Loading(on) => {
                t.loading = on;
                let u = t.url.clone();
                if !on && u.starts_with("http") {
                    let title = t.title.clone();
                    self.hist.record(&u);
                    if !title.is_empty() {
                        self.hist.title(&u, &title);
                    }
                }
                if let Some(v) = self.veil.as_mut().filter(|_| active && !on) {
                    *v = (*v).min(Instant::now() + Duration::from_millis(400));
                }
                (self.tabs_dirty, self.nav_dirty) = (true, self.nav_dirty || active);
            }
            Out::Nav { back, forward } => {
                (t.back, t.forward) = (back, forward);
                self.nav_dirty |= active;
            }
            Out::Cursor(c) if active => {
                self.cursors[1] = c;
                self.show_cursor();
            }
            Out::Status(s) if s == crate::page::input::PLOCK_ON || s == crate::page::input::PLOCK_OFF => {
                // Nor does a page take the pointer out of the blue.
                if s == crate::page::input::PLOCK_ON && active && self.visible && (self.locked_tab == Some(id) || self.used(id)) {
                    self.locked_tab = Some(id);
                    self.win.mouse_lock(true);
                } else if self.locked_tab == Some(id) || active {
                    self.locked_tab = None;
                    self.win.mouse_lock(false);
                }
            }
            Out::OpenTab { url, background, from } => {
                if self.may_open(&url, from.as_ref()) {
                    let new = self.add(&url, &cat, Some(id));
                    let t = self.get_mut(new).unwrap();
                    (t.from, t.by) = (from, Some((id, true)));
                    // In front only if the user has just asked for it there.
                    self.show_new(new, !background && self.used(id));
                }
            }
            Out::OpenWin { .. } | Out::WinSay { .. } | Out::WinDo { .. } | Out::Heard { .. } => {
                let l = self.links.said(id, o);
                self.acts(l);
            }
            Out::Here { url, coop, new } => {
                let l = self.links.page(id, url, coop, new);
                self.acts(l);
            }
            Out::Download { url, name, body } => {
                // A tab that is only there for this has nothing to show.
                if t.by.is_some_and(|b| b.1) {
                    self.close_for(id);
                }
                self.download(id, url, name, body)
            }
            Out::Load(l) => self.saving(id, l),
            // What the user has copied is not lost to a page that nobody has just clicked or typed in.
            // Some extensions may do that at any time.
            Out::Copy(s) => if self.used(id) || self.copies(id) {
                self.win.copy(&s);
            }
            // A page words this. So it is short and says whose it is, and only the page in front is heard.
            Out::Notify(s) if active => {
                let site = match &t.live {
                    Some(Page::Process(p)) => p.site().filter(|s| !s.ends_with(':')).map(String::from),
                    _ => Url::parse(&t.url).filter(|u| u.is_http()).map(|u| u.host),
                };
                let s = crate::page::ask::short(&s, 300);
                self.toast("toast", &site.map_or(s.clone(), |w| format!("{w}: {s}")));
            }
            // The words are the browser's own: a page could put a command there for the user to run.
            Out::Advise(_) if active => self.toast("advice", &crate::media::av::missing()),
            // Only the report that the user has asked for.
            Out::Report(s) => if active && self.report.is_some() {
                self.reported(s);
            }
            Out::Menu { x, y, link, img, text, editable } if active && menu => {
                let (hx, hy, _, _) = self.hole();
                let k = self.scale * self.get(id).unwrap().zoom;
                let u = self.scale;
                let at = |v: f32, o: i32| ((v * k + o as f32) / u) as f64;
                let page = self.get(id).unwrap().url.clone();
                let exts = self.exts_menu(id, crate::ext::face::Spot { page, link: link.clone(), img: img.clone(), text: text.clone(), editable });
                self.emit("ui:ctxmenu", obj! {"exts": exts, "x": at(x, hx), "y": at(y, hy), "linkURL": link, "imageURL": img, "editable": editable, "hasSelection": !text.is_empty(), "logins": editable && self.pass_on(), "tabId": id.to_string()});
                if std::mem::replace(&mut self.focus, Side::Ui) == Side::Page {
                    self.lent = Some(id);
                }
                self.focus_side(Side::Ui);
            }
            Out::Found { count, at } if active => {
                let v = if self.find.is_empty() { Json::Null } else { obj! {"active": at, "total": count} };
                self.emit("ui:find", v);
            }
            Out::Field { ticket, url, code, asked } => {
                let inst = t.inst;
                self.pass_field(pass::Field { inst, ticket, url, code, asked });
            }
            Out::Pick { ticket, url, code, key } => {
                let inst = t.inst;
                self.pass_pick(pass::Field { inst, ticket, url, code, asked: false }, key);
            }
            Out::Dragged(ok) if active => self.give_ok(ok),
            Out::Choose { ticket, many, folder, accept } => self.choose(id, ticket, many, folder, &accept),
            // Pages may only close what a page has opened, or what holds nothing else.
            Out::Closed if t.by.is_some() || !t.back && !t.forward => self.close_for(id),
            Out::Console(l, t) if quiet && (l == "eval" || crate::util::logs("console")) => println!("{t}"),
            Out::Crashed(_) if t.coming.is_some() => {
                (t.live, t.media) = (None, 0);
                hand_on(&t.sessions, &t.coming.as_ref().unwrap().page);
            }
            o @ Out::Ask { .. } => self.page_asks(id, o),
            Out::Wish { ticket, origin, what } => self.wish(id, ticket, origin, what),
            Out::Object(yes) => self.objects(id, yes),
            Out::Login(l) => self.server_asks(id, *l),
            Out::Crashed(e) => {
                eprintln!("graviton: tab crashed: {e}");
                (t.crashed, t.loading, t.live, t.media) = (true, false, None, 0);
                let l = self.links.gone(id);
                self.acts(l);
                if active {
                    self.no_page();
                }
                self.new_page(id);
                self.toast("toast", "This tab stopped working. Reload to try again.");
                self.changed();
            }
            _ => {}
        }
    }

    fn reported(&mut self, s: String) {
        self.report = None;
        self.win.copy(&s);
        self.toast("folder", "Report copied. Paste it wherever you want to send it.");
    }

    fn focus_side(&mut self, s: Side) {
        if std::mem::replace(&mut self.focus, s) != s {
            self.lent = None;
            if s != Side::Ui {
                self.emit("ui:left", Json::Null);
            }
            if s != Side::Pop && self.exts.pop.as_ref().is_some_and(|p| !p.panel) {
                self.pop_close();
            }
        }
        self.ui.send(Cmd::Focus(self.focused && s == Side::Ui));
        self.send(Cmd::Focus(self.focused && s == Side::Page));
        self.pop_page().into_iter().for_each(|p| p.send(Cmd::Focus(self.focused && s == Side::Pop)));
    }

    /// The interface does not need the keyboard any more. On the new-tab page people type an address.
    fn give_back(&mut self) {
        // The page of an extension has just been opened with a click.
        if self.focus != Side::Pop && !self.asking(self.active) && !self.asking(0) && (self.lent == Some(self.active) || self.tab().is_some_and(|t| !self.is_new(&t.url))) {
            self.focus_side(Side::Page);
        }
    }

    /// Which page is at a point of the window.
    fn side_at(&self, x: f32, y: f32) -> Side {
        let k = self.scale;
        let over = self.geo.2 > 0. || self.geo.1.iter().any(|(r, _)| r.contains(x / k, y / k));
        if self.pop_rect().is_some_and(|r| x >= r.x0 as f32 && y >= r.y0 as f32 && x < r.x1 as f32 && y < r.y1 as f32) {
            // The interface can lie above one at the side.
            return if over && self.exts.pop.as_ref().is_some_and(|p| p.panel) { Side::Ui } else { Side::Pop };
        }
        let (hx, hy, hw, hh) = self.hole();
        let (dx, dy) = (x - hx as f32, y - hy as f32);
        if dx < 0. || dy < 0. || dx >= hw as f32 || dy >= hh as f32 {
            return Side::Ui;
        }
        if over { Side::Ui } else { Side::Page }
    }
    fn edge_at(&self, x: f32, y: f32) -> Option<Edge> {
        if self.maximized || self.full.is || self.full.bare {
            return None;
        }
        let m = 5. * self.scale;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        // Corners are easier to hit.
        let c = 14. * self.scale;
        let (l, r, t, b) = (x < m, x >= w - m, y < m, y >= h - m);
        if !(l || r || t || b) {
            return None;
        }
        let (l, r, t, b) = (x < if t || b { c } else { m }, x >= w - if t || b { c } else { m }, y < if l || r { c } else { m }, y >= h - if l || r { c } else { m });
        Some(match (l, r, t, b) {
            (true, _, true, _) => 0,
            (_, true, true, _) => 2,
            (_, true, _, true) => 4,
            (true, _, _, true) => 6,
            (_, _, true, _) => 1,
            (_, true, _, _) => 3,
            (_, _, _, true) => 5,
            _ => 7,
        })
    }
    fn show_cursor(&mut self) {
        let side = self.grab.unwrap_or(self.over);
        self.win.cursor(self.cursors[side as usize], self.edge);
    }

    /// Window position in the coordinates of a page.
    fn local(&self, s: Side, x: f32, y: f32) -> (f32, f32) {
        match s {
            Side::Ui => (x / self.scale, y / self.scale),
            Side::Page => {
                let (hx, hy, _, _) = self.hole();
                let k = self.scale * self.tab().map_or(1., |t| t.zoom);
                ((x - hx as f32) / k, (y - hy as f32) / k)
            }
            Side::Pop => {
                let r = self.pop_rect().unwrap_or_default();
                ((x - r.x0 as f32) / self.scale, (y - r.y0 as f32) / self.scale)
            }
        }
    }
    fn to(&self, s: Side, c: Cmd) {
        match s {
            Side::Ui => self.ui.send(c),
            Side::Pop => self.pop_page().into_iter().for_each(|p| p.send(c.clone())),
            Side::Page => {
                if matches!(&c, Cmd::Key(Key { down: true, .. }) | Cmd::Mouse(Mouse { kind: MouseKind::Down | MouseKind::Up, .. })) {
                    self.give.used.set(self.tab().map(|t| (t.inst, Instant::now())));
                }
                self.send(c)
            }
        }
    }

    fn window(&mut self, e: WinEv) {
        if let WinEv::Paste(text) | WinEv::Clip { text, .. } = &e {
            if !self.exts.clips.is_empty() {
                return self.clip(Some(text));
            }
            // An extension has asked for it and does not wait any more. It is not for the page.
            if self.exts.late.take().is_some_and(|t| t.elapsed() < exts::LATE) {
                return;
            }
        }
        if matches!(e, WinEv::Key(_) | WinEv::Mouse { kind: MouseKind::Down, .. }) {
            self.opened = 0;
            self.exts.input = Some(Instant::now());
            self.exts.typed = matches!(e, WinEv::Key(_));
            let side = if let WinEv::Mouse { x, y, .. } = &e { self.side_at(*x, *y) } else { self.focus };
            if side == Side::Page {
                self.touched(self.active);
            }
            let of = match side {
                Side::Ui => None,
                Side::Page => self.tab().and_then(|t| Url::parse(&t.here)).filter(|u| u.is_ext()).map(|u| u.host),
                Side::Pop => self.exts.pop.as_ref().map(|p| p.id.clone()),
            };
            of.into_iter().for_each(|id| self.exts_used(id));
        }
        if matches!(e, WinEv::Mouse { .. } | WinEv::Wheel { .. } | WinEv::Key(_) | WinEv::Paste(_) | WinEv::Clip { .. } | WinEv::Focus(true) | WinEv::Size(..)) && self.touch() {
            // The page is not there yet, so it cannot be meant.
            match &e {
                WinEv::Key(k) => {
                    if k.down {
                        self.shortcut(k);
                    }
                    return;
                }
                WinEv::Mouse { kind: MouseKind::Down, x, y, .. } | WinEv::Wheel { x, y, .. } if self.side_at(*x, *y) == Side::Page => return,
                _ => {}
            }
        }
        match e {
            WinEv::Close => self.want_quit(),
            WinEv::Notice(no, what) => self.noticed(no, what),
            WinEv::Expose => self.damage_all(),
            WinEv::Size(w, h) => {
                if (w, h) != self.size {
                    self.size = (w, h);
                    let (w, h) = self.outer();
                    self.ui.send(Cmd::Resize { w, h, scale: self.scale, outer: (w, h) });
                    self.damage_all();
                    // On the way out the interface comes first.
                    if self.full.bare && self.full.asked {
                        self.place();
                    }
                }
            }
            WinEv::Scale(k) => {
                if k != self.scale {
                    self.scale = k;
                    let (w, h) = self.outer();
                    self.ui.send(Cmd::Resize { w, h, scale: k, outer: (w, h) });
                    self.damage_all();
                    self.place();
                }
            }
            WinEv::Maximized(on) => {
                if on != self.maximized {
                    self.maximized = on;
                    self.emit("ui:maximized", on.into());
                }
            }
            WinEv::Fullscreen(on) => {
                self.full.heard = Some(Instant::now());
                if std::mem::replace(&mut self.full.is, on) != on && on != self.full.asked && self.full.since.is_none() {
                    // Somebody else changed it, like a key of the desktop.
                    (self.full.asked, self.full.all) = (on, on);
                    if !on {
                        self.full.tab = None;
                    }
                }
            }
            WinEv::Hidden(on) => {
                if on && self.locked_tab.is_some() {
                    self.locked_tab = None;
                    self.win.mouse_lock(false);
                }
                if on == self.visible {
                    self.visible = !on;
                    self.ui.send(Cmd::Show(!on));
                    self.send(Cmd::Show(!on));
                    self.damage_all();
                }
            }
            WinEv::Focus(on) => {
                if !on && self.locked_tab.is_some() {
                    self.locked_tab = None;
                    self.win.mouse_lock(false);
                }
                self.focused = on;
                if !on && self.exts.pop.as_ref().is_some_and(|p| !p.panel) {
                    self.pop_close();
                }
                self.focus_side(self.focus);
            }
            WinEv::Paste(t) => self.to(self.focus, Cmd::Paste(t)),
            WinEv::Clip { text, uris, png } => self.paste_files(text, uris, png),
            WinEv::Drag(g) => self.drag(g),
            WinEv::Wheel { x, y, dx, dy, mods } => {
                if mods.ctrl && dy != 0. {
                    return self.action(if dy < 0. { "zoomIn" } else { "zoomOut" });
                }
                let s = self.side_at(x, y);
                let (x, y) = self.local(s, x, y);
                self.to(s, Cmd::Wheel { x, y, dx, dy, mods, smooth: true });
            }
            WinEv::Mouse { kind, x, y, button, mods } => self.mouse(kind, x, y, button, mods),
            WinEv::Key(k) => {
                // Escape always breaks pointer lock first, before the page sees it.
                if k.down && k.key == "Escape" && self.locked_tab.is_some() {
                    self.locked_tab = None;
                    self.win.mouse_lock(false);
                    self.to(Side::Page, Cmd::Key(k));
                    return;
                }
                if k.down && k.key == "Escape" && self.focus == Side::Pop {
                    return self.pop_close();
                }
                if k.down && (self.shortcut(&k) || self.exts_key(&k)) {
                    return;
                }
                let paste = k.down && k.mods.ctrl && k.key.eq_ignore_ascii_case("v") || k.down && k.mods.shift && k.key == "Insert";
                self.to(self.focus, Cmd::Key(k));
                if paste {
                    self.paste();
                }
            }
        }
    }

    fn mouse(&mut self, kind: MouseKind, x: f32, y: f32, button: u8, mods: Mods) {
        self.pointer = (x, y);
        if self.locked_tab.is_some() {
            if kind == MouseKind::Leave {
                return;
            }
            let (lx, ly) = self.local(Side::Page, x, y);
            self.to(Side::Page, Cmd::Mouse(Mouse { kind, x: lx, y: ly, on: self.local(Side::Ui, x, y), button, mods }));
            return;
        }
        if kind == MouseKind::Leave {
            self.edge = None;
            for s in [Side::Ui, Side::Page, Side::Pop] {
                self.to(s, Cmd::Mouse(Mouse { kind, x: -1., y: -1., on: (-1., -1.), button: 0, mods }));
            }
            return;
        }
        if self.grab.is_none() {
            let e = self.edge_at(x, y);
            if e != self.edge {
                self.edge = e;
                self.show_cursor();
            }
            if let (Some(e), MouseKind::Down, 0) = (e, kind, button) {
                return self.win.grab(e);
            }
        }
        if button > 2 {
            // Thumb buttons.
            match (kind, button) {
                (MouseKind::Down, 3) => self.action("back"),
                (MouseKind::Down, 4) => self.action("forward"),
                // Some mice have even more.
                _ => {}
            }
            return;
        }
        let side = self.grab.unwrap_or_else(|| self.side_at(x, y));
        if side != self.over {
            let left = self.over;
            self.over = side;
            self.to(left, Cmd::Mouse(Mouse { kind: MouseKind::Leave, x: -1., y: -1., on: (-1., -1.), button: 0, mods }));
            self.show_cursor();
        }
        match kind {
            MouseKind::Down => {
                self.grab = Some(side);
                self.exts.shut = self.exts.pop.as_ref().filter(|_| side == Side::Ui).map(|p| p.id.clone());
                if self.focus != side {
                    self.focus_side(side);
                }
            }
            MouseKind::Up => self.grab = None,
            _ => {}
        }
        // The interface fills the window, so its coordinates are those of the window.
        let on = self.local(Side::Ui, x, y);
        let (x, y) = self.local(side, x, y);
        self.to(side, Cmd::Mouse(Mouse { kind, x, y, on, button, mods }));
    }

    /// Keys the browser handles itself. Pages never see them, and extensions cannot have them: see `TAKEN` in `ext/more.rs`.
    fn shortcut(&mut self, k: &Key) -> bool {
        let m = k.mods;
        if m.meta {
            return false;
        }
        let key = k.key.to_lowercase();
        let ask = |b: &mut Browser, chan: &str, v: Json| {
            // It must be possible to see it.
            b.full.tab = None;
            b.focus_side(Side::Ui);
            b.emit(chan, v);
        };
        match (m.ctrl, m.shift, m.alt, key.as_str()) {
            (true, false, false, "t") => {
                self.create(NEW_TAB, None, None, true);
            }
            (true, false, false, "w") => self.close_asking(self.active),
            (true, true, false, "t") => self.duplicate(self.active),
            (true, false, false, "l") => ask(self, "ui:omniboxFocus", Json::Null),
            (true, false, false, "k" | "j") => ask(self, "ui:openPalette", Json::Null),
            (true, false, false, "f") => ask(self, "ui:omniboxFocus", obj! {"find": true}),
            (true, false, false, ",") => ask(self, "ui:openSettings", Json::Null),
            (true, s, false, "tab") => self.cycle(if s { -1 } else { 1 }),
            (false, false, true, "arrowdown") => self.cycle(1),
            (false, false, true, "arrowup") => self.cycle(-1),
            (false, false, true, "arrowleft") => self.action("back"),
            (false, false, true, "arrowright") => self.action("forward"),
            (true, false, false, "r") | (false, false, false, "f5") => self.action("reload"),
            (true, true, false, "r") | (true, false, false, "f5") => self.action("reloadHard"),
            (true, _, false, "0") => self.action("zoomReset"),
            (true, _, false, "+" | "=") => self.action("zoomIn"),
            (true, _, false, "-" | "_") => self.action("zoomOut"),
            (true, false, false, "q") => self.want_quit(),
            (false, false, false, "escape") if self.full.tab.is_some() => self.full.tab = None,
            (false, false, false, "f11") => {
                self.full.all = !(self.full.all || self.full.tab.is_some());
                self.full.tab = None;
            }
            (false, false, false, "f1") => ask(self, "ui:openShortcuts", Json::Null),
            (true, true, false, "d") => {
                let t = if self.set.v.s("theme") == "galaxy" { "liquid" } else { "galaxy" };
                self.set.set(&obj! {"theme": t});
                self.apply_settings();
                self.emit("ui:themeChanged", t.into());
            }
            (true, false, false, d) if d.len() == 1 && ("1"..="9").contains(&d) => {
                if let Some(id) = self.listed().get(d.as_bytes()[0] as usize - b'1' as usize).map(|t| t.id) {
                    self.activate(id);
                }
            }
            _ => return false,
        }
        true
    }

    // ---------------------------------------------------------------- putting it on screen

    /// Marks a part of the window for the next `compose`.
    fn damage(&mut self, r: IRect) {
        // Many small changes: one rectangle around them is cheaper to handle.
        let many = self.dirty.len() > 16;
        match self.dirty.last_mut() {
            Some(l) if many || l.and(&r) == r => *l = l.or(&r),
            _ => self.dirty.push(r),
        }
    }
    fn damage_all(&mut self) {
        self.dirty = vec![IRect { x0: 0, y0: 0, x1: self.size.0, y1: self.size.1 }];
    }
    fn damage_page(&mut self) {
        let (x, y, w, h) = self.hole();
        self.damage(IRect { x0: x, y0: y, x1: x + w, y1: y + h });
    }

    fn no_page(&mut self) {
        self.page = None;
        self.scr.drop_page();
        self.damage_page();
    }
    fn lift_veil(&mut self) {
        if self.veil.take().is_some() {
            self.scr.drop_veil();
            self.damage_page();
        }
    }
    /// Tells the screen about the size of the window and the place of the page.
    fn sync(&mut self) {
        let [hole, open] = [self.hole(), self.room()].map(|(x, y, w, h)| IRect { x0: x, y0: y, x1: x + w, y1: y + h });
        if self.scr.at(&mut *self.win, self.size, hole, open) {
            self.damage_all();
        }
    }

    /// Finishes what has changed and shows it.
    fn compose(&mut self) {
        if self.scr.ui.0 == 0 {
            return;
        }
        self.sync();
        let dirty = std::mem::take(&mut self.dirty);
        self.scr.compose(&mut *self.win, &dirty);
        let win = IRect { x0: 0, y0: 0, x1: self.size.0, y1: self.size.1 };
        let mut parts: Vec<IRect> = vec![];
        for r in dirty.iter().map(|r| r.and(&win)).filter(|r| !r.is_empty()) {
            if !parts.iter().any(|p| p.and(&r) == r) {
                parts.retain(|p| p.and(&r) != *p);
                parts.push(r);
            }
        }
        self.win.present(&parts);
        for (t, due) in self.films.iter_mut().flat_map(|l| l.drain(..)) {
            eprintln!("film {t} {:.2}", due.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Writes everything to disk. Pages are told to go first, so that they can store data.
    pub fn shut_down(mut self) {
        // Who starts Graviton now waits for the end of this one, see `run`.
        let _ = std::fs::remove_file(self.dir.join("socket"));
        self.save_session();
        self.loads_end();
        self.exts_end();
        let on = |k: &str| self.set.group("clearOnExit", k);
        let (a, b, c) = (on("cache"), on("cookies"), on("history"));
        self.tabs.iter_mut().for_each(|t| (t.live, t.coming) = (None, None));
        let end = Instant::now() + Duration::from_millis(300);
        while let Ok(_e) = self.rx.recv_timeout(end.saturating_duration_since(Instant::now())) {}
        net().cache.flush(Duration::from_millis(500));
        self.clear(a, b, c);
        if b {
            // What was still on its way may have set a cookie since. Nothing gets in between this time.
            let mut jar = net().jar.lock().unwrap();
            jar.list.clear();
            settings::write(&self.dir.join("cookies.tsv"), jar.serialize());
        } else {
            self.save_cookies();
        }
        self.set.save();
        self.hist.save();
        if b {
            // The same for what pages have stored, as closely as it can be done from here.
            crate::page::storage::clear();
            crate::serve::clear();
        }
        crate::serve::end();
        self.end_notices();
        crate::page::storage::save();
        crate::idb::quit();
        crate::opfs::quit();
    }
}

/// Where settings, tabs, cookies and the cache are. If there is a folder `Graviton-Data` next to the program, that is
/// the place, so that everything can be carried around together.
pub fn profile_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| beside_program(&as_file(e, |k| std::env::var_os(k).map(PathBuf::from)))).unwrap_or_else(usual_dir)
}
/// What the user has started. An AppImage is one file for them, but the program runs from a folder that is made of it, and
/// variables say where both are. Other programs that come as an AppImage and start this one leave theirs, too.
fn as_file(exe: PathBuf, var: impl Fn(&str) -> Option<PathBuf>) -> PathBuf {
    match (var("APPDIR"), var("APPIMAGE")) {
        (Some(dir), Some(file)) if cfg!(target_os = "linux") && file.is_absolute() && exe.starts_with(&dir) => file,
        _ => exe,
    }
}
fn beside_program(exe: &std::path::Path) -> Option<PathBuf> {
    Some(exe.with_file_name("Graviton-Data")).filter(|d| d.is_dir())
}
#[cfg(unix)]
fn usual_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local/share")).join("graviton")
}
#[cfg(windows)]
fn usual_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("LOCALAPPDATA")).or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
    PathBuf::from(base).join("Graviton")
}

/// What the command line says about how to start.
pub struct Start {
    pub dir: PathBuf,
    pub urls: Vec<String>,
    /// Folders with files that pages may be opened from.
    pub allow: Vec<PathBuf>,
    /// Folders with extensions that are only there this time.
    pub exts: Vec<PathBuf>,
    pub locked: bool,
}

/// Starts the helper and locks everything else in. `open` comes in between: it gets what is out of reach
/// afterwards. Nothing before the end of this may start a thread.
fn close_in<T>(s: &Start, listen: bool, write: Vec<PathBuf>, open: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let t = helper::Setup { dir: s.dir.clone(), urls: s.urls.clone(), folders: s.allow.clone(), exts: s.exts.clone(), listen };
    helper::start(t, s.locked).map_err(|e| format!("cannot start the helper: {e}"))?;
    #[cfg(unix)]
    crate::util::many_files();
    let r = open()?;
    if s.locked {
        crate::lock::lock(&crate::lock::Rooms { write: [vec![s.dir.clone()], write, crate::net::tape::dir().into_iter().collect()].concat(), read: s.allow.clone() });
    }
    Ok(r)
}

/// There is no window for macOS yet, only the ways to run without one.
#[cfg(target_os = "macos")]
pub fn run(_: Start) -> Result<(), String> {
    Err("Graviton cannot open a window on macOS yet; see --help for what works without one".into())
}

/// Runs the browser with a real window.
#[cfg(target_os = "linux")]
pub fn run(s: Start) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(&s.dir).map_err(|e| format!("{}: {e}", s.dir.display()))?;
    let _ = std::fs::set_permissions(&s.dir, std::fs::Permissions::from_mode(0o700));
    // Only one browser uses a profile: it and its helper have this lock for as long as they live.
    let own = std::fs::File::open(&s.dir).map_err(|e| format!("{}: {e}", s.dir.display()))?;
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        // A second start hands its addresses to the running browser.
        if let Ok(mut l) = std::os::unix::net::UnixStream::connect(s.dir.join("socket")) {
            return std::io::Write::write_all(&mut l, s.urls.join("\n").as_bytes()).map_err(|e| e.to_string());
        }
        // One that is just starting can be talked to soon, and one that ends has to save everything first.
        match own.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
            Err(std::fs::TryLockError::WouldBlock) => return Err(format!("another Graviton uses {} and does not answer", s.dir.display())),
            _ => break,
        }
    }
    let guests = exts::guests(&s.exts);
    let display = close_in(&s, true, vec![], x11::connect)?;
    let (tx, rx) = channel();
    let t = tx.clone();
    helper::watch(move |l| drop(t.send(Ev::Open(l))));
    let (win, size, scale, screen) = x11::open(display, tx.clone())?;
    let mut b = Browser::new(Box::new(win), tx, rx, Options { dir: s.dir, size, scale, screen, urls: s.urls, headless: false, apart: s.locked, guests });
    b.run(None);
    b.shut_down();
    if !s.locked {
        helper::again();
    }
    Ok(())
}

/// The same on Windows, where a second start finds the window instead of a socket.
#[cfg(windows)]
pub fn run(s: Start) -> Result<(), String> {
    std::fs::create_dir_all(&s.dir).map_err(|e| format!("{}: {e}", s.dir.display()))?;
    // Folders cannot be locked here.
    let own = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(s.dir.join("profile.lock")).map_err(|e| format!("{}: {e}", s.dir.display()))?;
    let end = Instant::now() + Duration::from_secs(15);
    while let Err(e) = own.try_lock() {
        match e {
            std::fs::TryLockError::Error(e) => return Err(format!("{}: {e}", s.dir.display())),
            _ if win32::hand_over(&s.dir, &s.urls) => return Ok(()),
            // It is just starting, or ends and has to save everything first.
            _ if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => return Err(format!("another Graviton uses {} and does not answer", s.dir.display())),
        }
    }
    if update::finish() {
        return Ok(());
    }
    let guests = exts::guests(&s.exts);
    close_in(&s, false, vec![], || Ok(()))?;
    let apart = s.locked && outside::works();
    let (tx, rx) = channel();
    let (win, size, scale, screen) = win32::open(&s.dir, tx.clone())?;
    let mut b = Browser::new(Box::new(win), tx, rx, Options { dir: s.dir, size, scale, screen, urls: s.urls, headless: false, apart, guests });
    b.run(None);
    b.shut_down();
    // The next start would only wait for this one as long as it has the profile.
    drop(own);
    helper::again();
    Ok(())
}
