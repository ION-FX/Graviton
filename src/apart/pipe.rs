//! The line on Windows: a pipe that both ends read and write at the same time. Files do not go through it,
//! only the numbers that they have in the process of the tab. It is always the browser that gets them from
//! there or puts them there: a tab has no right to do anything with the browser.
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::{Error, ErrorKind, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

type Handle = *mut c_void;
/// `OVERLAPPED`: something that the system does in the background.
#[repr(C)]
struct Overlapped {
    state: usize,
    moved: usize,
    at: u64,
    event: Handle,
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, most: u32, out: u32, into: u32, ms: u32, safe: *const c_void) -> Handle;
    fn CreateFileW(name: *const u16, access: u32, share: u32, safe: *const c_void, how: u32, flags: u32, like: Handle) -> Handle;
    fn CreateEventW(safe: *const c_void, manual: i32, set: i32, name: *const u16) -> Handle;
    fn ReadFile(h: Handle, to: *mut u8, n: u32, got: *mut u32, o: *mut Overlapped) -> i32;
    fn WriteFile(h: Handle, from: *const u8, n: u32, gone: *mut u32, o: *mut Overlapped) -> i32;
    fn GetOverlappedResult(h: Handle, o: *mut Overlapped, n: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(h: Handle, o: *mut Overlapped) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(p: Handle, code: *mut u32) -> i32;
    fn WaitForMultipleObjects(n: u32, l: *const Handle, all: i32, ms: u32) -> u32;
    fn DuplicateHandle(from: Handle, h: Handle, to: Handle, new: *mut Handle, access: u32, inherit: i32, how: u32) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn PeekNamedPipe(h: Handle, to: *mut u8, n: u32, got: *mut u32, there: *mut u32, left: *mut u32) -> i32;
}

/// One end of a line, and in the browser the process that has the other one.
pub struct End {
    pub pipe: OwnedHandle,
    pub kid: Option<OwnedHandle>,
}
impl End {
    /// Waits for the first word from the other process, which stays where it is. `false` if it ends before that.
    pub fn hears(&self, most: Duration) -> bool {
        let end = std::time::Instant::now() + most;
        loop {
            let mut n = 0;
            // SAFETY: only asks how much there is.
            let ok = unsafe { PeekNamedPipe(self.pipe.as_raw_handle(), null_mut(), 0, null_mut(), &mut n, null_mut()) } != 0;
            if !ok || n > 0 || std::time::Instant::now() > end {
                return ok && n > 0;
            }
            // SAFETY: the process is open as long as this is there.
            let gone = self.kid.as_ref().is_some_and(|k| unsafe { WaitForSingleObject(k.as_raw_handle(), 2) } == 0);
            if gone {
                return false;
            }
        }
    }
}

/// Both ends of a new pipe.
pub fn pair() -> Result<[OwnedHandle; 2]> {
    const BOTH_WAYS: u32 = 3;
    const ONLY_ONE: u32 = 0x0008_0000;
    const OVERLAPPED: u32 = 0x4000_0000;
    const NOT_REMOTE: u32 = 8;
    const READ_WRITE: u32 = 0xc000_0000;
    const EXISTING: u32 = 3;
    const ROOM: u32 = 1 << 20;
    // Pipes always have a name. Nobody can guess this one, and there is no room for a third.
    let no = crate::crypto::random(16).iter().fold(String::new(), |s, b| format!("{s}{b:02x}"));
    let name: Vec<u16> = format!("\\\\.\\pipe\\graviton-{no}\0").encode_utf16().collect();
    // SAFETY: the name ends with a zero, and the handles are new.
    unsafe {
        let own = |h: Handle| if h as isize == -1 { Err(Error::last_os_error()) } else { Ok(OwnedHandle::from_raw_handle(h)) };
        let a = own(CreateNamedPipeW(name.as_ptr(), BOTH_WAYS | ONLY_ONE | OVERLAPPED, NOT_REMOTE, 1, ROOM, ROOM, 0, null()))?;
        let b = own(CreateFileW(name.as_ptr(), READ_WRITE, 0, null(), EXISTING, OVERLAPPED, null_mut()))?;
        Ok([a, b])
    }
}

fn event() -> OwnedHandle {
    // SAFETY: a new event, which `GetOverlappedResult` wants to be reset by hand.
    unsafe {
        let h = CreateEventW(null(), 1, 0, null());
        assert!(!h.is_null(), "no more events: {}", Error::last_os_error());
        OwnedHandle::from_raw_handle(h)
    }
}

/// Reading or writing that has begun. The system uses the bytes and this structure until it is over.
struct Op {
    o: Box<Overlapped>,
    pipe: Arc<OwnedHandle>,
    over: bool,
}
// SAFETY: any thread may wait for it.
unsafe impl Send for Op {}
impl Op {
    /// How many bytes it was, or nothing if it goes on.
    fn end(&mut self, wait: bool) -> Option<Result<usize>> {
        const INCOMPLETE: i32 = 996;
        let mut n = 0;
        // SAFETY: the pipe is open as long as this is there.
        let ok = unsafe { GetOverlappedResult(self.pipe.as_raw_handle(), &mut *self.o, &mut n, wait as i32) } != 0;
        let r = if ok { Ok(n as usize) } else { Err(Error::last_os_error()) };
        self.over = !r.as_ref().is_err_and(|e| e.raw_os_error() == Some(INCOMPLETE));
        self.over.then_some(r)
    }
    fn cancel(&mut self) {
        // SAFETY: as above.
        unsafe { CancelIoEx(self.pipe.as_raw_handle(), &mut *self.o) };
    }
}
impl Drop for Op {
    fn drop(&mut self) {
        if !self.over {
            self.cancel();
            self.end(true);
        }
    }
}

/// Lengths of the message and its tail, and the number of a file or 0.
const HEAD: usize = 12;
/// Longer packets are a mistake.
const MOST: usize = 256 << 20;
/// The other end may leave so much unread, or it is given up.
const UNREAD: usize = 768 << 20;
/// Windows copies what it is given, so it does not get more at once.
const PIECE: usize = 256 << 10;
/// A shorter tail is copied behind its message, which is faster than writing twice.
const SHORT: usize = 16 << 10;

struct Packet {
    /// With `HEAD` bytes in front.
    b: Vec<u8>,
    tail: Option<Arc<Vec<u8>>>,
    sent: usize,
    op: Option<Op>,
    /// Overwritten afterwards.
    secret: bool,
}
impl Packet {
    fn len(&self) -> usize {
        self.b.len() + self.tail.as_ref().map_or(0, |t| t.len())
    }
    /// What it counts for among those that wait. The long ones are there anyway.
    fn weight(&self) -> usize {
        (self.len() - self.sent).min(MOST)
    }
    /// Sends as much as goes. True when that was all.
    fn go(&mut self, l: &Line, wait: bool) -> Result<bool> {
        loop {
            if let Some(o) = &mut self.op {
                let Some(r) = o.end(wait) else { return Ok(false) };
                self.op = None;
                self.sent += r?;
            }
            if self.sent == self.len() {
                return Ok(true);
            }
            let at = self.sent;
            let rest = if at < self.b.len() { &self.b[at..] } else { self.tail.as_ref().map_or(&[][..], |t| &t[at - self.b.len()..]) };
            let (p, n) = (rest.as_ptr(), rest.len().min(PIECE) as u32);
            // SAFETY: neither the message nor its tail changes or moves before this is over, see `drop`.
            self.op = Some(l.begin(&l.wrote, |h, o| unsafe { WriteFile(h, p, n, null_mut(), o) })?);
        }
    }
}
impl Drop for Packet {
    fn drop(&mut self) {
        self.op = None;
        if self.secret {
            wipe(&mut self.b);
        }
    }
}
/// Overwrites something in a way that is not optimized out.
pub fn wipe(b: &mut [u8]) {
    // SAFETY: valid places of a slice.
    b.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
}

#[derive(Default)]
struct Queue {
    wait: VecDeque<Packet>,
    size: usize,
    /// A thread sends them, one after the other.
    busy: bool,
    gone: bool,
    /// The other end has left too much unread.
    full: bool,
}

/// The sending side.
pub struct Line {
    /// Nothing once it is closed.
    pipe: RwLock<Option<Arc<OwnedHandle>>>,
    kid: Option<OwnedHandle>,
    /// Only one piece is written at a time.
    wrote: OwnedHandle,
    q: Mutex<Queue>,
    /// Whoever sends may be held up. The browser must not be, whatever a tab does.
    patient: bool,
}
impl Line {
    pub fn new(e: End, patient: bool) -> Arc<Line> {
        Arc::new(Line { pipe: RwLock::new(Some(Arc::new(e.pipe))), kid: e.kid, wrote: event(), q: Default::default(), patient })
    }
    /// The start of a message.
    pub fn message() -> Vec<u8> {
        let mut v = Vec::with_capacity(64);
        v.resize(HEAD, 0);
        v
    }
    pub fn send(self: &Arc<Self>, b: Vec<u8>, tail: Option<Arc<Vec<u8>>>, file: Option<OwnedHandle>, secret: bool) -> bool {
        tail.as_ref().is_none_or(|t| t.len() <= MOST) && self.send_long(b, tail, file, secret)
    }
    /// For a tail that the other side takes piece by piece.
    pub fn send_long(self: &Arc<Self>, mut b: Vec<u8>, mut tail: Option<Arc<Vec<u8>>>, file: Option<OwnedHandle>, secret: bool) -> bool {
        let n = tail.as_ref().map_or(0, |t| t.len());
        if n > u32::MAX as usize || b.len() > MOST {
            return false;
        }
        let len = (b.len() - HEAD) as u32;
        b[..4].copy_from_slice(&len.to_le_bytes());
        b[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        if let Some(t) = tail.take_if(|t| t.len() <= SHORT) {
            b.extend_from_slice(&t);
        }
        let mut q = self.q.lock().unwrap();
        if q.gone {
            return false;
        }
        if let Some(f) = file {
            let Some(no) = self.give(f) else { return false };
            b[8..12].copy_from_slice(&no.to_le_bytes());
        }
        let mut p = Packet { b, tail, sent: 0, op: None, secret };
        if q.wait.is_empty() && !q.busy {
            match p.go(self, self.patient) {
                Ok(true) => return true,
                Ok(false) => {}
                Err(_) => {
                    q.gone = true;
                    return false;
                }
            }
        }
        q.size += p.weight();
        q.wait.push_back(p);
        if q.size > UNREAD {
            q.full = true;
            drop(q);
            self.close();
            return false;
        }
        if !std::mem::replace(&mut q.busy, true) {
            let me = self.clone();
            q.busy = std::thread::Builder::new().name("line".into()).stack_size(64 << 10).spawn(move || me.rest()).is_ok();
        }
        true
    }
    /// Sends what waits.
    fn rest(&self) {
        let mut q = self.q.lock().unwrap();
        while let Some(mut p) = q.wait.pop_front().filter(|_| !q.gone) {
            q.size -= p.weight();
            drop(q);
            let r = p.go(self, true);
            drop(p);
            q = self.q.lock().unwrap();
            q.gone |= r.is_err();
        }
        (q.busy, q.size) = (false, 0);
        q.wait.clear();
    }
    /// Has the system start something with the pipe.
    fn begin(&self, event: &OwnedHandle, f: impl FnOnce(Handle, *mut Overlapped) -> i32) -> Result<Op> {
        const PENDING: i32 = 997;
        // `close` comes before this or after it, and then ends it.
        let l = self.pipe.read().unwrap();
        let pipe = l.clone().ok_or(ErrorKind::BrokenPipe)?;
        let mut op = Op { o: Box::new(Overlapped { state: 0, moved: 0, at: 0, event: event.as_raw_handle() }), pipe, over: false };
        if f(op.pipe.as_raw_handle(), &mut *op.o) == 0 {
            let e = Error::last_os_error();
            if e.raw_os_error() != Some(PENDING) {
                op.over = true;
                return Err(e);
            }
        }
        Ok(op)
    }
    /// Nothing more goes in or out.
    pub fn close(&self) {
        if let Some(p) = self.pipe.write().unwrap().take() {
            // SAFETY: the pipe is open. Whoever waits for it stops, and then nobody has it any more.
            unsafe { CancelIoEx(p.as_raw_handle(), null_mut()) };
        }
        let mut q = self.q.lock().unwrap();
        q.gone = true;
        q.wait.clear();
    }
    /// Whether this end has given up the other one, as that does not read.
    pub fn full(&self) -> bool {
        self.q.lock().unwrap().full
    }
    /// So much waits that whatever may get lost should.
    pub fn behind(&self) -> bool {
        self.q.lock().unwrap().size > 16 << 20
    }
    /// With which code the process at the other end has ended, if it has or does so in the next moment: the pipe
    /// can end a little before it.
    pub fn exit_code(&self, most: Duration) -> Option<u32> {
        let k = self.kid.as_ref()?.as_raw_handle();
        let mut code = 0;
        // SAFETY: the process is open as long as this is there, and there is room for the number.
        unsafe { (WaitForSingleObject(k, most.as_millis() as u32) == 0 && GetExitCodeProcess(k, &mut code) != 0).then_some(code) }
    }
    /// Puts a file into the process at the other end, or leaves it to be taken from this one. Its number there.
    fn give(&self, f: OwnedHandle) -> Option<u32> {
        const SAME_ACCESS: u32 = 2;
        let Some(k) = &self.kid else { return Some(f.into_raw_handle() as usize as u32) };
        let mut h = null_mut();
        // SAFETY: both handles are open.
        let ok = unsafe { DuplicateHandle(GetCurrentProcess(), f.as_raw_handle(), k.as_raw_handle(), &mut h, 0, 0, SAME_ACCESS) } != 0;
        ok.then_some(h as usize as u32)
    }
    /// The file that the other end means.
    fn take(&self, no: u32) -> Option<OwnedHandle> {
        const CLOSE_THERE: u32 = 1;
        const SAME_ACCESS: u32 = 2;
        // Some large numbers stand for the process or the thread that asks, which is this one.
        if no == 0 || no > i32::MAX as u32 {
            return None;
        }
        let mut h = no as usize as Handle;
        if let Some(k) = &self.kid {
            let from = std::mem::replace(&mut h, null_mut());
            // SAFETY: if there is something with this number in the tab, it is the tab that loses it.
            if unsafe { DuplicateHandle(k.as_raw_handle(), from, GetCurrentProcess(), &mut h, 0, 0, SAME_ACCESS | CLOSE_THERE) } == 0 {
                return None;
            }
        }
        // SAFETY: new, or put here by the browser for whoever reads this message.
        Some(unsafe { OwnedHandle::from_raw_handle(h) })
    }
    pub fn reader(self: &Arc<Self>) -> Reader {
        Reader { line: self.clone(), read: event(), b: vec![0; 32 << 10].into(), at: 0, end: 0 }
    }
    /// Waits until everything has been sent, but not for long.
    pub fn flush(&self, ms: i32) {
        let end = std::time::Instant::now() + Duration::from_millis(ms.max(0) as u64);
        while std::time::Instant::now() < end && !self.q.lock().is_ok_and(|q| q.wait.is_empty() && !q.busy || q.gone) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The receiving side.
pub struct Reader {
    line: Arc<Line>,
    read: OwnedHandle,
    b: Box<[u8]>,
    at: usize,
    end: usize,
}
impl Reader {
    /// Waits for some bytes. `None` at the end.
    ///
    /// # Safety
    /// There has to be room for them.
    unsafe fn some(&self, to: *mut u8, room: usize) -> Option<usize> {
        let mut op = self.line.begin(&self.read, |h, o| ReadFile(h, to, room.min(1 << 30) as u32, null_mut(), o)).ok()?;
        if let (Some(k), None) = (&self.line.kid, op.end(false)) {
            // The pipe ends with the process, unless a program that was started at the wrong moment has got it, too.
            if WaitForMultipleObjects(2, [self.read.as_raw_handle(), k.as_raw_handle()].as_ptr(), 0, u32::MAX) != 0 && WaitForSingleObject(self.read.as_raw_handle(), 200) != 0 {
                op.cancel();
            }
        }
        op.end(true)?.ok().filter(|n| *n > 0)
    }
    fn bytes(&mut self, n: usize) -> Option<Vec<u8>> {
        // Memory is only taken for what arrives, unless it is little.
        let mut v: Vec<u8> = Vec::with_capacity(n.min(1 << 20));
        while v.len() < n {
            if self.at < self.end {
                let k = (n - v.len()).min(self.end - self.at);
                v.extend_from_slice(&self.b[self.at..self.at + k]);
                self.at += k;
            } else if n - v.len() < self.b.len() {
                let (to, room) = (self.b.as_mut_ptr(), self.b.len());
                // SAFETY: into the buffer, of which nothing is left.
                (self.at, self.end) = (0, unsafe { self.some(to, room) }?);
            } else {
                // The rest of a long one goes to its place directly.
                if v.capacity() - v.len() < 64 << 10 {
                    v.reserve_exact((n - v.len()).min(v.len().max(1 << 20)));
                }
                let left = n - v.len();
                let room = v.spare_capacity_mut();
                // SAFETY: writes into spare capacity, and says how much afterwards.
                unsafe {
                    let k = self.some(room.as_mut_ptr().cast(), room.len().min(left))?;
                    v.set_len(v.len() + k);
                }
            }
        }
        Some(v)
    }
    /// The next message with its tail and file. `None` at the end, or if it makes no sense.
    pub fn next(&mut self) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedHandle>)> {
        self.next_or(|_, _| None)
    }
    /// The same, but `f` may take the tail of a message piece by piece, however long that is.
    pub fn next_or(&mut self, f: impl FnOnce(&[u8], usize) -> Option<Box<dyn FnMut(&[u8])>>) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedHandle>)> {
        let h = self.bytes(HEAD)?;
        let n = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        // Before anything else, or it would stay open there if the rest is wrong.
        let file = if n(8) == 0 { None } else { Some(self.line.take(n(8))?) };
        let tail = n(4) as usize;
        if n(0) as usize > MOST {
            return None;
        }
        let b = self.bytes(n(0) as usize)?;
        let tail = if let Some(mut to) = f(&b, tail) {
            let mut left = tail;
            while left > 0 {
                let v = self.bytes(left.min(1 << 20))?;
                left -= v.len();
                to(&v);
            }
            vec![]
        } else if tail > MOST {
            return None;
        } else {
            self.bytes(tail)?
        };
        Some((b, tail, file))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Instant;

    /// This process, as somebody else would see it.
    fn me() -> OwnedHandle {
        let mut h = null_mut();
        // SAFETY: a real handle instead of the number that everybody has for themselves.
        unsafe {
            assert!(DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &mut h, 0, 0, 2) != 0);
            OwnedHandle::from_raw_handle(h)
        }
    }
    /// The browser's end and that of a tab, both in this process.
    pub fn ends() -> [End; 2] {
        let [a, b] = pair().unwrap();
        [End { pipe: a, kid: Some(me()) }, End { pipe: b, kid: None }]
    }
    /// Somebody who sends and somebody who reads. `up`: the tab sends.
    fn talk(up: bool, patient: bool) -> (Arc<Line>, Reader) {
        let [a, b] = ends();
        let (from, to) = if up { (b, a) } else { (a, b) };
        (Line::new(from, patient), Line::new(to, true).reader())
    }
    fn say(b: &[u8]) -> Vec<u8> {
        [Line::message(), b.to_vec()].concat()
    }
    /// Whatever bytes these are.
    pub fn raw(l: &Line, b: &[u8]) {
        // SAFETY: waits until they are gone.
        let mut o = l.begin(&l.wrote, |h, o| unsafe { WriteFile(h, b.as_ptr(), b.len() as u32, null_mut(), o) }).unwrap();
        assert_eq!(o.end(true).unwrap().unwrap(), b.len());
    }

    #[test]
    fn packets_stay_whole() {
        for (up, patient) in [(true, true), (true, false), (false, true), (false, false)] {
            let (l, mut r) = talk(up, patient);
            let big: Arc<Vec<u8>> = Arc::new((0..3_000_000u32).map(|i| (i * 7) as u8).collect());
            let f = std::env::temp_dir().join(format!("graviton-pipe-{}", std::process::id()));
            std::fs::write(&f, "text").unwrap();
            let (big2, f2) = (big.clone(), f.clone());
            let t = std::thread::spawn(move || {
                for i in 0..50u8 {
                    let file = (i % 3 == 0).then(|| File::open(&f2).unwrap().into());
                    let tail = if i % 7 == 0 { Some(big2.clone()) } else { (i % 5 == 0).then(|| Arc::new(vec![i; 100])) };
                    assert!(l.send(say(&[i; 30]), tail, file, false));
                }
                l.flush(20_000);
            });
            for i in 0..50u8 {
                let (b, tail, file) = r.next().unwrap();
                assert_eq!(b, [i; 30]);
                assert!(if i % 7 == 0 { tail == *big } else { tail == vec![i; if i % 5 == 0 { 100 } else { 0 }] }, "{i}");
                assert_eq!(file.is_some(), i % 3 == 0);
                if let Some(h) = file {
                    assert_eq!(std::io::read_to_string(File::from(h)).unwrap(), "text");
                }
            }
            t.join().unwrap();
            assert!(r.next().is_none());
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn nobody_waits_for_a_tab_that_does_not_read() {
        let (l, r) = talk(false, false);
        let t = Instant::now();
        for _ in 0..100 {
            assert!(l.send(say(b"x"), Some(Arc::new(vec![0; 100_000])), None, false));
        }
        assert!(t.elapsed().as_millis() < 1000);
        drop(r);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!l.send(say(b"x"), None, None, false));
    }

    #[test]
    fn nonsense_ends_it() {
        let head = |b: u32, tail: u32, file: u32| [b, tail, file].map(u32::to_le_bytes).concat();
        // Longer than allowed, and files that are not there: some of these numbers stand for the browser itself.
        for h in [head(u32::MAX, 0, 0), head(0, u32::MAX, 0), head(0, 0, u32::MAX), head(0, 0, u32::MAX - 1), head(0, 0, 1 << 31), head(0, 0, 0x7fff_fffc)] {
            let (l, mut r) = talk(true, true);
            raw(&l, &h);
            assert!(r.next().is_none(), "{h:?}");
        }
    }

    /// Those would stay open for good.
    #[test]
    fn files_are_not_left_open() {
        for whole in [true, false] {
            let (l, mut r) = talk(true, true);
            let [a, b] = pair().unwrap();
            let head = [1, if whole { 0 } else { u32::MAX }, b.into_raw_handle() as usize as u32].map(u32::to_le_bytes).concat();
            raw(&l, &[&head[..], b"x"].concat());
            assert_eq!(r.next().is_some(), whole);
            // The other end is closed as soon as nobody has it.
            assert!(Line::new(End { pipe: a, kid: None }, true).reader().next().is_none());
        }
    }

    /// A page that waits for the browser is not stuck when the line ends, and nor is the browser.
    #[test]
    fn closing_wakes_everybody() {
        for up in [true, false] {
            let (l, mut r) = talk(up, true);
            let far = r.line.clone();
            let t = std::thread::spawn(move || r.next().is_none());
            // Too much for the pipe, and nobody reads it.
            let back = far.clone();
            let w = std::thread::spawn(move || back.send(say(b"x"), Some(Arc::new(vec![0; 5 << 20])), None, false));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!t.is_finished() && !w.is_finished());
            far.close();
            assert!(t.join().unwrap() && !w.join().unwrap());
            assert!(l.reader().next().is_none() || !l.send(say(b"x"), None, None, false));
        }
    }
}
