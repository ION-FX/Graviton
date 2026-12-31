//! How messages between the browser and the process of a tab become bytes and back. Both ends are the
//! same program, so there are no versions; but the browser must not trust what a tab sends, so
//! nothing here panics or takes memory for something that has not arrived.
use crate::css::style::Cursor;
use crate::ext::manifest::At as When;
use crate::ext::store::{Piece, Put};
use crate::page::ext::{Do as Say, Kind as Part, Shot, Word};
use crate::gfx::{IRect, Rect};
use crate::given::Picked;
use crate::page::drag::{Drag, Step};
use crate::net::cookies::Reach;
use crate::net::csp::{Dir, Guard, Trust};
use crate::net::times::Times;
use crate::net::url::{Around, Url};
use crate::net::ws::Ev;
use crate::net::{Kept, Kind, Response, Use};
use crate::page::ask::Kind as Asked;
use crate::page::frames::Open;
use crate::page::host::Nav;
use crate::page::input::{Key, Mods, Mouse, MouseKind};
use crate::page::rest::Rest;
use crate::page::tab::Entry;
use crate::page::passkey::Passkey;
use crate::page::wish::{Notice, Speech, Wish};
use crate::page::windows::{At, Coop, Do, Policy, Role};
use crate::page::{Cmd, Filled, Look, Out};
use crate::rtc::ways::{Do as ToWay, Server, Way};
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub trait Wire: Sized {
    fn put(&self, o: &mut Vec<u8>);
    fn get(i: &mut &[u8]) -> Option<Self>;
    fn put_all(v: &[Self], o: &mut Vec<u8>) {
        v.iter().for_each(|x| x.put(o));
    }
    fn get_all(i: &mut &[u8], n: usize) -> Option<Vec<Self>> {
        // The number is only a claim.
        let mut v = Vec::with_capacity(n.min(i.len()).min(256));
        for _ in 0..n {
            v.push(Self::get(i)?);
        }
        Some(v)
    }
}

fn take<'a>(i: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, b) = i.split_at_checked(n)?;
    *i = b;
    Some(a)
}

macro_rules! numbers {
    ($($t:ident)*) => { $(impl Wire for $t {
        fn put(&self, o: &mut Vec<u8>) {
            o.extend_from_slice(&self.to_le_bytes());
        }
        fn get(i: &mut &[u8]) -> Option<$t> {
            Some($t::from_le_bytes(take(i, size_of::<$t>())?.try_into().ok()?))
        }
    })* };
}
numbers!(u16 u32 u64 i32 i64 f32 f64);

impl Wire for u8 {
    fn put(&self, o: &mut Vec<u8>) {
        o.push(*self);
    }
    fn get(i: &mut &[u8]) -> Option<u8> {
        Some(take(i, 1)?[0])
    }
    fn put_all(v: &[u8], o: &mut Vec<u8>) {
        o.extend_from_slice(v);
    }
    fn get_all(i: &mut &[u8], n: usize) -> Option<Vec<u8>> {
        take(i, n).map(<[u8]>::to_vec)
    }
}
impl Wire for bool {
    fn put(&self, o: &mut Vec<u8>) {
        o.push(*self as u8);
    }
    fn get(i: &mut &[u8]) -> Option<bool> {
        Some(u8::get(i)? != 0)
    }
}
impl Wire for usize {
    fn put(&self, o: &mut Vec<u8>) {
        (*self as u64).put(o);
    }
    fn get(i: &mut &[u8]) -> Option<usize> {
        u64::get(i)?.try_into().ok()
    }
}
impl<T: Wire> Wire for Vec<T> {
    fn put(&self, o: &mut Vec<u8>) {
        self.len().put(o);
        T::put_all(self, o);
    }
    fn get(i: &mut &[u8]) -> Option<Vec<T>> {
        let n = usize::get(i)?;
        T::get_all(i, n)
    }
}
impl Wire for String {
    fn put(&self, o: &mut Vec<u8>) {
        self.len().put(o);
        o.extend_from_slice(self.as_bytes());
    }
    fn get(i: &mut &[u8]) -> Option<String> {
        String::from_utf8(Vec::get(i)?).ok()
    }
}
impl Wire for Arc<str> {
    fn put(&self, o: &mut Vec<u8>) {
        self.len().put(o);
        o.extend_from_slice(self.as_bytes());
    }
    fn get(i: &mut &[u8]) -> Option<Arc<str>> {
        String::get(i).map(Into::into)
    }
}
impl<T: Wire> Wire for Option<T> {
    fn put(&self, o: &mut Vec<u8>) {
        self.is_some().put(o);
        self.iter().for_each(|x| x.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Option<T>> {
        Some(if bool::get(i)? { Some(T::get(i)?) } else { None })
    }
}
impl<T: Wire, E: Wire> Wire for Result<T, E> {
    fn put(&self, o: &mut Vec<u8>) {
        self.is_ok().put(o);
        match self {
            Ok(v) => v.put(o),
            Err(e) => e.put(o),
        }
    }
    fn get(i: &mut &[u8]) -> Option<Result<T, E>> {
        Some(if bool::get(i)? { Ok(T::get(i)?) } else { Err(E::get(i)?) })
    }
}
macro_rules! tuples {
    ($(($($t:ident $n:tt),*))*) => { $(impl<$($t: Wire),*> Wire for ($($t,)*) {
        fn put(&self, o: &mut Vec<u8>) {
            $(self.$n.put(o);)*
        }
        fn get(i: &mut &[u8]) -> Option<Self> {
            Some(($($t::get(i)?,)*))
        }
    })* };
}
tuples!((A 0, B 1) (A 0, B 1, C 2) (A 0, B 1, C 2, D 3));
impl<T: Wire> Wire for Box<T> {
    fn put(&self, o: &mut Vec<u8>) {
        (**self).put(o);
    }
    fn get(i: &mut &[u8]) -> Option<Box<T>> {
        T::get(i).map(Box::new)
    }
}
impl<T: Wire> Wire for Arc<T> {
    fn put(&self, o: &mut Vec<u8>) {
        (**self).put(o);
    }
    fn get(i: &mut &[u8]) -> Option<Arc<T>> {
        T::get(i).map(Arc::new)
    }
}
macro_rules! maps {
    ($($m:ident: $($b:ident)*;)*) => { $(impl<K: Wire $(+ $b)*, V: Wire> Wire for $m<K, V> {
        fn put(&self, o: &mut Vec<u8>) {
            self.len().put(o);
            self.iter().for_each(|(k, v)| (k.put(o), v.put(o)).0);
        }
        fn get(i: &mut &[u8]) -> Option<Self> {
            (0..usize::get(i)?).map(|_| Some((K::get(i)?, V::get(i)?))).collect()
        }
    })* };
}
maps! { HashMap: Eq Hash; BTreeMap: Ord; }

impl Wire for Duration {
    fn put(&self, o: &mut Vec<u8>) {
        (self.as_nanos() as u64).put(o);
    }
    fn get(i: &mut &[u8]) -> Option<Duration> {
        u64::get(i).map(Duration::from_nanos)
    }
}
/// All processes have the same clock, and know the same instant from before they parted.
impl Wire for Instant {
    fn put(&self, o: &mut Vec<u8>) {
        let t = super::start();
        (if *self >= t { (*self - t).as_nanos() as i64 } else { -((t - *self).as_nanos() as i64) }).put(o);
    }
    fn get(i: &mut &[u8]) -> Option<Instant> {
        let (t, n) = (super::start(), i64::get(i)?);
        let d = Duration::from_nanos(n.unsigned_abs());
        if n >= 0 { t.checked_add(d) } else { t.checked_sub(d) }
    }
}

/// Structures, field by field.
macro_rules! records {
    ($($t:ident { $($f:ident),* })*) => { $(impl Wire for $t {
        fn put(&self, o: &mut Vec<u8>) {
            let $t { $($f),* } = self;
            $($f.put(o);)*
        }
        fn get(i: &mut &[u8]) -> Option<$t> {
            Some($t { $($f: Wire::get(i)?),* })
        }
    })* };
}
pub(crate) use records;
/// Names without anything else.
macro_rules! names {
    ($($t:ident: $($v:ident)*;)*) => { $(impl Wire for $t {
        fn put(&self, o: &mut Vec<u8>) {
            o.push(match self { $($t::$v => $t::$v as u8),* });
        }
        fn get(i: &mut &[u8]) -> Option<$t> {
            const ALL: &[$t] = &[$($t::$v),*];
            ALL.get(u8::get(i)? as usize).copied()
        }
    })* };
}
pub(crate) use names;
/// Choices, each with a number. With `rest` at the end there are others, which are never sent.
macro_rules! choices {
    ($t:ident { $($n:literal $v:ident $(($($a:ident),*))? $({ $($f:ident),* })?),* $(,)? } $($rest:ident)?) => {
        impl Wire for $t {
            fn put(&self, o: &mut Vec<u8>) {
                match self {
                    $($t::$v $(($($a),*))? $({ $($f),* })? => {
                        o.push($n);
                        $($($a.put(o);)*)?
                        $($($f.put(o);)*)?
                    })*
                    $(_ => {
                        let $rest = 255;
                        o.push($rest)
                    })?
                }
            }
            fn get(i: &mut &[u8]) -> Option<$t> {
                Some(match u8::get(i)? {
                    $($n => $t::$v $(($({ let $a = Wire::get(i)?; $a }),*))? $({ $($f: Wire::get(i)?),* })?,)*
                    _ => return None,
                })
            }
        }
    };
}
pub(crate) use choices;

names! {
    MouseKind: Move Down Up Leave;
    Reach: Same Link Any;
    Kind: Document Script Style Image Font Media Fetch Frame;
    Kept: Fresh Recent Checked Never;
    Use: None Worker Service Audio;
    Asked: Alert Confirm Prompt Leave;
    Role: Opened Opener Former;
    Coop: None Popups Same Alone NoOpener;
    When: Start End Idle;
    Part: Content Page Worker User Outer;
    Dir: Script ScriptElem ScriptAttr StyleElem StyleAttr Img Font Media Connect Worker Frame Object Base Form Trusted Trusting Peers;
    Cursor: Auto Default Pointer Text Move Grab Grabbing NotAllowed ColResize RowResize Wait Crosshair Help None Other;
}
records! {
    Server { url, host, port, user, pass, other }
    Around { top, page, origin }
    Url { scheme, username, password, host, port, path, query, fragment, opaque, around }
    Times { moved, begin, found, joined, safe, asked, heard, packed, whole, code, http, kept, hops, open, own, sw, work }
    Rect { x, y, w, h }
    IRect { x0, y0, x1, y1 }
    Look { dark, force, except }
    Mods { ctrl, shift, alt, meta }
    Mouse { kind, x, y, on, button, mods }
    Key { down, key, code, mods, repeat }
    Nav { url, replace, post, target, rules, form }
    Trust { nonce, parsed, sums, free, cross }
    Guard { rules, dir, trust, upgrade, also }
    Picked { name, path, date, body }
    Drag { x, y, mods, step }
    Entry { url, title, state, doc, scroll, post, rules }
    Rest { hist, at, sessions, film, back }
    Policy { coop, origin, first }
    Word { end, ext, what }
    Notice { title, body, tag, icon, silent, stays }
    Speech { text, lang, voice, rate, pitch, volume }
    Passkey { make, rp, rp_name, user, user_name, user_shown, challenge, algs, list, attach, resident, verify, attest, timeout }
    Put { id, about, parts, outer, boxed }
    Piece { at, main, user, js, css }
    Shot { no, ext, about, hosts, frames, all, now, main, user, js, css, off }
}
choices!(Say { 1 Open { url, frame, kind }, 2 Say(a), 3 Log(a, b), 4 Shut });
choices!(At { 1 Blank, 2 Foreign, 3 Here(a), 4 Gone });
choices!(Do { 1 Go { nav, from }, 2 Write(a, b, c), 3 Close, 4 Focus, 5 Reload, 6 Disown });
choices!(Cmd {
    1 Navigate(a), 2 Sleep(a), 3 Trim, 4 Restore(a), 5 Open(a), 6 Seen(a), 7 TabIn(a), 8 Reload(a), 9 Stop, 10 Go(a), 11 Resize { w, h, scale, outer }, 12 Show(a), 13 Look(a), 14 Focus(a),
    15 Fullscreen(a), 16 Mouse(a), 17 Wheel { x, y, dx, dy, mods, smooth }, 18 Key(a), 19 Paste(a), 20 Copy, 21 Cut, 22 SelectAll, 23 Find { text, step }, 24 Eval(a), 25 Emit { chan, args },
    26 Reply { id, ok, json }, 27 AskLogins, 28 Logins { ticket, head, rows }, 29 Fill(a), 30 Report, 31 Mem, 32 Bare(a), 33 Verify, 34 Close, 35 Around(a, b),
    75 Answer { ticket, ok, text, hush }, 76 Leaving, 77 Redraw, 78 Wished { ticket, got },
    55 Chosen { ticket, files }, 56 Drag(a), 57 PasteFiles { text, files },
    85 Ext { end, text }, 86 Inject(a), 87 Fit, 88 Ground(a), 89 Come,
    45 Kin { win, no, name, role, at, was },
    46 Said { win, no, origin, to, text, data },
});
// Pictures go their own way, see `Up::Frame`, and the rest is between a frame and the page around it.
choices!(Out {
    1 Title(a), 2 Favicon(a), 3 Url(a), 4 Committed, 5 Loading(a), 6 Slept(a), 7 Media(a), 8 Nav { back, forward }, 9 Cursor(a), 10 Status(a), 11 OpenTab { url, background, from },
    12 Download { url, name, body }, 13 Copy(a), 14 Fullscreen(a), 15 Console(a, b), 16 Notify(a), 17 Advise(a), 18 Report(a), 19 Menu { x, y, link, img, text, editable }, 20 Found { count, at },
    21 Field { ticket, url, code, asked }, 22 Pick { ticket, url, code, key }, 23 Closed, 24 Crashed(a), 25 Past(a), 26 Anew,
    75 Ask { ticket, kind, from, framed, text, default }, 76 Object(a), 77 Wish { ticket, origin, what },
    55 Choose { ticket, many, folder, accept }, 56 Dragged(a),
    45 OpenWin { no, win, name, nav, from, policy },
    46 WinSay { no, origin, to, text, data },
    47 WinDo { no, what },
    48 Heard { no, n },
    49 Here { url, coop, new },
    50 OpenExternal(a),
    85 Ext(a), 86 Ran { no, frame, kids, what }, 87 Size(a, b),
} rest);
choices!(Wish { 1 Right, 2 Notice(a), 3 End, 4 Voices, 5 Say(a), 6 Hold(a), 7 Keys, 8 Key(a), 9 Front });
choices!(ToWay { 1 Gather { user, pass, controlling, hidden, servers }, 2 Far { user, pass, lite }, 3 Add { kind, host, port, prio }, 4 End, 5 Count });
choices!(Way { 1 Own { kind, host, port, prio, foundation, url }, 2 Trouble { url, code, text }, 3 Gathered, 4 State(a), 5 Chosen { own, far, prio }, 6 Count { trip, sent, got }, 7 Data });
choices!(Step { 1 Over(a), 2 Leave, 3 Drop(a) });
choices!(Ev { 1 Open(a), 2 Text(a), 3 Binary(a), 4 Closed { code, reason, clean } });

impl Wire for Filled {
    fn put(&self, o: &mut Vec<u8>) {
        self.ticket.put(o);
        [&self.user, &self.pass, &self.code].into_iter().for_each(|s| s.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Filled> {
        Some(Filled { ticket: Wire::get(i)?, user: Wire::get(i)?, pass: Wire::get(i)?, code: Wire::get(i)? })
    }
}
/// Without who hears of it, which is only for a frame, whose page is in the same process.
impl Wire for Open {
    fn put(&self, o: &mut Vec<u8>) {
        let Open { nav, from, text, note: _ } = self;
        (nav.put(o), from.put(o), text.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Open> {
        Some(Open { nav: Wire::get(i)?, from: Wire::get(i)?, text: Wire::get(i)?, note: None })
    }
}
/// The body goes separately.
impl Wire for Response {
    fn put(&self, o: &mut Vec<u8>) {
        let Response { url, status, status_text, headers, body: _, redirected, times } = self;
        (url.put(o), status.put(o), status_text.put(o), headers.put(o));
        (redirected.put(o), times.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Response> {
        Some(Response { url: Wire::get(i)?, status: Wire::get(i)?, status_text: Wire::get(i)?, headers: Wire::get(i)?, body: Default::default(), redirected: Wire::get(i)?, times: Wire::get(i)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same<T: Wire + std::fmt::Debug>(v: &T) {
        let mut b = vec![];
        v.put(&mut b);
        let mut i = &b[..];
        let w = T::get(&mut i).unwrap();
        assert!(i.is_empty());
        assert_eq!(format!("{v:?}"), format!("{w:?}"));
        // Whatever is missing or wrong, nothing falls over.
        for n in 0..b.len() {
            assert!(T::get(&mut &b[..n]).is_none(), "{v:?} {n}");
            let mut c = b.clone();
            c[n] ^= 0xff;
            let _ = T::get(&mut &c[..]);
        }
    }

    #[test]
    fn there_and_back() {
        let u = Url::parse("https://a.b:81/c?d#e").unwrap();
        let rest = Rest { hist: vec![Entry { url: "u".into(), title: "é".into(), state: "{}".into(), doc: 3, scroll: (1., 2.5), post: Some(("t".into(), vec![1, 2].into())), rules: Default::default() }], at: 0, sessions: HashMap::from([("o".into(), BTreeMap::from([("k".into(), "v".into())]))]), film: "f".into(), back: true };
        for c in [
            Cmd::Open(Box::new(Open { nav: Nav { url: "x".into(), replace: true, post: None, target: "_top".into(), rules: Default::default(), form: true }, from: u.clone(), text: Some(("t".into(), u.clone())), note: None })),
            Cmd::Restore(Box::new(rest)),
            Cmd::Resize { w: 1.5, h: 2., scale: 1.25, outer: (3., 4.5) },
            Cmd::Mouse(Mouse { kind: MouseKind::Up, x: 1., y: -1., on: (3., 4.5), button: 2, mods: Mods { ctrl: true, ..Default::default() } }),
            Cmd::Look(Look { dark: true, force: false, except: Arc::new(vec!["a.b".into()]) }),
            Cmd::Logins { ticket: 9, head: "h".into(), rows: vec![("a".into(), "b".into())] },
            Cmd::Close,
            Cmd::Answer { ticket: 3, ok: true, text: "é".into(), hush: true },
            Cmd::Kin { win: 1, no: 2, name: "n".into(), role: Role::Opener, at: At::Here("https://a.b/".into()), was: Some(Policy { coop: Coop::Popups, origin: "https://a.b".into(), first: true }) },
            Cmd::Said { win: 0, no: 3, origin: "o".into(), to: "*".into(), text: "[]".into(), data: vec![1, 2] },
        ] {
            same(&c);
        }
        same(&Response { url: u, status: 200, status_text: "OK".into(), headers: vec![("a".into(), "b".into())], body: Default::default(), redirected: true, times: Times { moved: 1, begin: 2, found: 3, joined: 4, safe: 5, asked: 6, heard: 7, packed: 8, whole: 9, code: 2, http: 2, kept: 1, hops: 3, open: true, own: false, sw: 2, work: 5 } });
        same(&Ok::<(u8, i64), String>((1, -5)));
        same(&(Instant::now(), Some(Duration::from_millis(5)), Kind::Frame, (Cursor::Other, Asked::Leave)));
        let mut b = vec![];
        Out::OpenExternal("roblox-player://1/places/123?a=1&b=2".into()).put(&mut b);
        assert!(matches!(Out::get(&mut &b[..]), Some(Out::OpenExternal(u)) if u == "roblox-player://1/places/123?a=1&b=2"));
        b.clear();
        Out::Pick { ticket: 1, url: "u".into(), code: true, key: "k".into() }.put(&mut b);
        assert!(matches!(Out::get(&mut &b[..]), Some(Out::Pick { ticket: 1, code: true, .. })));
        // A length that nobody could have sent.
        assert!(Vec::<String>::get(&mut &u64::MAX.to_le_bytes()[..]).is_none());
        assert!(Vec::<u8>::get(&mut &u64::MAX.to_le_bytes()[..]).is_none());
    }
}
