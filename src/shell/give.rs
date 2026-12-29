//! Files that the user gives to a page. The window cannot see them: the helper shows the desktop's own dialog,
//! or lists folders for the one in the interface if there is none, and sends what was chosen, open for reading.
//! A page only gets that: contents, names, sizes and dates, never where the files are.
use super::*;
#[cfg(target_os = "linux")]
use crate::apart::line::Line;
use crate::given::{self, Given, Picked};
use crate::net::url::percent_decode;
use crate::page::drag::{Drag, Step};
#[cfg(windows)]
use crate::shell::choose;
#[cfg(target_os = "linux")]
use crate::shell::portal;
use std::cell::Cell;
use std::fs::File;
use std::io::ErrorKind;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, OwnedFd};
#[cfg(target_os = "linux")]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "linux"))]
use std::sync::mpsc as ch;
use std::time::UNIX_EPOCH;

// ---------------------------------------------------------------- the window's side

/// A page may ask for files so long after a click or key that it got.
const AFTER: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Give {
    open: Option<Asked>,
    /// Which page the user did something with, and when. Asking for files uses it up.
    pub used: Cell<Option<(u32, Instant)>>,
    next: u32,
    /// Files that were dropped or pasted and are being opened, for this page.
    bring: Option<(u32, u32, String, Way)>,
    /// The page that files are dragged over and where, and whether somebody waits for what it says.
    over: Option<(u32, (f32, f32))>,
    owed: bool,
}
/// How files come to a page without a dialog.
enum Way {
    Drop(f32, f32),
    Paste(String),
}
/// Files that are dragged across the window by another program.
#[derive(Clone, Debug)]
pub enum Guest {
    Over { x: f32, y: f32, names: Vec<String> },
    #[cfg_attr(windows, allow(dead_code))] // that only tells of the drop
    Leave,
    Drop { uris: Vec<String> },
}
/// The names of files at `file:` addresses.
pub fn names(uris: &[String]) -> Vec<String> {
    uris.iter().map(|u| String::from_utf8_lossy(&percent_decode(u.trim_end_matches('/').rsplit('/').next().unwrap_or(""))).into_owned()).collect()
}
/// What the user is asked right now.
struct Asked {
    no: u32,
    inst: u32,
    ticket: u32,
    site: String,
    #[cfg(target_os = "linux")]
    line: Arc<Line>,
    /// Answers of the user, for the dialog thread on Windows.
    #[cfg(not(target_os = "linux"))]
    tx: ch::Sender<Json>,
    /// The dialog is that of the interface.
    own: bool,
    /// It is not for a page but for an extension: `load` its folder or its `zip`, or a folder for the `example`.
    ext: Option<&'static str>,
}
pub enum Note {
    /// Something for the dialog in the interface.
    Show(Json),
    /// `None` if the user has not chosen anything.
    Done(Option<Vec<Picked>>),
    /// What was dropped on a page or could not be read, for the user.
    Trouble(String),
    /// The folder of an extension that the user has chosen.
    Folder(String),
}

/// How the user knows a page.
fn site(url: &str) -> String {
    match Url::parse(url) {
        Some(u) if u.is_http() && !u.host.is_empty() => u.host.strip_prefix("www.").unwrap_or(&u.host).to_string(),
        Some(u) if u.scheme == "file" => "a page on your computer".into(),
        _ => "this page".into(),
    }
}

/// What the dialog for an extension is called, and which files it shows.
fn title(what: &str) -> (&'static str, &'static str) {
    match what {
        "example" => ("Choose a folder to put the example in", ""),
        "zip" => ("Choose the .zip file of an extension", ".zip"),
        _ => ("Choose the folder of an extension", ""),
    }
}

impl Browser {
    /// A page wants files. It only gets as far as this if the user has just done something there, looks at
    /// it, and is not choosing files already. Everything else is dropped: nobody waits for an answer.
    #[cfg(target_os = "linux")]
    pub(super) fn choose(&mut self, id: u32, ticket: u32, many: bool, folder: bool, accept: &str) {
        // Not while the page is being left: the address is that of the next one already, and this one would get the files.
        let Some(t) = self.tab().filter(|t| t.id == id && t.coming.is_none() && self.visible) else { return };
        let (inst, site) = (t.inst, site(&t.url));
        if self.give.open.is_some() || !self.give.used.get().is_some_and(|u| u.0 == inst && u.1.elapsed() < AFTER) {
            return;
        }
        self.give.used.set(None);
        let what = if folder { "a folder" } else if many { "files" } else { "a file" };
        let on = |b: bool| if b { "1" } else { "" };
        let accept: String = accept.chars().filter(|c| !c.is_control()).take(2000).collect();
        let s = helper::ask(&["choose", &self.win.name(), &format!("Choose {what} for {site}"), on(many), on(folder), &accept]);
        self.choosing(s, inst, ticket, site, None);
    }
    /// Lets the user choose an extension, or a folder to make the example in.
    #[cfg(target_os = "linux")]
    pub(super) fn choose_ext(&mut self, what: &'static str) {
        if self.give.open.is_none() {
            let s = helper::ask(&["extension", "choose", &self.win.name(), what]);
            self.choosing(s, 0, 0, String::new(), Some(what));
        }
    }
    #[cfg(target_os = "linux")]
    fn choosing(&mut self, s: std::io::Result<helper::HelperStream>, inst: u32, ticket: u32, site: String, ext: Option<&'static str>) {
        let Ok(s) = s else { return self.toast("error", "Graviton cannot ask for files: its helper does not answer.") };
        self.give.next += 1;
        let (no, line, tx) = (self.give.next, Line::new(s.into(), true), self.tx.clone());
        self.give.open = Some(Asked { no, inst, ticket, site, line: line.clone(), own: false, ext });
        listen(line, no, tx);
    }

    /// Has the helper open what was dropped or pasted.
    #[cfg(target_os = "linux")]
    fn bring(&mut self, uris: Vec<String>, way: Way) {
        // Neither while the page is being left, see `choose`.
        let Some((inst, site)) = self.tab().filter(|t| t.live.is_some() && t.coming.is_none()).map(|t| (t.inst, site(&t.url))) else { return self.win.dropped(false) };
        let Ok(s) = helper::ask(&["give"]) else { return self.win.dropped(false) };
        self.give.next += 1;
        let (no, line) = (self.give.next, Line::new(s.into(), true));
        self.give.bring = Some((no, inst, site, way));
        say(&line, obj! {"uris": uris.into_iter().map(Json::from).collect::<Vec<_>>()}, None);
        listen(line, no, self.tx.clone());
    }
    fn brought(&mut self, l: Vec<Picked>) {
        let Some((_, inst, was, way)) = self.give.bring.take() else { return };
        let drop = matches!(way, Way::Drop(..));
        if let Some(t) = self.tab().filter(|t| t.inst == inst && site(&t.url) == was) {
            let files = Arc::new(l);
            let c = match way {
                Way::Drop(x, y) => Cmd::Drag(Drag { x, y, mods: Mods::default(), step: Step::Drop(files) }),
                Way::Paste(text) => Cmd::PasteFiles { text, files },
            };
            t.live.iter().for_each(|p| p.send(c.clone()));
        }
        if drop {
            self.win.dropped(true);
        }
    }
    pub(super) fn drag(&mut self, g: Guest) {
        let inst = self.tab().filter(|t| t.live.is_some()).map(|t| t.inst);
        match g {
            Guest::Over { x, y, names } => {
                let page = self.side_at(x, y) == Side::Page && self.give.open.is_none();
                let Some(inst) = inst.filter(|_| page) else {
                    self.drag_away();
                    return self.win.dragged(false);
                };
                let (x, y) = self.local(Side::Page, x, y);
                (self.give.over, self.give.owed) = (Some((inst, (x, y))), true);
                // Not even the names, before the files are dropped.
                self.send(Cmd::Drag(Drag { x, y, mods: Mods::default(), step: Step::Over(names.iter().map(|n| given::mime(n).to_string()).collect()) }));
            }
            Guest::Leave => self.drag_away(),
            Guest::Drop { uris } => match self.give.over.take().filter(|o| Some(o.0) == inst) {
                Some((_, (x, y))) => {
                    self.focus_side(Side::Page);
                    self.bring(uris, Way::Drop(x, y));
                }
                None => self.win.dropped(false),
            },
        }
    }
    fn drag_away(&mut self) {
        if self.give.over.take().is_some() {
            self.send(Cmd::Drag(Drag { x: -1., y: -1., mods: Mods::default(), step: Step::Leave }));
        }
    }
    /// The page has said whether it takes what is dragged over it.
    pub(super) fn give_ok(&mut self, ok: bool) {
        if std::mem::take(&mut self.give.owed) {
            self.win.dragged(ok);
        }
    }
    pub(super) fn paste_files(&mut self, text: String, uris: Vec<String>, png: Option<Vec<u8>>) {
        if self.focus != Side::Page {
            return self.to(self.focus, Cmd::Paste(text));
        }
        if !uris.is_empty() {
            // The text would say where the files are.
            return self.bring(uris, Way::Paste(String::new()));
        }
        let date = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let files = png.map(|b| Picked { name: "image.png".into(), path: String::new(), date, body: b.into() }).into_iter().collect();
        self.to(Side::Page, Cmd::PasteFiles { text, files: Arc::new(files) });
    }

    pub(super) fn give_note(&mut self, no: u32, n: Note) {
        if let Note::Trouble(t) = &n {
            return self.toast("warn", t);
        }
        if self.give.bring.as_ref().is_some_and(|b| b.0 == no) {
            return if let Note::Done(l) = n { self.brought(l.unwrap_or_default()) };
        }
        let Some(a) = self.give.open.as_mut().filter(|a| a.no == no) else { return };
        match n {
            Note::Show(mut j) => {
                j.set("site", a.site.as_str().into());
                a.ext.into_iter().for_each(|e| j.set("ext", e.into()));
                if !std::mem::replace(&mut a.own, true) {
                    // It must be possible to see it.
                    self.full.tab = None;
                    self.focus_side(Side::Ui);
                }
                self.emit("ui:files", j);
            }
            Note::Done(l) => self.give_end(l),
            Note::Folder(p) if a.ext.is_some() => {
                self.give_end(None);
                self.exts_fetch(p, exts::Why::Add);
            }
            Note::Trouble(_) | Note::Folder(_) => {}
        }
    }
    /// The user has decided, or does not have to any more.
    pub(super) fn give_end(&mut self, l: Option<Vec<Picked>>) {
        let Some(a) = self.give.open.take() else { return };
        #[cfg(target_os = "linux")]
        a.line.close();
        if a.own {
            self.emit("ui:files", Json::Null);
        }
        if let Some(p) = self.tabs.iter().find(|t| t.inst == a.inst && site(&t.url) == a.site).and_then(|t| t.live.as_ref()) {
            p.send(Cmd::Chosen { ticket: a.ticket, files: l.map(Arc::new) });
        }
    }
    /// Nobody needs the dialog when its page has gone.
    pub(super) fn give_look(&mut self) {
        let Some(a) = &self.give.open else { return };
        if a.ext.is_some() {
            return;
        }
        let there = |t: &Tab| t.inst == a.inst && t.live.is_some() && site(&t.url) == a.site && !(a.own && t.id != self.active);
        if !self.tabs.iter().any(there) {
            self.give_end(None);
        }
    }
    /// Another page has come to a tab: nothing that the user did or was asked for before is for that one.
    pub(super) fn give_left(&mut self, inst: u32) {
        if self.give.used.get().is_some_and(|u| u.0 == inst) {
            self.give.used.set(None);
        }
        if self.give.open.as_ref().is_some_and(|a| a.inst == inst) {
            self.give_end(None);
        }
        if self.give.bring.take_if(|b| b.1 == inst).is_some_and(|b| matches!(b.3, Way::Drop(..))) {
            self.win.dropped(false);
        }
    }
    /// What the user does in the dialog of the interface.
    pub(super) fn give_say(&mut self, what: &str, p: &Json) {
        #[cfg(not(target_os = "linux"))]
        return match &self.give.open {
            Some(a) if what == "say" => _ = a.tx.send(p.clone()),
            Some(_) => self.give_end(None),
            None => {}
        };
        #[cfg(target_os = "linux")]
        match &self.give.open {
            Some(a) if what == "say" => _ = a.line.send([Line::message(), p.to_string().into_bytes()].concat(), None, None, false),
            Some(_) => self.give_end(None),
            None => {}
        }
    }
}

/// Passes on what the helper sends.
#[cfg(target_os = "linux")]
fn listen(line: Arc<Line>, no: u32, tx: Sender<Ev>) {
    let _ = std::thread::Builder::new().name("files".into()).stack_size(256 << 10).spawn(move || {
        let mut r = line.reader();
        let mut l = vec![];
        let end = loop {
            let Some((b, _, fd)) = r.next() else { break None };
            let j = std::str::from_utf8(&b).ok().and_then(json::parse).unwrap_or(Json::Null);
            match j.s("kind") {
                "file" => l.extend(fd.and_then(|fd| Given::new(fd.into(), None).ok()).map(|g| Picked::new(j.s("name").into(), j.s("path").into(), g))),
                "end" => break Some(l),
                "folder" => _ = tx.send(Ev::Give(no, Note::Folder(j.s("path").into()))),
                "trouble" => _ = tx.send(Ev::Give(no, Note::Trouble(j.s("text").into()))),
                _ => _ = tx.send(Ev::Give(no, Note::Show(j))),
            }
        };
        let _ = tx.send(Ev::Give(no, Note::Done(end)));
    });
}

// ---------------------------------------------------------------- the helper's side

/// So much of a folder is shown.
const SHOWN: usize = 5000;

/// Opens a file for reading, however it got here. `Err` for everything that is not a plain file.
fn open(p: &Path) -> std::io::Result<File> {
    #[cfg(target_os = "linux")]
    const NONBLOCK_NOCTTY: i32 = 0o4000 | 0o400;
    let f = {
        let mut o = File::options();
        o.read(true);
        #[cfg(target_os = "linux")]
        o.custom_flags(NONBLOCK_NOCTTY);
        o.open(p)?
    };
    if f.metadata()?.is_file() { Ok(f) } else { Err(ErrorKind::InvalidInput.into()) }
}

/// The user's folders, as this process knows them.
struct Rooms {
    home: PathBuf,
    /// The browser's own folder.
    own: PathBuf,
}
impl Rooms {
    fn new(own: &Path) -> Rooms {
        let real = |p: &Path| p.canonicalize().unwrap_or(p.into());
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(|| if cfg!(windows) { "C:\\".into() } else { "/".into() });
        Rooms { home: real(Path::new(&home)), own: real(own) }
    }
    /// Whether the window can have something without a dialog of the desktop, where nobody but the window
    /// says that the user wants it. Keys and passwords are in hidden folders, and what is not a disk is no file.
    /// Where the window is not locked in, it could open them all by itself, so that hiding them from the user
    /// would be of no use: only the browser's own folder is not for pages.
    fn may(&self, p: &Path) -> bool {
        let rest = p.strip_prefix(&self.home).unwrap_or(p);
        let hidden = cfg!(target_os = "linux") && rest.iter().any(|c| c.to_string_lossy().starts_with('.'));
        let parent = p.iter().any(|c| c == "..");
        let system = cfg!(unix) && ["/proc", "/sys", "/dev"].iter().any(|d| p.starts_with(d));
        !p.starts_with(&self.own) && !system && !hidden && !parent
    }
    /// Opens a file if it may, where it really is after all links.
    #[cfg(target_os = "linux")]
    fn open(&self, p: &Path) -> std::io::Result<File> {
        // Only a handle to the place at first (`O_PATH`): opening a device or a pipe for reading does things already.
        const PATH: i32 = 0o10000000;
        let at = File::options().read(true).custom_flags(PATH).open(p)?;
        let link = format!("/proc/self/fd/{}", at.as_raw_fd());
        if !at.metadata()?.is_file() {
            return Err(ErrorKind::InvalidInput.into());
        }
        if self.may(&std::fs::read_link(&link)?) { open(Path::new(&link)) } else { Err(ErrorKind::PermissionDenied.into()) }
    }
    #[cfg(not(target_os = "linux"))]
    fn open(&self, p: &Path) -> std::io::Result<File> {
        let at = p.canonicalize()?;
        if self.may(&at) { open(&at) } else { Err(ErrorKind::PermissionDenied.into()) }
    }
    /// Where people keep things, with an icon for each.
    #[cfg(not(target_os = "linux"))]
    fn places(&self) -> Vec<(String, &'static str, PathBuf)> {
        let mut l = vec![("Home".to_string(), "home", self.home.clone())];
        for (p, name) in helper::folders(&self.home) {
            // The dialog knows folders by where they really are, too.
            let p = p.canonicalize().unwrap_or_default();
            if p.is_dir() && !l.iter().any(|x| x.2 == p) && self.may(&p) {
                l.push((name.to_string(), "folder", p));
            }
        }
        l.extend(helper::disks().into_iter().filter_map(|(name, p)| Some((name, "disk", p.canonicalize().ok()?))));
        l
    }
    #[cfg(target_os = "linux")]
    fn places(&self) -> Vec<(String, &'static str, PathBuf)> {
        let conf = std::env::var_os("XDG_CONFIG_HOME").map_or(self.home.join(".config"), PathBuf::from);
        let t = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
        let mut l = vec![("Home".to_string(), "home", self.home.clone())];
        for (k, name) in [("DESKTOP", "Desktop"), ("DOCUMENTS", "Documents"), ("DOWNLOAD", "Downloads"), ("PICTURES", "Pictures"), ("MUSIC", "Music"), ("VIDEOS", "Videos")] {
            let set = t.lines().find_map(|l| l.trim().strip_prefix(&format!("XDG_{k}_DIR="))).map(|v| PathBuf::from(v.trim_matches('"').replace("$HOME", &self.home.to_string_lossy())));
            let p = set.unwrap_or(self.home.join(name)).canonicalize().unwrap_or_default();
            if p.is_dir() && !l.iter().any(|x| x.2 == p) && self.may(&p) {
                l.push((p.file_name().unwrap_or_default().to_string_lossy().into_owned(), "folder", p));
            }
        }
        // Sticks and other disks.
        let user = self.home.file_name().unwrap_or_default();
        for d in [Path::new("/run/media").join(user), Path::new("/media").join(user), "/mnt".into()] {
            let mut on: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && self.may(p)).take(20).collect();
            on.sort();
            l.extend(on.into_iter().map(|p| (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), "disk", p)));
        }
        l.push(("Computer".into(), "disk", "/".into()));
        l
    }
}

/// Something in a folder.
struct Item {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
    date: i64,
}
/// Compares names like people do: `img 9` comes before `Img 10`.
fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let mut v: Vec<(String, u64)> = vec![];
        let mut digits = false;
        for c in s.chars().flat_map(char::to_lowercase) {
            let d = c.is_ascii_digit();
            if v.is_empty() || digits && !d {
                v.push((String::new(), 0));
            }
            let l = v.last_mut().unwrap();
            match c.to_digit(10) {
                Some(n) => l.1 = l.1.saturating_mul(10).saturating_add(n as u64),
                None => l.0.push(c),
            }
            digits = d;
        }
        v
    };
    split(a).cmp(&split(b)).then_with(|| a.cmp(b))
}

/// Where a dialog sends its lists and reads answers from: the helper's line, or threads of this process.
trait Talk {
    fn send(&self, j: Json) -> bool;
    fn next(&mut self) -> Option<Json>;
}

/// The dialog of the interface, as far as it needs somebody who can look into folders.
struct Dialog<'a> {
    rooms: Rooms,
    talk: &'a mut dyn Talk,
    many: bool,
    folder: bool,
    accept: &'a str,
    dir: PathBuf,
    items: Vec<Item>,
}
impl Dialog<'_> {
    /// Shows a folder, or says why not.
    fn go(&mut self, d: PathBuf) -> bool {
        let Ok(d) = d.canonicalize() else {
            self.talk.send(obj! {"kind": "note", "text": "There is no such folder."});
            return false;
        };
        let l = match std::fs::read_dir(&d) {
            Ok(l) if self.rooms.may(&d) => l,
            Err(e) if e.kind() != ErrorKind::PermissionDenied => {
                self.talk.send(obj! {"kind": "note", "text": format!("The folder cannot be opened: {e}")});
                return false;
            }
            _ => {
                self.talk.send(obj! {"kind": "note", "text": "This folder is not open to Graviton."});
                return false;
            }
        };
        let mut items: Vec<Item> = l.flatten().take(20 * SHOWN).filter(|e| !e.file_name().to_string_lossy().starts_with('.') && self.rooms.may(&e.path())).filter_map(|e| {
            let m = std::fs::metadata(e.path()).ok().filter(|m| m.is_dir() || m.is_file())?;
            let date = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
            Some(Item { path: e.path(), name: e.file_name().to_string_lossy().into_owned(), dir: m.is_dir(), size: m.len(), date })
        }).collect();
        items.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| by_name(&a.name, &b.name)));
        let more = items.len().saturating_sub(SHOWN);
        items.truncate(SHOWN);
        let (up, rest) = self.above(&d);
        let entries: Vec<Json> = items.iter().map(|i| obj! {
            "name": i.name.as_str(), "dir": i.dir, "size": i.size as f64, "date": i.date as f64, "fits": i.dir || given::accepts(self.accept, &i.name),
        }).collect();
        let places: Vec<Json> = self.rooms.places().into_iter().map(|p| obj! {"name": p.0, "icon": p.1, "here": p.2 == d}).collect();
        (self.dir, self.items) = (d, items);
        self.talk.send(obj! {
            "kind": "list", "many": self.many, "folder": self.folder, "all": self.accept.trim().is_empty(), "crumbs": [vec![Json::from(up)], rest.into_iter().map(Json::from).collect()].concat(),
            "places": places, "entries": entries, "more": more,
        });
        true
    }
    /// The names of the folders that a folder is in, from the user's own or from the top on, and of itself.
    fn above(&self, d: &Path) -> (&'static str, Vec<String>) {
        let inside = d.strip_prefix(&self.rooms.home).is_ok();
        let rest = d.strip_prefix(&self.rooms.home).unwrap_or(d).components().filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        }).collect();
        (if inside { "Home" } else { "Computer" }, rest)
    }
    /// The files, once the user has chosen some; `None` if they do not want to.
    fn run(&mut self) -> Option<Vec<PathBuf>> {
        loop {
            let j = self.talk.next()?;
            let n = j.n("i") as usize;
            match j.s("do") {
                "entry" => _ = self.items.get(n).filter(|i| i.dir).map(|i| i.path.clone()).map(|p| self.go(p)),
                "place" => _ = self.rooms.places().into_iter().nth(n).map(|p| self.go(p.2)),
                "crumb" => {
                    let away = self.above(&self.dir).1.len().saturating_sub(n);
                    let to = self.dir.ancestors().nth(away).map(PathBuf::from);
                    to.map(|p| self.go(p));
                }
                "path" => {
                    let t = j.s("path");
                    let p = t.strip_prefix('~').map_or(PathBuf::from(t), |r| self.rooms.home.join(r.trim_start_matches(['/', '\\'])));
                    if p.is_absolute() {
                        // The file itself is not chosen by that, but it is in sight.
                        self.go(if p.is_dir() { p } else { p.parent().unwrap_or(&p).into() });
                    }
                }
                "here" if self.folder => return Some(vec![self.dir.clone()]),
                "take" => {
                    let l: Vec<PathBuf> = j.get("list").map_or(&[][..], |l| l.as_arr()).iter().filter_map(|i| self.items.get(i.as_f64()? as usize)).filter(|i| i.dir == self.folder).map(|i| i.path.clone()).collect();
                    if !l.is_empty() {
                        return Some(l);
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn say(l: &Arc<Line>, j: Json, fd: Option<OwnedFd>) -> bool {
    l.send([Line::message(), j.to_string().into_bytes()].concat(), None, fd, false)
}

#[cfg(target_os = "linux")]
struct LineTalk<'a> {
    r: crate::apart::line::Reader,
    line: &'a Arc<Line>,
}
#[cfg(target_os = "linux")]
impl LineTalk<'_> {
    fn new(line: &Arc<Line>) -> LineTalk<'_> {
        LineTalk { r: line.reader(), line }
    }
}
#[cfg(target_os = "linux")]
impl Talk for LineTalk<'_> {
    fn send(&self, j: Json) -> bool {
        say(self.line, j, None)
    }
    fn next(&mut self) -> Option<Json> {
        let (b, ..) = self.r.next()?;
        std::str::from_utf8(&b).ok().and_then(json::parse)
    }
}

/// Everything in a folder, but not what is hidden, and nothing that is somewhere else and only linked.
fn walk(top: &Path) -> Vec<(PathBuf, String)> {
    let name = top.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (mut todo, mut out, mut i) = (vec![(top.to_path_buf(), name)], vec![], 0);
    while let Some((d, at)) = todo.get(i).cloned() {
        i += 1;
        let mut l: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
        l.sort_by_key(|e| e.file_name());
        for e in l {
            let p = format!("{at}/{}", e.file_name().to_string_lossy());
            match e.file_type() {
                Ok(t) if t.is_dir() && todo.len() < given::MOST => todo.push((e.path(), p)),
                Ok(t) if t.is_file() => out.push((e.path(), p)),
                _ => {}
            }
            // One more tells that there are too many.
            if out.len() > given::MOST {
                return out;
            }
        }
    }
    out
}

/// What a page gets of what the user has chosen: files, each with where it is in a chosen folder. And what to tell the
/// user if those are not all.
fn chosen(l: Vec<PathBuf>, folder: bool) -> (Vec<(PathBuf, String)>, Option<String>) {
    let mut l: Vec<_> = if folder { l.iter().take(1).flat_map(|p| walk(p)).collect() } else { l.into_iter().map(|p| (p, String::new())).collect() };
    let many = l.len() > given::MOST;
    l.truncate(given::MOST);
    (l, many.then(|| format!("These are too many files. A page gets the first {}.", given::MOST)))
}
/// What to tell the user about files that cannot be read.
fn unread(bad: &[String]) -> Option<String> {
    match bad {
        [] => None,
        [one] => Some(format!("Graviton cannot read \u{201c}{one}\u{201d}.")),
        l => Some(format!("Graviton cannot read \u{201c}{}\u{201d} and {} more.", l[0], l.len() - 1)),
    }
}

/// Sends files to the window. `rooms` is there if only the window says that the user wants them.
#[cfg(target_os = "linux")]
fn hand_over(line: &Arc<Line>, l: Vec<PathBuf>, folder: bool, rooms: Option<&Rooms>) {
    let (l, many) = chosen(l, folder);
    let trouble = |t: String| _ = say(line, obj! {"kind": "trouble", "text": t}, None);
    many.map(trouble);
    let mut bad = vec![];
    for (p, path) in l {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match rooms.map_or_else(|| open(&p), |r| r.open(&p)) {
            Ok(f) => {
                if !say(line, obj! {"kind": "file", "name": name, "path": path}, Some(f.into())) {
                    return;
                }
            }
            Err(_) => bad.push(name),
        }
    }
    unread(&bad).map(trouble);
    say(line, obj! {"kind": "end"}, None);
}

/// Names for the dialog of the desktop, from an `accept` like `image/*,.pdf`.
#[cfg(any(target_os = "linux", windows, test))]
fn filter(accept: &str) -> Option<(String, Vec<String>)> {
    let l: Vec<&str> = accept.split(',').map(str::trim).filter(|a| !a.is_empty()).collect();
    if l.is_empty() || l.iter().any(|a| matches!(*a, "*" | "*/*")) {
        return None;
    }
    let mut out = vec![];
    for a in &l {
        let ends = if let Some(e) = a.strip_prefix('.') { vec![e] } else { given::endings(a) };
        if cfg!(windows) {
            // There, capital letters make no difference, kinds of files have no names, and `;` is between two patterns.
            out.extend(ends.iter().filter(|e| e.starts_with(char::is_alphanumeric) && e.chars().all(|c| c.is_alphanumeric() || "._-+~".contains(c))).map(|e| format!("*.{e}")));
            continue;
        }
        if ends.is_empty() && a.contains('/') {
            out.push(a.to_string());
        }
        // Capital letters, too.
        out.extend(ends.iter().map(|e| e.chars().fold("*.".to_string(), |s, c| if c.is_ascii_alphabetic() { format!("{s}[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()) } else { format!("{s}{c}") })));
    }
    let all = |k: &str| l.iter().all(|a| a.starts_with(k) || a.starts_with('.') && given::mime(&format!("x{a}")).starts_with(k));
    let name = [("image/", "Pictures"), ("video/", "Videos"), ("audio/", "Sound")].into_iter().find(|k| all(k.0)).map_or("Files of the right kind", |k| k.1);
    out.dedup();
    (!out.is_empty()).then(|| (name.into(), out))
}

/// Lets the user choose files, and sends them to the window: `how` is what `choose` above has asked for.
#[cfg(target_os = "linux")]
pub fn serve(own: &Path, how: &[&str], s: UnixStream) {
    let [window, title, many, folder, accept] = how[..] else { return };
    let (many, folder) = (!many.is_empty(), !folder.is_empty());
    if let Some((line, l, rooms)) = asked(own, window, title, many, folder, accept, s) {
        hand_over(&line, if many { l } else { l.into_iter().take(1).collect() }, folder, rooms.as_ref());
    }
}
/// The same for the folder of an extension. The window only gets its name, and may have it read from then on.
#[cfg(target_os = "linux")]
pub fn serve_folder(own: &Path, how: &[&str], s: UnixStream) {
    let [window, what] = how[..] else { return };
    let (title, accept) = title(what);
    let Some((line, l, _)) = asked(own, window, title, false, accept.is_empty(), accept, s) else { return };
    let Some(p) = l.first() else { return };
    let r = super::unpacked::choose(own, p, what);
    say(&line, r.map_or_else(|e| obj! {"kind": "trouble", "text": e}, |p| obj! {"kind": "folder", "path": p}), None);
    say(&line, obj! {"kind": "end"}, None);
}
/// Shows the dialog, and waits for the user.
#[cfg(target_os = "linux")]
fn asked(own: &Path, window: &str, title: &str, many: bool, folder: bool, accept: &str, s: UnixStream) -> Option<(Arc<Line>, Vec<PathBuf>, Option<Rooms>)> {
    use std::ffi::OsString;
    let last = own.join("last-folder");
    let start = std::fs::read(&last).ok().map(|b| PathBuf::from(OsString::from_vec(b))).filter(|p| p.is_dir());
    let boss = s.as_raw_fd();
    let line = Line::new(s.into(), true);
    let ask = portal::Ask { window, title, many, folder, filter: filter(accept).filter(|_| !folder), start: start.as_deref() };
    let mut rooms = None;
    let l = match portal::choose(&ask, boss) {
        Ok(l) => l,
        Err(e) if e.kind() == ErrorKind::Interrupted => return None,
        Err(_) => {
            let r = Rooms::new(own);
            let mut t = LineTalk::new(&line);
            let mut d = Dialog { dir: r.home.clone(), rooms: r, talk: &mut t, many, folder, accept, items: vec![] };
            if !start.clone().is_some_and(|s| d.go(s)) {
                d.go(d.rooms.home.clone());
            }
            let l = d.run();
            rooms = Some(d.rooms);
            l
        }
    };
    let l = l?;
    if let Some(d) = l.first().and_then(|p| p.parent()) {
        let _ = std::fs::write(last, d.as_os_str().as_bytes());
    }
    Some((line, l, rooms))
}

/// Opens files that were dropped on a page or pasted, going by their addresses.
#[cfg(target_os = "linux")]
pub fn bring(own: &Path, s: UnixStream) {
    let line = Line::new(s.into(), true);
    let Some(j) = line.reader().next().and_then(|m| json::parse(std::str::from_utf8(&m.0).ok()?)) else { return };
    let path = |u: &Json| Some(PathBuf::from(std::ffi::OsString::from_vec(percent_decode(u.as_str()?.strip_prefix("file://")?.trim_start_matches(|c| c != '/')))));
    let l = j.get("uris").map_or(&[][..], |l| l.as_arr()).iter().filter_map(path).collect();
    hand_over(&line, l, false, Some(&Rooms::new(own)));
}


// ---------------------------------------------------------------- Windows: in this process

/// The path of a file that the user has dropped or pasted, from its address.
#[cfg(not(target_os = "linux"))]
fn uri_path(u: &str) -> Option<PathBuf> {
    let rest = u.strip_prefix("file://")?.split(['#', '?']).next()?;
    let path = String::from_utf8_lossy(&percent_decode(rest)).into_owned();
    if !cfg!(windows) {
        // There may be the name of this computer in front of it.
        return path.find('/').map(|i| path[i..].into());
    }
    // A share of another computer has its name first.
    crate::net::url::windows_path(&path).or_else(|| (!path.starts_with(['/', '\\']) && !path.is_empty()).then(|| format!(r"\\{}", path.replace('/', "\\")))).map(PathBuf::from)
}

/// Opens chosen files right here, for a browser without a sandbox that keeps it from opening files. Also returns what to
/// tell the user. `rooms` is there if the desktop's own dialog was not.
#[cfg(not(target_os = "linux"))]
fn pick_files(l: Vec<PathBuf>, folder: bool, rooms: Option<&Rooms>) -> (Vec<Picked>, Vec<String>) {
    let (l, many) = chosen(l, folder);
    let (mut out, mut bad) = (vec![], vec![]);
    for (p, path) in l {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match rooms.map_or_else(|| open(&p), |r| r.open(&p)).and_then(|f| Given::new(f, None)) {
            Ok(g) => out.push(Picked::new(name, path, g)),
            Err(_) => bad.push(name),
        }
    }
    (out, many.into_iter().chain(unread(&bad)).collect())
}

#[cfg(not(target_os = "linux"))]
impl Browser {
    /// Lets a page choose files with the dialog of Windows, or if there is none, with that of the interface. A thread of
    /// this process waits for the user.
    pub(super) fn choose(&mut self, id: u32, ticket: u32, many: bool, folder: bool, accept: &str) {
        // Not while the page is being left: the address is that of the next one already, and this one would get the files.
        let Some(t) = self.tab().filter(|t| t.id == id && t.coming.is_none() && self.visible) else { return };
        let (inst, site) = (t.inst, site(&t.url));
        if self.give.open.is_some() || !self.give.used.get().is_some_and(|u| u.0 == inst && u.1.elapsed() < AFTER) {
            return;
        }
        self.give.used.set(None);
        let title = format!("Choose {} for {site}", if folder { "a folder" } else if many { "files" } else { "a file" });
        let asked = |no, tx| Asked { no, inst, ticket, site, tx, own: false, ext: None };
        self.choosing(title, many, folder, accept.chars().filter(|c| !c.is_control()).take(2000).collect(), asked);
    }
    /// Lets the user choose an extension, or a folder to make the example in.
    pub(super) fn choose_ext(&mut self, what: &'static str) {
        if self.give.open.is_none() {
            let asked = |no, tx| Asked { no, inst: 0, ticket: 0, site: String::new(), tx, own: false, ext: Some(what) };
            let (title, accept) = title(what);
            self.choosing(title.into(), false, accept.is_empty(), accept.into(), asked);
        }
    }
    #[cfg_attr(not(windows), allow(unused_variables))] // `title`: only Windows has a dialog of its own
    fn choosing(&mut self, title: String, many: bool, folder: bool, accept: String, asked: impl FnOnce(u32, ch::Sender<Json>) -> Asked) {
        self.give.next += 1;
        let (no, own, tx) = (self.give.next, self.dir.clone(), self.tx.clone());
        let (utx, urx) = ch::channel::<Json>();
        #[cfg(windows)]
        let window = self.win.handle();
        struct ChanTalk {
            ev: Sender<Ev>,
            no: u32,
            rx: ch::Receiver<Json>,
        }
        impl Talk for ChanTalk {
            fn send(&self, j: Json) -> bool {
                self.ev.send(Ev::Give(self.no, Note::Show(j))).is_ok()
            }
            fn next(&mut self) -> Option<Json> {
                self.rx.recv().ok()
            }
        }
        let a = asked(no, utx);
        let ext = a.ext;
        self.give.open = Some(a);
        let _ = std::thread::Builder::new().name("files".into()).stack_size(4 << 20).spawn(move || {
            let mut talk = ChanTalk { ev: tx, no, rx: urx };
            let last = own.join("last-folder");
            let start = std::fs::read_to_string(&last).ok().map(PathBuf::from).filter(|p| p.is_dir());
            #[cfg(windows)]
            let theirs = {
                let ask = choose::Ask { window, title: &title, many, folder, filter: filter(&accept).filter(|_| !folder), start: start.as_deref() };
                // The other end goes away with the page, or when the user goes on without the dialog.
                let wanted = || !matches!(talk.rx.try_recv(), Err(ch::TryRecvError::Disconnected));
                // Without a window, there is nobody who could see it.
                if window == 0 { None } else { choose::choose(&ask, &wanted).ok() }
            };
            #[cfg(not(windows))]
            let theirs: Option<Option<Vec<PathBuf>>> = None;
            let rooms = theirs.is_none().then(|| Rooms::new(&own));
            let chosen = if let Some(l) = theirs {
                l
            } else {
                let r = Rooms::new(&own);
                let home = r.home.clone();
                let mut d = Dialog { dir: home, rooms: r, talk: &mut talk, many, folder, accept: &accept, items: vec![] };
                if !start.clone().is_some_and(|s| d.go(s)) {
                    d.go(d.rooms.home.clone());
                }
                d.run()
            };
            let Some(l) = chosen else {
                let _ = talk.ev.send(Ev::Give(no, Note::Done(None)));
                return;
            };
            if let Some(dir) = l.first().and_then(|p| p.parent()) {
                let _ = std::fs::write(&last, dir.to_string_lossy().as_bytes());
            }
            if let Some(what) = ext {
                let r = l.first().map(|p| super::unpacked::choose(&own, p, what));
                r.into_iter().for_each(|r| _ = talk.ev.send(Ev::Give(no, r.map_or_else(Note::Trouble, Note::Folder))));
                let _ = talk.ev.send(Ev::Give(no, Note::Done(None)));
                return;
            }
            let (picked, trouble) = pick_files(if many { l } else { l.into_iter().take(1).collect() }, folder, rooms.as_ref());
            trouble.into_iter().for_each(|t| _ = talk.ev.send(Ev::Give(no, Note::Trouble(t))));
            let _ = talk.ev.send(Ev::Give(no, Note::Done(Some(picked))));
        });
    }

    /// Opens what was dropped on a page or pasted, in this process.
    fn bring(&mut self, uris: Vec<String>, way: Way) {
        // Neither while the page is being left, see `choose`.
        let Some((inst, site)) = self.tab().filter(|t| t.live.is_some() && t.coming.is_none()).map(|t| (t.inst, site(&t.url))) else { return self.win.dropped(false) };
        self.give.next += 1;
        let (no, tx) = (self.give.next, self.tx.clone());
        self.give.bring = Some((no, inst, site, way));
        let own = self.dir.clone();
        let _ = std::thread::Builder::new().name("give".into()).spawn(move || {
            let (picked, trouble) = pick_files(uris.iter().filter_map(|u| uri_path(u)).collect(), false, Some(&Rooms::new(&own)));
            trouble.into_iter().for_each(|t| _ = tx.send(Ev::Give(no, Note::Trouble(t))));
            let _ = tx.send(Ev::Give(no, Note::Done(Some(picked))));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_window_may_have() {
        let d = std::env::temp_dir().join(format!("graviton-give-{}", std::process::id())).join("home");
        for p in ["Pictures/.thumbs", ".ssh", "graviton", "Pictures/holiday/2024"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let d = d.canonicalize().unwrap();
        for p in ["Pictures/a.png", "Pictures/.thumbs/b", ".ssh/id", "graviton/cookies.tsv", "Pictures/holiday/1.jpg", "Pictures/holiday/2024/2.jpg", "Pictures/holiday/.x"] {
            std::fs::write(d.join(p), p).unwrap();
        }
        std::os::unix::fs::symlink(d.join(".ssh/id"), d.join("Pictures/link")).unwrap();
        std::os::unix::fs::symlink(d.join(".ssh/id"), d.join("Pictures/holiday/link")).unwrap();
        let r = Rooms { home: d.clone(), own: d.join("graviton") };
        assert!(r.open(&d.join("Pictures/a.png")).is_ok() && r.may(&d));
        for p in ["Pictures/link", ".ssh/id", "Pictures/.thumbs/b", "graviton/cookies.tsv", "Pictures", "nothing"] {
            assert!(r.open(&d.join(p)).is_err(), "{p}");
        }
        assert!(r.open(Path::new("/proc/self/environ")).is_err() && r.open(Path::new("/dev/zero")).is_err());
        // A folder with all that is in it, and nothing else.
        let mut l: Vec<_> = walk(&d.join("Pictures/holiday")).into_iter().map(|f| f.1).collect();
        l.sort();
        assert_eq!(l, ["holiday/1.jpg", "holiday/2024/2.jpg"]);

        // The dialog of the interface: the other end only gets names, and names no places but folders.
        let (a, b) = UnixStream::pair().unwrap();
        let (mine, yours) = (Line::new(a.into(), true), Line::new(b.into(), true));
        let home = d.clone();
        let t = std::thread::spawn(move || {
            let r = Rooms { own: home.join("graviton"), home };
            let mut t = LineTalk::new(&yours);
            let mut d = Dialog { dir: r.home.clone(), rooms: r, talk: &mut t, many: false, folder: false, accept: "image/*", items: vec![] };
            d.go(d.rooms.home.clone());
            let l = d.run().unwrap();
            hand_over(&yours, l, false, Some(&d.rooms));
        });
        let mut r = mine.reader();
        let mut next = || r.next().map(|m| (json::parse(std::str::from_utf8(&m.0).unwrap()).unwrap(), m.2)).unwrap();
        let names = |j: &Json| j.get("entries").unwrap().as_arr().iter().map(|e| format!("{}{}", e.s("name"), if e.b("fits") { "" } else { "?" })).collect::<Vec<_>>();
        assert_eq!(names(&next().0), ["Pictures"], "the browser's own folder is in sight, but cannot be opened");
        say(&mine, obj! {"do": "path", "path": "~/.ssh"}, None);
        assert_eq!(next().0.s("kind"), "note");
        say(&mine, obj! {"do": "entry", "i": 0usize}, None);
        let j = next().0;
        assert_eq!(names(&j), ["holiday", "a.png", "link?"]);
        assert_eq!(j.get("crumbs").unwrap().to_string(), r#"["Home","Pictures"]"#);
        say(&mine, obj! {"do": "take", "list": vec![Json::from(1usize)]}, None);
        let (j, fd) = next();
        assert_eq!((j.s("name"), std::io::read_to_string(File::from(fd.unwrap())).unwrap().as_str()), ("a.png", "Pictures/a.png"));
        assert_eq!(next().0.s("kind"), "end");
        t.join().unwrap();
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn what_a_page_gets() {
        let d = std::env::temp_dir().join(format!("graviton-pick-{}", std::process::id()));
        for p in ["photos/new", "graviton"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in ["photos/a \u{e5}.png", "photos/new/b.txt", "photos/.hidden", "graviton/cookies.tsv"] {
            std::fs::write(d.join(p), p).unwrap();
        }
        let r = Rooms { home: d.canonicalize().unwrap(), own: d.join("graviton").canonicalize().unwrap() };
        let of = |l: &[&str], folder, r| {
            let (l, t) = pick_files(l.iter().map(|p| d.join(p)).collect(), folder, r);
            (l.iter().map(|p| format!("{}|{}", p.name, p.path)).collect::<Vec<_>>(), t)
        };
        // A page must not learn more than the name; only in a folder there is a path, and that begins with the folder.
        assert_eq!(of(&["photos/a \u{e5}.png", "photos/.hidden"], false, Some(&r)), (vec!["a \u{e5}.png|".into(), ".hidden|".into()], vec![]));
        assert_eq!(of(&["photos"], true, None), (vec!["a \u{e5}.png|photos/a \u{e5}.png".into(), "b.txt|photos/new/b.txt".into()], vec![]));
        // The user learns what is not there: a folder that was dropped, the browser's own files, and what has gone.
        assert_eq!(of(&["photos", "graviton/cookies.tsv", "gone"], false, Some(&r)), (vec![], vec!["Graviton cannot read \u{201c}photos\u{201d} and 2 more.".to_string()]));
        assert_eq!(of(&["gone"], false, None).1, ["Graviton cannot read \u{201c}gone\u{201d}."]);
        let (l, many) = chosen(vec!["x".into(); given::MOST + 1], false);
        assert!(l.len() == given::MOST && many.is_some() && chosen(l.into_iter().map(|p| p.0).collect(), false).1.is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn order_and_filters() {
        let mut l = vec!["img 10", "Img 9", "b", "a", "img 9b", "10", "9"];
        l.sort_by(|a, b| by_name(a, b));
        assert_eq!(l, ["9", "10", "a", "b", "Img 9", "img 9b", "img 10"]);
        if cfg!(windows) {
            assert_eq!(filter(" .pdf, .a;*.exe, .., model/x"), Some(("Files of the right kind".into(), vec!["*.pdf".into()])));
            let f = filter("image/*, .PNG").unwrap();
            assert!(f.0 == "Pictures" && f.1.iter().any(|p| p == "*.jpg"));
            return assert_eq!((filter(""), filter("*/*"), filter("model/x")), (None, None, None));
        }
        assert_eq!(filter(" .pdf"), Some(("Files of the right kind".into(), vec!["*.[pP][dD][fF]".into()])));
        let f = filter("image/*, .png").unwrap();
        assert!(f.0 == "Pictures" && f.1.iter().any(|p| p == "*.[jJ][pP][gG]"));
        assert_eq!((filter(""), filter("*/*"), filter("model/x").unwrap().1), (None, None, vec!["model/x".to_string()]));
    }
}
