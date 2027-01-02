//! Pages: documents, scripting, input and the per-tab event loop.
pub mod ask;
mod bind;
pub mod canvas2d;
mod decls;
pub mod compile;
pub mod caret;
pub mod doc;
pub mod drag;
mod early;
pub mod ext;
pub mod fetch;
pub mod files;
pub mod frame_doc;
pub mod forms;
pub mod frames;
pub mod host;
pub mod idb;
pub mod images;
mod importmap;
pub mod input;
pub mod js;
pub mod media;
pub mod modules;
mod moves;
pub mod moving;
mod nodes;
pub mod opfs;
pub mod passkey;
pub mod wish;
pub mod popup;
pub mod ports;
pub mod rest;
mod rules;
pub mod rtc;
pub mod stream;
pub mod secret;
pub mod serve;
pub mod stage;
pub mod report;
mod wasm;
pub mod storage;
pub mod tab;
pub mod timing;
pub mod windows;
mod words;
pub mod worker;
pub mod worlds;
pub mod webgl;
#[cfg(windows)]
mod wgl;

use crate::css::style::Cursor;
use crate::gfx::{Bitmap, IRect, Rect};
use crate::net::url::Url;
use crate::net::Response;
use rest::Rest;
use std::sync::{Arc, Mutex};

/// Input of a tab thread.
pub enum Msg {
    Net { gen: u32, id: u32, res: Result<Response, String> },
    /// The beginning or more of an answer that script reads while it arrives.
    Part { gen: u32, id: u32, part: fetch::Part },
    /// News about files that the user has given, and what is sent of them.
    Files { gen: u32, ev: files::Ev },
    /// More of the text of the page has arrived.
    More { gen: u32 },
    /// A script file that was asked for.
    Script { gen: u32, id: u32, res: Result<Box<compile::Loaded>, String> },
    Socket { gen: u32, id: u32, ev: crate::net::ws::Ev },
    /// Of a connection to another page.
    Rtc { gen: u32, id: u32, ev: rtc::Ev },
    Worker { gen: u32, id: u32, ev: worker::Ev },
    /// To a worker, from its owner.
    Post(Vec<u8>),
    Decoded { gen: u32, url: String, w: i32, h: i32, bm: Option<Bitmap> },
    /// Frames of pictures that move.
    Moved { gen: u32, done: Vec<moving::Done> },
    /// News from the player with the number `no` of an element.
    Media { gen: u32, node: crate::dom::NodeId, no: u32, ev: crate::media::player::Ev },
    /// News from the frame of an element.
    Kid { gen: u32, node: crate::dom::NodeId, win: u32, ev: Out },
    /// What `crypto.subtle` was asked for.
    Crypto { gen: u32, id: u32, res: crate::crypto::Answer },
    /// Something came through a channel.
    Port { gen: u32, id: u32 },
    /// News for `performance`.
    Timed { gen: u32 },
    /// There is news from the sound that a page makes.
    Sound { gen: u32 },
    /// Another document has changed what is stored. Without a key everything is gone.
    Stored { gen: u32, session: bool, key: Option<String>, old: Option<String>, new: Option<String>, url: String },
    /// Another document has said something in a `BroadcastChannel`, or the world `by` of this one.
    Cast { gen: u32, name: String, data: std::sync::Arc<Vec<u8>>, by: Option<u32> },
    /// Something from the databases of a document (`idb.rs`).
    Idb { gen: u32, data: Vec<u8> },
    /// The answer to a question about files that pages make for themselves (`opfs.rs`).
    Own { gen: u32, id: u32, data: Vec<u8>, file: Option<std::fs::File> },
    /// Something has come of a wish (`wish.rs`).
    Wished { gen: u32, id: u32, got: String },
    /// Something about service workers, or for one (`serve.rs`).
    Served { gen: u32, what: String, data: Option<std::sync::Arc<Vec<u8>>> },
    /// `postMessage()` from the window `from`, for a page of the origin `to`.
    Mail { from: u32, origin: String, to: String, data: Vec<u8> },
    /// A same-origin window left a request in this engine's bridge inbox, or wants a callback run.
    Bridge,
    /// The frame was removed, but some script still has its window.
    Detached,
    /// The browser has something for the end of an extension with this number.
    Ext { gen: u32, end: u32, text: String },
    Cmd(Cmd),
}

/// How websites should look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// Darkens pages without a dark design, except on these hosts.
    pub force: bool,
    pub except: Arc<Vec<String>>,
}
impl Look {
    /// `part`: it is the document of a frame, which may have been written by the page itself.
    pub fn forces(&self, u: &Url, part: bool) -> bool {
        self.force && (part || u.is_http() || u.scheme == "file") && !self.except.iter().any(|h| h == site(&u.host))
    }
    /// For the frames of a page, which look like the page.
    pub fn frames(&self, force: bool) -> Look {
        Look { force, ..self.clone() }
    }
}
/// The name of a site for settings: its host without `www.`.
pub fn site(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

/// Requests from the window to a tab.
#[derive(Clone, Debug)]
pub enum Cmd {
    Navigate(String),
    /// Asks for a description of the page, `Out::Slept`, because it is going to be dropped. Pages
    /// that somebody needs can refuse unless they must.
    Sleep(bool),
    /// Gives back memory the page can do without.
    Trim,
    /// Loads a page from its description.
    Restore(Box<Rest>),
    /// How many places other processes have in the history, before those of this one and after them.
    Around(usize, usize),
    /// Where to go, as told from outside.
    Open(Box<frames::Open>),
    /// For frames: whether any of it can be seen in the page around it.
    Seen(bool),
    /// For frames: whether the page around it is dark where the frame is.
    Ground(bool),
    /// For frames: the script that has made it, or comes right behind it, is through, so its first page can come.
    Come,
    /// For frames: the Tab key has come in, from behind or not.
    TabIn(bool),
    Reload(bool),
    Stop,
    Go(i32),
    /// `outer` is the size of the whole window, in pixels that do not depend on the zoom.
    Resize { w: f32, h: f32, scale: f32, outer: (f32, f32) },
    Show(bool),
    /// Whether websites are asked for their dark design, and which of them get darkened.
    Look(Look),
    Focus(bool),
    /// The window fills the screen, or no longer does.
    Fullscreen(bool),
    Mouse(input::Mouse),
    Wheel { x: f32, y: f32, dx: f32, dy: f32, mods: input::Mods, smooth: bool },
    Key(input::Key),
    Paste(String),
    Copy,
    Cut,
    SelectAll,
    /// `step` moves between matches of the same text; an empty text ends the search.
    Find { text: String, step: i32 },
    Eval(String),
    Emit { chan: String, args: String },
    Reply { id: u32, ok: bool, json: String },
    /// Asks for logins for the field that has the focus, as if somebody had gone into it.
    AskLogins,
    /// Logins to choose from below the field with this ticket: what to show, and their keys. Lines
    /// without a key are only for reading.
    Logins { ticket: u64, head: String, rows: Vec<(String, String)> },
    Fill(Arc<Filled>),
    /// The files that the user has chosen for `Out::Choose` with this ticket; `None` if they do not want to.
    Chosen { ticket: u32, files: Option<Arc<Vec<crate::given::Picked>>> },
    /// Files from another program are dragged over the page; `Out::Dragged` answers.
    Drag(drag::Drag),
    /// Like `Paste`, with files that are on the clipboard.
    PasteFiles { text: String, files: Arc<Vec<crate::given::Picked>> },
    /// Asks for a description of what the page is missing.
    Report,
    /// Prints what the page's memory is spent on.
    Mem,
    /// The page fills the window, or no longer; the interface only shows what lies above it.
    Bare(bool),
    /// What there is to know about a window in another tab, for the page or its frame `win`; and what the
    /// tab has been so far, for one that does not know that yet.
    Kin { win: u32, no: u32, name: String, role: windows::Role, at: windows::At, was: Option<windows::Policy> },
    /// `postMessage()` from such a window, for a page of the origin `to`.
    Said { win: u32, no: u32, origin: String, to: String, text: String, data: Vec<u8> },
    /// Prints how styles and layout differ from computing everything anew.
    Verify,
    Close,
    /// To a question of the page or of one of its frames, `Out::Ask`. `hush`: it must not ask more.
    Answer { ticket: u32, ok: bool, text: String, hush: bool },
    /// What has come of `Out::Wish` with this ticket, in a word.
    Wished { ticket: u32, got: String },
    /// Asks whether the page would rather be kept, `Out::Object`, because somebody wants to leave it.
    Leaving,
    /// The window is made for the page: `Out::Size` tells how large it wants to be.
    Fit,
    /// Nobody has the picture any more.
    Redraw,
    /// For something of an extension in this process, see `ext::Word`.
    Ext { end: u32, text: String },
    /// An extension wants to do something in the page or in its frames. Each document that hears it answers
    /// with `Out::Ran`.
    Inject(Box<ext::Shot>),
}

/// A login, or a one-time code, for the field with this ticket. Overwritten when it is no longer needed.
pub struct Filled {
    pub ticket: u64,
    pub user: String,
    pub pass: String,
    pub code: String,
}
impl std::fmt::Debug for Filled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Filled({})", self.ticket)
    }
}
impl Drop for Filled {
    fn drop(&mut self) {
        for s in [&mut self.pass, &mut self.code] {
            // SAFETY: zeros are valid UTF-8; written in a way that is not optimized out.
            unsafe { s.as_bytes_mut().iter_mut().for_each(|b| std::ptr::write_volatile(b, 0)) };
        }
    }
}

/// Newly painted pixels at a position within the page.
pub struct Part {
    pub x: i32,
    pub y: i32,
    pub bm: Arc<Bitmap>,
}

/// One painted frame: whatever changed since the last one.
pub struct Frame {
    pub size: (i32, i32),
    /// The parts make up a complete picture.
    pub full: bool,
    /// An area whose pixels move by this much before the parts are put on top.
    pub moved: Option<(IRect, (i32, i32))>,
    pub parts: Vec<Part>,
    /// Where the browser page wants the active tab's page, in CSS pixels.
    pub hole: Option<Rect>,
    /// Parts of the browser page that lie above the tab's page, with their corner radius.
    pub over: Vec<(Rect, f32)>,
    /// Darkens the tab's page behind a dialog.
    pub dim: f32,
    /// The picture of a video in it: its time, and when it should be on the screen.
    pub film: Option<(i64, std::time::Instant)>,
}

impl Part {
    pub fn area(&self) -> IRect {
        IRect { x0: self.x, y0: self.y, x1: self.x + self.bm.w, y1: self.y + self.bm.h }
    }
}

impl Frame {
    /// Brings `to` up to date and returns the changed rectangles, or `None` if `to` is not the
    /// frame before this one.
    pub fn apply(self, shown: &mut Arc<Bitmap>) -> Option<Vec<IRect>> {
        // One that is shared goes back to the tab, which needs it for the next.
        if self.moved.is_none() && self.parts.len() == 1 && (self.parts[0].bm.w, self.parts[0].bm.h) == self.size && self.parts[0].bm.px.piece().is_none() {
            *shown = self.parts.into_iter().next()?.bm;
            return Some(vec![IRect { x0: 0, y0: 0, x1: self.size.0, y1: self.size.1 }]);
        }
        if (shown.w, shown.h) != self.size {
            if !self.full {
                return None;
            }
            *shown = Arc::new(Bitmap::new(self.size.0, self.size.1));
        }
        Some(self.draw(&mut Arc::make_mut(shown).px, self.size.0, (0, 0)))
    }
    /// The same for a picture at some place in pixels with `w` in a row.
    pub fn draw(&self, px: &mut [u32], w: i32, at: (i32, i32)) -> Vec<IRect> {
        let all = IRect { x0: 0, y0: 0, x1: self.size.0, y1: self.size.1 };
        let mut v: Vec<IRect> = vec![];
        if let Some((r, d)) = self.moved {
            shift(px, w, &r.and(&all).shift(at.0, at.1), d);
            v.push(r);
        }
        for p in &self.parts {
            let r = p.area();
            for y in 0..p.bm.h {
                let (s, d, n) = ((y * p.bm.w) as usize, ((y + p.y + at.1) * w + p.x + at.0) as usize, p.bm.w as usize);
                px[d..d + n].copy_from_slice(&p.bm.px[s..s + n]);
            }
            // Strips of the same area make one rectangle.
            if let Some(l) = v.last_mut().filter(|l| (l.x0, l.x1, l.y1) == (r.x0, r.x1, r.y0)) {
                l.y1 = r.y1;
            } else if !v.iter().any(|o| o.and(&r) == r) {
                v.push(r);
            }
        }
        v
    }
}

/// Moves the pixels in `r`, as far as they stay inside. There are `w` in a row.
pub fn shift(px: &mut [u32], w: i32, r: &IRect, (dx, dy): (i32, i32)) {
    let to = r.and(&r.shift(dx, dy));
    if to.is_empty() {
        return;
    }
    let n = to.w() as usize;
    let mut row = |y: i32| {
        let s = ((y - dy) * w + to.x0 - dx) as usize;
        px.copy_within(s..s + n, (y * w + to.x0) as usize);
    };
    if dy > 0 { (to.y0..to.y1).rev().for_each(&mut row) } else { (to.y0..to.y1).for_each(&mut row) }
}

/// The device pixels of a box of the browser page.
pub fn device(r: &Rect, k: f32) -> IRect {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    IRect { x0: x as i32, y0: y as i32, x1: ((r.right() * k).round()).max(x + 1.) as i32, y1: ((r.bottom() * k).round()).max(y + 1.) as i32 }
}

/// The device pixels that a box above the tab's page touches.
pub fn above(r: &Rect, k: f32) -> IRect {
    IRect { x0: (r.x * k).floor() as i32, y0: (r.y * k).floor() as i32, x1: (r.right() * k).ceil() as i32, y1: (r.bottom() * k).ceil() as i32 }
}

/// What can be seen of the browser page: everything around the tab's page, and what lies above
/// it. Nothing else is painted.
pub struct Open {
    around: Vec<IRect>,
    over: Vec<IRect>,
    /// Those of the last frame, and what could not be seen there.
    old: (Vec<IRect>, Vec<IRect>),
    new: Vec<IRect>,
}
impl Open {
    /// `bare` if the tab's page fills the window.
    pub fn new(old: &tab::Geo, now: &tab::Geo, size: (i32, i32), k: f32, bare: bool) -> Open {
        let all = IRect { x0: 0, y0: 0, x1: size.0, y1: size.1 };
        let split = |g: &tab::Geo| -> (Vec<IRect>, Vec<IRect>) {
            let hole = if bare { all } else { g.0.map_or(IRect::default(), |h| device(&h, k)) };
            (cut(vec![all], &[hole]), g.1.iter().map(|o| above(&o.0, k)).filter(|o| !o.and(&hole).is_empty()).map(|o| o.and(&all)).collect())
        };
        let ((around, over), old) = (split(now), split(old));
        // What lies above is painted as a whole when it appears.
        let mut new = cut(around.clone(), &old.0);
        new.extend(cut(over.clone(), &old.1));
        Open { around, over, old, new }
    }
    /// Whether the pixels in `r` are all there and can be moved.
    pub fn holds(&self, r: &IRect) -> bool {
        let all = |v: &[IRect]| cut(vec![*r], v).is_empty();
        let one = |v: &[IRect]| v.iter().any(|o| o.and(r) == *r);
        all(&self.around) && all(&self.old.0) || one(&self.over) && one(&self.old.1)
    }
    /// The parts of these areas that can be seen, and what has come into view.
    pub fn limit(&self, v: Vec<IRect>) -> Vec<IRect> {
        let new = cut(self.new.clone(), &v);
        let mut seen = self.around.clone();
        for o in &self.over {
            seen.extend(cut(vec![*o], &seen));
        }
        v.iter().chain(&new).flat_map(|a| seen.iter().map(move |s| s.and(a))).filter(|r| !r.is_empty()).collect()
    }
}
/// Whether there is something everywhere in `r`. If they are in too many pieces to say so, it is not.
pub fn covers(r: IRect, by: impl IntoIterator<Item = IRect>) -> bool {
    by.into_iter().try_fold(vec![r], |v, b| Some(cut(v, &[b])).filter(|v| v.len() <= 1000)).is_some_and(|v| v.is_empty())
}
/// What is left of rectangles without others.
fn cut(v: Vec<IRect>, by: &[IRect]) -> Vec<IRect> {
    by.iter().fold(v, |v, b| v.iter().flat_map(|r| r.minus(b)).filter(|r| !r.is_empty()).collect())
}

/// What a tab reports back.
pub enum Out {
    Title(String),
    /// PNG as a data URL.
    Favicon(String),
    Url(String),
    /// A new document replaced the old one.
    Committed,
    Loading(bool),
    Slept(Option<Box<Rest>>),
    /// Bits from `rest.rs`: what plays.
    Media(u8),
    Nav { back: bool, forward: bool },
    Frame(Frame),
    Cursor(Cursor),
    Status(String),
    /// `from` is the page that wants it.
    OpenTab { url: String, background: bool, from: Option<Url> },
    /// Asks the window whether a program on this computer may open this address.
    OpenExternal(String),
    Download { url: String, name: String, body: Option<Arc<Vec<u8>>> },
    Copy(String),
    /// The page wants an element to fill the screen, or is done with that. `Cmd::Fullscreen` answers.
    Fullscreen(bool),
    Console(String, String),
    Notify(String),
    /// Something the user has to do; stays until it is closed.
    Advise(String),
    Report(String),
    Menu { x: f32, y: f32, link: String, img: String, text: String, editable: bool },
    Found { count: usize, at: usize },
    /// Somebody went into a field for a login, or for a one-time code; `asked` if through the menu.
    Field { ticket: u64, url: String, code: bool, asked: bool },
    /// One of `Cmd::Logins` was chosen.
    Pick { ticket: u64, url: String, code: bool, key: String },
    /// The user has clicked on something that takes files.
    Choose { ticket: u32, many: bool, folder: bool, accept: String },
    /// Whether what is dragged over the page can be dropped where it is.
    Dragged(bool),
    /// Script, or a link or form for a window with a name, opens one that the page in `win`, if not 0, will call
    /// `no`; without a number the two have nothing to do with each other.
    OpenWin { no: u32, win: u32, name: String, nav: Box<host::Nav>, from: Option<Url>, policy: windows::Policy },
    /// `postMessage()` to another window. The browser looks at who says that.
    WinSay { no: u32, origin: String, to: String, text: String, data: Vec<u8> },
    WinDo { no: u32, what: windows::Do },
    /// The page has dealt with a message of this size.
    Heard { no: u32, n: usize },
    /// Where the page is, for windows that have to do with it. It comes before the first script of a `new` one.
    Here { url: String, coop: windows::Coop, new: bool },
    /// The user drags the window by a `-webkit-app-region: drag` area.
    DragWindow,
    /// Call from a browser page through the `graviton` bridge.
    Invoke { id: u32, chan: String, args: String },
    /// So many places before the first or after the last one of this process in the history.
    Past(i32),
    /// The page has gone somewhere, so what came after it in the history is not there any more.
    Anew,
    /// Another process gets the page that this one wanted to go to. This comes from the browser itself.
    Beyond(Box<crate::apart::Beyond>),
    /// From a frame: the page around it, or the whole tab, should go somewhere.
    Leave { nav: Box<host::Nav>, top: bool },
    /// From a frame: a turn of the wheel that it has no use for.
    Rolled { dx: f32, dy: f32, smooth: bool },
    /// From a frame: the Tab key has left it, backwards or not.
    Tabbed(bool),
    /// From a frame: a script has given the focus to something in it, or to its window. With the origin of that page.
    Wants(String),
    /// The page waits for `Cmd::Answer`. `from`: the host that asks, unless it is `framed`, a stranger in the page.
    Ask { ticket: u32, kind: ask::Kind, from: String, framed: bool, text: String, default: String },
    Object(bool),
    /// A page of this origin wants something that is outside of it, see `wish.rs`.
    Wish { ticket: u32, origin: String, what: wish::Wish },
    /// A server wants a login for something that the page has asked for. This comes from the browser itself.
    Login(Box<crate::net::login::Login>),
    /// A file has begun to arrive, or the page has made one. This does not come from a page itself either.
    Load(Arc<crate::shell::downloads::Load>),
    /// How much room the page needs, see `Cmd::Fit`.
    Size(f32, f32),
    /// Something of an extension in the page has something to say.
    Ext(ext::Word),
    /// What came of `Cmd::Inject` with this number in one document: JSON, an error, or nothing if it was not for
    /// that one. `kids`: how many frames in there have been told as well.
    Ran { no: u32, frame: u32, kids: u32, what: Option<Result<String, String>> },
    Closed,
    Crashed(String),
}
pub type Sink = Arc<dyn Fn(Out) + Send + Sync>;

/// Sets up the C heap. By default every thread has a heap of its own, and large blocks move into
/// them once some have been freed; what is left between small ones then stays occupied for good.
pub fn set_up_heap() {
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn mallopt(what: i32, value: i32) -> i32;
        }
        // Blocks of this size and more are returned at once, a few heaps are shared, and freed
        // memory at the end of a heap is kept for a while.
        const MMAP_THRESHOLD: i32 = -3;
        const ARENA_MAX: i32 = -8;
        const TRIM_THRESHOLD: i32 = -1;
        unsafe {
            mallopt(MMAP_THRESHOLD, 1 << 20);
            mallopt(ARENA_MAX, 4);
            mallopt(TRIM_THRESHOLD, 8 << 20);
        }
    }
}

/// Says where the list of fonts and the compiled scripts of the browser itself are kept between starts. Whoever needs
/// one of them before that makes it anew.
pub fn kept_in(dir: &std::path::Path) {
    let _ = crate::gfx::font::LIST.set(dir.join("fonts.tsv"));
    let _ = compile::OWN.set(dir.join("code"));
}

/// Returns freed heap pages to the system. Pages with scripts do it for theirs, see `compile::trim`.
pub fn trim_heap() {
    unsafe { rquickjs::qjs::JS_TrimHeap(std::ptr::null_mut()) }
    crate::heap::trim();
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Bytes of the C heap and those of scripts (in use, free but kept, mapped separately).
pub fn heap_use() -> (usize, usize, usize) {
    let (mut used, mut kept) = (0, 0);
    unsafe { rquickjs::qjs::JS_GetHeapUse(&mut used, &mut kept) }
    #[cfg(target_os = "linux")]
    {
        // arena, ordblks, smblks, hblks, hblkhd, usmblks, fsmblks, uordblks, fordblks, keepcost
        #[repr(C)]
        struct Info([usize; 10]);
        extern "C" {
            fn mallinfo2() -> Info;
        }
        let Info(m) = unsafe { mallinfo2() };
        (m[7] + used, m[8] + kept, m[4])
    }
    #[cfg(not(target_os = "linux"))]
    (used, kept, 0)
}
/// Where the system says how much memory this process has. The process of a tab opens it as long as it can.
#[cfg(target_os = "linux")]
pub fn statm() -> Option<&'static std::fs::File> {
    static F: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
    F.get_or_init(|| std::fs::File::open("/proc/self/statm").ok()).as_ref()
}

/// Resident memory that is neither heap in use nor mapped blocks: code, fonts and freed heap.
pub fn heap_slack() -> usize {
    #[cfg(target_os = "linux")]
    let rss = {
        let mut b = [0; 128];
        let n = statm().and_then(|f| std::os::unix::fs::FileExt::read_at(f, &mut b, 0).ok()).unwrap_or(0);
        String::from_utf8_lossy(&b[..n]).split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0) * 4096
    };
    #[cfg(not(target_os = "linux"))]
    let rss = crate::system::memory().0;
    let (used, _, mapped) = heap_use();
    if used == 0 { 0 } else { rss.saturating_sub(used + mapped) }
}

/// Values the new-tab page shows, as JSON. Kept up to date by the browser.
pub static NEW_TAB: Mutex<String> = Mutex::new(String::new());

/// Files of `graviton://chrome/` (the browser's own interface) and `graviton://newtab/`.
fn builtin(host: &str, path: &str) -> Option<(Vec<u8>, String)> {
    macro_rules! files {
        ($($f:literal),*) => { &[$(($f, include_str!(concat!("../../ui/", $f)))),*] };
    }
    const FILES: &[(&str, &str)] = files!(
        "index.html", "css/theme-vars.css", "css/chrome.css", "css/settings2.css", "css/ntp.css", "js/icons.js", "js/galaxy-bg.js", "js/palette.js", "js/files.js", "js/settings-ui.js", "js/ask.js", "js/renderer.js", "js/loads.js", "js/exts.js", "ntp/index.html", "js/omni-extra.js", "css/omni-pop.css"
    );
    let name = match (host, path) {
        ("newtab", "") => "ntp/index.html",
        ("chrome" | "newtab", p) => p,
        _ => return None,
    };
    let text = FILES.iter().find(|f| f.0 == name)?.1;
    let data = NEW_TAB.lock().unwrap();
    let text = if name == "ntp/index.html" { text.replace("__NTP_DATA__", if data.is_empty() { "{}" } else { &data }) } else { text.to_string() };
    Some((text.into_bytes(), name.into()))
}

/// What the content blocker does on a page.
#[derive(Default)]
pub struct Shield {
    /// Style sheet that hides ad slots.
    pub css: String,
    /// Adds the rules for a class or id name to a style sheet. Asked about each name in use.
    pub names: Option<crate::css::cascade::Names>,
    /// Calls for `scriptlets.js`, one per line.
    pub run: String,
    /// Selectors for `hide.js`, one per line.
    pub find: String,
}
pub static SHIELD: Mutex<Option<fn(&Url) -> Shield>> = Mutex::new(None);
/// Whether the content blocker stops script from opening the first address on the page at the second.
pub static POPUP: Mutex<Option<fn(&str, &Url) -> bool>> = Mutex::new(None);

/// Loads `file:`, `about:` and built-in `graviton:` pages.
pub fn local(u: &Url) -> Result<Response, String> {
    let path = String::from_utf8_lossy(&crate::net::url::percent_decode(&u.path)).into_owned();
    let mut path = path;
    let body = match u.scheme.as_str() {
        "file" => {
            let mut b = vec![];
            crate::shell::helper::open(&path).and_then(|mut f| std::io::Read::read_to_end(&mut f, &mut b)).map_err(|e| format!("{path}: {e}"))?;
            b
        }
        "graviton" => {
            let (body, name) = builtin(&u.host, path.trim_start_matches('/')).ok_or("There is no such page.")?;
            path = name;
            body
        }
        "about" => {
            path = "blank.html".into();
            vec![]
        }
        _ => return Err("There is no such page.".into()),
    };
    let mime = match path.rsplit('.').next().unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" | "m4v" | "mov" => "video/mp4",
        "webm" => "video/webm",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "txt" | "md" | "rs" | "toml" | "log" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    Ok(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), mime.into())], body: Arc::new(body), redirected: false, times: Default::default() })
}
