//! Which windows know each other: a page that has opened one, and the page there, can talk to each other
//! and see where the other is, even if they are of different sites and in different processes.
//! This is where it is decided who hears what. What a tab says about itself has been looked at
//! before (`Kid::said` in `apart/outside.rs`), and what a process must not get does not get there
//! (`Kid::fit`); here only the two ends of a link that really exists are brought together.
use crate::net::url::Url;
use crate::page::frames::Open;
use crate::page::host::Nav;
use crate::page::windows::{At, Coop, Do, Policy, Role, FAR, MOST};
use crate::page::{Cmd, Out};
use std::collections::HashMap;

/// What may be on its way through a link in one direction. What comes on top of that is lost.
const FLYING: usize = 2 * MOST;
/// What a message takes besides its text.
const EACH: usize = 1 << 10;

struct Link {
    /// The tab that has opened the other, and the frame there that did, or 0 for the page itself.
    a: u32,
    win: u32,
    /// What the page there calls the other window.
    no: u32,
    b: u32,
    name: String,
    role: Role,
    /// What the two have not dealt with yet.
    flying: [usize; 2],
}
/// Where a tab is that has a link.
struct Place {
    url: String,
    policy: Policy,
}
#[derive(Default)]
pub struct Links {
    l: Vec<Link>,
    at: HashMap<u32, Place>,
}
/// What the browser has to do now.
#[derive(Debug)]
pub enum Act {
    Tell(u32, Cmd),
    /// A tab beside this one, with a link if there is one.
    Open { by: u32, nav: Box<Nav>, from: Option<Url>, link: Option<New> },
    Go(u32, Box<Nav>, Option<Url>),
    Reload(u32),
    Close(u32),
    /// The page of the first wants the second to be in front.
    Show(u32, u32),
}
#[derive(Debug)]
pub struct New {
    win: u32,
    no: u32,
    name: String,
    policy: Policy,
    /// Where the page is that opens it.
    url: String,
}

impl Links {
    fn place(&self, id: u32) -> (&str, bool) {
        self.at.get(&id).map_or(("", false), |p| (&p.url, p.policy.first))
    }
    /// What the tab at one end of a link gets to know about the other.
    fn kin(&self, l: &Link, to: u32) -> Cmd {
        let opener = to == l.b;
        let (url, first) = self.place(if opener { l.a } else { l.b });
        let at = if !opener && first {
            At::Blank
        } else if opener && l.win != 0 || !url.starts_with("http") {
            At::Foreign
        } else {
            At::Here(url.into())
        };
        let (win, no) = if opener { (0, FAR | l.a) } else { (l.win, l.no) };
        Cmd::Kin { win, no, name: l.name.clone(), role: if opener { l.role } else { Role::Opened }, at, was: None }
    }
    /// The links that match come to an end; those hear of it that are not `but`.
    fn cut(&mut self, but: u32, f: impl Fn(&Link) -> bool) -> Vec<Act> {
        let mut out = vec![];
        for l in std::mem::take(&mut self.l) {
            if !f(&l) {
                self.l.push(l);
                continue;
            }
            for to in [l.a, l.b].into_iter().filter(|t| *t != but) {
                let mut c = self.kin(&l, to);
                if to == l.a && self.place(l.b).0.is_empty() {
                    out.push(Act::Tell(to, c.clone()));
                }
                if let Cmd::Kin { at, .. } = &mut c {
                    *at = At::Gone;
                }
                out.push(Act::Tell(to, c.clone()));
                // A process that is about to take over knows it by the other number, see `meet`.
                if let Cmd::Kin { no, win: 0, .. } = &mut c {
                    if to == l.a && *no != FAR | l.b {
                        *no = FAR | l.b;
                        out.push(Act::Tell(to, c));
                    }
                }
            }
        }
        self.at.retain(|id, _| self.l.iter().any(|l| l.a == *id || l.b == *id));
        out
    }

    /// A tab has been made for this.
    pub fn join(&mut self, a: u32, b: u32, n: New) {
        let first = Policy { first: true, ..n.policy.clone() };
        self.at.entry(a).or_insert(Place { url: n.url, policy: n.policy });
        self.at.insert(b, Place { url: "about:blank".into(), policy: first });
        self.l.push(Link { a, win: n.win, no: n.no, b, name: n.name, role: Role::Opener, flying: [0; 2] });
    }
    /// What a new process for this tab has to know before it gets a page.
    pub fn meet(&self, id: u32) -> Vec<Cmd> {
        let was = self.at.get(&id).map(|p| &p.policy);
        self.l.iter().filter(|l| l.a == id && l.win == 0 || l.b == id).map(|l| {
            let mut c = self.kin(l, id);
            if let Cmd::Kin { no, was: w, .. } = &mut c {
                if l.a == id {
                    // Now it is the browser that says what the window is called.
                    *no = FAR | l.b;
                }
                *w = was.cloned();
            }
            c
        }).collect()
    }
    /// That process has taken over.
    pub fn moved(&mut self, id: u32) -> Vec<Act> {
        let out = self.cut(id, |l| l.a == id && l.win != 0);
        for l in self.l.iter_mut().filter(|l| l.a == id || l.b == id) {
            // The one before does not deal with anything any more.
            l.flying[(l.a == id) as usize] = 0;
            if l.a == id {
                l.no = FAR | l.b;
            }
        }
        out
    }
    /// The page of a tab is here now; `new` if it is not the one before.
    pub fn page(&mut self, id: u32, url: String, coop: Coop, new: bool) -> Vec<Act> {
        let Some(p) = self.at.get_mut(&id) else { return vec![] };
        let mut out = vec![];
        if url == "about:blank" && p.policy.first {
            return out;
        }
        if new {
            let policy = if url == "about:blank" { p.policy.clone() } else { Policy { coop, origin: Url::parse(&url).map_or(String::new(), |u| u.origin()), first: false } };
            let cuts = std::mem::replace(&mut p.policy, policy.clone()).cuts(&policy);
            if cuts {
                // It is gone for those that knew it, but not before it was somewhere else.
                p.url.clear();
                p.policy.first = false;
            }
            // The frames of the page before are gone as well.
            out = self.cut(id, |l| (l.a == id || l.b == id) && (cuts || l.a == id && l.win != 0));
        }
        if let Some(p) = self.at.get_mut(&id) {
            p.url = url;
        }
        let far = |l: &Link| if l.a == id { l.b } else { l.a };
        out.extend(self.l.iter().filter(|l| l.a == id || l.b == id).map(|l| Act::Tell(far(l), self.kin(l, far(l)))));
        out
    }
    /// The tab is not there any more, or its page is not.
    pub fn gone(&mut self, id: u32) -> Vec<Act> {
        self.cut(id, |l| l.a == id || l.b == id)
    }
    /// The page is asleep. Those that it has opened have no opener any more, but it finds its own again.
    pub fn slept(&mut self, id: u32) -> Vec<Act> {
        self.cut(id, |l| l.a == id)
    }

    /// The tabs that have links.
    pub fn tabs(&self) -> impl Iterator<Item = u32> + '_ {
        self.at.keys().copied()
    }
    pub fn opener(&self, id: u32) -> Option<u32> {
        self.l.iter().find(|l| l.b == id).map(|l| l.a)
    }
    /// Whether one of those is linked that this tab has opened.
    pub fn any(&self, id: u32, mut f: impl FnMut(u32) -> bool) -> bool {
        self.l.iter().any(|l| l.a == id && f(l.b))
    }

    /// What the page of a tab says about, or to, another window.
    pub fn said(&mut self, id: u32, o: Out) -> Vec<Act> {
        let find = |l: &[Link], n: u32| l.iter().position(|l| l.a == id && l.no == n || l.b == id && FAR | l.a == n);
        match o {
            Out::OpenWin { no, win, name, nav, from, policy } => {
                let url = from.as_ref().filter(|_| win == 0).map_or(String::new(), |u| u.to_string());
                let link = (no != 0 && no < FAR && find(&self.l, no).is_none()).then_some(New { win, no, name, policy, url });
                vec![Act::Open { by: id, nav, from, link }]
            }
            Out::WinSay { no, origin, to, text, data } => {
                let Some(i) = find(&self.l, no) else { return vec![] };
                let l = &mut self.l[i];
                let (side, n) = ((l.b == id) as usize, text.len() + data.len());
                // A page that has set its `opener` to null has no window there. Only its own code kept to that.
                if n > MOST || l.flying[side] + n + EACH > FLYING || side == 1 && l.role == Role::Former {
                    return vec![];
                }
                l.flying[side] += n + EACH;
                let (t, win, no) = if l.b == id { (l.a, l.win, l.no) } else { (l.b, 0, FAR | l.a) };
                vec![Act::Tell(t, Cmd::Said { win, no, origin, to, text, data })]
            }
            Out::Heard { no, n } => {
                if let Some(i) = find(&self.l, no) {
                    let l = &mut self.l[i];
                    let f = &mut l.flying[(l.a == id) as usize];
                    *f = f.saturating_sub(n.saturating_add(EACH));
                }
                vec![]
            }
            Out::WinDo { no, what } => {
                let Some(i) = find(&self.l, no) else { return vec![] };
                let mine = self.l[i].a == id;
                // The page here has set its `opener` to null, and the process does not get it back.
                if !mine && self.l[i].role == Role::Former {
                    return vec![];
                }
                let far = if mine { self.l[i].b } else { self.l[i].a };
                let (url, first) = self.place(far);
                match what {
                    Do::Go { mut nav, from } => {
                        // Nobody wants to go back to an empty page.
                        nav.replace |= first;
                        vec![Act::Go(far, nav, from)]
                    }
                    Do::Write(text, base, rules) if mine && first && text.len() <= MOST => {
                        let nav = Nav { url: "about:blank".into(), replace: true, rules, ..Default::default() };
                        vec![Act::Tell(far, Cmd::Open(Box::new(Open { nav, from: base.clone(), text: Some((text, base)), note: None })))]
                    }
                    // Script may close what script has opened.
                    Do::Close if mine || self.l.iter().any(|l| l.b == far) => vec![Act::Close(far)],
                    Do::Focus => vec![Act::Show(id, far)],
                    Do::Reload if site(url).is_some_and(|s| site(self.place(id).0) == Some(s)) => vec![Act::Reload(far)],
                    // Either end may say so. The page there hears of it if it was not its own doing.
                    Do::Disown => {
                        let was = std::mem::replace(&mut self.l[i].role, Role::Former);
                        if mine && was != Role::Former { vec![Act::Tell(far, self.kin(&self.l[i], far))] } else { vec![] }
                    }
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }
}
fn site(u: &str) -> Option<String> {
    Url::parse(u).filter(|u| u.is_http()).map(|u| u.site())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str = "https://shop.example/cart";
    fn nav(url: &str) -> Box<Nav> {
        Box::new(Nav { url: url.into(), ..Default::default() })
    }
    /// Tab 1 has opened tab 2 and calls it 7.
    fn two(coop: Coop) -> Links {
        let mut l = Links::default();
        open(&mut l, 1, 2, 7, 0, coop);
        l
    }
    fn open(l: &mut Links, a: u32, b: u32, no: u32, win: u32, coop: Coop) {
        let o = Out::OpenWin { no, win, name: "login".into(), nav: nav("https://id.example/"), from: Url::parse(SHOP), policy: Policy { coop, origin: "https://shop.example".into(), first: false } };
        let Act::Open { by, link: Some(n), .. } = l.said(a, o).remove(0) else { panic!() };
        assert_eq!(by, a);
        l.join(a, b, n);
    }
    fn at(l: &[Act]) -> Vec<(u32, u32, u32, At)> {
        l.iter().filter_map(|a| if let Act::Tell(t, Cmd::Kin { win, no, at, .. }) = a { Some((*t, *win, *no, at.clone())) } else { None }).collect()
    }
    fn say(no: u32, n: usize) -> Out {
        Out::WinSay { no, origin: "https://id.example".into(), to: "*".into(), text: "x".repeat(n), data: vec![] }
    }

    #[test]
    fn only_the_two_ends_hear_each_other() {
        let mut l = two(Coop::None);
        open(&mut l, 3, 4, 7, 0, Coop::None);
        let to = |a: Vec<Act>| a.iter().filter_map(|a| if let Act::Tell(t, Cmd::Said { no, .. }) = a { Some((*t, *no)) } else { None }).collect::<Vec<_>>();
        assert_eq!(to(l.said(1, say(7, 1))), [(2, FAR | 1)]);
        assert_eq!(to(l.said(2, say(FAR | 1, 1))), [(1, 7)]);
        // Others cannot, whatever number they try.
        for (id, no) in [(2, 7), (2, FAR | 3), (2, FAR | 2), (4, FAR | 1), (5, 7), (5, FAR | 1), (1, FAR | 2), (1, FAR | 4), (3, FAR | 2), (1, 0)] {
            assert!(l.said(id, say(no, 1)).is_empty(), "{id} {no}");
            for what in [Do::Close, Do::Focus, Do::Reload, Do::Disown, Do::Go { nav: nav("https://a.b/"), from: None }] {
                assert!(l.said(id, Out::WinDo { no, what }).is_empty(), "{id} {no}");
            }
        }
        // A number that is in use already, or that is not one of the tab's own.
        for no in [7, 0, FAR | 9] {
            let o = Out::OpenWin { no, win: 0, name: String::new(), nav: nav(SHOP), from: None, policy: Policy::default() };
            assert!(matches!(&l.said(1, o)[..], [Act::Open { link: None, .. }]), "{no}");
        }
    }
    #[test]
    fn a_window_goes_from_site_to_site() {
        let mut l = two(Coop::None);
        assert!(matches!(&l.meet(2)[..], [Cmd::Kin { no, role: Role::Opener, at: At::Here(u), was: Some(w), .. }] if *no == FAR | 1 && u == SHOP && w.first));
        assert!(matches!(&l.meet(1)[..], [Cmd::Kin { at: At::Blank, .. }]));
        // The empty page is no news.
        assert!(l.page(2, "about:blank".into(), Coop::None, true).is_empty());
        let here = |u: &str| At::Here(u.into());
        assert_eq!(at(&l.page(2, "https://id.example/".into(), Coop::None, true)), [(1, 0, 7, here("https://id.example/"))]);
        assert!(l.moved(2).is_empty());
        assert_eq!(at(&l.page(2, "https://shop.example/done#1".into(), Coop::None, false)), [(1, 0, 7, here("https://shop.example/done#1"))]);
        // The opener goes elsewhere: another process, which hears of the window by another number.
        assert!(matches!(&l.meet(1)[..], [Cmd::Kin { no, role: Role::Opened, name, .. }] if *no == FAR | 2 && name == "login"));
        l.moved(1);
        assert_eq!(at(&l.page(1, "https://other.example/".into(), Coop::None, true)), [(2, 0, FAR | 1, here("https://other.example/"))]);
        assert!(l.said(1, say(7, 1)).is_empty() && !l.said(1, say(FAR | 2, 1)).is_empty());
        assert_eq!(at(&l.gone(2)), [(1, 0, FAR | 2, At::Gone)]);
        assert!(l.l.is_empty() && l.at.is_empty());
    }
    #[test]
    fn policies_and_frames() {
        let mut l = two(Coop::Same);
        assert_eq!(at(&l.page(2, "https://id.example/".into(), Coop::None, true)), [(1, 0, 7, At::Foreign), (1, 0, 7, At::Gone), (1, 0, FAR | 2, At::Gone)]);
        let mut l = two(Coop::Popups);
        assert_ne!(at(&l.page(2, "https://id.example/".into(), Coop::None, true))[0].3, At::Gone);
        assert_eq!(at(&l.page(2, "https://id.example/b".into(), Coop::Same, true)), [(1, 0, 7, At::Foreign), (1, 0, 7, At::Gone), (1, 0, FAR | 2, At::Gone)]);
        // What a frame has opened: it is another page, and goes with the one around it.
        let mut l = Links::default();
        open(&mut l, 1, 2, 8, 5, Coop::None);
        assert!(matches!(&l.meet(2)[..], [Cmd::Kin { at: At::Foreign, .. }]) && l.meet(1).is_empty());
        assert!(matches!(&l.said(2, say(FAR | 1, 1))[..], [Act::Tell(1, Cmd::Said { win: 5, no: 8, .. })]));
        assert_eq!(at(&l.page(1, "https://shop.example/2".into(), Coop::None, true)), [(2, 0, FAR | 1, At::Gone)]);
    }
    #[test]
    fn messages_do_not_pile_up() {
        let mut l = two(Coop::None);
        assert!(l.said(1, say(7, MOST + 1)).is_empty());
        let n = (0..10_000).filter(|_| !l.said(1, say(7, MOST / 8)).is_empty()).count();
        assert_eq!(n, 15);
        // The other way there is still room, and here as soon as something has been dealt with.
        assert!(!l.said(2, say(FAR | 1, 1)).is_empty());
        l.said(2, Out::Heard { no: FAR | 1, n: MOST / 8 });
        assert!(!l.said(1, say(7, MOST / 8)).is_empty() && l.said(1, say(7, MOST / 8)).is_empty());
        l.said(2, Out::Heard { no: FAR | 1, n: usize::MAX });
        assert_eq!(l.l[0].flying[0], 0);
    }
    #[test]
    fn who_may_do_what() {
        let mut l = two(Coop::None);
        let go = |l: &mut Links, id, no, what| l.said(id, Out::WinDo { no, what });
        assert!(matches!(&go(&mut l, 1, 7, Do::Close)[..], [Act::Close(2)]));
        // Nobody closes a tab that the user has opened.
        assert!(go(&mut l, 2, FAR | 1, Do::Close).is_empty());
        assert!(matches!(&go(&mut l, 1, 7, Do::Go { nav: nav(SHOP), from: None })[..], [Act::Go(2, n, _)] if n.replace));
        assert!(matches!(&go(&mut l, 1, 7, Do::Write("x".into(), Url::parse(SHOP).unwrap(), Default::default()))[..], [Act::Tell(2, Cmd::Open(_))]));
        l.page(2, "https://id.example/".into(), Coop::None, true);
        assert!(go(&mut l, 1, 7, Do::Write("x".into(), Url::parse(SHOP).unwrap(), Default::default())).is_empty());
        assert!(go(&mut l, 2, FAR | 1, Do::Reload).is_empty());
        l.page(2, "https://www.shop.example/".into(), Coop::None, true);
        assert!(matches!(&go(&mut l, 2, FAR | 1, Do::Reload)[..], [Act::Reload(1)]));
        go(&mut l, 2, FAR | 1, Do::Disown);
        assert!(matches!(&l.meet(2)[..], [Cmd::Kin { role: Role::Former, .. }]));
        // A page without an opener has nothing to say there, whatever its process tries.
        for what in [Do::Close, Do::Focus, Do::Reload, Do::Go { nav: nav(SHOP), from: None }] {
            assert!(go(&mut l, 2, FAR | 1, what).is_empty());
        }
        assert!(l.said(2, say(FAR | 1, 1)).is_empty());
        // The one that has opened it still has its window.
        assert!(matches!(&go(&mut l, 1, 7, Do::Focus)[..], [Act::Show(1, 2)]) && !l.said(1, say(7, 1)).is_empty());
    }
    #[test]
    fn the_opener_lets_go() {
        let mut l = two(Coop::None);
        let go = |l: &mut Links, id, no, what| l.said(id, Out::WinDo { no, what });
        // `w.opener = null` in the page that has opened it: the page there hears that it has no opener, once.
        assert!(matches!(&go(&mut l, 1, 7, Do::Disown)[..], [Act::Tell(2, Cmd::Kin { no, role: Role::Former, .. })] if *no == FAR | 1));
        assert!(go(&mut l, 1, 7, Do::Disown).is_empty());
        // So does a process that takes over there, and nothing gets through that it tries.
        assert!(matches!(&l.meet(2)[..], [Cmd::Kin { role: Role::Former, .. }]));
        assert!(go(&mut l, 2, FAR | 1, Do::Go { nav: nav(SHOP), from: None }).is_empty() && l.said(2, say(FAR | 1, 1)).is_empty());
        assert!(matches!(&go(&mut l, 1, 7, Do::Go { nav: nav(SHOP), from: None })[..], [Act::Go(2, ..)]));
    }
}
