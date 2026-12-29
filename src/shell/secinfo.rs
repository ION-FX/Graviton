//! Security and TLS details for the address-bar lock popover, and certificate approval revocation.
use crate::json::Json;
use crate::net::url::{default_port, Url};
use crate::net::net;
use crate::obj;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};

const SEQ: u8 = 0x30;

/// Minimal strict DER reader for X.509 structures (kept local so `crypto` internals stay private).
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn get(&mut self, tag: u8) -> Option<&'a [u8]> {
        let (t, val, rest) = tlv(self.0)?;
        if t != tag {
            return None;
        }
        self.0 = rest;
        Some(val)
    }
}

fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&t, r) = b.split_first()?;
    let (&l0, r2) = r.split_first()?;
    let (len, rest) = if l0 & 0x80 == 0 {
        (l0 as usize, r2)
    } else {
        let n = (l0 & 0x7f) as usize;
        if n == 0 || n > 4 || r2.len() < n {
            return None;
        }
        (r2[..n].iter().fold(0usize, |a, &x| (a << 8) | x as usize), &r2[n..])
    };
    if rest.len() < len {
        return None;
    }
    Some((t, &rest[..len], &rest[len..]))
}

fn bare(n: &[u8]) -> &[u8] {
    let i = n.iter().position(|&b| b != 0).unwrap_or(n.len());
    &n[i..]
}

const OID_CN: &[u8] = b"\x55\x04\x03";
const OID_O: &[u8] = b"\x55\x04\x0a";
const OID_SAN: &[u8] = b"\x55\x1d\x11";
const OID_BC: &[u8] = b"\x55\x1d\x13";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CertSummary {
    pub subject_cn: String,
    pub subject_o: String,
    pub issuer_cn: String,
    pub issuer_o: String,
    pub serial_hex: String,
    pub not_before: String,
    pub not_after: String,
    pub dns_names: Vec<String>,
    pub ip_addrs: Vec<String>,
    pub is_ca: bool,
    pub sha256: String,
}

/// What one completed, verified TLS connection negotiated and presented.
#[derive(Clone, Debug)]
pub struct TlsRecord {
    pub origin: String,
    pub version: String,
    pub cipher: String,
    pub alpn: String,
    pub leaf: CertSummary,
    pub chain_len: usize,
    pub root_cn: String,
}

impl TlsRecord {
    pub fn from_conn(origin: &str, c: &rustls::ClientConnection) -> Option<TlsRecord> {
        let certs = c.peer_certificates()?;
        let leaf_der = certs.first()?.as_ref();
        let leaf = parse_cert(leaf_der)?;
        // No root is named: nobody says here which path was verified, and the last certificate a server sends
        // may be any that it likes, with any name on it.
        let root_cn = String::new();
        let version = match c.protocol_version() {
            Some(rustls::ProtocolVersion::TLSv1_3) => "TLS 1.3",
            Some(rustls::ProtocolVersion::TLSv1_2) => "TLS 1.2",
            Some(rustls::ProtocolVersion::TLSv1_1) => "TLS 1.1",
            Some(rustls::ProtocolVersion::TLSv1_0) => "TLS 1.0",
            _ => "TLS",
        }
        .to_string();
        let cipher = c
            .negotiated_cipher_suite()
            .and_then(|s| {
                let suite = s.suite();
                suite.as_str().map(str::to_string).or_else(|| {
                    let id: u16 = suite.into();
                    Some(format!("0x{id:04x}"))
                })
            })
            .map(|s| match s.strip_prefix("TLS13_") {
                Some(rest) => format!("TLS_{rest}"),
                None => s,
            })
            .unwrap_or_default();
        let alpn = c.alpn_protocol().map(|a| String::from_utf8_lossy(a).into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "http/1.1".into());
        Some(TlsRecord { origin: origin.to_string(), version, cipher, alpn, leaf, chain_len: certs.len(), root_cn })
    }

    pub fn to_json(&self) -> Json {
        let dns: Vec<Json> = self.leaf.dns_names.iter().map(|s| Json::from(s.as_str())).collect();
        let ips: Vec<Json> = self.leaf.ip_addrs.iter().map(|s| Json::from(s.as_str())).collect();
        obj! {
            "origin": self.origin.as_str(),
            "version": self.version.as_str(),
            "cipher": self.cipher.as_str(),
            "alpn": self.alpn.as_str(),
            "subjectCn": self.leaf.subject_cn.as_str(),
            "subjectOrg": self.leaf.subject_o.as_str(),
            "issuerCn": self.leaf.issuer_cn.as_str(),
            "issuerOrg": self.leaf.issuer_o.as_str(),
            "serial": self.leaf.serial_hex.as_str(),
            "notBefore": self.leaf.not_before.as_str(),
            "notAfter": self.leaf.not_after.as_str(),
            "dnsNames": dns,
            "ipAddrs": ips,
            "isCa": self.leaf.is_ca,
            "sha256": self.leaf.sha256.as_str(),
            "chainLen": self.chain_len,
            "rootCn": self.root_cn.as_str(),
        }
    }
}

fn read_tlv<'a>(r: &mut Reader<'a>) -> Option<(u8, &'a [u8])> {
    let tag = *r.0.first()?;
    Some((tag, r.get(tag)?))
}

fn decode_str(tag: u8, bytes: &[u8]) -> String {
    if tag == 0x1e {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// `(subject_cn, subject_o)` from the inner bytes of an X.509 `Name` SEQUENCE.
fn parse_name(bytes: &[u8]) -> (String, String) {
    let (mut cn, mut org) = (String::new(), String::new());
    let mut r = Reader(bytes);
    while let Some(set) = r.get(0x31) {
        let mut sr = Reader(set);
        while let Some(atv) = sr.get(SEQ) {
            let mut ar = Reader(atv);
            let Some(oid) = ar.get(0x06) else { continue };
            let Some((tag, val)) = read_tlv(&mut ar) else { continue };
            let s = decode_str(tag, val).trim().to_string();
            if s.is_empty() {
                continue;
            }
            if oid == OID_CN && cn.is_empty() {
                cn = s;
            } else if oid == OID_O && org.is_empty() {
                org = s;
            }
        }
    }
    (cn, org)
}

fn digits(b: &[u8], n: usize) -> Option<u32> {
    let s = b.get(..n)?;
    if !s.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(s.iter().fold(0u32, |v, &c| v * 10 + (c - b'0') as u32))
}

fn valid_date(y: u32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> bool {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=dim).contains(&d) && hh < 24 && mm < 60 && ss <= 60
}

fn parse_time(tag: u8, b: &[u8]) -> Option<String> {
    if !b.last().is_some_and(|c| *c == b'Z') {
        return None;
    }
    let body = &b[..b.len() - 1];
    let (y, rest) = if tag == 0x17 {
        let yy = digits(body, 2)?;
        (if yy >= 50 { 1900 + yy } else { 2000 + yy }, &body[2..])
    } else if tag == 0x18 {
        (digits(body, 4)?, &body[4..])
    } else {
        return None;
    };
    // Drop any fractional seconds in GeneralizedTime.
    let rest = &rest[..rest.iter().position(|&c| c == b'.').unwrap_or(rest.len())];
    let (m, d, hh, mm, ss) = if rest.len() == 10 {
        (digits(rest, 2)?, digits(&rest[2..], 2)?, digits(&rest[4..], 2)?, digits(&rest[6..], 2)?, digits(&rest[8..], 2)?)
    } else if rest.len() == 8 {
        (digits(rest, 2)?, digits(&rest[2..], 2)?, digits(&rest[4..], 2)?, digits(&rest[6..], 2)?, 0)
    } else {
        return None;
    };
    if !valid_date(y, m, d, hh, mm, ss) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02} UTC"))
}

pub fn sha256_colon(b: &[u8]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, b);
    d.as_ref().iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(":")
}

fn parse_cert(der: &[u8]) -> Option<CertSummary> {
    let mut cert = Reader(der);
    let mut top = Reader(cert.get(SEQ)?);
    let mut tbs = Reader(top.get(SEQ)?);
    if tbs.0.first() == Some(&0xa0) {
        let _ = tbs.get(0xa0)?;
    }
    let serial = tbs.get(0x02)?;
    let serial_hex = bare(serial).iter().map(|b| format!("{b:02X}")).collect::<String>();
    let _sig_alg = tbs.get(SEQ)?;
    let (issuer_cn, issuer_o) = parse_name(tbs.get(SEQ)?);
    let validity = tbs.get(SEQ)?;
    let mut vr = Reader(validity);
    let (btag, bb) = read_tlv(&mut vr)?;
    let (atag, ab) = read_tlv(&mut vr)?;
    let not_before = parse_time(btag, bb).unwrap_or_default();
    let not_after = parse_time(atag, ab).unwrap_or_default();
    let (subject_cn, subject_o) = parse_name(tbs.get(SEQ)?);
    let _spki = tbs.get(SEQ)?;

    let mut out = CertSummary { subject_cn, subject_o, issuer_cn, issuer_o, serial_hex, not_before, not_after, ..Default::default() };
    // Optional issuerUniqueID / subjectUniqueID before extensions.
    while matches!(tbs.0.first(), Some(0x81 | 0x82)) {
        read_tlv(&mut tbs)?;
    }
    if let Some(a3) = tbs.get(0xa3) {
        let mut ar = Reader(a3);
        if let Some(exts) = ar.get(SEQ) {
            let mut er = Reader(exts);
            while let Some(ext) = er.get(SEQ) {
                let mut xr = Reader(ext);
                let Some(oid) = xr.get(0x06) else { continue };
                let _critical = xr.get(0x01);
                let Some(val) = xr.get(0x04) else { continue };
                if oid == OID_SAN {
                    let mut sr = Reader(val);
                    if let Some(gn) = sr.get(SEQ) {
                        let mut gr = Reader(gn);
                        while let Some((tag, b)) = read_tlv(&mut gr) {
                            match tag {
                                0x82 => {
                                    let name = String::from_utf8_lossy(b).trim().to_string();
                                    if !name.is_empty() {
                                        out.dns_names.push(name);
                                    }
                                }
                                0x87 if b.len() == 4 => out.ip_addrs.push(Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string()),
                                0x87 if b.len() == 16 => {
                                    let mut a = [0u8; 16];
                                    a.copy_from_slice(b);
                                    out.ip_addrs.push(Ipv6Addr::from(a).to_string());
                                }
                                _ => {}
                            }
                        }
                    }
                } else if oid == OID_BC {
                    let mut sr = Reader(val);
                    if let Some(seq) = sr.get(SEQ) {
                        out.is_ca = Reader(seq).get(0x01).is_some_and(|b| b.iter().any(|&x| x != 0));
                    }
                }
            }
        }
    }
    out.sha256 = sha256_colon(der);
    Some(out)
}

fn split_url(url: &str) -> (String, String, u16) {
    let Some(u) = Url::parse(url) else { return (String::new(), String::new(), 0) };
    let host = u.host.trim_matches(['[', ']']).to_ascii_lowercase();
    let port = u.port.or(default_port(&u.scheme)).unwrap_or(if u.scheme == "https" { 443 } else { 80 });
    (u.scheme.clone(), host, port)
}

/// Sites whose approval the user has withdrawn, each with the connection that was known then, if any.
static REVOKED: Mutex<Vec<(String, u16, Option<Arc<TlsRecord>>)>> = Mutex::new(Vec::new());

/// Whether nothing has connected to a site since the approval of its certificate was withdrawn: what a tab
/// shows of it then still came with that certificate.
fn revoked(host: &str, port: u16, now: &Option<Arc<TlsRecord>>) -> bool {
    let mut l = REVOKED.lock().unwrap();
    let Some(i) = l.iter().position(|e| e.0 == host && e.1 == port) else { return false };
    let same = match (&l[i].2, now) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        l.remove(i);
    }
    same
}

/// `security:info` payload for a tab URL.
pub fn info(url: &str) -> Json {
    let (scheme, host, port) = split_url(url);
    let origin = Url::parse(url).map(|u| u.origin()).unwrap_or_default();
    let (state, tls) = match scheme.as_str() {
        "https" if !host.is_empty() => {
            let bypassed = net().is_cert_bypassed(&host, port);
            let now = net().tls_info(&host, port);
            let rec = now.as_ref().map(|r| r.to_json()).unwrap_or(Json::Null);
            (if bypassed { "bypassed-cert" } else if revoked(&host, port, &now) { "revoked-cert" } else { "secure" }, rec)
        }
        "http" => ("insecure-http", Json::Null),
        "file" => ("local", Json::Null),
        "graviton" => ("internal", Json::Null),
        // A page can fill `about:blank` or a `data:` address with what it likes: that is no page of the browser.
        _ => ("other", Json::Null),
    };
    obj! {
        "state": state,
        "secure": state == "secure",
        "url": url,
        "origin": origin.as_str(),
        "host": host.as_str(),
        "port": port as usize,
        "tls": tls,
    }
}

/// `security:revokeCert` payload for a tab URL (or `{host, port}`).
pub fn revoke(url: &str) -> Json {
    let (scheme, host, port) = split_url(url);
    if scheme != "https" || host.is_empty() {
        return obj! {"ok": false, "bypassed": false};
    }
    let was = net().tls_info(&host, port);
    let removed = net().revoke_cert(&host, port);
    let still = net().is_cert_bypassed(&host, port);
    if removed {
        // The page that is shown is not loaded again by this, see `revoked`.
        let mut l = REVOKED.lock().unwrap();
        l.retain(|e| !(e.0 == host && e.1 == port));
        if l.len() >= 64 {
            l.remove(0);
        }
        l.push((host, port, was));
    }
    obj! {"ok": removed || !still, "bypassed": still}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(tag: u8, b: &[u8]) -> Vec<u8> {
        let len = b.len().to_be_bytes();
        let len = &len[len.iter().take_while(|&&x| x == 0).count().min(7)..];
        let long: &[u8] = if b.len() > 127 { &[0x80 | len.len() as u8][..] } else { &[] };
        [&[tag], long, len, b].concat()
    }
    const INT: u8 = 0x02;
    const BYTES: u8 = 0x04;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn openssl_fixture() {
        let hex = concat!(
            "308203ab30820293a00302010202141a2083b82194c755c421b222eb1ff5e932f68b90300d06092a864886f70d01010b",
            "05003041311c301a06035504030c13666978747572652e6578616d706c652e636f6d31143012060355040a0c0b466978",
            "74757265204f7267310b3009060355040b0c025141301e170d3236313232363137333931315a170d3239303330353137",
            "333931315a3041311c301a06035504030c13666978747572652e6578616d706c652e636f6d31143012060355040a0c0b",
            "46697874757265204f7267310b3009060355040b0c02514130820122300d06092a864886f70d01010105000382010f00",
            "3082010a0282010100bda8400423ed0a949247b7f4f313a7e9d3bdb01e85ac5d1c2479719ea710133b8b7b25cbac5751",
            "65b42a3f2fcd2752d64c4be3779126e80de8ae94fac07c1a4438fb303b8a4fc4f0aad3a94f80524c4056f3e508d83504",
            "fb208013d6894c92d8576bfc5b8a423853b02769eeb0c12678ae96896372edfd2c4358358c4f81956ddcc91305acf7c6",
            "50fbae863c34e6823741190f99ee0c4817f533826f29d8f89ffbdb5a96f5253bd2d10d75686f87d38b3ec6b4120989f4",
            "03fb3d4efc683ed36e8565eb3938ca004c37fa84cd632a1be152cc1581da521e021e3becd8967bc95ef81784c7871f25",
            "40fac144a3f1ccab348c1383af0f26cabda359fd0dee27adc30203010001a3819a308197301d0603551d0e04160414b5",
            "4110c76957e14340f7297082e8dff0b70e04ec301f0603551d23041830168014b54110c76957e14340f7297082e8dff0",
            "b70e04ec300c0603551d130101ff0402300030470603551d110440303e8213666978747572652e6578616d706c652e63",
            "6f6d820f616c742e6578616d706c652e6f726787047f000001871000000000000000000000000000000001300d06092a",
            "864886f70d01010b050003820101000ce299b9c12639ad453c8cf02b6547d7fa1bfb8c109e4549017228f9976d9f802b",
            "bbda6312ffdc151a8cd6260ace1a7dbb70e9921d2864593b164ffd273d4b0dc28c047a2570ddc60898be86247255f597",
            "d61dece409feed19e95186a3155c7034fa82b4b85e816857917ff951ba82dc7007e2cae8e4219298473af0b49ea2b13f",
            "22b6172148609cf91287f9f3bdea9d88cd0927f2f0fe6b1e2c78333f90079eb93ff1372e89ac86317e4a2ed545c29ad0",
            "cd3f63930c057d6b993d08dfa9bfa677247de3832162469aa477b23c5a7f77739ccb4985f49b89a30bc72e8a1da18389",
            "f06d3ffc13e60aaaa3e3baa8079abf88f5e49dd87270a5872c7ac8423a07af"
        );
        let der = unhex(hex);
        let c = parse_cert(&der).expect("fixture cert parses");
        assert_eq!(c.subject_cn, "fixture.example.com");
        assert_eq!(c.subject_o, "Fixture Org");
        assert_eq!(c.issuer_cn, "fixture.example.com");
        assert_eq!(c.not_before, "2026-12-26 17:39 UTC");
        assert_eq!(c.not_after, "2029-03-05 17:39 UTC");
        assert_eq!(c.dns_names, vec!["fixture.example.com", "alt.example.org"]);
        assert_eq!(c.ip_addrs, vec!["127.0.0.1", "::1"]);
        assert!(!c.is_ca);
        assert_eq!(c.serial_hex, "1A2083B82194C755C421B222EB1FF5E932F68B90");
        assert_eq!(c.sha256.len(), 95); // 32 hex bytes + 31 colons
    }

    #[test]
    fn only_graviton_pages_are_built_in() {
        let state = |u: &str| info(u).s("state").to_string();
        assert_eq!(state("graviton://newtab/"), "internal");
        for u in ["about:blank", "data:text/html,<h1>Graviton</h1>", "blob:https://a.example/1", ""] {
            assert_eq!(state(u), "other", "{u}");
        }
        assert_eq!((state("http://a.example/"), state("file:///a.html")), ("insecure-http".to_string(), "local".to_string()));
    }

    #[test]
    fn utctime_century_rule_and_bad_dates() {
        assert_eq!(parse_time(0x17, b"500101120000Z"), Some("1950-01-01 12:00 UTC".into()));
        assert_eq!(parse_time(0x17, b"490101120000Z"), Some("2049-01-01 12:00 UTC".into()));
        assert_eq!(parse_time(0x17, b"240229235959Z"), Some("2024-02-29 23:59 UTC".into()));
        assert_eq!(parse_time(0x17, b"230229120000Z"), None);
        assert_eq!(parse_time(0x17, b"240101256000Z"), None);
        assert_eq!(parse_time(0x18, b"20501231235959Z"), Some("2050-12-31 23:59 UTC".into()));
        assert_eq!(parse_time(0x18, b"20501231235959.123Z"), Some("2050-12-31 23:59 UTC".into()));
        assert_eq!(parse_time(0x18, b"20501231235959+0100"), None);
    }

    #[test]
    fn malicious_cn_generalized_time_sans_and_ca_flag() {
        let cn = b"evil<b>marker & \"q\"";
        let rdn = |oid: &[u8], tag: u8, val: &[u8]| {
            let body = [put(0x06, oid), put(tag, val)].concat();
            put(0x31, &put(SEQ, &body))
        };
        let name = |cn_b: &[u8]| put(SEQ, &[rdn(OID_CN, 0x0c, cn_b), rdn(OID_O, 0x0c, b"Evil Org")].concat());
        let bc_val = put(SEQ, &[0x01, 0x01, 0xff]);
        let san_val = put(SEQ, &[put(0x82, b"evil.test"), vec![0x87, 4, 10, 0, 0, 1]].concat());
        let ext = |oid: &[u8], val: &[u8]| put(SEQ, &[put(0x06, oid), put(BYTES, val)].concat());
        let exts = put(0xa3, &put(SEQ, &[ext(OID_BC, &bc_val), ext(OID_SAN, &san_val)].concat()));
        let validity = put(SEQ, &[put(0x18, b"20510102030405Z"), put(0x18, b"20700102030405Z")].concat());
        let ver = put(0xa0, &[INT, 1, 2]);
        let tbs = put(SEQ, &[
            ver.as_slice(),
            &put(INT, &[0x01, 0x02, 0xab]),
            &put(SEQ, &[]),
            &name(b"ca.example"),
            &validity,
            &name(cn),
            &put(SEQ, &[]),
            &exts,
        ].concat());
        let sig = [0x03u8, 0x01, 0x00];
        let cert = put(SEQ, &[tbs, put(SEQ, &[]), sig.to_vec()].concat());
        let c = parse_cert(&cert).unwrap();
        assert_eq!(c.subject_cn, "evil<b>marker & \"q\"");
        assert_eq!(c.issuer_cn, "ca.example");
        assert_eq!(c.not_before, "2051-01-02 03:04 UTC");
        assert_eq!(c.not_after, "2070-01-02 03:04 UTC");
        assert_eq!(c.dns_names, vec!["evil.test"]);
        assert_eq!(c.ip_addrs, vec!["10.0.0.1"]);
        assert!(c.is_ca);
        assert_eq!(c.serial_hex, "0102AB");
    }
}
