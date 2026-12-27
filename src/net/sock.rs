//! TCP connections that wait for a limited time. Elsewhere the system does all of that. On Windows, a
//! call that waits too long says something else than on Linux, and what it has sent or received by then
//! may be lost. There, the sockets never wait themselves, but are asked first whether they are ready.
use std::io;
use std::net::TcpStream;

#[cfg(unix)]
pub type Sock = TcpStream;

/// A connection for reading and writing from different threads.
#[cfg(unix)]
pub fn sock(s: TcpStream) -> io::Result<Sock> {
    Ok(s)
}
#[cfg(windows)]
pub use os::{sock, Sock};

/// What to wait for, and what may have happened. The numbers are not the same on all systems.
pub const READ: i16 = if cfg!(windows) { 0x300 } else { 1 };
pub const WRITE: i16 = if cfg!(windows) { 0x10 } else { 4 };

#[repr(C)]
pub struct Poll {
    #[cfg(unix)]
    pub fd: std::os::fd::RawFd,
    #[cfg(windows)]
    pub fd: std::os::windows::io::RawSocket,
    pub events: i16,
    pub revents: i16,
}
/// Waits until something happens on one of them, for so many milliseconds or, with -1, for ever.
pub fn poll(l: &mut [Poll], ms: i32) -> i32 {
    #[cfg(unix)]
    {
        // The number of entries has another type on a Mac.
        #[cfg(target_os = "linux")]
        type Count = std::ffi::c_ulong;
        #[cfg(not(target_os = "linux"))]
        type Count = std::ffi::c_uint;
        extern "C" {
            fn poll(fds: *mut Poll, n: Count, ms: i32) -> i32;
        }
        // SAFETY: the list is as long as it says.
        unsafe { poll(l.as_mut_ptr(), l.len() as Count, ms) }
    }
    #[cfg(windows)]
    {
        #[link(name = "ws2_32")]
        extern "system" {
            fn WSAPoll(fds: *mut Poll, n: u32, ms: i32) -> i32;
        }
        // SAFETY: the list is as long as it says.
        unsafe { WSAPoll(l.as_mut_ptr(), l.len() as u32, ms) }
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::io::{ErrorKind, Read, Write};
    use std::net::Shutdown;
    use std::os::windows::io::{AsRawSocket, RawSocket};
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
    use std::time::{Duration, Instant};

    pub struct Sock {
        s: TcpStream,
        /// How long to wait in milliseconds, or -1.
        read: AtomicI32,
        write: AtomicI32,
        /// Does not wait at all.
        never: AtomicBool,
    }
    pub fn sock(s: TcpStream) -> io::Result<Sock> {
        s.set_nonblocking(true)?;
        Ok(Sock { s, read: (-1).into(), write: (-1).into(), never: false.into() })
    }
    fn millis(d: Option<Duration>) -> i32 {
        d.map_or(-1, |d| d.as_millis().clamp(1, i32::MAX as u128) as i32)
    }
    impl Sock {
        pub fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
            self.read.store(millis(d), Relaxed);
            Ok(())
        }
        pub fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()> {
            self.write.store(millis(d), Relaxed);
            Ok(())
        }
        pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
            self.never.store(on, Relaxed);
            Ok(())
        }
        pub fn set_nodelay(&self, on: bool) -> io::Result<()> {
            self.s.set_nodelay(on)
        }
        pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
            self.s.shutdown(how)
        }
        /// Does it once the socket is ready. Says like Linux that it would have to wait longer.
        fn when<T>(&self, events: i16, ms: &AtomicI32, mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
            let since = Instant::now();
            loop {
                match f() {
                    Err(e) if e.kind() == ErrorKind::WouldBlock && !self.never.load(Relaxed) => {
                        let left = match ms.load(Relaxed) {
                            -1 => -1,
                            ms => ms.saturating_sub(since.elapsed().as_millis().min(i32::MAX as u128) as i32).max(0),
                        };
                        let mut l = [Poll { fd: self.s.as_raw_socket(), events, revents: 0 }];
                        match poll(&mut l, left) {
                            0 => return Err(e),
                            -1 => return Err(io::Error::last_os_error()),
                            _ => {}
                        }
                    }
                    r => return r,
                }
            }
        }
    }
    impl Read for &Sock {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.when(READ, &self.read, || (&self.s).read(b))
        }
    }
    impl Write for &Sock {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.when(WRITE, &self.write, || (&self.s).write(b))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Read for Sock {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            (&*self).read(b)
        }
    }
    impl Write for Sock {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            (&*self).write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl AsRawSocket for Sock {
        fn as_raw_socket(&self) -> RawSocket {
            self.s.as_raw_socket()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    /// Who waits in vain hears so in time, and nothing gets lost: neither what comes later, nor a part of
    /// what the other side does not take.
    #[test]
    fn waiting() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut s = sock(TcpStream::connect(l.local_addr().unwrap()).unwrap()).unwrap();
        let mut other = l.accept().unwrap().0;
        s.set_read_timeout(Some(Duration::from_millis(80))).unwrap();
        s.set_write_timeout(Some(Duration::from_millis(80))).unwrap();
        let (t, mut b) = (Instant::now(), [0; 9]);
        assert_eq!(s.read(&mut b).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(t.elapsed() >= Duration::from_millis(60) && t.elapsed() < Duration::from_secs(5));
        other.write_all(b"later").unwrap();
        assert_eq!((s.read(&mut b).unwrap(), &b[..5]), (5, &b"later"[..]));
        let (mut sent, piece) = (vec![], (0..50_021u32).map(|i| (i % 251) as u8).collect::<Vec<_>>());
        let e = loop {
            match s.write(&piece) {
                Ok(n) => sent.extend_from_slice(&piece[..n]),
                Err(e) => break e,
            }
        };
        assert!(e.kind() == ErrorKind::WouldBlock && !sent.is_empty(), "{e:?}");
        let t = std::thread::spawn(move || {
            let mut l = vec![];
            other.read_to_end(&mut l).unwrap();
            l
        });
        let n = loop {
            match s.write(b"end") {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                r => break r.unwrap(),
            }
        };
        drop(s);
        sent.extend_from_slice(&b"end"[..n]);
        assert!(t.join().unwrap() == sent);
        // One that never waits.
        let s = sock(TcpStream::connect(l.local_addr().unwrap()).unwrap()).unwrap();
        s.set_nonblocking(true).unwrap();
        assert_eq!((&s).read(&mut b).unwrap_err().kind(), ErrorKind::WouldBlock);
    }
}
