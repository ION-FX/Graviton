//! A line between two processes. A packet is a message, perhaps with a long tail of plain bytes that
//! is not copied together with it, and perhaps with an open file.
#[cfg(target_os = "linux")]
mod imp {
    use std::collections::VecDeque;
    use std::ffi::{c_int, c_void};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::sync::{Arc, Mutex};

    extern "C" {
        fn sendmsg(fd: c_int, m: *const Message, flags: c_int) -> isize;
        fn recvmsg(fd: c_int, m: *mut Message, flags: c_int) -> isize;
        fn read(fd: c_int, to: *mut c_void, n: usize) -> isize;
        fn poll(f: *mut Poll, n: u64, ms: c_int) -> c_int;
        fn shutdown(fd: c_int, how: c_int) -> c_int;
        fn setsockopt(fd: c_int, level: c_int, name: c_int, value: *const c_int, len: u32) -> c_int;
    }

    #[repr(C)]
    struct Part(*mut u8, usize);
    /// `struct msghdr`.
    #[repr(C)]
    struct Message {
        name: *mut u8,
        name_len: u32,
        parts: *mut Part,
        n: usize,
        extra: *mut Extra,
        extra_len: usize,
        flags: c_int,
    }
    /// `struct cmsghdr` with one descriptor. For another there is room, too, and the kernel uses it.
    #[repr(C, align(8))]
    struct Extra {
        len: usize,
        level: c_int,
        ty: c_int,
        fd: [RawFd; 2],
    }
    /// SOL_SOCKET and SCM_RIGHTS.
    const RIGHTS: (c_int, c_int) = (1, 1);

    /// `struct pollfd`: what to wait for, and what has happened.
    #[repr(C)]
    pub struct Poll {
        pub fd: RawFd,
        pub want: i16,
        pub is: i16,
    }
    pub const IN: i16 = 1;
    const OUT: i16 = 4;
    /// Waits until something happens with one of these, or for so many milliseconds; -1 for as long as it takes.
    pub fn wait(l: &mut [Poll], ms: c_int) {
        // SAFETY: a slice of the right structure.
        unsafe { poll(l.as_mut_ptr(), l.len() as u64, ms) };
    }

    /// Sends the first of these bytes, together with a descriptor.
    pub fn send(to: RawFd, b: [&[u8]; 2], fd: Option<RawFd>, wait: bool) -> Result<usize> {
        const NOSIGNAL: c_int = 0x4000;
        const DONTWAIT: c_int = 0x40;
        let mut parts = b.map(|b| Part(b.as_ptr() as *mut u8, b.len()));
        let mut x = Extra { len: 20, level: RIGHTS.0, ty: RIGHTS.1, fd: [fd.unwrap_or(-1), -1] };
        let (extra, extra_len) = if fd.is_some() { (&mut x as *mut Extra, size_of::<Extra>()) } else { (std::ptr::null_mut(), 0) };
        let m = Message { name: std::ptr::null_mut(), name_len: 0, parts: parts.as_mut_ptr(), n: 2, extra, extra_len, flags: 0 };
        loop {
            // SAFETY: all pointers are to values that outlive the call; nothing is written through them.
            let n = unsafe { sendmsg(to, &m, NOSIGNAL | if wait { 0 } else { DONTWAIT }) };
            if n >= 0 {
                return Ok(n as usize);
            }
            let e = Error::last_os_error();
            if e.kind() != ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
    /// The next packet, or what is there of a stream. No bytes: the other end is closed.
    pub fn receive(from: RawFd, b: &mut [u8]) -> Result<(usize, Option<OwnedFd>)> {
        const CLOEXEC: c_int = 0x4000_0000;
        const TRUNCATED: c_int = 0x20;
        loop {
            let mut part = Part(b.as_mut_ptr(), b.len());
            let mut x = Extra { len: 0, level: 0, ty: 0, fd: [-1; 2] };
            let mut m = Message { name: std::ptr::null_mut(), name_len: 0, parts: &mut part, n: 1, extra: &mut x, extra_len: size_of::<Extra>(), flags: 0 };
            // SAFETY: the buffers are borrowed for the call, with their real sizes.
            let n = unsafe { recvmsg(from, &mut m, CLOEXEC) };
            if n < 0 {
                let e = Error::last_os_error();
                if e.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            // SAFETY: descriptors that the kernel has just made for this process, and nobody else knows.
            let mut fds = x.fd.map(|n| ((x.level, x.ty) == RIGHTS && n >= 0).then(|| unsafe { OwnedFd::from_raw_fd(n) })).into_iter().flatten();
            let fd = fds.next();
            if fds.next().is_some() || m.flags & TRUNCATED != 0 {
                return Err(ErrorKind::InvalidData.into());
            }
            return Ok((n as usize, fd));
        }
    }

    /// Lengths of the message and its tail, and whether there is a file.
    const HEAD: usize = 9;
    /// Longer packets are a mistake.
    const MOST: usize = 256 << 20;
    /// The other end may leave so much unread, or it is given up.
    const UNREAD: usize = 768 << 20;
    /// What a file counts for among it, as there can only be so many that are open.
    const FILE: usize = 64 << 10;

    struct Packet {
        /// With `HEAD` bytes in front.
        b: Vec<u8>,
        tail: Option<Arc<Vec<u8>>>,
        fd: Option<OwnedFd>,
        sent: usize,
        /// Overwritten afterwards.
        secret: bool,
    }
    impl Packet {
        fn len(&self) -> usize {
            self.b.len() + self.tail.as_ref().map_or(0, |t| t.len())
        }
        /// What it counts for among those that wait. The long ones are there anyway.
        fn weight(&self) -> usize {
            (self.len() - self.sent).min(MOST) + if self.fd.is_some() { FILE } else { 0 }
        }
        /// Sends as much as goes. True when that was all.
        fn go(&mut self, fd: RawFd, wait: bool) -> Result<bool> {
            while self.sent < self.len() {
                let (b, t) = (&self.b[self.sent.min(self.b.len())..], self.tail.as_ref().map_or(&[][..], |t| &t[self.sent.saturating_sub(self.b.len())..]));
                self.sent += match send(fd, [b, t], self.fd.as_ref().map(|f| f.as_raw_fd()), wait) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(false),
                    n => n?,
                };
                self.fd = None;
            }
            Ok(true)
        }
    }
    impl Drop for Packet {
        fn drop(&mut self) {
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
        fd: OwnedFd,
        q: Mutex<Queue>,
        /// Whoever sends may be held up. The browser must not be, whatever a tab does.
        patient: bool,
    }
    impl Line {
        pub fn new(fd: OwnedFd, patient: bool) -> Arc<Line> {
            // SAFETY: SO_SNDBUF takes a number. The kernel gives as much of it as the system allows.
            unsafe { setsockopt(fd.as_raw_fd(), 1, 7, &(1 << 20), 4) };
            Arc::new(Line { fd, q: Default::default(), patient })
        }
        /// The start of a message.
        pub fn message() -> Vec<u8> {
            let mut v = Vec::with_capacity(64);
            v.resize(HEAD, 0);
            v
        }
        pub fn send(self: &Arc<Self>, b: Vec<u8>, tail: Option<Arc<Vec<u8>>>, fd: Option<OwnedFd>, secret: bool) -> bool {
            tail.as_ref().is_none_or(|t| t.len() <= MOST) && self.send_long(b, tail, fd, secret)
        }
        /// For a tail that the other side takes piece by piece.
        pub fn send_long(self: &Arc<Self>, mut b: Vec<u8>, tail: Option<Arc<Vec<u8>>>, fd: Option<OwnedFd>, secret: bool) -> bool {
            let n = tail.as_ref().map_or(0, |t| t.len());
            if n > u32::MAX as usize || b.len() > MOST {
                return false;
            }
            let len = (b.len() - HEAD) as u32;
            b[..4].copy_from_slice(&len.to_le_bytes());
            b[4..8].copy_from_slice(&(n as u32).to_le_bytes());
            b[8] = fd.is_some() as u8;
            let mut p = Packet { b, tail, fd, sent: 0, secret };
            let mut q = self.q.lock().unwrap();
            if q.gone {
                return false;
            }
            if q.wait.is_empty() && !q.busy {
                match p.go(self.fd.as_raw_fd(), self.patient) {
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
                let r = p.go(self.fd.as_raw_fd(), true);
                drop(p);
                q = self.q.lock().unwrap();
                q.gone |= r.is_err();
            }
            (q.busy, q.size) = (false, 0);
            q.wait.clear();
        }
        /// Nothing more goes in or out.
        pub fn close(&self) {
            // SAFETY: the descriptor is open. 2 is both directions.
            unsafe { shutdown(self.fd.as_raw_fd(), 2) };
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
        pub fn reader(self: &Arc<Self>) -> Reader {
            Reader { line: self.clone(), b: vec![0; 32 << 10].into(), at: 0, end: 0, fds: VecDeque::new() }
        }
        /// Waits until everything has been sent, but not for long.
        pub fn flush(&self, ms: c_int) {
            let mut left = ms;
            while left > 0 && !self.q.lock().is_ok_and(|q| q.wait.is_empty() && !q.busy || q.gone) {
                wait(&mut [Poll { fd: self.fd.as_raw_fd(), want: OUT, is: 0 }], 5);
                std::thread::sleep(std::time::Duration::from_millis(1));
                left -= 6;
            }
        }
    }

    /// The receiving side.
    pub struct Reader {
        line: Arc<Line>,
        b: Box<[u8]>,
        at: usize,
        end: usize,
        fds: VecDeque<OwnedFd>,
    }
    impl Reader {
        /// Gets more into the buffer, of which nothing is left.
        fn fill(&mut self) -> Option<()> {
            let (n, fd) = receive(self.line.fd.as_raw_fd(), &mut self.b).ok()?;
            self.fds.extend(fd);
            if self.fds.len() > 8 {
                return None;
            }
            (self.at, self.end) = (0, n);
            (n > 0).then_some(())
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
                    self.fill()?;
                } else {
                    // The rest of a long one goes to its place directly. A file only ever comes with the
                    // first bytes of a packet.
                    if v.capacity() - v.len() < 64 << 10 {
                        v.reserve_exact((n - v.len()).min(v.len().max(1 << 20)));
                    }
                    let left = n - v.len();
                    let room = v.spare_capacity_mut();
                    let k = room.len().min(left);
                    // SAFETY: writes into spare capacity.
                    let r = unsafe { read(self.line.fd.as_raw_fd(), room.as_mut_ptr().cast(), k) };
                    if r < 0 && Error::last_os_error().kind() == ErrorKind::Interrupted {
                        continue;
                    }
                    if r <= 0 {
                        return None;
                    }
                    // SAFETY: as many have been written.
                    unsafe { v.set_len(v.len() + r as usize) };
                }
            }
            Some(v)
        }
        /// The next message with its tail and file. `None` at the end, or if it makes no sense.
        pub fn next(&mut self) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedFd>)> {
            self.next_or(|_, _| None)
        }
        /// The same, but `f` may take the tail of a message piece by piece, however long that is.
        pub fn next_or(&mut self, f: impl FnOnce(&[u8], usize) -> Option<Box<dyn FnMut(&[u8])>>) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedFd>)> {
            let h = self.bytes(HEAD)?;
            let n = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap()) as usize;
            if n(0) > MOST {
                return None;
            }
            let b = self.bytes(n(0))?;
            let tail = if let Some(mut to) = f(&b, n(4)) {
                let mut left = n(4);
                while left > 0 {
                    let v = self.bytes(left.min(1 << 20))?;
                    left -= v.len();
                    to(&v);
                }
                vec![]
            } else if n(4) > MOST {
                return None;
            } else {
                self.bytes(n(4))?
            };
            let fd = if h[8] == 1 { Some(self.fds.pop_front()?) } else { None };
            // Those of the next packets may be here already, but nobody sends files that are not announced.
            (self.fds.len() < 8).then_some((b, tail, fd))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::Read;
        use std::os::unix::net::UnixStream;

        fn pair(patient: bool) -> (Arc<Line>, Reader) {
            let (a, b) = UnixStream::pair().unwrap();
            (Line::new(a.into(), patient), Line::new(b.into(), true).reader())
        }
        fn say(b: &[u8]) -> Vec<u8> {
            [Line::message(), b.to_vec()].concat()
        }

        #[test]
        fn packets_stay_whole() {
            for patient in [true, false] {
                let (l, mut r) = pair(patient);
                let big: Arc<Vec<u8>> = Arc::new((0..3_000_000u32).map(|i| (i * 7) as u8).collect());
                let f = std::env::temp_dir().join(format!("graviton-line-{}", std::process::id()));
                std::fs::write(&f, "text").unwrap();
                let (big2, f2) = (big.clone(), f.clone());
                let t = std::thread::spawn(move || {
                    for i in 0..50u8 {
                        let fd = (i % 3 == 0).then(|| std::fs::File::open(&f2).unwrap().into());
                        assert!(l.send(say(&[i; 30]), (i % 7 == 0).then(|| big2.clone()), fd, false));
                    }
                    l.flush(20_000);
                });
                for i in 0..50u8 {
                    let (b, tail, fd) = r.next().unwrap();
                    assert_eq!(b, [i; 30]);
                    assert!(if i % 7 == 0 { tail == *big } else { tail.is_empty() }, "{i}");
                    assert_eq!(fd.is_some(), i % 3 == 0);
                    if let Some(fd) = fd {
                        let mut s = String::new();
                        std::fs::File::from(fd).read_to_string(&mut s).unwrap();
                        assert_eq!(s, "text");
                    }
                }
                t.join().unwrap();
                assert!(r.next().is_none());
                let _ = std::fs::remove_file(f);
            }
        }

        #[test]
        fn nobody_waits_for_a_tab_that_does_not_read() {
            let (l, r) = pair(false);
            let t = std::time::Instant::now();
            for _ in 0..100 {
                assert!(l.send(say(b"x"), Some(Arc::new(vec![0; 100_000])), None, false));
            }
            assert!(t.elapsed().as_millis() < 1000);
            drop(r);
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(!l.send(say(b"x"), None, None, false));
        }

        #[test]
        fn nonsense_ends_it() {
            let (l, mut r) = pair(true);
            // Longer than allowed.
            send(l.fd.as_raw_fd(), [&[0xff; 20], &[]], None, true).unwrap();
            assert!(r.next().is_none());
            let (l, mut r) = pair(true);
            // Says that there is a file.
            send(l.fd.as_raw_fd(), [&[1, 0, 0, 0, 0, 0, 0, 0, 1, 5], &[]], None, true).unwrap();
            assert!(r.next().is_none());
        }

        /// Descriptors that nobody takes would stay open for good.
        #[test]
        fn files_are_not_left_open() {
            #[repr(C, align(8))]
            struct Extra<const N: usize>(usize, c_int, c_int, [RawFd; N]);
            fn give<const N: usize>(to: RawFd, fd: RawFd) {
                let mut b = [&[1u8, 0, 0, 0, 0, 0, 0, 0, 1, 5][..], &[]].map(|b| Part(b.as_ptr() as *mut u8, b.len()));
                let mut x = Extra(16 + 4 * N, RIGHTS.0, RIGHTS.1, [fd; N]);
                let m = Message { name: std::ptr::null_mut(), name_len: 0, parts: b.as_mut_ptr(), n: 2, extra: (&mut x as *mut Extra<N>).cast(), extra_len: size_of::<Extra<N>>(), flags: 0 };
                // SAFETY: laid out like what the kernel expects, and only read.
                assert_eq!(unsafe { sendmsg(to, &m, 0) }, 10);
            }
            for n in [1, 2, 9] {
                let (l, mut r) = pair(true);
                let (mut a, b) = UnixStream::pair().unwrap();
                let to = l.fd.as_raw_fd();
                match n {
                    1 => give::<1>(to, b.as_raw_fd()),
                    2 => give::<2>(to, b.as_raw_fd()),
                    _ => give::<9>(to, b.as_raw_fd()),
                }
                drop(b);
                assert_eq!(r.next().is_some(), n == 1);
                a.set_read_timeout(Some(std::time::Duration::from_millis(100))).unwrap();
                // The other end is closed as soon as nobody has it.
                assert!(a.read(&mut [0; 1]).is_ok_and(|n| n == 0), "{n}");
            }
        }
    }

}
#[cfg(target_os = "linux")]
pub use imp::*;

/// Elsewhere tabs run on threads and no lines pass open files between processes. These types keep the
/// same shape for code that also builds in process mode, and never carry anything.
#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use crate::apart::OwnedFd;
    use std::sync::Arc;

    pub fn wipe(b: &mut [u8]) {
        b.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
    }

    pub struct Line;
    impl Line {
        pub fn new(_fd: OwnedFd, _patient: bool) -> Arc<Line> {
            Arc::new(Line)
        }
        pub fn message() -> Vec<u8> {
            vec![0; 9]
        }
        pub fn send(&self, _b: Vec<u8>, _tail: Option<Arc<Vec<u8>>>, _fd: Option<OwnedFd>, _secret: bool) -> bool {
            false
        }
        pub fn send_long(&self, b: Vec<u8>, tail: Option<Arc<Vec<u8>>>, fd: Option<OwnedFd>, secret: bool) -> bool {
            self.send(b, tail, fd, secret)
        }
        pub fn close(&self) {}
        pub fn full(&self) -> bool {
            false
        }
        /// So much waits that whatever may get lost should.
        pub fn behind(&self) -> bool {
            false
        }
        pub fn reader(self: &Arc<Self>) -> Reader {
            Reader
        }
        pub fn flush(&self, _ms: i32) {}
    }

    pub struct Reader;
    impl Reader {
        pub fn next(&mut self) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedFd>)> {
            None
        }
        pub fn next_or(&mut self, _f: impl FnOnce(&[u8], usize) -> Option<Box<dyn FnMut(&[u8])>>) -> Option<(Vec<u8>, Vec<u8>, Option<OwnedFd>)> {
            None
        }
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
pub use imp::*;
#[cfg(windows)]
pub use super::pipe::*;

/// What one end of a line is made of.
#[cfg(not(windows))]
pub type End = super::OwnedFd;
