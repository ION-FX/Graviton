//! Reaching into the document of a same-origin frame. A frame keeps its own thread and script
//! engine, which paint and run its scripts as for any frame. A page that is allowed to reach a
//! frame's document sends small requests over an in-process channel and waits for the answer.
//! While it waits, it answers requests that came the other way (events, or a callback that calls
//! back into the frame), so two windows never wait for each other without doing work.
//! What needs no answer, such as that a window has nothing left of another one's objects, goes the same way.
//!
//! Security: the outer envelope (caller's window number and origin) is written by native code on
//! the calling thread, never by script. The thread that owns the document checks it against its
//! own current origin when it executes the request, not before it was sent. An opaque origin
//! (`sandbox` without `allow-same-origin`, `data:`) or a cross-origin document never answers.
//! What is known here of a window's origin is only good for saying no at once, never for saying yes.
use super::host::Host;
use super::js::call;
use super::{Msg, worker};
use rquickjs::{CatchResultExt, Ctx, FromJs, Object, Value, qjs};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::Mutex;
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

/// One call to another thread's document (or into a script callback in that thread), and where to reply. If it is empty, that
/// window has to run its promises. The answer tells besides whether there are any left to run.
pub struct BridgeMsg {
    req: Vec<u8>,
    reply: Option<SyncSender<(Vec<u8>, bool)>>,
    asker: Thread,
}
impl Drop for BridgeMsg {
    /// Wakes whoever waits for the answer, also if there is none: then the way back has to be gone by now.
    fn drop(&mut self) {
        self.reply = None;
        self.asker.unpark();
    }
}

/// One side of a window's bridge: the inbox of its script engine, and a way to wake its thread.
#[derive(Clone)]
struct Peer {
    /// The inbox, what tells its thread of a `Msg`, and that thread for when it waits for an answer itself. None of that if it
    /// has only just been made.
    door: Option<(Sender<BridgeMsg>, Sender<Msg>, Thread)>,
    /// Windows above the one owning this inbox, closest first.
    above: Vec<u32>,
    /// The origin of its page, or of the one that it is about to get if it has none yet.
    origin: Option<String>,
    /// The frames in its page with their names, in the order of the page.
    frames: Vec<(u32, String)>,
}
impl Peer {
    fn new(above: Vec<u32>, origin: Option<String>) -> Peer {
        Peer { door: None, above, origin, frames: vec![] }
    }
}

static PEERS: Mutex<Option<HashMap<u32, Peer>>> = Mutex::new(None);

fn peers<R>(f: impl FnOnce(&mut HashMap<u32, Peer>) -> R) -> R {
    f(PEERS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// Gives a window's bridge inbox to the windows of this process; called on the thread of that window. One per tab thread, shared by
/// every document that window has while it lives, so messages never land in a retired engine.
pub fn register(win: u32, above: Vec<u32>, tx: &Sender<BridgeMsg>, wake: &Sender<Msg>) {
    let door = Some((tx.clone(), wake.clone(), thread::current()));
    peers(|p| p.entry(win).or_insert(Peer::new(above, None)).door = door);
}
/// Says that there is going to be a window, before its thread has begun: from now on it can be asked, and it is known of which
/// origin its page will be, if that has an address.
pub fn expect(win: u32, above: Vec<u32>, origin: Option<String>) {
    peers(|p| p.insert(win, Peer::new(above, origin)));
}

/// Says of which origin the page of a window is, or will be if nothing leads it somewhere else on its way. A page must
/// not stand still until another server has sent a frame that will not answer it anyway.
pub fn is_from(win: u32, origin: String) {
    peers(|p| p.get_mut(&win).map(|p| p.origin = Some(origin)));
}
fn said(win: u32, own: &str, same: bool) -> bool {
    peers(|p| p.get(&win).and_then(|p| p.origin.as_deref()).is_some_and(|o| same_origin(o, own) == same))
}
/// Whether a window is known to be of another origin than `own`.
pub fn foreign(win: u32, own: &str) -> bool {
    said(win, own, false)
}
/// Whether a window is, or is about to be, of the origin `own`: for what does no harm if it gets to another one after all.
pub fn alike(win: u32, own: &str) -> bool {
    said(win, own, true)
}

/// Says which frames the page of a window has. Pages of all origins may know that, and which names they have.
pub fn frames_are(win: u32, l: Vec<(u32, String)>) {
    peers(|p| p.get_mut(&win).map(|p| p.frames = l));
}
/// Looks at the frames of a window in the same tree.
pub fn frames_of<R: Default>(h: &Host, win: u32, f: impl FnOnce(&[(u32, String)]) -> R) -> R {
    peers(|p| same_tree(p, h.win, win).map(|w| f(&w.frames)).unwrap_or_default())
}
/// The window around another one in the same tree, or 0.
pub fn parent_of(h: &Host, win: u32) -> u32 {
    peers(|p| same_tree(p, h.win, win).and_then(|w| w.above.first().copied()).unwrap_or(0))
}
/// The window `b` if it has the same one at the top as `a`.
fn same_tree(p: &HashMap<u32, Peer>, a: u32, b: u32) -> Option<&Peer> {
    let top = |w: u32| p.get(&w).and_then(|p| p.above.last().copied()).unwrap_or(w);
    p.get(&b).filter(|_| top(a) == top(b))
}

/// Forgets a window that closed. Old engines of a page that moved on keep no inbox once dropped.
pub fn forget(win: u32) {
    peers(|p| p.remove(&win));
}

/// Whether `win` is a frame directly inside this page.
pub fn is_kid(h: &Host, win: u32) -> bool {
    let fr = h.frames.borrow();
    fr.kids.values().any(|k| k.win == win) || fr.is_retired(win)
}

/// The frame directly inside this page that `win` is, or that it is somewhere in, by the number of its window; or 0.
pub fn kid_towards(h: &Host, win: u32) -> u32 {
    if is_kid(h, win) {
        return win;
    }
    let above = peers(|p| p.get(&win).map(|p| p.above.clone())).unwrap_or_default();
    // The windows around it, from the closest one up to this one.
    above.iter().position(|&w| w == h.win).filter(|&i| i > 0).map_or(0, |i| above[i - 1])
}

/// Whether the two windows are related in the same frame tree: one in the other at any depth, or both in the same page.
fn kin_windows(h: &Host, win: u32) -> bool {
    is_kid(h, win) || h.within.as_ref().is_some_and(|w| w.above.iter().any(|a| a.0 == win)) || peers(|p| same_tree(p, h.win, win).is_some())
}

/// Only a non-opaque origin that is exactly the caller's own origin may have its document read.
fn same_origin(doc_origin: &str, caller_origin: &str) -> bool {
    doc_origin != "null" && doc_origin == caller_origin
}

fn refusal<'js>(cx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let o = Object::new(cx.clone())?;
    o.set("ok", false)?;
    o.set("denied", true)?;
    Ok(o.into_value())
}

/// Runs one request on this thread's document, if the sender and its origin allow it.
fn serve(cx: &Ctx, h: &Host, bytes: &[u8]) -> Option<Vec<u8>> {
    let env: Value = worker::unpack(cx, bytes).catch(cx).ok()?;
    let obj = Object::from_js(cx, env).ok()?;
    let req: Value = obj.get("req").ok()?;
    let from_origin: String = obj.get("fromOrigin").ok()?;
    let from_win: u32 = obj.get("fromWin").ok()?;
    // Workers are not windows, and unrelated windows are not part of this frame tree. The origin also counts for a call of
    // a function that was handed over: only a window of this origin has been given one.
    if h.worker.is_some() || !kin_windows(h, from_win) || !same_origin(&h.origin(), &from_origin) {
        return worker::pack(&refusal(cx).ok()?).catch(cx).ok();
    }
    let res = call::<_, Value>(cx, h, "bridge", (req, from_win))?;
    Some(worker::pack(&res).catch(cx).ok()?)
}

/// Runs all requests waiting in this thread's bridge inbox. Never holds the inbox borrow while
/// script runs, since handling one request can re-enter `pump` on the same thread. Says whether
/// there were any.
pub fn pump(cx: &Ctx, h: &Host) -> bool {
    // Promises wait until no script is running here any more.
    let idle = h.resting.get() || !busy(h);
    // Two windows that wait for each other's would do so for ever if that were only looked at when they are asked.
    let mut jobs = if idle { std::mem::take(&mut *h.owed.borrow_mut()) } else { vec![] };
    jobs.extend(h.bridge_rx.borrow().try_iter());
    let any = !jobs.is_empty();
    for job in jobs {
        let b = if job.req.is_empty() {
            if !idle {
                // That is over when `checkpoint` is.
                h.owed.borrow_mut().push(job);
                continue;
            }
            super::js::checkpoint(cx, h);
            Some(vec![])
        } else {
            let was = (h.resting.replace(false), h.serving.replace(h.serving.get() + 1));
            let b = serve(cx, h, &job.req);
            h.resting.set(was.0);
            h.serving.set(was.1);
            b
        };
        if let (Some(b), Some(to)) = (b, &job.reply) {
            // SAFETY: this only looks whether there are any.
            let left = unsafe { qjs::JS_IsJobPending(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) } || !h.left.borrow().is_empty();
            // One reply at most, into a queue with room for one: never blocks here.
            let _ = to.send((b, left));
        }
    }
    any
}
/// The same while a script is running here.
pub fn pump_within(cx: &Ctx, h: &Host) -> bool {
    h.asking.set(h.asking.get() + 1);
    let any = pump(cx, h);
    h.asking.set(h.asking.get() - 1);
    any
}
/// In a browser with one thread for all windows, what promises of other windows wait for has happened as soon as a script is
/// through that has called something there. So has those windows run them before anything else happens here. False if there is
/// nothing to do.
pub fn rest(cx: &Ctx, h: &Host) -> bool {
    if busy(h) || h.left.borrow().is_empty() {
        return false;
    }
    h.resting.set(true);
    let (l, own) = (std::mem::take(&mut *h.left.borrow_mut()), h.origin());
    for win in l {
        if !foreign(win, &own) {
            let _ = send(cx, h, win, &own, vec![]);
        }
    }
    h.resting.set(false);
    true
}
/// Whether something waits for an answer here, or for one from here.
pub fn busy(h: &Host) -> bool {
    h.asking.get() + h.serving.get() > 0
}

/// Sends a request to a related window and waits for its answer, serving incoming requests of
/// our own meanwhile. Returns `None` if the window is not reachable, foreign or gone, and an error if
/// something went wrong here, as when the page has nested its calls too deeply: that is not a refusal.
pub fn ask<'js>(cx: &Ctx<'js>, h: &Host, target: u32, req: Value<'js>) -> rquickjs::Result<Option<Value<'js>>> {
    if target == 0 || target == h.win || !kin_windows(h, target) {
        return Ok(None);
    }
    super::frames::settle(h, target);
    let own = h.origin();
    if foreign(target, &own) {
        return refusal(cx).map(Some);
    }
    let env = Object::new(cx.clone())?;
    env.set("req", req)?;
    env.set("fromOrigin", own.as_str())?;
    env.set("fromWin", h.win)?;
    match send(cx, h, target, &own, worker::pack(&env.into_value())?) {
        Got::Answer(b) => worker::unpack(cx, &b).map(Some),
        Got::Nothing => Ok(None),
        Got::Foreign => refusal(cx).map(Some),
    }
}
enum Got {
    Answer(Vec<u8>),
    Nothing,
    Foreign,
}
fn send(cx: &Ctx, h: &Host, target: u32, own: &str, bytes: Vec<u8>) -> Got {
    h.asking.set(h.asking.get() + 1);
    let got = send_and_wait(cx, h, target, own, bytes);
    h.asking.set(h.asking.get() - 1);
    got
}
fn send_and_wait(cx: &Ctx, h: &Host, target: u32, own: &str, bytes: Vec<u8>) -> Got {
    let (tx, rx) = sync_channel(1);
    let start = Instant::now();
    let mut sent = false;
    // A frame just made may still be starting its engine. Give its inbox a moment to appear.
    while start.elapsed() < Duration::from_secs(4) && !h.stop.load(Ordering::Relaxed) && kin_windows(h, target) {
        let peer = peers(|p| p.get(&target).cloned());
        if let Some((inbox, wake, thread)) = peer.and_then(|p| p.door) {
            if inbox.send(BridgeMsg { req: bytes.clone(), reply: Some(tx.clone()), asker: thread::current() }).is_ok() {
                let _ = wake.send(Msg::Bridge);
                thread.unpark();
                sent = true;
                break;
            }
        }
        pump(cx, h);
        thread::sleep(Duration::from_millis(1));
    }
    // Only the request has a way back from here on, so it shows if that goes away without an answer.
    drop(tx);
    if !sent {
        return Got::Nothing;
    }
    let end = Instant::now() + Duration::from_secs(15);
    let mut spins = 0;
    loop {
        match rx.try_recv() {
            Ok((b, left)) => {
                let mut l = h.left.borrow_mut();
                if left && !l.contains(&target) {
                    l.push(target);
                }
                return Got::Answer(b);
            }
            Err(TryRecvError::Disconnected) => return Got::Nothing,
            Err(TryRecvError::Empty) => {}
        }
        if Instant::now() > end || h.stop.load(Ordering::Relaxed) {
            return Got::Nothing;
        }
        if pump(cx, h) {
            // What ran there may have waited as well, and used up the call that was meant for this.
            continue;
        }
        // An answer and a request both wake this thread up. The time is for `stop`, which does not.
        if spins < 32 {
            spins += 1;
            thread::yield_now();
        } else {
            thread::park_timeout(Duration::from_millis(20));
            // One that has just been made may only know by now where it goes.
            if foreign(target, own) {
                return Got::Foreign;
            }
        }
    }
}

/// Sends something to a related window that needs no answer, and does not wait. The window that gets it checks it like a
/// request, and nothing goes to one that is known to be foreign. Says whether there is such a window.
pub fn tell<'js>(cx: &Ctx<'js>, h: &Host, target: u32, req: Value<'js>) -> rquickjs::Result<bool> {
    let Some(p) = Some(target).filter(|&t| t != 0 && t != h.win && kin_windows(h, t)).and_then(|t| peers(|p| p.get(&t).cloned())) else { return Ok(false) };
    let own = h.origin();
    if foreign(target, &own) {
        return Ok(true);
    }
    // One that has only just been made has nothing of anybody yet, and nobody has anything of it.
    let Some((inbox, wake, thread)) = p.door else { return Ok(true) };
    let env = Object::new(cx.clone())?;
    env.set("req", req)?;
    env.set("fromOrigin", own.as_str())?;
    env.set("fromWin", h.win)?;
    let sent = inbox.send(BridgeMsg { req: worker::pack(&env.into_value())?, reply: None, asker: thread::current() }).is_ok();
    let _ = wake.send(Msg::Bridge);
    thread.unpark();
    Ok(sent)
}

/// The shared inbox type of one tab window, used by all of its documents in turn.
pub type Inbox = Rc<RefCell<Receiver<BridgeMsg>>>;

/// Creates the channel halves for a tab window's bridge inbox.
pub fn channels() -> (Sender<BridgeMsg>, Inbox) {
    let (tx, rx) = channel();
    (tx, Rc::new(RefCell::new(rx)))
}

/// One native bridge function's target: window, function id in its table, constructor flag and
/// the engine instance the table belongs to.
pub type FnTarget = (u32, u32, bool, String);
/// So many functions of other windows can be used by a page.
const MOST_FNS: i32 = 65536;

unsafe extern "C" fn fn_magic_c(raw_cx: *mut qjs::JSContext, this: qjs::JSValue, argc: std::ffi::c_int, argv: *mut qjs::JSValue, magic: std::ffi::c_int) -> qjs::JSValue {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> rquickjs::Result<qjs::JSValue> {
        let Some(home) = super::bind::home(raw_cx) else { return Err(rquickjs::Error::Unknown) };
        let h = &home.h;
        let Some((win, id, ctor, inst)) = h.fn_handles.borrow().get(&magic).cloned() else { return Err(rquickjs::Error::Unknown) };
        // SAFETY: called by the engine while this context is running and argv holds argc values.
        let cx = home.cx.clone();
        // For constructor_or_func C functions `this` is new_target on `new`, undefined on a call.
        // SAFETY: this only looks at the value.
        let is_new = ctor && !unsafe { qjs::JS_IsUndefined(this) };
        // SAFETY: both are live JS values on this context's stack: no script has run since the call.
        let this_val = unsafe { Value::from_raw(cx.clone(), qjs::JS_DupValue(raw_cx, if ctor && !is_new { qjs::JS_CalledOn(raw_cx) } else { this })) };
        let args = rquickjs::Array::new(cx.clone())?;
        for i in 0..argc.max(0) as usize {
            // SAFETY: argv[i] is a live JS value for this call.
            let v = unsafe { Value::from_raw(cx.clone(), qjs::JS_DupValue(raw_cx, *argv.add(i))) };
            args.set(i, v)?;
        }
        let entry = h.entry.borrow().clone().ok_or(rquickjs::Error::Unknown)?;
        let obj: Object = entry.restore(&cx)?;
        let f: rquickjs::Function = obj.get("winFnCall")?;
        let res: Value = f.call((win, id, is_new, this_val, args, inst))?;
        // SAFETY: one owned reference for the engine to take over.
        Ok(unsafe { qjs::JS_DupValue(raw_cx, res.as_raw()) })
    }));
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(rquickjs::Error::Exception)) => qjs::JS_EXCEPTION,
        Ok(Err(_)) | Err(_) => unsafe { qjs::JS_ThrowTypeError(raw_cx, c"frame bridge call failed".as_ptr()) },
    }
}

/// Makes a native function of this context that runs a function of another same-origin window.
/// Native class means `Function.prototype.toString` gives native code text, and its real name
/// and length and whether it is a constructor all match the function in the frame.
pub fn make_win_fn<'js>(cx: &Ctx<'js>, h: &Host, win: u32, id: u32, name: &str, len: u32, ctor: bool, inst: &str) -> rquickjs::Result<Value<'js>> {
    let (mut numbers, target) = (h.fn_numbers.borrow_mut(), (win, id, ctor, inst.to_string()));
    let magic = *numbers.entry(target.clone()).or_insert_with(|| {
        let next = h.fn_next.get().max(1);
        h.fn_next.set(next.wrapping_add(1).max(1));
        h.fn_handles.borrow_mut().insert(next, target);
        next
    });
    // The table does not grow forever: a call of the function that is gone from it, the oldest one, is an error.
    if let Some(old) = h.fn_handles.borrow_mut().remove(&(magic - MOST_FNS)) {
        numbers.remove(&old);
    }
    drop(numbers);
    let clean = name.replace('\0', "");
    let cname = std::ffi::CString::new(clean.as_str()).unwrap_or_default();
    let cproto = if ctor { qjs::JSCFunctionEnum_JS_CFUNC_constructor_or_func_magic } else { qjs::JSCFunctionEnum_JS_CFUNC_generic_magic };
    let jft = qjs::JSCFunctionType { generic_magic: Some(fn_magic_c) };
    // SAFETY: cproto matches generic_magic, and the context owns the new reference returned.
    let v = unsafe { qjs::JS_NewCFunction2(cx.as_raw().as_ptr(), jft.generic, cname.as_ptr(), len.clamp(0, 64) as std::ffi::c_int, cproto, magic) };
    if unsafe { qjs::JS_IsException(v) } {
        Err(rquickjs::Error::Exception)
    } else {
        Ok(unsafe { Value::from_raw(cx.clone(), v) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_page_is_complete_from_the_start() {
        super::super::worlds::tests::page("", |js, _| {
            let says = |ready, blank, opened| {
                { let mut s = js.host.s.borrow_mut(); (s.ready, s.blank, s.opened) = (ready, blank, opened); }
                super::super::worlds::tests::eval(js, "", "document.readyState")
            };
            assert_eq!([says(0, true, false), says(1, true, false), says(3, true, false)], ["complete"; 3]);
            // Until a script writes one of its own there.
            assert_eq!([says(0, true, true), says(1, true, true), says(0, false, false), says(3, false, false)], ["loading", "interactive", "loading", "complete"]);
        });
    }
    #[test]
    fn bridge_origins() {
        assert!(same_origin("https://a.test", "https://a.test"));
        assert!(!same_origin("null", "null") && !same_origin("https://a.test", "http://a.test"));
        assert!(!same_origin("https://a.test:8443", "https://a.test") && !same_origin("https://b.test", "https://a.test"));
    }

    #[test]
    fn foreign_windows_are_not_waited_for() {
        super::super::worlds::tests::page("<p>x", |js, _| {
            js.cx.with(|cx| {
                let (h, win) = (&js.host, super::super::frames::number());
                let ((tx, inbox), (wake, _woken)) = (channels(), channel());
                register(win, vec![h.win], &tx, &wake);
                let denied = || ask(&cx, h, win, Value::new_null(cx.clone())).unwrap().is_some_and(|r| r.as_object().unwrap().get::<_, bool>("denied").unwrap());
                // Nobody looks into the inbox: whoever waits for an answer does so for 15 seconds.
                let start = Instant::now();
                for other in ["https://elsewhere.example", "http://shop.example", "https://shop.example:8443", "null"] {
                    is_from(win, other.into());
                    assert!(denied(), "{other}");
                }
                assert!(start.elapsed() < Duration::from_secs(5) && inbox.borrow().try_recv().is_err());
                // One that only knows where it goes while it is being asked.
                peers(|p| p.get_mut(&win).unwrap().origin = None);
                let late = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(100));
                    is_from(win, "https://elsewhere.example".into());
                });
                assert!(denied() && start.elapsed() < Duration::from_secs(5));
                late.join().unwrap();
                assert!(inbox.borrow().try_recv().is_ok());
                // Being of the same origin is not enough: the window itself has to say so.
                let (tx, rx) = channel::<BridgeMsg>();
                register(win, vec![h.win], &tx, &wake);
                is_from(win, h.origin());
                let there = thread::spawn(move || drop(rx.recv().unwrap()));
                assert!(ask(&cx, h, win, Value::new_null(cx.clone())).unwrap().is_none());
                there.join().unwrap();
                forget(win);
            });
        });
    }

    #[test]
    fn many_functions_of_frames() {
        super::super::worlds::tests::page("<p>x", |js, _| {
            js.cx.with(|cx| {
                let h = &js.host;
                let make = |id| rquickjs::Function::from_value(make_win_fn(&cx, h, 7, id, "f", 0, false, "x").unwrap()).unwrap();
                // Nobody is there to answer, but it knows whom to ask.
                let works = |f: &rquickjs::Function| f.call::<_, Value>(()).catch(&cx).is_ok_and(|v| v.is_undefined());
                let first = make(1);
                (2..40_000).for_each(|id| drop(make(id)));
                make(1);
                assert!(works(&first) && works(&make(39_999)));
                assert_eq!((h.fn_handles.borrow().len(), h.fn_numbers.borrow().len()), (39_999, 39_999));
                (40_000..MOST_FNS as u32 + 2).for_each(|id| drop(make(id)));
                let e = first.call::<_, Value>(()).catch(&cx).unwrap_err().to_string();
                assert!(e.contains("frame bridge call failed") && works(&make(2)), "{e}");
            });
        });
    }
}
