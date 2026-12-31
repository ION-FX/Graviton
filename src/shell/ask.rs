//! Questions that wait for the user: those of pages (see `page/ask.rs`), whether something may be lost,
//! and the logins that servers ask for. The interface shows one at a time, over the page that it is
//! about. Which page that is and who asks is decided here.
use super::exts::Said;
use super::*;
use crate::net::login::Login;
use crate::page::ask::Kind as Asked;

/// So many can wait in one tab. A page has more only if many of its frames ask at once.
const MOST: usize = 8;
/// Who asks again within this time may be told to stop.
const SOON: Duration = Duration::from_secs(10);
/// How long a page may take to say whether it objects.
const REPLY: Duration = Duration::from_millis(1500);
/// Whoever closes the window again after this time means it.
const INSIST: Duration = Duration::from_secs(2);

/// What was to be done with a tab, or the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Close,
    Go(String),
    Travel(i32),
    Quit,
}
enum About {
    /// A script waits for the answer, with a ticket of its own.
    Page(u32, Asked),
    Leave(Then),
    /// So many pages would rather be kept, and so many downloads are under way.
    Quit(usize, usize, bool),
    Login(Box<Login>),
    /// The page wants to save one file after the other.
    Save,
    /// Pages of this origin want to show notices. One of them waits for the answer, with this ticket.
    Notices(u32, String),
    /// Whether a program on this computer may open this address. The address is kept here, never trusted from an answer.
    External(String),
    /// An extension wants to do so much, and works only with things that Graviton does not have. The user has just
    /// added it, or wants to use it.
    Extension(String, Json),
    /// It wants to do more than before. The hub knows by this number what for.
    Grant(u32, Vec<String>),
}
struct Ask {
    no: u32,
    /// 0 for the whole window.
    tab: u32,
    about: About,
    who: String,
    /// It is not the page itself but something in it.
    framed: bool,
    text: String,
    default: String,
    /// There was another one just now.
    more: bool,
}

#[derive(Default)]
pub struct Asks {
    list: Vec<Ask>,
    next: u32,
    /// What the interface shows.
    shown: u32,
    /// Since when the window is to be closed, and how many pages have objected.
    quitting: Option<(Instant, usize)>,
}

/// What a tab remembers of them.
#[derive(Default)]
pub struct Told {
    /// When the last one was answered.
    last: Option<Instant>,
    /// The user does not want to see more from this page.
    hushed: bool,
    /// The page has been asked whether it objects.
    leaving: Option<(Instant, Then)>,
    /// When the user last did something in the page.
    used: Option<Instant>,
    /// How many files the page has saved since the user has done something in it, and what the user thinks of that.
    pub(super) saves: u32,
    pub(super) saver: Option<bool>,
}
impl Told {
    pub(super) fn used(&self) -> Option<Instant> {
        self.used
    }
}

impl Browser {
    fn ask(&mut self, tab: u32, about: About) -> &mut Ask {
        self.asks.next += 1;
        self.asks.list.push(Ask { no: self.asks.next, tab, about, who: String::new(), framed: false, text: String::new(), default: String::new(), more: false });
        self.tabs_dirty = true;
        self.asks.list.last_mut().unwrap()
    }
    /// Whether somebody has to answer something about a tab.
    pub(super) fn asking(&self, tab: u32) -> bool {
        self.asks.list.iter().any(|a| a.tab == tab)
    }

    /// The host of the page that a tab shows, whatever the address bar says about the next one.
    fn host_of(&self, id: u32) -> String {
        let t = self.get(id);
        match t.and_then(|t| t.live.as_ref()) {
            Some(Page::Process(p)) => {
                let s = p.site().filter(|s| !s.ends_with(':') && *s != "?").unwrap_or("");
                Url::parse(s).filter(|u| u.is_ext()).map_or(s.into(), |u| self.exts.hub.name_of(&u.host))
            }
            _ => t.and_then(|t| Url::parse(&t.url)).filter(|u| u.is_http() || u.is_ext()).map_or(String::new(), |u| if u.is_ext() { self.exts.hub.name_of(&u.host) } else { u.host_port() }),
        }
    }

    /// A page, or a frame in it, asks something.
    pub(super) fn page_asks(&mut self, id: u32, o: Out) {
        let Out::Ask { ticket, kind, from, framed, text, default } = o else { return };
        let waits = self.asks.list.iter().filter(|a| a.tab == id).count();
        let Some(t) = self.get_mut(id) else { return };
        let hush = t.told.hushed;
        // Nobody listens to a page that is being left.
        if hush || t.coming.is_some() || t.told.leaving.is_some() || waits >= MOST {
            return t.live.iter().for_each(|p| p.send(Cmd::Answer { ticket, ok: kind == Asked::Leave, text: String::new(), hush }));
        }
        let more = waits > 0 || t.told.last.is_some_and(|l| l.elapsed() < SOON);
        let who = if framed { self.host_of(id) } else { from };
        let a = self.ask(id, About::Page(ticket, kind));
        (a.who, a.framed, a.text, a.default, a.more) = (who, framed, text, default, more);
    }
    /// A server wants a login. Whoever is not asked has none.
    pub(super) fn server_asks(&mut self, id: u32, l: Login) {
        if self.asks.list.iter().filter(|a| a.tab == id).count() < MOST {
            self.ask(id, About::Login(Box::new(l)));
        }
    }
    pub(super) fn ask_saving(&mut self, id: u32) {
        if !self.asks.list.iter().any(|a| a.tab == id && matches!(a.about, About::Save)) {
            let who = self.host_of(id);
            self.ask(id, About::Save).who = who;
        }
    }

    /// Asks whether an origin may show notices, if that can be asked now.
    pub(super) fn ask_right(&mut self, id: u32, ticket: u32, origin: &str) -> bool {
        let hushed = self.get(id).is_none_or(|t| t.told.hushed || t.told.leaving.is_some());
        if hushed || self.asks.list.iter().any(|a| a.tab == id && matches!(a.about, About::Notices(..))) {
            return false;
        }
        let who = Url::parse(origin).map_or(String::new(), |u| u.host_port());
        self.ask(id, About::Notices(ticket, origin.into())).who = who;
        true
    }

    /// Offers to open a link for another program. Only within a bounded time after the user did something,
    /// only one at a time per tab, and never on its own. Escape, closing or cancelling runs nothing.
    pub(super) fn ask_external(&mut self, id: u32, url: &str, who: Option<String>) {
        if !crate::page::tab::external_url_ok(url) {
            return;
        }
        let Some(t) = self.get(id) else { return };
        // What the user does elsewhere in the window says nothing about a tab that is not in front.
        let window = crate::page::tab::EXTERNAL_WINDOW;
        let used = t.told.used.is_some_and(|u| u.elapsed() < window) || id == self.active && self.touched.elapsed() < window;
        if !used || t.told.hushed || t.coming.is_some() || t.told.leaving.is_some() {
            return;
        }
        let more = t.told.last.is_some_and(|l| l.elapsed() < SOON);
        if self.asks.list.iter().any(|a| a.tab == id && matches!(a.about, About::External(_))) {
            return;
        }
        let Some(u) = Url::parse(url) else { return };
        let who = who.unwrap_or_else(|| self.host_of(id));
        let text = format!("Protocol: {}\n\n{}", u.scheme, crate::page::ask::short(url, 600));
        let a = self.ask(id, About::External(url.to_string()));
        (a.who, a.framed, a.text, a.default, a.more) = (who, false, text, String::new(), more);
    }

    /// Runs `xdg-open` outside the window's lock through the helper, off the window's thread.
    fn open_external_url(&self, url: String) {
        if !crate::page::tab::external_url_ok(&url) {
            return;
        }
        let tx = self.tx.clone();
        let scheme = Url::parse(&url).map_or_else(String::new, |u| u.scheme);
        let _ = std::thread::Builder::new().name("ext-open".into()).stack_size(256 << 10).spawn(move || {
            use std::io::Read;
            let ok = helper::ask(&["ext-open", &url]).and_then(|mut s| {
                let mut b = [0u8; 1];
                s.read_exact(&mut b).map(|_| b[0] == b'y')
            }).unwrap_or(false);
            let _ = tx.send(Ev::ExtOpened(ok, scheme));
        });
    }

    /// The user has done something in a page.
    pub(super) fn touched(&mut self, id: u32) {
        self.loads.stray = 0;
        let Some(t) = self.get_mut(id) else { return };
        t.told.used = Some(Instant::now());
        t.told.saves = 0;
        t.told.saver.take_if(|yes| !*yes);
    }
    /// A server wants a login for something that is not of a certain tab, or all of them are threads.
    pub(super) fn some_server_asks(&mut self, l: Login) {
        let at = |t: &&Tab| Url::parse(&t.url).is_some_and(|u| u.origin() == l.origin);
        let id = self.tab().filter(at).or_else(|| self.tabs.iter().find(at)).map(|t| t.id);
        if let Some(id) = id {
            self.server_asks(id, l);
        }
    }

    /// Asks whether an extension may be used, and tells what it wants. `known`: it is not a new one.
    pub(super) fn ask_extension(&mut self, x: &Json) {
        let id = x.s("id").to_string();
        if !self.asks.list.iter().any(|a| matches!(&a.about, About::Extension(i, _) if *i == id)) {
            self.ask(self.active, About::Extension(id, x.clone()));
        }
    }
    pub(super) fn ask_grant(&mut self, name: &str, ticket: u32, wants: Vec<String>) {
        self.ask(self.active, About::Grant(ticket, wants)).who = name.into();
    }

    /// The questions of a tab are not of interest any more.
    pub(super) fn unask(&mut self, id: u32) {
        let (gone, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.asks.list).into_iter().partition(|a| a.tab == id);
        self.asks.list = rest;
        self.tabs_dirty |= !gone.is_empty();
        for a in gone {
            match (&a.about, self.get(id).and_then(|t| t.live.as_ref())) {
                (About::Page(ticket, _), Some(p)) => p.send(Cmd::Answer { ticket: *ticket, ok: false, text: String::new(), hush: false }),
                (About::Save, _) => self.may_save(id, false),
                (About::Notices(ticket, _), Some(p)) => p.send(Cmd::Wished { ticket: *ticket, got: "ask".into() }),
                (About::Extension(x, _), _) => self.exts.said(Said::Agreed(x.clone(), None)),
                (About::Grant(t, _), _) => self.exts.said(Said::Granted(*t, false)),
                _ => {}
            }
        }
    }
    /// There is another page in a tab.
    pub(super) fn new_page(&mut self, id: u32) {
        self.unask(id);
        self.end_notices(id);
        self.end_aloud(id);
        let Some(t) = self.get_mut(id) else { return };
        (t.told.used, t.told.hushed, t.told.saver) = (None, false, None);
        if let Some((_, then)) = t.told.leaving.take() {
            self.go_on(id, then);
        }
    }

    /// Asks the page of a tab whether it objects to being left, if it might. `then` is done when it does
    /// not, or when the user insists. Returns whether that has to wait.
    pub(super) fn guard(&mut self, id: u32, then: Then) -> bool {
        // A page can ask to go back or forth by itself. That never takes the place of what the user wants done with the tab.
        let users = |t: &Then| !matches!(t, Then::Travel(_));
        let waits = self.get(id).is_some_and(|t| t.told.leaving.as_ref().is_some_and(|l| users(&l.1))) || self.asks.list.iter().any(|a| a.tab == id && matches!(&a.about, About::Leave(t) if users(t)));
        if !users(&then) && waits {
            return true;
        }
        self.unask(id);
        let Some(t) = self.get_mut(id).filter(|t| t.media & rest::GUARDS != 0 && t.coming.is_none() && !t.crashed) else { return false };
        let Some(p) = &t.live else { return false };
        p.send(Cmd::Leaving);
        t.told.leaving = Some((Instant::now(), then));
        true
    }
    /// The page has answered.
    pub(super) fn objects(&mut self, id: u32, yes: bool) {
        let Some((_, then)) = self.get_mut(id).and_then(|t| t.told.leaving.take()) else { return };
        match (then, yes) {
            (Then::Quit, _) => self.asks.quitting.iter_mut().for_each(|q| q.1 += yes as usize),
            (then, false) => self.go_on(id, then),
            (then, true) => {
                // Going back or forth may be the page's own idea, which is no reason to bring its tab to the front.
                if !matches!(then, Then::Travel(_)) {
                    self.activate(id);
                }
                self.ask(id, About::Leave(then));
            }
        }
    }
    fn go_on(&mut self, id: u32, then: Then) {
        match then {
            Then::Close => self.close(id),
            Then::Go(u) if self.get(id).is_some_and(|t| t.live.is_some()) => self.swap(id, &u, Way::Push, Cmd::Navigate(u.clone())),
            Then::Go(u) if id == self.active => self.goto(&u),
            Then::Go(_) => {}
            Then::Travel(n) => self.travel_now(id, n),
            Then::Quit => {}
        }
    }
    pub(super) fn close_asking(&mut self, id: u32) {
        if !self.guard(id, Then::Close) {
            self.close(id);
        }
    }

    /// The window is to be closed. Asks once if anything would be lost.
    pub(super) fn want_quit(&mut self) {
        if let Some((t, _)) = self.asks.quitting {
            self.quit |= t.elapsed() > INSIST;
            return;
        }
        self.asks.quitting = Some((Instant::now(), 0));
        let ids: Vec<u32> = self.tabs.iter().map(|t| t.id).collect();
        for id in ids {
            if self.get(id).is_some_and(|t| t.media & rest::GUARDS != 0) {
                self.guard(id, Then::Quit);
            }
        }
    }

    /// When to look again at pages that have not answered.
    pub(super) fn ask_due(&self) -> Option<Instant> {
        self.tabs.iter().filter_map(|t| t.told.leaving.as_ref()).map(|l| l.0 + REPLY).min()
    }
    /// Shows the question that is next, or nothing if there is none.
    pub(super) fn ask_turn(&mut self) {
        let now = Instant::now();
        let late: Vec<u32> = self.tabs.iter().filter(|t| t.told.leaving.as_ref().is_some_and(|l| l.0 + REPLY <= now)).map(|t| t.id).collect();
        late.into_iter().for_each(|id| self.objects(id, false));
        if let Some((_, pages)) = self.asks.quitting.filter(|_| !self.asking(0) && !self.tabs.iter().any(|t| matches!(t.told.leaving, Some((_, Then::Quit))))) {
            let (loads, runs) = self.loads.open();
            if pages + loads == 0 {
                self.quit = true;
                return;
            }
            self.ask(0, About::Quit(pages, loads, runs));
            self.win.raise();
        }
        let a = self.asks.list.iter().filter(|a| a.tab == 0 || a.tab == self.active).min_by_key(|a| (a.tab != 0, a.no));
        let no = a.map_or(0, |a| a.no);
        if no == self.asks.shown && (no == 0 || self.focus == Side::Ui) {
            return;
        }
        let v = a.map_or(Json::Null, Ask::json);
        self.asks.shown = no;
        if no != 0 {
            // It must be possible to see it.
            self.full.tab = None;
            self.focus_side(Side::Ui);
        }
        self.emit("ui:ask", v);
    }

    /// Shows the question once more, if there is one.
    pub(super) fn asks_again(&mut self) -> bool {
        std::mem::take(&mut self.asks.shown) != 0
    }

    /// The user has answered.
    pub(super) fn answered(&mut self, p: &Json) {
        let Some(i) = self.asks.list.iter().position(|a| a.no as f64 == p.n("no")) else { return };
        let (a, ok, hush) = (self.asks.list.remove(i), p.b("ok"), p.b("hush"));
        self.tabs_dirty = true;
        match a.about {
            About::Page(ticket, kind) => {
                let Some(t) = self.get_mut(a.tab) else { return };
                (t.told.last, t.told.hushed) = (Some(Instant::now()), hush);
                t.live.iter().for_each(|h| h.send(Cmd::Answer { ticket, ok, text: if kind == Asked::Prompt { p.s("text").into() } else { String::new() }, hush }));
                if hush {
                    self.unask(a.tab);
                }
            }
            About::Leave(then) if ok => self.go_on(a.tab, then),
            // The address bar shows where it is again.
            About::Leave(_) => self.nav_dirty = true,
            About::Quit(..) if ok => self.quit = true,
            About::Quit(..) => self.asks.quitting = None,
            About::Save => {
                self.get_mut(a.tab).into_iter().for_each(|t| t.told.saver = Some(ok));
                self.may_save(a.tab, ok);
            }
            About::Notices(ticket, origin) => self.said_right(a.tab, ticket, &origin, ok),
            About::Extension(x, _) => self.exts.said(Said::Agreed(x, Some(ok))),
            About::Grant(t, _) => self.exts.said(Said::Granted(t, ok)),
            About::External(url) => {
                // As with what pages ask: who asks again soon can be told to stop.
                if let Some(t) = self.get_mut(a.tab) {
                    (t.told.last, t.told.hushed) = (Some(Instant::now()), hush);
                }
                if hush {
                    self.unask(a.tab);
                }
                if ok {
                    self.open_external_url(url);
                }
            }
            About::Login(l) => {
                let who = ok.then(|| (p.s("user").to_string(), p.s("pass").to_string()));
                // Others that wait for the same need not be asked.
                let (same, rest) = std::mem::take(&mut self.asks.list).into_iter().partition(|b| matches!(&b.about, About::Login(m) if m.origin == l.origin && (ok || b.tab == a.tab)));
                self.asks.list = rest;
                l.answer(who.clone());
                let same: Vec<Ask> = same;
                same.into_iter().for_each(|b| if let About::Login(m) = b.about { m.answer(who.clone()) });
            }
        }
    }
}

impl Ask {
    /// For the interface.
    fn json(&self) -> Json {
        let mut v = obj! {"no": self.no as f64, "who": self.who.as_str(), "framed": self.framed, "text": self.text.as_str(), "value": self.default.as_str(), "more": self.more};
        v.set("kind", match &self.about {
            About::Page(_, Asked::Alert) => "alert",
            About::Page(_, Asked::Confirm) => "confirm",
            About::Page(_, Asked::Prompt) => "prompt",
            About::Page(_, Asked::Leave) | About::Leave(_) => "leave",
            About::Quit(..) => "quit",
            About::Login(_) => "login",
            About::Save => "save",
            About::Notices(..) => "notices",
            About::External(_) => "external",
            About::Extension(..) => "extension",
            About::Grant(..) => "grant",
        }.into());
        match &self.about {
            About::Quit(pages, loads, runs) => {
                v.set("runs", (*runs).into());
                v.set("pages", (*pages).into());
                v.set("loads", (*loads).into());
            }
            About::Extension(_, j) => {
                v.set("who", j.s("name").into());
                v.set("known", j.b("known").into());
                for k in ["wants", "missing"] {
                    v.set(k, j.get(k).cloned().unwrap_or(Json::Null));
                }
            }
            About::Grant(_, l) => v.set("wants", l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>().into()),
            About::Login(l) => {
                v.set("who", l.host.as_str().into());
                v.set("text", l.realm.as_str().into());
                v.set("safe", l.safe.into());
                v.set("again", l.again.into());
            }
            _ => {}
        }
        v
    }
}
