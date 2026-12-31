//! What a page wants of a passkey (WebAuthn): to have one made, or to have something signed by one. The system or a
//! security key does that; the browser says who has asked, and nobody else gets to.
use crate::json::{self, Json};
use crate::net::base64_decode;
use crate::net::url::{site_of, Url};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Passkey {
    /// To make one, instead of using one.
    pub make: bool,
    /// Whose it is: the page's host, or a part of it that is the same site.
    pub rp: String,
    pub rp_name: String,
    /// What the site calls the user, and what people read.
    pub user: Vec<u8>,
    pub user_name: String,
    pub user_shown: String,
    pub challenge: Vec<u8>,
    /// Kinds of keys that the site knows, the best ones first (COSE).
    pub algs: Vec<i32>,
    /// Those that must not be there yet, or those that can be used, and how to get at each (`TRANSPORTS`).
    pub list: Vec<(Vec<u8>, u32)>,
    /// 1 for what is built in, 2 for what is not.
    pub attach: u32,
    /// 0 if it need not be found without its name, 1 if that would be good, 2 if it must.
    pub resident: u32,
    /// Whether to make sure that it is the user: 1 for certain, 2 if possible, 3 no.
    pub verify: u32,
    /// Whether the site wants to know what has made it: 1 no, 2 a little, 3 yes.
    pub attest: u32,
    pub timeout: u32,
}
/// How to get at one, by the bits of Windows.
pub const TRANSPORTS: [(&str, u32); 6] = [("usb", 1), ("nfc", 2), ("ble", 4), ("internal", 16), ("hybrid", 32), ("smart-card", 64)];

impl Passkey {
    /// As the browser's script puts it.
    pub fn read(t: &str) -> Option<Passkey> {
        let j = json::parse(t)?;
        let bytes = |v: &Json, k: &str| base64_decode(v.s(k).as_bytes());
        let n = |k: &str| j.n(k) as u32;
        let list = j.get("list")?.as_arr().iter().map(|c| (bytes(c, "id"), TRANSPORTS.iter().filter(|t| c.get("by").is_some_and(|b| b.as_arr().iter().any(|x| x.as_str() == Some(t.0)))).map(|t| t.1).sum())).collect();
        let algs = j.get("algs")?.as_arr().iter().filter_map(|a| a.as_f64()).map(|a| a as i32).collect();
        let text = |k: &str| j.s(k).to_string();
        Some(Passkey { make: j.b("make"), rp: text("rp"), rp_name: text("rpName"), user: bytes(&j, "user"), user_name: text("userName"), user_shown: text("userShown"), challenge: bytes(&j, "challenge"), algs, list, attach: n("attach"), resident: n("resident"), verify: n("verify"), attest: n("attest"), timeout: n("timeout") }.bound())
    }
    /// Only what anybody could want.
    pub fn bound(mut self) -> Passkey {
        let clean = |t: &str| super::ask::short(&t.chars().filter(|c| !c.is_control()).collect::<String>(), 200);
        (self.rp_name, self.user_name, self.user_shown) = (clean(&self.rp_name), clean(&self.user_name), clean(&self.user_shown));
        self.user.truncate(64);
        self.challenge.truncate(64 << 10);
        self.algs.truncate(50);
        self.list.truncate(100);
        self.list.retain(|c| (1..=1023).contains(&c.0.len()));
        self.list.iter_mut().for_each(|c| c.1 &= 0x77);
        (self.attach, self.resident, self.verify, self.attest) = (self.attach.min(2), self.resident.min(2), self.verify.clamp(1, 3), self.attest.clamp(1, 3));
        self.timeout = self.timeout.clamp(15_000, 600_000);
        self
    }
}
/// Whether passkeys of this name are those of a page at this address.
pub fn owns(u: &Url, rp: &str) -> bool {
    let (host, site) = (u.host.as_str(), site_of(&u.host));
    let ends = |a: &str, b: &str| a.strip_suffix(b).is_some_and(|r| r.is_empty() || r.ends_with('.'));
    u.is_http() && u.is_secure() && !rp.is_empty() && host.parse::<std::net::Ipv4Addr>().is_err() && !host.starts_with('[') && (host == rp || ends(host, rp) && ends(rp, &site))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_passkeys_they_are() {
        let is = |u: &str, rp: &str| owns(&Url::parse(u).unwrap(), rp);
        for (u, rp) in [("https://a.example.com", "a.example.com"), ("https://a.example.com:444/x", "example.com"), ("https://a.b.example.com", "b.example.com"), ("http://localhost:8000", "localhost"), ("https://a.co.uk", "a.co.uk")] {
            assert!(is(u, rp), "{u} {rp}");
        }
        for (u, rp) in [
            ("https://a.example.com", "com"), ("https://a.example.com", "b.example.com"), ("https://example.com", "a.example.com"), ("https://badexample.com", "example.com"), ("https://a.co.uk", "co.uk"),
            ("https://a.example.com", ""), ("https://a.example.com", ".example.com"), ("https://a.example.com", "example.com."), ("https://a.example.com", "EXAMPLE.com"), ("http://example.com", "example.com"),
            ("https://1.2.3.4", "1.2.3.4"), ("https://1.2.3.4", "3.4"), ("https://[::1]", "[::1]"), ("file:///x", ""), ("https://x.github.io", "github.io"),
        ] {
            assert!(!is(u, rp), "{u} {rp}");
        }
    }
    #[test]
    fn as_the_script_says_it() {
        let p = Passkey::read(r#"{"make":true,"rp":"a.b","rpName":"A\u0007","user":"AQI","userName":"u","userShown":"U","challenge":"_-8","algs":[-7,-257],"list":[{"id":"AA","by":["usb","internal","x"]},{"id":""}],"attach":9,"resident":1,"verify":0,"attest":1,"timeout":1}"#).unwrap();
        assert_eq!(p, Passkey { make: true, rp: "a.b".into(), rp_name: "A".into(), user: vec![1, 2], user_name: "u".into(), user_shown: "U".into(), challenge: vec![255, 239], algs: vec![-7, -257], list: vec![(vec![0], 17)], attach: 2, resident: 1, verify: 1, attest: 1, timeout: 15_000 });
        assert_eq!(Passkey::read("{}"), None);
    }
}
