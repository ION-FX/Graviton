//! Locks the browser in, with what Linux offers to every program: Landlock for files and sockets, and a
//! seccomp filter for system calls. A bug that lets a page run its own machine code then does not give
//! it the files of the user, or a way to start programs. What the browser still needs from outside, a
//! second process does, see `shell/helper.rs`.
//!
//! On Windows, only tabs are locked in, see `apart/cage.rs`.
#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_int, c_long, c_ulong};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    extern "C" {
        fn syscall(n: c_long, ...) -> c_long;
        fn prctl(what: c_int, ...) -> c_int;
    }

    /// What came of it: the version of Landlock and nothing, or why it does not work.
    pub struct State {
        files: Result<i32, String>,
        calls: Result<(), String>,
    }
    static STATE: OnceLock<State> = OnceLock::new();

    /// One line for people.
    pub fn state() -> String {
        let Some(s) = STATE.get() else { return "Not locked in: it was started with --unlocked".into() };
        match (&s.files, &s.calls) {
            // Before that version, Landlock does not say which sockets of other programs may be used, and the desktop
            // has some that start programs for whoever asks. A tab has no sockets at all.
            (Ok(v), Ok(())) if *v < 9 => format!("Locked in by Linux: a web page that finds a bug still cannot read your files, start programs, or get at the logins of other sites. This Linux has version {v} of Landlock: only from version 9 on is the browser around the tabs also kept from the other services of your desktop"),
            (Ok(_), Ok(())) => "Locked in by Linux: a web page that finds a bug still cannot read your files, start programs, or get at the logins of other sites".into(),
            (Err(e), _) => format!("Not locked in, your files are only protected by Graviton itself: {e}"),
            (_, Err(e)) => format!("Partly locked in: {e}"),
        }
    }
    /// The same for reports.
    pub fn brief() -> String {
        let Some(s) = STATE.get() else { return "no".into() };
        let files = s.files.as_ref().map_or_else(|e| e.clone(), |v| format!("Landlock {v}"));
        format!("{files}, {}", s.calls.as_ref().map_or_else(|e| e.as_str(), |()| "system calls"))
    }

    fn last(n: c_long) -> std::io::Result<c_long> {
        if n < 0 { Err(std::io::Error::last_os_error()) } else { Ok(n) }
    }

    // ---------------------------------------------------------------- files

    // Numbers of the calls, the same on every kind of processor.
    const CREATE_RULESET: c_long = 444;
    const ADD_RULE: c_long = 445;
    const RESTRICT_SELF: c_long = 446;

    const WRITE_FILE: u64 = 1 << 1;
    const READ_FILE: u64 = 1 << 2;
    const READ_DIR: u64 = 1 << 3;
    const REMOVE_DIR: u64 = 1 << 4;
    const REMOVE_FILE: u64 = 1 << 5;
    const MAKE_DIR: u64 = 1 << 7;
    const MAKE_REG: u64 = 1 << 8;
    const REFER: u64 = 1 << 13;
    const TRUNCATE: u64 = 1 << 14;
    const IOCTL_DEV: u64 = 1 << 15;
    const RESOLVE_UNIX: u64 = 1 << 16;
    /// What applies to a file; a rule for one may contain nothing else.
    const OF_FILES: u64 = 1 | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV | RESOLVE_UNIX;

    const READ: u64 = READ_FILE | READ_DIR;
    /// Nothing that is written there can be started: that right is never given.
    const WRITE: u64 = READ | WRITE_FILE | TRUNCATE | REMOVE_DIR | REMOVE_FILE | MAKE_DIR | MAKE_REG | REFER;
    const DEVICE: u64 = READ | WRITE_FILE | TRUNCATE | IOCTL_DEV;

    /// Folders beyond those that every program needs.
    #[derive(Default)]
    pub struct Rooms {
        pub write: Vec<PathBuf>,
        pub read: Vec<PathBuf>,
    }

    fn home() -> PathBuf {
        std::env::var_os("HOME").unwrap_or_default().into()
    }
    fn from_env(name: &str, or: PathBuf) -> PathBuf {
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or(or)
    }

    /// What the process of a tab needs: libraries for videos, fonts and time zones, to read.
    fn rules_of_tab() -> Vec<(PathBuf, u64)> {
        let mut l: Vec<(PathBuf, u64)> = vec![];
        let mut add = |how: u64, of: &[&str]| l.extend(of.iter().map(|p| (PathBuf::from(p), how)));
        add(READ, &["/usr", "/lib", "/lib64", "/lib32", "/nix/store", "/gnu/store", "/run/current-system", "/sys/devices/system/cpu"]);
        add(READ_FILE, &["/etc/ld.so.cache", "/etc/localtime", "/etc/timezone", "/etc/os-release", "/dev/urandom"]);
        add(DEVICE, &["/dev/null"]);
        let home = home();
        l.extend([home.join(".fonts"), from_env("XDG_DATA_HOME", home.join(".local/share")).join("fonts"), home.join(".local/share/fonts")].map(|p| (p, READ)));
        l.extend(std::env::var_os("LD_LIBRARY_PATH").iter().flat_map(std::env::split_paths).filter(|p| p.is_absolute()).map(|p| (p, READ)));
        l.extend(crate::media::av::ours_at().map(|p| (p.into(), READ_FILE)));
        l
    }

    /// Everything that may be used, and how.
    fn rules(r: &Rooms) -> Vec<(PathBuf, u64)> {
        let mut l: Vec<(PathBuf, u64)> = vec![];
        let mut add = |how: u64, of: &[&str]| l.extend(of.iter().map(|p| (PathBuf::from(p), how)));
        // Libraries, fonts, time zones, settings of the system. The last three lines are where the name
        // servers of the network are noted.
        add(READ, &["/usr", "/lib", "/lib64", "/lib32", "/etc", "/nix/store", "/gnu/store", "/run/current-system"]);
        add(READ, &["/proc", "/sys/devices/system", "/sys/fs/cgroup"]);
        add(READ | RESOLVE_UNIX, &["/run/systemd/resolve", "/run/nscd", "/run/avahi-daemon"]);
        add(READ, &["/run/NetworkManager", "/run/resolvconf", "/run/connman", "/run/netconfig"]);
        // PipeWire asks there for its thread to be on time, or sound would crackle.
        add(RESOLVE_UNIX, &["/run/dbus/system_bus_socket"]);
        add(DEVICE, &["/dev/null", "/dev/zero", "/dev/full", "/dev/random", "/dev/urandom", "/dev/snd"]);
        let (home, run) = (home(), from_env("XDG_RUNTIME_DIR", "/nonexistent".into()));
        let (conf, data) = (from_env("XDG_CONFIG_HOME", home.join(".config")), from_env("XDG_DATA_HOME", home.join(".local/share")));
        for p in [".fonts", ".icons", ".asoundrc", ".pulse"] {
            l.push((home.join(p), READ));
        }
        l.extend([data.join("fonts"), data.join("icons"), conf.join("alsa"), conf.join("pipewire"), conf.join("pulse")].map(|p| (p, READ)));
        l.extend(crate::media::av::ours_at().map(|p| (p.into(), READ_FILE)));
        // Only the user can set these.
        let lists = ["XCURSOR_PATH", "LD_LIBRARY_PATH", "ALSA_CONFIG_PATH", "ALSA_CONFIG_DIR", "ALSA_PLUGIN_DIR", "PIPEWIRE_CONFIG_DIR", "PIPEWIRE_MODULE_DIR", "SPA_PLUGIN_DIR"].map(std::env::var_os);
        l.extend(lists.iter().flatten().flat_map(std::env::split_paths).filter(|p| p.is_absolute()).map(|p| (p, READ)));
        // Where sound goes.
        l.extend([run.join("pulse"), "/run/pulse".into()].map(|p| (p, READ | RESOLVE_UNIX)));
        l.push((from_env("PIPEWIRE_RUNTIME_DIR", run).join(std::env::var_os("PIPEWIRE_REMOTE").unwrap_or("pipewire-0".into())), RESOLVE_UNIX));
        let pulse = std::env::var("PULSE_SERVER").unwrap_or_default();
        l.extend(pulse.split(' ').filter_map(|s| s.rsplit_once("unix:")).map(|s| (s.1.into(), RESOLVE_UNIX)));
        if let Some(d) = Path::new("/etc/resolv.conf").canonicalize().ok().as_deref().and_then(Path::parent).filter(|d| d.components().count() > 2) {
            l.push((d.into(), READ));
        }
        l.extend(r.read.iter().map(|p| (p.clone(), READ)));
        l.extend(r.write.iter().map(|p| (p.clone(), WRITE)));
        l
    }

    fn files(rules: Vec<(PathBuf, u64)>) -> Result<i32, String> {
        // SAFETY: asks for the version, without a structure.
        let v = last(unsafe { syscall(CREATE_RULESET, 0usize, 0usize, 1u32) }).map_err(|e| match e.raw_os_error() {
            Some(38) => "this Linux is older than 5.13".into(),
            Some(95) => "Landlock is turned off in this Linux".to_string(),
            _ => format!("Landlock: {e}"),
        })? as i32;
        // What a kernel does not know must not be named.
        let known = |from: i32, bits: u64| if v >= from { bits } else { 0 };
        let handled = 0x1fff | known(2, REFER) | known(3, TRUNCATE) | known(5, IOCTL_DEV) | known(9, RESOLVE_UNIX);
        // No servers; no signals to other programs, no sockets of theirs that have no place in a folder.
        let attr = [handled, known(4, 1), known(6, 3)];
        let size = match v {
            ..=3 => 8usize,
            4 | 5 => 16,
            _ => 24,
        };
        let fail = |e: std::io::Error| format!("Landlock: {e}");
        // SAFETY: `attr` is laid out like the structure of that size; the descriptor is new.
        let set = unsafe { OwnedFd::from_raw_fd(last(syscall(CREATE_RULESET, attr.as_ptr(), size, 0u32)).map_err(fail)? as c_int) };
        const O_PATH: c_int = 0o10000000;
        for (p, how) in rules {
            // Many of them exist on some systems only.
            let Ok(f) = std::fs::File::options().read(true).custom_flags(O_PATH).open(&p) else { continue };
            let dir = f.metadata().is_ok_and(|m| m.is_dir());
            let how = how & handled & if dir { !0 } else { OF_FILES };
            if how == 0 {
                continue;
            }
            #[repr(C, packed)]
            struct Beneath(u64, i32);
            let b = Beneath(how, f.as_raw_fd());
            // SAFETY: a rule of kind 1 is described by this structure.
            let added = last(unsafe { syscall(ADD_RULE, set.as_raw_fd(), 1 as c_int, &b as *const Beneath, 0u32) });
            // Without a rule, less is allowed. To stop here would leave all files open instead.
            if let Err(e) = added {
                if crate::util::logs("lock") {
                    eprintln!("lock: nothing is allowed in {} ({e})", p.display());
                }
            }
        }
        // SAFETY: plain system call.
        last(unsafe { syscall(RESTRICT_SELF, set.as_raw_fd(), 0u32) }).map_err(fail)?;
        Ok(v)
    }

    // ---------------------------------------------------------------- system calls

    /// Calls that no part of a browser makes: starting programs, looking into other ones, the kernel's own
    /// store of keys, changing the system, and some that are known for their bugs. Landlock has no say in who
    /// may read a file of the user or when it was changed, so those are not set by name either.
    #[cfg(target_arch = "x86_64")]
    const NEVER: &[u32] = &[
        57, 58, 59, 322, // fork, vfork, execve, execveat
        76, // truncate, which Landlock knows since Linux 6.2 only
        90, 268, 452, 92, 94, 260, 132, 235, 261, 188, 189, 197, 198, 463, 466, // chmod, chown, utime, setxattr, removexattr and their kin, for a file by its name
        253, 294, 254, 255, 301, // inotify, fanotify
        101, 310, 311, 312, 279, 434, 438, 440, // ptrace, process_vm_readv, process_vm_writev, kcmp, move_pages, pidfd_open, pidfd_getfd, process_madvise
        62, 200, 129, 297, 424, // kill, tkill, rt_sigqueueinfo, rt_tgsigqueueinfo, pidfd_send_signal
        248, 249, 250, // add_key, request_key, keyctl
        321, 298, 323, 425, 426, 427, // bpf, perf_event_open, userfaultfd, io_uring_setup, io_uring_enter, io_uring_register
        155, 161, 165, 166, 272, 308, 428, 429, 430, 431, 432, 433, 442, // pivot_root, chroot, mount, umount2, unshare, setns, open_tree, move_mount, fsopen, fsconfig, fsmount, fspick, mount_setattr
        174, 175, 176, 177, 178, 313, 246, 320, // modules and other kernels
        163, 164, 167, 168, 169, 170, 171, 172, 173, 227, 305, 159, // acct, settimeofday, swapon, swapoff, reboot, sethostname, setdomainname, iopl, ioperm, clock_settime, clock_adjtime, adjtimex
        103, 134, 135, 136, 153, 154, 156, 179, 180, 212, 300, 303, 304, 443, // syslog, uselib, personality, ustat, vhangup, modify_ldt, _sysctl, quotactl, nfsservctl, lookup_dcookie, fanotify_init, name_to_handle_at, open_by_handle_at, quotactl_fd
    ];

    /// The process of a tab has even less to do with other programs: no connections, no memory that they
    /// have a name for, no changing of the properties of files.
    #[cfg(target_arch = "x86_64")]
    const NEVER_IN_TAB: &[u32] = &[
        41, 42, 43, 288, 49, 50, 53, // socket, connect, accept, accept4, bind, listen, socketpair
        29, 30, 31, 67, 64, 65, 66, 220, 68, 69, 70, 71, 240, 241, 242, 243, 244, 245, // shared memory, semaphores and messages by number and by name
        91, 93, 280, 190, 199, // fchmod, fchown, utimensat, fsetxattr, fremovexattr: the same for a file that is open
        191, 192, 194, 195, 464, 465, // getxattr, listxattr and their kin, for a file by its name
        142, 144, 203, 251, 256, 314, // sched_setparam, sched_setscheduler, sched_setaffinity, ioprio_set, migrate_pages, sched_setattr: also for others
    ];

    /// One step of a filter: what to do, where to go on if it is so and if not, and a number.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Op(u16, u8, u8, u32);

    #[cfg(target_arch = "x86_64")]
    fn filter(tab: bool) -> Vec<Op> {
        const LOAD: u16 = 0x20;
        const IS: u16 = 0x15;
        const FROM: u16 = 0x35;
        const HAS: u16 = 0x45;
        const AND: u16 = 0x54;
        const RET: u16 = 0x06;
        const ALLOW: Op = Op(RET, 0, 0, 0x7fff_0000);
        const STOP: Op = Op(RET, 0, 0, 0x8000_0000);
        let no = |errno: u32| Op(RET, 0, 0, 0x5_0000 | errno);
        const PERM: u32 = 1;
        // Only the 64-bit calls: the numbers of the others mean something else.
        let mut f = vec![Op(LOAD, 0, 0, 4), Op(IS, 1, 0, 0xc000_003e), STOP, Op(LOAD, 0, 0, 0), Op(FROM, 0, 1, 0x4000_0000), STOP];
        for n in NEVER.iter().chain(if tab { NEVER_IN_TAB } else { &[] }) {
            f.extend([Op(IS, 0, 1, *n), no(PERM)]);
        }
        if tab {
            // ioctl: there are no devices.
            f.extend([Op(IS, 0, 1, 16), no(25)]);
            // setpriority: only its own threads go last.
            f.extend([Op(IS, 0, 6, 141), Op(LOAD, 0, 0, 16), Op(IS, 0, 2, 0), Op(LOAD, 0, 0, 24), Op(IS, 1, 0, 0), no(PERM), ALLOW]);
            // prctl: it cannot outlive the helper.
            f.extend([Op(IS, 0, 4, 157), Op(LOAD, 0, 0, 16), Op(IS, 0, 1, 1), no(PERM), ALLOW]);
        } else {
            // utimensat: only without a name, for a file that is open. That is how the cache notes that an entry was used.
            f.extend([Op(IS, 0, 6, 280), Op(LOAD, 0, 0, 24), Op(IS, 0, 3, 0), Op(LOAD, 0, 0, 28), Op(IS, 0, 1, 0), ALLOW, no(PERM)]);
        }
        // clone3 and openat2 hide what they are for; without them, the C library uses clone and openat.
        f.extend([Op(IS, 0, 1, 435), no(38), Op(IS, 0, 1, 437), no(38)]);
        // open, openat: the fourth kind of access is neither to read nor to write, so that Landlock has no
        // objections, but before Linux 6.2 it can empty files. So can reading: a tab never empties a file, and the
        // browser only one that it opens to write.
        for (n, at) in [(2, 24), (257, 32)] {
            f.extend([Op(IS, 0, 8, n), Op(LOAD, 0, 0, at), Op(HAS, if tab { 4 } else { 0 }, 2, 0o1000), Op(AND, 0, 0, 3), Op(IS, 2, 0, 0), Op(AND, 0, 0, 3), Op(IS, 0, 1, 3), no(PERM), ALLOW]);
        }
        // prlimit64: only for itself. Others end when they have used up their time.
        f.extend([Op(IS, 0, 4, 302), Op(LOAD, 0, 0, 16), Op(IS, 1, 0, 0), no(PERM), ALLOW]);
        // fcntl: files can send any signal to anybody (F_SETOWN, F_SETSIG, F_SETOWN_EX).
        f.extend([Op(IS, 0, 6, 72), Op(LOAD, 0, 0, 24), Op(IS, 2, 0, 8), Op(IS, 1, 0, 10), Op(IS, 0, 1, 15), no(PERM), ALLOW]);
        // clone: threads, but no processes.
        f.extend([Op(IS, 0, 4, 56), Op(LOAD, 0, 0, 16), Op(HAS, 1, 0, 0x10000), no(PERM), ALLOW]);
        // tgkill: signals to itself.
        f.extend([Op(IS, 0, 4, 234), Op(LOAD, 0, 0, 16), Op(IS, 1, 0, std::process::id()), no(PERM), ALLOW]);
        // ioctl: not those that type into the terminal the browser was started from, or say who gets signals.
        f.extend([Op(IS, 0, 7, 16), Op(LOAD, 0, 0, 24), Op(IS, 3, 0, 0x5412), Op(IS, 2, 0, 0x541c), Op(IS, 1, 0, 0x8901), Op(IS, 0, 1, 0x8902), no(PERM), ALLOW]);
        // socket: local ones, the internet, and the kernel's list of networks.
        f.extend([Op(IS, 0, 7, 41), Op(LOAD, 0, 0, 16), Op(IS, 3, 0, 1), Op(IS, 2, 0, 2), Op(IS, 1, 0, 10), Op(IS, 0, 1, 16), ALLOW, no(97)]);
        f.push(ALLOW);
        f
    }

    fn calls(tab: bool) -> Result<(), String> {
        #[cfg(target_arch = "x86_64")]
        {
            let f = filter(tab);
            #[repr(C)]
            struct Program(u16, *const Op);
            let p = Program(f.len() as u16, f.as_ptr());
            // SAFETY: the kernel copies the program; 22 is PR_SET_SECCOMP, 2 a filter.
            last(unsafe { prctl(22, 2 as c_ulong, &p as *const Program) } as c_long).map(drop).map_err(|e| format!("system calls cannot be limited ({e})"))
        }
        #[cfg(not(target_arch = "x86_64"))]
        Err("system calls are not limited on this kind of processor".into())
    }

    /// Locks this process in for good. It counts for this thread and those that it starts, so it has to
    /// come before all others.
    pub fn lock(r: &Rooms) {
        close(rules(r), false);
    }
    /// The same for the process of a tab, which gets everything else from the browser.
    pub fn tab() {
        close(rules_of_tab(), true);
    }
    fn close(rules: Vec<(PathBuf, u64)>, tab: bool) {
        // SAFETY: 38 is PR_SET_NO_NEW_PRIVS: no program that is started can get more rights. Needed for both.
        unsafe { prctl(38, 1 as c_ulong, 0 as c_ulong, 0 as c_ulong, 0 as c_ulong) };
        let s = State { files: files(rules), calls: calls(tab) };
        if crate::util::logs("lock") {
            eprintln!("lock{}: {}, {}", if tab { " of a tab" } else { "" }, s.files.as_ref().map_or_else(|e| e.clone(), |v| format!("Landlock {v}")), s.calls.as_ref().map_or_else(|e| e.as_str(), |()| "system calls"));
        }
        let _ = STATE.set(s);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::process::{Command, Stdio};

        /// A process cannot take the lock off again, so what is behind it runs in one of its own.
        #[test]
        fn keeps_out() {
            let d = std::env::temp_dir().join(format!("graviton-lock-{}", std::process::id()));
            for p in ["mine", "yours"] {
                std::fs::create_dir_all(d.join(p)).unwrap();
                std::fs::write(d.join(p).join("a"), "text").unwrap();
            }
            // Like the bus of the desktop, which starts programs for everybody who asks.
            let _bus = std::os::unix::net::UnixListener::bind(d.join("yours/bus")).unwrap();
            let run = |test: &str, var: &str| {
                let mut c = Command::new(std::env::current_exe().unwrap());
                c.args(["--exact", test, "--nocapture", "--test-threads=1"]).env(var, &d);
                let o = c.stdin(Stdio::null()).output().unwrap();
                assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            };
            run("lock::tests::inside_a_tab", "GRAVITON_LOCK_TAB");
            run("lock::tests::inside", "GRAVITON_LOCK_TEST");
            std::fs::remove_dir_all(&d).unwrap();
        }

        #[test]
        fn inside_a_tab() {
            let Some(d) = std::env::var_os("GRAVITON_LOCK_TAB").map(PathBuf::from) else { return };
            tab();
            let s = STATE.get().unwrap();
            let no = |e: std::io::Result<()>, what: &str| assert!(e.is_err(), "{what}");
            if s.files.is_ok() {
                for p in [d.join("mine/a"), "/etc/passwd".into(), "/proc/self/status".into(), "/proc/self/maps".into(), "/sys/class/net".into(), home().join(".bashrc")] {
                    no(std::fs::File::open(&p).map(drop), &p.display().to_string());
                }
                no(std::fs::write(d.join("mine/b"), "x"), "create");
                no(std::fs::remove_file(d.join("mine/a")), "remove");
                no(std::fs::read_dir("/").map(drop), "list");
                std::fs::read_dir("/usr/lib").unwrap();
                std::fs::read_to_string("/etc/os-release").unwrap();
                std::io::Write::write_all(&mut std::fs::File::options().write(true).open("/dev/null").unwrap(), b"x").unwrap();
            }
            if s.calls.is_ok() {
                no(Command::new("true").status().map(drop), "start");
                no(std::net::UdpSocket::bind("127.0.0.1:0").map(drop), "bind");
                no(std::net::TcpStream::connect("127.0.0.1:1").map(drop), "connect");
                no(std::os::unix::net::UnixStream::pair().map(drop), "pair");
                // SAFETY: plain system calls.
                unsafe {
                    assert_eq!(syscall(29, 0, 4096, 0o1600), -1, "shared memory");
                    assert_eq!(syscall(16, 1, 0x5413, 0), -1, "ioctl");
                    assert_eq!(syscall(62, std::process::id(), 0), -1, "signal");
                }
                leaves_others_alone();
                // SAFETY: plain system calls.
                unsafe {
                    assert_eq!(syscall(141, 2, 0, 0), -1, "how soon others are served");
                    assert_eq!(syscall(141, 0, 0, 10), 0, "waits itself");
                    assert_eq!(prctl(1, 0 as c_ulong), -1, "lives longer than the browser");
                    let s = c"/usr/share/graviton-is-not-there".as_ptr();
                    assert_eq!((syscall(257, -100, s, 0o1000), *errno()), (-1, 1), "opens to empty");
                }
            }
            // What a page needs: threads, memory for pictures, and machine code.
            assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
            let (m, fd) = crate::apart::shared::Map::new(4096).unwrap();
            // SAFETY: there is room for it.
            unsafe { *m.place::<u8>() = 7 };
            let m = crate::apart::shared::Map::open(fd, false).unwrap();
            // SAFETY: the same memory.
            assert_eq!(unsafe { *m.place::<u8>() }, 7);
            // SAFETY: new memory that is only looked at.
            unsafe { assert!(syscall(9, 0, 4096, 7, 0x22, -1, 0) > 0, "machine code") };
        }

        unsafe extern "C" {
            fn __errno_location() -> *mut c_int;
            fn getppid() -> c_int;
        }
        unsafe fn errno() -> *mut c_int {
            __errno_location()
        }
        /// Other programs of the same user can be stopped in more ways than with a signal, and files be emptied
        /// without writing to them.
        fn leaves_others_alone() {
            // SAFETY: plain system calls; what is allowed changes nothing.
            unsafe {
                let up = getppid();
                let (mut old, mut own) = ([0u64; 2], [0u64; 2]);
                assert_eq!(syscall(302, 0, 7, 0usize, &mut own), 0, "own limits");
                assert_eq!(syscall(302, up, 7, 0usize, &mut old), -1, "limits of others");
                let (a, _b) = pipe();
                assert_eq!(syscall(72, a, 1, 0), 1, "flags");
                for (what, v) in [(8, up as i64), (10, 9), (15, [1, up].as_ptr() as i64)] {
                    assert_eq!(syscall(72, a, what, v), -1, "signals for others, {what}");
                }
                let s = c"/usr/share/graviton-is-not-there".as_ptr();
                for (what, r) in [("truncate", syscall(76, s, 0usize)), ("open", syscall(2, s, 0o1003)), ("openat", syscall(257, -100, s, 0o1003))] {
                    assert_eq!((r, *errno()), (-1, 1), "{what}");
                }
                // Nor emptied by reading, or changed in who may read them and when they were written.
                for (what, r) in [("open to empty", syscall(2, s, 0o1000)), ("openat to empty", syscall(257, -100, s, 0o1000)), ("chmod", syscall(90, s, 0o600)), ("utimensat", syscall(280, -100, s, 0usize, 0))] {
                    assert_eq!((r, *errno()), (-1, 1), "{what}");
                }
                assert_eq!((syscall(437, -100, s, [0u64; 3].as_ptr(), 24usize), *errno()), (-1, 38), "openat2");
            }
        }
        unsafe fn pipe() -> (c_int, c_int) {
            let mut f = [0; 2];
            // Closes with the process.
            assert_eq!(syscall(293, f.as_mut_ptr(), 0o2000000), 0);
            (f[0], f[1])
        }

        #[test]
        fn inside() {
            let Some(d) = std::env::var_os("GRAVITON_LOCK_TEST").map(PathBuf::from) else { return };
            let (mine, yours) = (d.join("mine"), d.join("yours"));
            lock(&Rooms { write: vec![mine.clone()], read: vec![] });
            let s = STATE.get().unwrap();
            let no = |e: std::io::Result<()>, what: &str| assert!(matches!(e.as_ref().map_err(|e| e.raw_os_error()), Err(Some(1 | 13))), "{what}: {e:?}");
            if let Err(e) = &s.files {
                // Nothing to test on such a system.
                eprintln!("{e}");
            } else {
                std::fs::write(mine.join("b"), "x").unwrap();
                std::fs::rename(mine.join("b"), mine.join("a")).unwrap();
                assert_eq!(std::fs::read_to_string(mine.join("a")).unwrap(), "x");
                no(std::fs::read(yours.join("a")).map(drop), "read");
                no(std::fs::write(yours.join("a"), "x"), "write");
                no(std::fs::write(yours.join("b"), "x"), "create");
                no(std::fs::remove_file(yours.join("a")), "remove");
                no(std::fs::read_dir(&yours).map(drop), "list");
                no(std::fs::read(yours.join("../yours/a")).map(drop), "around");
                std::os::unix::fs::symlink(yours.join("a"), mine.join("l")).unwrap_err();
                if s.files.as_ref().is_ok_and(|v| *v >= 9) {
                    no(std::os::unix::net::UnixStream::connect(yours.join("bus")).map(drop), "connect");
                }
                std::fs::read_to_string("/etc/os-release").unwrap();
                std::fs::write("/dev/null", "x").unwrap();
            }
            if s.calls.is_ok() {
                no(Command::new("true").status().map(drop), "start");
                // SAFETY: plain system calls. The last one would send nothing.
                unsafe {
                    assert_eq!(syscall(101, 16, 1, 0, 0), -1, "ptrace");
                    assert_eq!(syscall(57), -1, "fork");
                    assert_eq!(syscall(41, 17, 3, 0), -1, "packets");
                    assert_eq!(syscall(234, 1, 1, 0), -1, "signal");
                    assert_eq!(syscall(234, std::process::id(), syscall(186), 0), 0, "signal to itself");
                }
                leaves_others_alone();
                // What the cache does with an entry that was used.
                std::fs::File::open(mine.join("a")).and_then(|f| f.set_modified(std::time::SystemTime::now())).unwrap();
            }
            assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
            drop(std::net::UdpSocket::bind("127.0.0.1:0").unwrap());
        }
    }

}
#[cfg(target_os = "linux")]
pub use imp::*;

/// Other systems have no Landlock or seccomp. On Windows, tabs are locked in from outside when their process starts.
/// Elsewhere they run on threads without a sandbox. The settings page and crash reports say what there is.
#[cfg(not(target_os = "linux"))]
mod fallback {
    use std::path::PathBuf;

    #[allow(dead_code)] // the same as on Linux for those who fill it
    #[derive(Default)]
    pub struct Rooms {
        pub write: Vec<PathBuf>,
        pub read: Vec<PathBuf>,
    }

    pub fn state() -> String {
        #[cfg(windows)]
        return crate::apart::cage::state();
        #[cfg(not(windows))]
        "Not locked in: this system has no Landlock sandbox, and tabs run on threads in the browser process".into()
    }
    pub fn brief() -> String {
        #[cfg(windows)]
        return crate::apart::cage::brief();
        #[cfg(not(windows))]
        "no".into()
    }
    pub fn lock(_r: &Rooms) {}
    pub fn tab() {}
}
#[cfg(not(target_os = "linux"))]
pub use fallback::*;
