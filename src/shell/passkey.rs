//! Passkeys (WebAuthn). The browser puts down who has asked for what, and has the system ask the user: Windows shows its
//! own dialog, which also knows security keys and phones. There is nothing like that on Linux, where pages hear that there
//! is no passkey.
use super::*;
use crate::page::js::base64;
use crate::page::passkey::{owns, Passkey};

/// So soon after the user has done something in a page it may ask again.
const SOON: Duration = Duration::from_secs(60);

/// The one question that can be there.
struct Now {
    no: u32,
    tab: u32,
    ticket: u32,
    stop: Stop,
}
#[derive(Default)]
pub struct Keys {
    now: Option<Now>,
    next: u32,
    /// Tabs whose user has just said no. They need a click before the next question.
    refused: Vec<u32>,
}

/// What tells the system that nobody waits any more.
#[cfg(windows)]
type Stop = win::Stop;
#[cfg(not(windows))]
type Stop = ();

/// Nobody hears why, as that would say what this user has.
const NO: &str = "error NotAllowedError";

/// For addresses, without what fills it up.
pub fn b64(b: &[u8]) -> String {
    if b.is_empty() { "-".into() } else { base64(b).trim_end_matches('=').replace('+', "-").replace('/', "_") }
}
/// What is signed along: who has asked. A page has no say in it but for the challenge.
pub fn client_data(k: &Passkey, origin: &str) -> String {
    let mut o = String::new();
    let _ = json::quote(origin, &mut o);
    let (what, c) = (if k.make { "create" } else { "get" }, if k.challenge.is_empty() { String::new() } else { b64(&k.challenge) });
    format!("{{\"type\":\"webauthn.{what}\",\"challenge\":\"{c}\",\"origin\":{o},\"crossOrigin\":false}}")
}
/// An attestation that says nothing about what has made it.
fn plain(auth: &[u8]) -> Vec<u8> {
    let mut o = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x59".to_vec();
    o.extend((auth.len() as u16).to_be_bytes());
    o.extend(auth);
    o
}

impl Browser {
    /// Whether this computer can make sure by itself that it is the user, and how new the system's part is.
    pub(super) fn wish_keys(&self, id: u32, ticket: u32) {
        #[cfg(windows)]
        let (own, how) = if self.headless { (false, 0) } else { win::able() };
        #[cfg(not(windows))]
        let (own, how) = (false, 0);
        self.wished(id, ticket, &format!("keys {} {how}", own as u8));
    }
    pub(super) fn wish_key(&mut self, id: u32, ticket: u32, origin: &str, k: Box<Passkey>) {
        let used = self.get(id).is_some_and(|t| t.told.used().is_some_and(|u| u.elapsed() < SOON));
        if used {
            self.keys.refused.retain(|t| *t != id);
        }
        let there = id == self.active && self.focused && self.get(id).is_some_and(|t| t.coming.is_none());
        if !there || self.keys.now.is_some() || self.keys.refused.contains(&id) || !Url::parse(origin).is_some_and(|u| owns(&u, &k.rp)) {
            return self.wished(id, ticket, NO);
        }
        let no = self.keys.next.wrapping_add(1);
        self.keys.next = no;
        let tx = self.tx.clone();
        match begin(&*self.win, origin.into(), k, move |got| drop(tx.send(Ev::Key(no, got)))) {
            Some(stop) => self.keys.now = Some(Now { no, tab: id, ticket, stop }),
            None => self.wished(id, ticket, NO),
        }
    }
    /// The system is done with it.
    pub(super) fn had_key(&mut self, no: u32, got: &str) {
        if let Some(n) = self.keys.now.take_if(|n| n.no == no) {
            if got.starts_with("error") {
                self.keys.refused.push(n.tab);
            }
            self.wished(n.tab, n.ticket, got);
        }
    }
    /// The page does not want it any more, or is not there. True if it was one of these.
    pub(super) fn end_key(&mut self, tab: u32, ticket: Option<u32>) -> bool {
        // The next question can only come when the system's dialog has gone.
        let Some(n) = self.keys.now.as_ref().filter(|n| n.tab == tab && ticket.is_none_or(|t| t == n.ticket)) else { return false };
        #[cfg(windows)]
        n.stop.stop();
        #[cfg(not(windows))]
        let () = n.stop;
        true
    }
}
#[cfg(windows)]
fn begin(w: &dyn Window, origin: String, k: Box<Passkey>, done: impl FnOnce(String) + Send + 'static) -> Option<Stop> {
    win::begin(w.handle(), origin, k, done)
}
#[cfg(not(windows))]
fn begin(_: &dyn Window, _: String, _: Box<Passkey>, _: impl FnOnce(String) + Send + 'static) -> Option<Stop> {
    None
}

/// `webauthn.dll`, which is there since Windows 10 1903.
#[cfg(windows)]
pub mod win {
    use super::super::choose::wide;
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    type P = *mut c_void;
    type W = *const u16;
    type Hr = i32;
    /// `GUID`
    #[repr(C)]
    #[derive(Clone, Copy, Default, PartialEq, Debug)]
    pub struct Stop([u32; 4]);

    #[repr(C)]
    struct Site {
        version: u32,
        id: W,
        name: W,
        icon: W,
    }
    #[repr(C)]
    struct User {
        version: u32,
        len: u32,
        id: *const u8,
        name: W,
        icon: W,
        shown: W,
    }
    #[repr(C)]
    struct Client {
        version: u32,
        len: u32,
        data: *const u8,
        hash: W,
    }
    #[repr(C)]
    struct Alg {
        version: u32,
        kind: W,
        alg: i32,
    }
    #[repr(C)]
    struct Many {
        n: u32,
        list: *const c_void,
    }
    #[repr(C)]
    struct Cred {
        version: u32,
        len: u32,
        id: *const u8,
        kind: W,
        by: u32,
    }
    /// `WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS`, up to its fourth version.
    #[repr(C)]
    struct MakeHow {
        version: u32,
        timeout: u32,
        creds: Many,
        extensions: Many,
        attach: u32,
        resident: i32,
        verify: u32,
        attest: u32,
        flags: u32,
        stop: *const Stop,
        list: *const Many,
        enterprise: u32,
        blob: u32,
        prefer_resident: i32,
    }
    /// `WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS`, the same way.
    #[repr(C)]
    struct GetHow {
        version: u32,
        timeout: u32,
        creds: Many,
        extensions: Many,
        attach: u32,
        verify: u32,
        flags: u32,
        app: W,
        app_used: *mut i32,
        stop: *const Stop,
        list: *const Many,
    }
    /// `WEBAUTHN_CREDENTIAL_ATTESTATION`, which can be longer or shorter by its version.
    #[repr(C)]
    struct Made {
        version: u32,
        format: W,
        auth_len: u32,
        auth: *const u8,
        proof_len: u32,
        proof: *const u8,
        kind: u32,
        decoded: P,
        all_len: u32,
        all: *const u8,
        id_len: u32,
        id: *const u8,
        extensions: Many,
        by: u32,
        enterprise: i32,
        blob: i32,
        resident: i32,
    }
    /// `WEBAUTHN_ASSERTION`
    #[repr(C)]
    struct Signed {
        version: u32,
        auth_len: u32,
        auth: *const u8,
        sign_len: u32,
        sign: *const u8,
        cred: Cred2,
        user_len: u32,
        user: *const u8,
        extensions: Many,
        blob_len: u32,
        blob: *const u8,
        blob_status: u32,
        secret: P,
        by: u32,
    }
    #[repr(C)]
    struct Cred2 {
        version: u32,
        len: u32,
        id: *const u8,
        kind: W,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: W, file: P, flags: u32) -> P;
        fn GetProcAddress(lib: P, name: *const u8) -> P;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> P;
    }
    struct Dll {
        version: u32,
        able: unsafe extern "system" fn(*mut i32) -> Hr,
        make: unsafe extern "system" fn(P, *const Site, *const User, *const Many, *const Client, *const MakeHow, *mut *mut Made) -> Hr,
        get: unsafe extern "system" fn(P, W, *const Client, *const GetHow, *mut *mut Signed) -> Hr,
        free_made: unsafe extern "system" fn(*mut Made),
        free_signed: unsafe extern "system" fn(*mut Signed),
        new_stop: unsafe extern "system" fn(*mut Stop) -> Hr,
        stop: unsafe extern "system" fn(*const Stop) -> Hr,
        name: unsafe extern "system" fn(Hr) -> W,
    }
    fn dll() -> Option<&'static Dll> {
        static DLL: OnceLock<Option<Dll>> = OnceLock::new();
        DLL.get_or_init(|| {
            const SYSTEM_ONLY: u32 = 0x800;
            // SAFETY: only the one of Windows itself, whose functions have these types (`webauthn.h`).
            unsafe {
                let l = LoadLibraryExW(wide("webauthn.dll").as_ptr(), null_mut(), SYSTEM_ONLY);
                if l.is_null() {
                    return None;
                }
                macro_rules! f {
                    ($n:literal) => {{
                        let p = GetProcAddress(l, concat!($n, "\0").as_ptr());
                        if p.is_null() {
                            return None;
                        }
                        std::mem::transmute(p)
                    }};
                }
                let version: unsafe extern "system" fn() -> u32 = f!("WebAuthNGetApiVersionNumber");
                Some(Dll {
                    version: version(),
                    able: f!("WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable"),
                    make: f!("WebAuthNAuthenticatorMakeCredential"),
                    get: f!("WebAuthNAuthenticatorGetAssertion"),
                    free_made: f!("WebAuthNFreeCredentialAttestation"),
                    free_signed: f!("WebAuthNFreeAssertion"),
                    new_stop: f!("WebAuthNGetCancellationId"),
                    stop: f!("WebAuthNCancelCurrentOperation"),
                    name: f!("WebAuthNGetErrorName"),
                })
            }
        })
        .as_ref()
    }
    impl Stop {
        fn new(d: &Dll) -> Option<Stop> {
            let mut s = Stop::default();
            // SAFETY: room for one.
            (unsafe { (d.new_stop)(&mut s) } >= 0).then_some(s)
        }
        pub fn stop(&self) {
            if let Some(d) = dll() {
                // SAFETY: only reads it. Nothing happens if that one is over.
                unsafe { (d.stop)(self) };
            }
        }
    }
    pub fn able() -> (bool, u32) {
        let mut b = 0;
        // SAFETY: room for the answer.
        dll().map_or((false, 0), |d| (unsafe { (d.able)(&mut b) } >= 0 && b != 0, d.version))
    }

    /// In a thread of its own, as it takes until the user has decided.
    pub fn begin(hwnd: usize, origin: String, k: Box<Passkey>, done: impl FnOnce(String) + Send + 'static) -> Option<Stop> {
        let d = dll()?;
        let s = Stop::new(d)?;
        std::thread::Builder::new().name("passkey".into()).spawn(move || done(run(d, hwnd, &client_data(&k, &origin), &k, &s))).ok()?;
        Some(s)
    }
    unsafe fn bytes<'a>(p: *const u8, n: u32) -> &'a [u8] {
        if p.is_null() { &[] } else { std::slice::from_raw_parts(p, n as usize) }
    }
    fn run(d: &Dll, hwnd: usize, client: &str, k: &Passkey, stop: &Stop) -> String {
        // SAFETY: a call without arguments.
        let hwnd = if hwnd == 0 { unsafe { GetForegroundWindow() } } else { hwnd as P };
        let (kind, hash, rp) = (wide("public-key"), wide("SHA-256"), wide(&k.rp));
        let none = || Many { n: 0, list: null() };
        let data = Client { version: 1, len: client.len() as u32, data: client.as_ptr(), hash: hash.as_ptr() };
        let creds: Vec<Cred> = k.list.iter().map(|(id, by)| Cred { version: 1, len: id.len() as u32, id: id.as_ptr(), kind: kind.as_ptr(), by: *by }).collect();
        let creds: Vec<*const Cred> = creds.iter().map(|c| c as *const Cred).collect();
        let list = Many { n: creds.len() as u32, list: creds.as_ptr().cast() };
        let list = if creds.is_empty() { null() } else { &list as *const Many };
        if k.make {
            let (name, user, shown) = (wide(&k.rp_name), wide(&k.user_name), wide(&k.user_shown));
            let site = Site { version: 1, id: rp.as_ptr(), name: name.as_ptr(), icon: null() };
            let user = User { version: 1, len: k.user.len() as u32, id: k.user.as_ptr(), name: user.as_ptr(), icon: null(), shown: shown.as_ptr() };
            let algs: Vec<Alg> = k.algs.iter().map(|a| Alg { version: 1, kind: kind.as_ptr(), alg: *a }).collect();
            let algs = Many { n: algs.len() as u32, list: algs.as_ptr().cast() };
            let how = MakeHow { version: if d.version >= 3 { 4 } else { 3 }, timeout: k.timeout, creds: none(), extensions: none(), attach: k.attach, resident: (k.resident == 2) as i32, verify: k.verify, attest: k.attest, flags: 0, stop, list, enterprise: 0, blob: 0, prefer_resident: (k.resident == 1) as i32 };
            let mut m: *mut Made = null_mut();
            // SAFETY: all that it reads is there until it is back, with as many entries as it says, and what it gives is
            // read by the version that it has, and given back.
            unsafe {
                let r = (d.make)(hwnd, &site, &user, &algs, &data, &how, &mut m);
                if r < 0 || m.is_null() {
                    return failed(d, r, true);
                }
                let v = (*m).version;
                let auth = bytes((*m).auth, (*m).auth_len);
                let all = if k.attest == 1 { plain(auth) } else { bytes((*m).all, (*m).all_len).to_vec() };
                let by = if v >= 3 { (*m).by } else { 0 };
                let resident = if v >= 4 { 1 + ((*m).resident != 0) as u32 } else { 0 };
                let o = format!("made {} {} {by} {resident}", b64(client.as_bytes()), b64(&all));
                (d.free_made)(m);
                return o;
            }
        }
        let how = GetHow { version: 4, timeout: k.timeout, creds: none(), extensions: none(), attach: k.attach, verify: k.verify, flags: 0, app: null(), app_used: null_mut(), stop, list };
        let mut s: *mut Signed = null_mut();
        // SAFETY: as above.
        unsafe {
            let r = (d.get)(hwnd, rp.as_ptr(), &data, &how, &mut s);
            if r < 0 || s.is_null() {
                return failed(d, r, false);
            }
            let a = &raw const *s;
            let by = if (*a).version >= 4 { (*a).by } else { 0 };
            let o = format!("signed {} {} {} {} {} {by}", b64(client.as_bytes()), b64(bytes((*a).cred.id, (*a).cred.len)), b64(bytes((*a).auth, (*a).auth_len)), b64(bytes((*a).sign, (*a).sign_len)), b64(bytes((*a).user, (*a).user_len)));
            (d.free_signed)(s);
            o
        }
    }
    /// Only that it is there already may be known, which the user has agreed to by then.
    unsafe fn failed(d: &Dll, r: Hr, make: bool) -> String {
        let p = (d.name)(r);
        let n = if p.is_null() { 0 } else { (0..64).take_while(|i| *p.add(*i) != 0).count() };
        let name = if n == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n)) };
        if make && name == "InvalidStateError" { "error InvalidStateError".into() } else { NO.into() }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        /// The sizes that the header has for these versions, on 64 bits.
        #[test]
        fn as_windows_has_them() {
            if size_of::<usize>() == 8 {
                assert_eq!([size_of::<Site>(), size_of::<User>(), size_of::<Client>(), size_of::<Alg>(), size_of::<Cred>(), size_of::<Cred2>()], [32, 40, 24, 24, 32, 24]);
                use std::mem::offset_of;
                assert_eq!([offset_of!(MakeHow, stop), offset_of!(MakeHow, list), offset_of!(MakeHow, prefer_resident), offset_of!(GetHow, app), offset_of!(GetHow, stop), offset_of!(GetHow, list)], [64, 72, 88, 56, 72, 80]);
                assert_eq!([offset_of!(Made, auth), offset_of!(Made, all), offset_of!(Made, extensions), offset_of!(Made, by), offset_of!(Made, resident)], [24, 72, 96, 112, 124]);
                assert_eq!([offset_of!(Signed, sign), offset_of!(Signed, cred), offset_of!(Signed, user), offset_of!(Signed, extensions), offset_of!(Signed, by)], [24, 32, 64, 72, 120]);
            }
            let (_, version) = able();
            if version > 0 {
                let d = dll().unwrap();
                let s = Stop::new(d).unwrap();
                assert_ne!(s, Stop::default());
                s.stop();
            }
        }
    }
}

/// A security key for tests, which is made of nothing but numbers and agrees to everything.
#[derive(Default)]
pub struct Soft(Vec<(Vec<u8>, String, Vec<u8>, ring::signature::EcdsaKeyPair)>, u32);
impl Soft {
    pub fn answer(&mut self, k: &Passkey, origin: &str) -> String {
        use ring::digest::{digest, SHA256};
        use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING as KIND};
        let rng = ring::rand::SystemRandom::new();
        let client = client_data(k, origin);
        if !Url::parse(origin).is_some_and(|u| owns(&u, &k.rp)) {
            return NO.into();
        }
        self.1 += 1;
        // Somebody was there, and it was the user.
        let auth = |more: u8| [digest(&SHA256, k.rp.as_bytes()).as_ref(), &[5 | more], &self.1.to_be_bytes()].concat();
        if k.make {
            if self.0.iter().any(|o| o.1 == k.rp && k.list.iter().any(|l| l.0 == o.0)) {
                return "error InvalidStateError".into();
            }
            let Some(key) = Some(()).filter(|_| k.algs.contains(&-7)).and_then(|_| EcdsaKeyPair::generate_pkcs8(&KIND, &rng).ok()).and_then(|p| EcdsaKeyPair::from_pkcs8(&KIND, p.as_ref(), &rng).ok()) else { return NO.into() };
            let id = digest(&SHA256, key.public_key().as_ref()).as_ref()[..16].to_vec();
            let p = key.public_key().as_ref();
            let auth = [&auth(64)[..], &[0; 16], &[0, 16], &id, b"\xa5\x01\x02\x03\x26\x20\x01\x21\x58\x20", &p[1..33], b"\x22\x58\x20", &p[33..]].concat();
            self.0.push((id, k.rp.clone(), k.user.clone(), key));
            return format!("made {} {} 1 2", b64(client.as_bytes()), b64(&plain(&auth)));
        }
        let Some(o) = self.0.iter().find(|o| o.1 == k.rp && (k.list.is_empty() || k.list.iter().any(|l| l.0 == o.0))) else { return NO.into() };
        let auth = auth(0);
        let Ok(s) = o.3.sign(&rng, &[&auth, digest(&SHA256, client.as_bytes()).as_ref()].concat()) else { return NO.into() };
        format!("signed {} {} {} {} {} 1", b64(client.as_bytes()), b64(&o.0), b64(&auth), b64(s.as_ref()), b64(&o.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_has_asked_is_signed_along() {
        let k = Passkey { make: true, challenge: vec![251, 255, 1], ..Default::default() };
        assert_eq!(client_data(&k, "https://a.example"), r#"{"type":"webauthn.create","challenge":"-_8B","origin":"https://a.example","crossOrigin":false}"#);
        assert_eq!(client_data(&Passkey { make: false, challenge: vec![], ..k }, "https://a.example"), r#"{"type":"webauthn.get","challenge":"","origin":"https://a.example","crossOrigin":false}"#);
        assert_eq!(plain(&[7; 300])[..33], *b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x59\x01\x2c\x07\x07");
    }
}
