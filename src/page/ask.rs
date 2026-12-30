//! Questions of a page to the user: `alert`, `confirm`, `prompt`, and whether to leave it. The script stands
//! still until there is an answer, and with it everything else that the page does. Only what cannot wait goes
//! on in here: the page can still be seen, and nobody is held who wants to leave it.
use super::doc::{env_for, Painted};
use super::frames;
use super::host::Host;
use super::{Cmd, Frame, Out};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Alert,
    Confirm,
    Prompt,
    /// The page has something that would be lost.
    Leave,
}

/// What a page may ask.
#[derive(Default)]
pub struct Asks {
    /// The user does not want to see more of them.
    pub hushed: Cell<bool>,
    /// The page is being left. It cannot ask anything itself then.
    pub mute: Cell<bool>,
    /// The one of the tab: not 0 while somebody wants to leave, and the page has not heard that yet.
    pub away: Arc<AtomicU64>,
}

/// What somebody hears who waits for an answer.
#[derive(Clone)]
enum News {
    Answer { ok: bool, text: String, hush: bool },
    Show(bool),
    Size(f32, f32, f32, (f32, f32)),
    /// Nobody is going to answer.
    End,
}
struct Wait {
    ticket: u32,
    /// The tab or frame, by its `stop`.
    tab: usize,
    to: Sender<News>,
}
static WAITS: Mutex<Vec<Wait>> = Mutex::new(vec![]);
fn waits() -> MutexGuard<'static, Vec<Wait>> {
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}
fn tell(tab: &Arc<AtomicBool>, n: News) {
    let key = Arc::as_ptr(tab) as usize;
    waits().iter().filter(|w| w.tab == key).for_each(|w| drop(w.to.send(n.clone())));
}

/// Hears everything that is sent to a tab, as its thread may be the one that waits. Returns whether that was
/// all there is to do.
pub fn hear(tab: &Arc<AtomicBool>, c: &Cmd) -> bool {
    match c {
        Cmd::Answer { ticket, ok, text, hush } => {
            answer(*ticket, *ok, text.clone(), *hush);
            return true;
        }
        Cmd::Show(on) => tell(tab, News::Show(*on)),
        Cmd::Resize { w, h, scale, outer } => tell(tab, News::Size(*w, *h, *scale, *outer)),
        Cmd::Navigate(_) | Cmd::Reload(_) | Cmd::Go(_) | Cmd::Stop | Cmd::Close => end(tab),
        _ => {}
    }
    false
}
/// Goes to the page itself or to one of its frames, whichever has that ticket.
pub fn answer(ticket: u32, ok: bool, text: String, hush: bool) {
    waits().iter().filter(|w| w.ticket == ticket).for_each(|w| drop(w.to.send(News::Answer { ok, text: text.clone(), hush })));
}
pub fn end(tab: &Arc<AtomicBool>) {
    tell(tab, News::End);
}

/// Asks the user and waits, as long as it takes. `None` if there is no answer.
pub fn ask(h: &Host, kind: Kind, text: &str, default: &str) -> Option<(bool, String)> {
    let gone = || h.stop.load(Ordering::SeqCst) || h.asks.away.load(Ordering::SeqCst) != 0;
    if h.asks.hushed.get() || h.asks.mute.get() || h.privileged {
        return None;
    }
    if kind != Kind::Leave && !h.allowed(|a| a.modals) {
        h.log("warn", format!("A frame without permission tried to show a dialog: {text:.200}"));
        return None;
    }
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let (ticket, (to, rx)) = (NEXT.fetch_add(1, Ordering::Relaxed), channel());
    waits().push(Wait { ticket, tab: Arc::as_ptr(&h.stop) as usize, to });
    struct Done(u32);
    impl Drop for Done {
        fn drop(&mut self) {
            waits().retain(|w| w.ticket != self.0);
        }
    }
    let _done = Done(ticket);
    // Whoever wanted that before this one waited has not told it.
    if gone() {
        return None;
    }
    let since = Instant::now();
    show(h, false);
    frames::hold(h, true);
    // What is foreign to the page around it does not get to speak in the name of that.
    let framed = h.within.is_some() && (!h.part().is_empty() || h.origin() == "null");
    let from = h.origin().split_once("://").filter(|_| !framed).map_or(String::new(), |o| o.1.into());
    h.send(Out::Ask { ticket, kind, from, framed, text: short(text, 10_000), default: short(default, 100_000) });
    let got = loop {
        match rx.recv() {
            Ok(News::Answer { ok, text, hush }) => {
                h.asks.hushed.set(hush);
                break Some((ok, text));
            }
            Ok(News::Show(on)) => {
                h.doc.borrow_mut().visible = on;
                show(h, true);
            }
            Ok(News::Size(w, ht, k, outer)) => {
                super::frames::resized(h, outer);
                let mut d = h.doc.borrow_mut();
                if k != d.scale {
                    d.imgs.drop_pixels();
                }
                let env = env_for(w, ht, k, d.st.env.dark);
                d.resize(env);
                drop(d);
                show(h, false);
            }
            Ok(News::End) | Err(_) => break None,
        }
    };
    frames::hold(h, false);
    // That time was not the script's.
    h.deadline.set(h.deadline.get().map(|d| d + since.elapsed()));
    got
}

/// Shows the page as the script has left it, because its thread does not get round to that.
/// `whole`: nobody has the picture from before.
fn show(h: &Host, whole: bool) {
    let mut d = h.doc.borrow_mut();
    if !d.visible || !d.painted && (d.d.body() == 0 || d.sheets_pending()) {
        return;
    }
    if whole {
        (d.need_paint, d.painted) = (true, false);
        d.stage.clear();
    }
    d.flush();
    if d.need_paint {
        d.paint(&|_, _| (), None, &mut |Painted { size, film, full, moved, parts }| h.send(Out::Frame(Frame { size, full, moved, parts, hole: None, over: vec![], dim: 0., film })));
    }
}

/// As much of a text as anybody would read.
pub fn short(t: &str, most: usize) -> String {
    match t.char_indices().nth(most) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(tab: &Arc<AtomicBool>, ticket: u32) -> std::sync::mpsc::Receiver<News> {
        let (to, rx) = channel();
        waits().push(Wait { ticket, tab: Arc::as_ptr(tab) as usize, to });
        rx
    }

    #[test]
    fn who_hears_what() {
        let (a, b) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (x, y) = (wait_for(&a, 4_000_000_001), wait_for(&b, 4_000_000_002));
        let nothing = |r: &std::sync::mpsc::Receiver<News>| r.try_recv().is_err();
        // An answer goes to its ticket, whichever tab it was sent to, and to nobody else.
        assert!(hear(&a, &Cmd::Answer { ticket: 4_000_000_002, ok: true, text: "t".into(), hush: false }));
        assert!(matches!(y.try_recv(), Ok(News::Answer { ok: true, hush: false, .. })) && nothing(&x) && nothing(&y));
        // The others also have to reach the page itself.
        assert!(!hear(&a, &Cmd::Show(false)) && matches!(x.try_recv(), Ok(News::Show(false))) && nothing(&y));
        for c in [Cmd::Navigate("https://a.example/".into()), Cmd::Reload(false), Cmd::Go(-1), Cmd::Stop, Cmd::Close] {
            assert!(!hear(&b, &c) && matches!(y.try_recv(), Ok(News::End)) && nothing(&x));
        }
        assert!(!hear(&a, &Cmd::Leaving) && nothing(&x));
        waits().retain(|w| w.ticket < 4_000_000_000);
    }

    #[test]
    fn long_texts() {
        assert_eq!(short("abc", 3), "abc");
        let s = short(&"\u{e4}".repeat(50), 10);
        assert!(s.chars().count() <= 11 && s.starts_with("\u{e4}\u{e4}"));
    }
}
