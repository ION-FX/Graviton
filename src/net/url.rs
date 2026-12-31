//! WHATWG-style URL parsing (the subset the web actually exercises).
use std::fmt;
use std::sync::Arc;

/// What the address of a document knows about the document's surroundings. It goes along with
/// everything the document asks for, but is no part of the address and never makes two differ.
#[derive(Clone, Debug, Default)]
pub struct Around {
    /// For a frame: the site it is part of.
    pub top: Option<Arc<str>>,
    /// For a frame: the host of the page in the address bar.
    pub page: Option<Arc<str>>,
    /// The origin, if it is not the one of the address.
    pub origin: Option<Arc<str>>,
}
impl PartialEq for Around {
    fn eq(&self, _: &Around) -> bool {
        true
    }
}
impl Eq for Around {}
impl std::hash::Hash for Around {
    fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Url {
    pub scheme: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
    /// `data:`, `about:`, `javascript:`, `blob:` … have no authority.
    pub opaque: bool,
    pub around: Around,
}

pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        _ => None,
    }
}

pub fn is_special(s: &str) -> bool {
    matches!(s, "http" | "https" | "ws" | "wss" | "ftp" | "file")
}

fn encode(s: &str, keep: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b > 0x20 && b < 0x7f && keep(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The address of a file, whose name may have marks in it that mean something in addresses.
pub fn of_file(path: &str) -> String {
    if cfg!(windows) {
        return of_windows_file(path);
    }
    let odd = |c: char| matches!(c, '%' | '?' | '#' | '\\') || c.is_ascii_control();
    path.chars().fold(String::from("file://"), |o, c| if odd(c) { format!("{o}%{:02X}", c as u32) } else { o + &*c.encode_utf8(&mut [0; 4]) })
}
/// `file:///C:/...` for a drive path, `file://server/share` for a network share, escaped for URLs.
pub fn of_windows_file(path: &str) -> String {
    let raw = path.strip_prefix(r"\\?\").unwrap_or(path);
    let norm = if let Some(rest) = raw.strip_prefix(r"UNC\") { format!(r"\\{rest}") } else { raw.to_string() };
    let body: String = norm.replace('\\', "/").chars().fold(String::new(), |mut s, c| {
        if c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '-' | '_' | '.' | '~' | '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '=' | '@') {
            s.push(c);
        } else {
            let mut b = [0u8; 4];
            for byte in c.encode_utf8(&mut b).as_bytes() {
                s.push_str(&format!("%{byte:02X}"));
            }
        }
        s
    });
    if body.starts_with("//") {
        format!("file:{body}")
    } else if body.starts_with('/') {
        format!("file://{body}")
    } else {
        format!("file:///{body}")
    }
}
/// The path on Windows that a decoded `/C:/...` of an address stands for. `None` if it is not on a drive of
/// this computer: a page must not make Windows sign in to a server just by naming a file there.
pub fn windows_path(p: &str) -> Option<String> {
    let p = p.strip_prefix('/').unwrap_or(p);
    let b = p.as_bytes();
    (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')).then(|| p.replace('/', "\\"))
}
pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// RFC 3492 punycode for one label.
fn punycode(label: &str) -> Option<String> {
    let input: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(|c| c.is_ascii()).collect();
    let basic = out.len() as u32;
    let (mut n, mut delta, mut bias, mut h) = (128u32, 0u32, 72u32, basic);
    if basic > 0 {
        out.push('-');
    }
    while (h as usize) < input.len() {
        let m = *input.iter().filter(|&&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in &input {
            if c < n {
                delta += 1;
            }
            if c == n {
                let mut q = delta;
                let mut k = 36;
                loop {
                    let t = if k <= bias { 1 } else if k >= bias + 26 { 26 } else { k - bias };
                    if q < t {
                        break;
                    }
                    let d = t + (q - t) % (36 - t);
                    out.push(if d < 26 { (b'a' + d as u8) as char } else { (b'0' + (d - 26) as u8) as char });
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                out.push(if q < 26 { (b'a' + q as u8) as char } else { (b'0' + (q - 26) as u8) as char });
                let mut d = if h == basic { delta / 700 } else { delta / 2 };
                d += d / (h + 1);
                let mut k = 0;
                while d > 455 {
                    d /= 35;
                    k += 36;
                }
                bias = k + 36 * d / (d + 38);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(format!("xn--{out}"))
}

/// An IPv4 address in one of its many forms. If the last part is a number, it has to be one: `Some(None)` is wrong.
fn ipv4(h: &str) -> Option<Option<String>> {
    let l: Vec<&str> = h.strip_suffix('.').unwrap_or(h).split('.').collect();
    let num = |s: &str| {
        let (d, r) = if let Some(d) = s.strip_prefix("0x") { (d, 16) } else if s.len() > 1 && s.starts_with('0') { (&s[1..], 8) } else { (s, 10) };
        if d.is_empty() && r == 16 { Some(0) } else { u64::from_str_radix(d, r).ok().filter(|_| !d.starts_with('+')) }
    };
    let (last, n) = (l.last()?, l.len());
    if last.is_empty() || num(last).is_none() && !last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: Option<Vec<u64>> = l.iter().map(|s| num(s)).collect();
    let v = v.filter(|v| n <= 4 && v[..n - 1].iter().all(|x| *x < 256) && v[n - 1] < 1 << (8 * (5 - n)));
    Some(v.map(|v| std::net::Ipv4Addr::from(v[..n - 1].iter().enumerate().fold(v[n - 1] as u32, |a, (i, x)| a | (*x as u32) << (24 - 8 * i))).to_string()))
}

fn parse_host(h: &str, special: bool) -> Option<String> {
    if let Some(h) = h.strip_prefix('[') {
        let a: std::net::Ipv6Addr = h.strip_suffix(']')?.parse().ok()?;
        let g = a.segments();
        return Some(if a.to_ipv4_mapped().is_some() { format!("[::ffff:{:x}:{:x}]", g[6], g[7]) } else { format!("[{a}]") });
    }
    // Wide letters mean the usual ones, and what cannot be seen means nothing.
    let plain = |c: char| match c {
        '\u{ad}' | '\u{200b}' | '\u{2060}' | '\u{feff}' => None,
        '\u{ff61}' => Some('.'),
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0),
        c => Some(c),
    };
    let dec: String = String::from_utf8(percent_decode(h)).ok()?.chars().filter_map(plain).collect();
    if special && (dec.is_empty() || dec.chars().any(|c| " #%/:<>?@[\\]^|".contains(c) || c < ' ')) {
        return None;
    }
    let lower = dec.to_lowercase().replace('\u{3002}', ".");
    let mut labels = Vec::new();
    for l in lower.split('.') {
        labels.push(if l.is_ascii() { l.to_string() } else { punycode(l)? });
    }
    let h = labels.join(".");
    if special { ipv4(&h).unwrap_or(Some(h)) } else { Some(h) }
}

fn normalize_path(path: &str) -> String {
    let mut segs: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let n = parts.len();
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == n;
        match p.to_ascii_lowercase().as_str() {
            "." | "%2e" => {
                if last {
                    segs.push("");
                }
            }
            ".." | ".%2e" | "%2e." | "%2e%2e" => {
                segs.pop();
                if last {
                    segs.push("");
                }
            }
            _ => segs.push(p),
        }
    }
    format!("/{}", segs.join("/"))
}

impl Url {
    pub fn parse(input: &str) -> Option<Url> {
        Self::parse_with(input, None)
    }

    pub fn join(&self, rel: &str) -> Option<Url> {
        // Where a link leads knows nothing of where it was.
        Self::parse_with(rel, Some(self)).map(|u| Url { around: Around::default(), ..u })
    }

    fn parse_with(input: &str, base: Option<&Url>) -> Option<Url> {
        let cleaned: String = input
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let s = cleaned.as_str();
        // scheme
        let mut scheme = None;
        if s.starts_with(|c: char| c.is_ascii_alphabetic()) {
            if let Some(i) = s.find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c))) {
                if s.as_bytes()[i] == b':' {
                    scheme = Some((s[..i].to_ascii_lowercase(), &s[i + 1..]));
                }
            }
        }
        if let Some((sch, rest)) = scheme {
            let special = is_special(&sch);
            if special {
                if let Some(b) = base {
                    if b.scheme == sch && !rest.starts_with(['/', '\\']) {
                        return Self::relative(rest, b);
                    }
                }
                let rest = rest.trim_start_matches(['/', '\\']);
                if sch == "file" {
                    let mut u = Url { scheme: sch, ..Default::default() };
                    u.set_tail(&format!("/{rest}"));
                    return Some(u);
                }
                return Self::authority(sch, rest);
            }
            if let Some(r) = rest.strip_prefix("//") {
                return Self::authority(sch, r);
            }
            let mut u = Url { scheme: sch, opaque: true, ..Default::default() };
            // A path without a host, which other addresses can be relative to: `new URL('/a', 'x:/')`.
            if rest.starts_with('/') {
                u.set_tail(rest);
                return Some(u);
            }
            let (rest, frag) = match rest.split_once('#') {
                Some((a, f)) => (a, Some(f.to_string())),
                None => (rest, None),
            };
            u.fragment = frag.map(|f| Self::enc_fragment(&f));
            if u.scheme != "data" && u.scheme != "javascript" {
                if let Some((p, q)) = rest.split_once('?') {
                    u.path = Self::enc_opaque(p);
                    u.query = Some(Self::enc_query(q));
                    return Some(u);
                }
            }
            u.path = Self::enc_opaque(rest);
            return Some(u);
        }
        Self::relative(s, base?)
    }

    fn authority(scheme: String, rest: &str) -> Option<Url> {
        let special = is_special(&scheme);
        let end = rest.find(|c| matches!(c, '/' | '?' | '#') || (special && c == '\\')).unwrap_or(rest.len());
        let (auth, tail) = rest.split_at(end);
        let mut u = Url { scheme, ..Default::default() };
        let hostport = match auth.rfind('@') {
            // Whoever signs in does so somewhere.
            Some(i) if auth[i + 1..].is_empty() || auth[i + 1..].starts_with(':') => return None,
            Some(i) => {
                let (user, pass) = auth[..i].split_once(':').unwrap_or((&auth[..i], ""));
                u.set_user(user);
                u.set_password(pass);
                &auth[i + 1..]
            }
            None => auth,
        };
        let (h, p) = match hostport.rfind(':') {
            Some(0) => return None,
            Some(i) if !hostport[i..].contains(']') => (&hostport[..i], &hostport[i + 1..]),
            _ => (hostport, ""),
        };
        u.host = parse_host(h, special)?;
        if !p.is_empty() {
            let port: u16 = p.parse().ok().filter(|_| !p.starts_with('+'))?;
            if default_port(&u.scheme) != Some(port) {
                u.port = Some(port);
            }
        }
        u.set_tail(tail);
        Some(u)
    }

    fn set_tail(&mut self, tail: &str) {
        let (rest, frag) = match tail.split_once('#') {
            Some((a, f)) => (a, Some(f)),
            None => (tail, None),
        };
        let (path, query) = match rest.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (rest, None),
        };
        self.set_path(path);
        self.query = query.map(Self::enc_query);
        self.fragment = frag.map(Self::enc_fragment);
    }

    /// What has no parts keeps all that can be written.
    fn enc_opaque(s: &str) -> String {
        if s.bytes().all(|b| (0x20..0x7f).contains(&b)) {
            return s.into();
        }
        s.split(' ').map(|p| encode(p, |_| true)).collect::<Vec<_>>().join(" ")
    }
    fn enc_fragment(f: &str) -> String {
        encode(f, |b| !b"\"<>`".contains(&b))
    }
    fn enc_user(s: &str) -> String {
        encode(s, |b| !b"\"#<>?`{}/:;=@[\\]^|".contains(&b))
    }
    pub fn set_user(&mut self, s: &str) {
        self.username = Self::enc_user(s);
    }
    pub fn set_password(&mut self, s: &str) {
        self.password = Self::enc_user(s);
    }
    pub fn set_fragment(&mut self, f: &str) {
        self.fragment = (!f.is_empty()).then(|| Self::enc_fragment(f.strip_prefix('#').unwrap_or(f)));
    }
    pub fn set_scheme(&mut self, s: &str) {
        let s = s.split(':').next().unwrap_or("").to_ascii_lowercase();
        let name = s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
        // One of the web stays one, and what has no server gets none.
        if name && is_special(&s) == is_special(&self.scheme) && s != "file" && self.scheme != "file" {
            self.port = self.port.filter(|p| default_port(&s) != Some(*p));
            self.scheme = s;
        }
    }
    /// Takes the number at the start, if there is one.
    pub fn set_port(&mut self, p: &str) {
        let d = p.bytes().take_while(|b| b.is_ascii_digit()).count();
        if let Ok(n) = p[..d].parse::<u16>() {
            self.port = (default_port(&self.scheme) != Some(n)).then_some(n);
        } else if p.is_empty() {
            self.port = None;
        }
    }

    fn enc_query(q: &str) -> String {
        encode(q, |b| !b"\"#<>'".contains(&b))
    }

    pub fn set_path(&mut self, path: &str) {
        let p = if is_special(&self.scheme) { path.replace('\\', "/") } else { path.to_string() };
        let p = if p.starts_with('/') { p } else { format!("/{p}") };
        self.path = normalize_path(&encode(&p, |b| !b"\"#<>?`{}^".contains(&b)));
    }

    pub fn set_query(&mut self, q: &str) {
        let q = q.strip_prefix('?').unwrap_or(q);
        self.query = (!q.is_empty()).then(|| Self::enc_query(q));
    }

    /// `port` if one may follow the name.
    pub fn set_host(&mut self, h: &str, port: bool) -> bool {
        let special = is_special(&self.scheme);
        let h = &h[..h.find(|c| matches!(c, '/' | '?' | '#') || special && c == '\\').unwrap_or(h.len())];
        let (h, p) = match h.rfind(':').filter(|i| !h[*i..].contains(']')) {
            Some(_) if !port => return false,
            Some(i) => (&h[..i], &h[i + 1..]),
            None => (h, ""),
        };
        let Some(h) = parse_host(h, special) else { return false };
        self.host = h;
        if !p.is_empty() {
            self.set_port(p);
        }
        true
    }

    fn relative(s: &str, b: &Url) -> Option<Url> {
        if b.opaque {
            if let Some(f) = s.strip_prefix('#') {
                let mut u = b.clone();
                u.fragment = Some(Self::enc_fragment(f));
                return Some(u);
            }
            if !b.path.starts_with('/') {
                return None;
            }
        }
        let s2 = if is_special(&b.scheme) {
            let cut = s.find(['?', '#']).unwrap_or(s.len());
            format!("{}{}", s[..cut].replace('\\', "/"), &s[cut..])
        } else {
            s.to_string()
        };
        let s = s2.as_str();
        if let Some(r) = s.strip_prefix("//") {
            return Self::authority(b.scheme.clone(), r);
        }
        let mut u = b.clone();
        u.fragment = None;
        if s.is_empty() {
            return Some(u);
        }
        if let Some(f) = s.strip_prefix('#') {
            u.fragment = Some(encode(f, |b| !b"\"<>`".contains(&b)));
            return Some(u);
        }
        if s.starts_with('?') {
            let path = u.path.clone();
            u.set_tail(s);
            u.path = path;
            return Some(u);
        }
        if s.starts_with('/') {
            u.set_tail(s);
        } else {
            let dir = &b.path[..b.path.rfind('/').map_or(0, |i| i + 1)];
            u.set_tail(&format!("{}{}", if dir.is_empty() { "/" } else { dir }, s));
        }
        Some(u)
    }

    pub fn host_port(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{}", self.host, p),
            None => self.host.clone(),
        }
    }

    /// The server that the address leads to: scheme, host and port, and nothing of what is around it.
    /// Connections and whatever else is kept for a server go by this, never by `origin`, which a
    /// document can have another one of.
    pub fn server(&self) -> String {
        format!("{}://{}", self.scheme, self.host_port())
    }

    pub fn origin(&self) -> String {
        if let Some(o) = &self.around.origin {
            return o.to_string();
        }
        if self.scheme == "blob" {
            // The address inside is none of these again: it would go as deep as the text is long.
            return Url::parse(&self.path).filter(|u| u.scheme != "blob").map_or("null".into(), |u| u.origin());
        }
        if self.opaque || self.scheme == "file" {
            "null".into()
        } else {
            self.server()
        }
    }

    /// The address without anything personal: of the query only the names are left.
    pub fn discreet(&self) -> String {
        if self.opaque || self.scheme == "file" {
            return format!("{}:…", self.scheme);
        }
        let names: Vec<&str> = self.query.iter().flat_map(|q| q.split('&')).map(|p| p.split('=').next().unwrap_or("")).take(12).collect();
        let q = if names.is_empty() { String::new() } else { format!("?{:.120}", names.join("&")) };
        format!("{}{:.200}{q}", self.origin(), self.path)
    }

    pub fn path_query(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{}", self.path, q),
            None => self.path.clone(),
        }
    }

    pub fn without_fragment(&self) -> Url {
        Url { fragment: None, ..self.clone() }
    }

    pub fn is_http(&self) -> bool {
        self.scheme == "http" || self.scheme == "https"
    }
    /// Whether nobody on the way can read along or change it. What stays on this computer counts as such.
    pub fn is_secure(&self) -> bool {
        !matches!(self.scheme.as_str(), "http" | "ws") || matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]") || self.host.ends_with(".localhost")
    }
    /// A file of an extension.
    pub fn is_ext(&self) -> bool {
        self.scheme == crate::ext::store::SCHEME
    }

    /// The host of the page that this document belongs to: its own, unless it is in a frame.
    pub fn page(&self) -> &str {
        self.around.page.as_deref().unwrap_or(&self.host)
    }

    /// Registrable domain approximation: last two labels, three for `co.uk`-style suffixes.
    pub fn site(&self) -> String {
        // An extension is no website, whatever name it has.
        if self.is_ext() { format!("{}://{}", self.scheme, self.host) } else { site_of(&self.host) }
    }
}

/// Names under which unrelated people get names of their own, besides what `suffix` knows by rule: where
/// sites are hosted, addresses that follow a computer, and second levels of countries. Far from all
/// there are: the Public Suffix List has thousands.
const SUFFIXES: &[&str] = &[
    "github.io", "githubusercontent.com", "gitlab.io", "bitbucket.io", "codeberg.page", "pages.dev", "workers.dev", "r2.dev", "trycloudflare.com", "vercel.app", "vercel.dev", "now.sh",
    "netlify.app", "herokuapp.com", "web.app", "firebaseapp.com", "appspot.com", "cloudfunctions.net", "run.app", "translate.goog", "usercontent.goog", "blogspot.com",
    "cloudfront.net", "s3.amazonaws.com", "elb.amazonaws.com", "compute.amazonaws.com", "elasticbeanstalk.com", "amplifyapp.com", "azurewebsites.net", "azurestaticapps.net", "azureedge.net",
    "cloudapp.net", "cloudapp.azure.com", "trafficmanager.net", "blob.core.windows.net", "web.core.windows.net", "akamaized.net", "akamaihd.net", "b-cdn.net", "digitaloceanspaces.com",
    "ondigitalocean.app", "onrender.com", "fly.dev", "deno.dev", "glitch.me", "repl.co", "replit.dev", "replit.app", "ngrok.io", "ngrok.app", "ngrok.dev", "ngrok-free.app", "surge.sh",
    "neocities.org", "readthedocs.io", "pythonanywhere.com", "000webhostapp.com", "altervista.org", "supabase.co", "streamlit.app", "hf.space", "csb.app", "webcontainer.io",
    "githubpreview.dev", "framer.app", "framer.website", "carrd.co", "notion.site", "bubbleapps.io", "webflow.io", "wixsite.com", "myshopify.com", "mystrikingly.com", "js.org", "is-a.dev",
    "eu.org", "dyndns.org", "duckdns.org", "ddns.net", "no-ip.org", "no-ip.biz", "hopto.org", "zapto.org", "sytes.net", "myftp.org", "mooo.com", "sslip.io", "nip.io", "ts.net",
    "synology.me", "myds.me", "diskstation.me", "dscloud.me", "familyds.com", "dsmynas.com",
    "uk.com", "us.com", "eu.com", "de.com", "br.com", "cn.com", "ru.com", "za.com", "jpn.com", "co.com", "gb.net", "uk.net", "se.net",
    "me.uk", "ltd.uk", "plc.uk", "nhs.uk", "police.uk", "id.au", "asn.au", "school.nz", "geek.nz", "gen.nz", "kiwi.nz", "maori.nz", "iwi.nz", "ad.jp", "ed.jp", "gr.jp", "lg.jp",
    "re.kr", "pe.kr", "gv.at", "asso.fr", "tm.fr", "info.pl", "biz.pl", "waw.pl", "web.za", "law.za", "school.za", "web.id", "my.id", "biz.id", "firm.in", "gen.in", "ind.in", "res.in",
    "nic.in", "gen.tr", "web.tr", "info.tr", "biz.tr", "bel.tr", "k12.tr", "av.tr", "dr.tr", "name.tr", "tv.tr", "k12.il", "muni.il", "idv.tw", "idv.hk", "per.sg", "in.th", "mi.th",
    "in.ua", "pp.ua", "kiev.ua", "kyiv.ua", "adv.br", "app.br", "art.br", "blog.br", "dev.br", "eng.br", "esp.br", "eti.br", "ind.br", "inf.br", "med.br", "pro.br", "tur.br", "tv.br", "wiki.br",
];

/// How many labels at the end of a name belong to nobody in particular: one in `com`, two in `co.uk`
/// and in `github.io`. A guess where the list ends.
fn suffix(name: &str, l: &[&str]) -> usize {
    let listed = SUFFIXES.iter().filter(|s| name.strip_suffix(**s).is_some_and(|r| r.is_empty() || r.ends_with('.'))).map(|s| s.split('.').count()).max();
    let n = l.len();
    let second = n >= 2 && l[n - 1].len() == 2 && matches!(l[n - 2], "co" | "com" | "net" | "org" | "gov" | "edu" | "ac" | "or" | "ne" | "go" | "gob" | "nom" | "mil" | "gouv" | "govt" | "sch");
    listed.unwrap_or(0).max(1 + second as usize)
}

/// Whether a host is an address in numbers, which has no parts that belong to others.
fn numbers(host: &str) -> bool {
    host.starts_with('[') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

pub fn site_of(host: &str) -> String {
    if numbers(host) {
        return host.into();
    }
    // A dot at the end only says that the name is complete: `a.com.` is no part of a site `com.`.
    let name = host.trim_end_matches('.');
    let l: Vec<&str> = name.split('.').collect();
    let n = (suffix(name, &l) + 1).min(l.len());
    format!("{}{}", l[l.len() - n..].join("."), &host[name.len()..])
}

/// Whether unrelated people have their names under this one, as far as that is known here: `com`,
/// `co.uk`, `github.io`.
pub fn is_suffix(host: &str) -> bool {
    let name = host.trim_end_matches('.');
    let l: Vec<&str> = name.split('.').collect();
    !numbers(host) && suffix(name, &l) >= l.len()
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:", self.scheme)?;
        if !self.opaque {
            f.write_str("//")?;
            if !self.username.is_empty() || !self.password.is_empty() {
                f.write_str(&self.username)?;
                if !self.password.is_empty() {
                    write!(f, ":{}", self.password)?;
                }
                f.write_str("@")?;
            }
            f.write_str(&self.host_port())?;
        }
        f.write_str(&self.path)?;
        if let Some(q) = &self.query {
            write!(f, "?{q}")?;
        }
        if let Some(h) = &self.fragment {
            write!(f, "#{h}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn j(b: &str, r: &str) -> String {
        Url::parse(b).unwrap().join(r).unwrap().to_string()
    }
    #[test]
    fn absolute_and_relative() {
        assert_eq!(Url::parse("HTTPS://Example.com:443/a/../b?x=1#f").unwrap().to_string(), "https://example.com/b?x=1#f");
        assert_eq!(j("https://a.com/x/y?q", "z"), "https://a.com/x/z");
        assert_eq!(j("https://a.com/x/y?q", "../z?k"), "https://a.com/z?k");
        assert_eq!(j("https://a.com/x/y?q", "?n"), "https://a.com/x/y?n");
        assert_eq!(j("https://a.com/x", "//b.org/c"), "https://b.org/c");
        assert_eq!(j("https://a.com/x#z", "#t"), "https://a.com/x#t");
        assert_eq!(j("https://a.com", "data:text/plain,hi"), "data:text/plain,hi");
        assert_eq!(j("x:/", "/a/../b.js?q"), "x:/b.js?q");
        assert_eq!(j("x:/a/b", "c"), "x:/a/c");
        assert!(Url::parse("mailto:a@b.c").unwrap().join("d").is_none());
        assert!(Url::parse("not a url").is_none());
        assert!(Url::parse("https://").is_none());
    }
    #[test]
    fn wrong_and_opaque_ones() {
        for s in ["http://u@/", "http://u:p@:80/", "http://a:+8/", "http://a:99999/", "sc://:80", "sc://u@/x"] {
            assert!(Url::parse(s).is_none(), "{s}");
        }
        let s = |s: &str| Url::parse(s).unwrap().to_string();
        assert_eq!(s("mailto:\u{e9} a"), "mailto:%C3%A9 a");
        assert_eq!(s("data:,a%20b#\u{e9} \"x"), "data:,a%20b#%C3%A9%20%22x");
        assert_eq!(s("http://a.b:80/"), "http://a.b/");
    }
    #[test]
    fn hosts() {
        let h = |s: &str| Url::parse(&format!("http://{s}/")).map(|u| u.host);
        for s in ["127.0.0.1", "127.1", "0x7f.1", "2130706433", "0177.0.0.1", "127.0.0.1."] {
            assert_eq!(h(s).as_deref(), Some("127.0.0.1"), "{s}");
        }
        assert!(["256.1.1.1", "1.2.3.4.5", "1.2.3.08", "foo.0x4", "[1:2]", "[::1", "a b"].into_iter().all(|s| h(s).is_none()));
        assert_eq!((h("1e3"), h("a.1x"), h("\u{ff27}o.com")), (Some("1e3".into()), Some("a.1x".into()), Some("go.com".into())));
        assert_eq!((h("[2001:DB8:0:0::1]"), h("[::ffff:1.2.3.4]")), (Some("[2001:db8::1]".into()), Some("[::ffff:102:304]".into())));
    }
    #[test]
    fn parts_are_set() {
        let mut u = Url::parse("http://a.com:443/b").unwrap();
        assert!(!u.set_host("x.com:81", false) && u.set_host("[::1]:81", true) && u.set_host("x.com/y", true));
        u.set_port("abc");
        u.set_fragment("a b\u{e9}");
        u.set_user("u r");
        assert_eq!(u.to_string(), "http://u%20r@x.com:81/b#a%20b%C3%A9");
        u.set_port("443");
        u.set_scheme("https:");
        u.set_scheme("foo");
        assert_eq!((u.scheme.as_str(), u.port), ("https", None));
    }
    #[test]
    fn idn_and_site() {
        assert_eq!(Url::parse("https://bücher.de/").unwrap().host, "xn--bcher-kva.de");
        assert_eq!(site_of("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(site_of("www.g2g.com"), "g2g.com");
        // Where everybody gets a name, each name is a site.
        assert_eq!([site_of("a.evil.appspot.com"), site_of("b.s3.amazonaws.com"), site_of("x.y.me.uk"), site_of("github.io")], ["evil.appspot.com", "b.s3.amazonaws.com", "y.me.uk", "github.io"]);
        // A dot at the end makes no site of `com`.
        assert_eq!([site_of("www.evil.com."), site_of("com."), site_of("127.0.0.1")], ["evil.com.", "com.", "127.0.0.1"]);
        assert!(["com", "co.uk", "co.uk.", "github.io", "localhost"].into_iter().all(|h| is_suffix(h)));
        assert!(!["g2g.com", "a.co.uk", "a.github.io", "127.0.0.1", "[::1]", ""].into_iter().any(|h| is_suffix(h)));
    }
    #[test]
    fn origins() {
        let mut u = Url::parse("https://a.example:8443/x").unwrap();
        assert_eq!([u.origin(), u.server()], ["https://a.example:8443", "https://a.example:8443"]);
        // What a document says about itself is no part of where its address leads.
        u.around.origin = Some("https://bank.example".into());
        assert_eq!([u.origin(), u.server()], ["https://bank.example", "https://a.example:8443"]);
        let o = |s: &str| Url::parse(s).unwrap().origin();
        assert_eq!([o("blob:https://a.example/1"), o("blob:blob:https://a.example/1"), o("data:,x")], ["https://a.example", "null", "null"]);
        assert_eq!(o(&format!("{}https://a.example/", "blob:".repeat(100_000))), "null");
    }
    #[test]
    fn decode() {
        assert_eq!(percent_decode("a%20b%2"), b"a b%2");
        assert_eq!(percent_decode("%"), b"%");
        let odd = "/tmp/50% #1 what?.html";
        assert_eq!(percent_decode(&Url::parse(&of_file(odd)).unwrap().path), odd.as_bytes());
    }
    #[test]
    fn who_can_be_trusted_on_the_way() {
        let is = |u| Url::parse(u).unwrap().is_secure();
        assert!(["https://a.example/", "wss://a.example/", "http://localhost:80/", "http://127.0.0.1/", "http://[::1]/", "http://a.localhost/", "file:///a", "data:,a"].into_iter().all(is));
        assert!(!["http://a.example/", "ws://a.example/", "http://localhost.example/", "http://127.0.0.1.example/", "http://notlocalhost/", "http://192.168.0.1/"].into_iter().any(is));
    }
    #[test]
    fn windows_files() {
        assert_eq!(of_windows_file(r"C:\Users\Alice\my file.html"), "file:///C:/Users/Alice/my%20file.html");
        assert_eq!(of_windows_file(r"\\NAS\share\файл.txt"), "file://NAS/share/%D1%84%D0%B0%D0%B9%D0%BB.txt");
        assert_eq!(of_windows_file(r"\\?\C:\a.txt"), "file:///C:/a.txt");
        assert_eq!(of_windows_file(r"\\?\UNC\NAS\share"), "file://NAS/share");
        assert_eq!(of_windows_file("/tmp/a b"), "file:///tmp/a%20b");
        // And back again.
        let odd = r"C:\Åsa & Bo\50% #1 (2).html";
        let u = Url::parse(&of_windows_file(odd)).unwrap();
        assert_eq!(windows_path(&String::from_utf8(percent_decode(&u.path)).unwrap()).as_deref(), Some(odd));
        for p in ["/NAS/share/a", "//NAS/share/a", "/C:", "C:a", "/tmp/a", "", "/", r"\\.\pipe\x", "/?/C:/a"] {
            assert_eq!(windows_path(p), None, "{p}");
        }
    }
}
