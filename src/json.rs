//! A small JSON reader and writer for import maps, settings and session files.
use std::fmt::{self, Write};

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.iter().find(|e| e.0 == k).map(|e| &e.1),
            _ => None,
        }
    }
    pub fn set(&mut self, k: &str, v: Json) {
        if let Json::Obj(m) = self {
            match m.iter_mut().find(|e| e.0 == k) {
                Some(e) => e.1 = v,
                None => m.push((k.into(), v)),
            }
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn as_f64(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
    pub fn as_bool(&self) -> Option<bool> {
        if let Json::Bool(b) = self { Some(*b) } else { None }
    }
    pub fn as_arr(&self) -> &[Json] {
        if let Json::Arr(a) = self { a } else { &[] }
    }
    /// Field helpers with defaults.
    pub fn s(&self, k: &str) -> &str {
        self.get(k).and_then(Json::as_str).unwrap_or("")
    }
    pub fn n(&self, k: &str) -> f64 {
        self.get(k).and_then(Json::as_f64).unwrap_or(0.)
    }
    pub fn b(&self, k: &str) -> bool {
        self.get(k).and_then(Json::as_bool).unwrap_or(false)
    }
}
impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::Str(s.into())
    }
}
impl From<String> for Json {
    fn from(s: String) -> Json {
        Json::Str(s)
    }
}
impl From<f64> for Json {
    fn from(n: f64) -> Json {
        Json::Num(n)
    }
}
impl From<usize> for Json {
    fn from(n: usize) -> Json {
        Json::Num(n as f64)
    }
}
impl From<bool> for Json {
    fn from(b: bool) -> Json {
        Json::Bool(b)
    }
}
impl From<Vec<Json>> for Json {
    fn from(v: Vec<Json>) -> Json {
        Json::Arr(v)
    }
}
/// `obj! { "a": 1., "b": "x" }`
#[macro_export]
macro_rules! obj {
    ($($k:literal : $v:expr),* $(,)?) => { $crate::json::Json::Obj(vec![$(($k.to_string(), $crate::json::Json::from($v))),*]) };
}

pub fn quote(s: &str, o: &mut impl Write) -> fmt::Result {
    o.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' => o.write_str("\\\"")?,
            '\\' => o.write_str("\\\\")?,
            '\n' => o.write_str("\\n")?,
            '\r' => o.write_str("\\r")?,
            '\t' => o.write_str("\\t")?,
            c if c < ' ' || c == '\u{2028}' || c == '\u{2029}' => write!(o, "\\u{:04x}", c as u32)?,
            c => o.write_char(c)?,
        }
    }
    o.write_char('"')
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Num(n) if n.is_finite() => write!(f, "{n}"),
            Json::Num(_) => f.write_str("null"),
            Json::Str(s) => quote(s, f),
            Json::Arr(a) => {
                f.write_char('[')?;
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        f.write_char(',')?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_char(']')
            }
            Json::Obj(m) => {
                f.write_char('{')?;
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        f.write_char(',')?;
                    }
                    quote(k, f)?;
                    write!(f, ":{v}")?;
                }
                f.write_char('}')
            }
        }
    }
}

pub fn parse(s: &str) -> Option<Json> {
    let mut p = P { b: s.as_bytes(), i: 0 };
    let v = p.value(0)?;
    p.ws();
    (p.i == p.b.len()).then_some(v)
}

/// The same, or what is wrong and where, for people who have written it themselves.
pub fn read(s: &str) -> Result<Json, String> {
    let mut p = P { b: s.as_bytes(), i: 0 };
    let v = p.value(0);
    p.ws();
    match v {
        Some(v) if p.i == p.b.len() => return Ok(v),
        _ if p.i >= p.b.len() => return Err("the file ends too early: something is not closed".into()),
        _ => {}
    }
    let before = String::from_utf8_lossy(&p.b[..p.i]).into_owned();
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    let what = match p.b[p.i] {
        b'}' | b']' if before.trim_end().ends_with(',') => "there is a comma too many before this",
        b'"' => "a comma or a colon is missing before this",
        b'\'' => "texts are between \" and \", not between ' and '",
        _ => "this is not JSON",
    };
    Err(format!("line {line}, column {column}: {what}"))
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}
impl P<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| matches!(c, b' ' | b'\n' | b'\t' | b'\r')) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let ok = self.b.get(self.i) == Some(&c);
        self.i += ok as usize;
        ok
    }
    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        self.b[self.i..].starts_with(w.as_bytes()).then(|| {
            self.i += w.len();
            v
        })
    }
    fn value(&mut self, depth: u32) -> Option<Json> {
        self.ws();
        if depth > 200 {
            return None;
        }
        match *self.b.get(self.i)? {
            b'n' => self.word("null", Json::Null),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'"' => self.string().map(Json::Str),
            b'[' => {
                self.i += 1;
                let mut a = vec![];
                if self.eat(b']') {
                    return Some(Json::Arr(a));
                }
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Some(Json::Arr(a));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut m = vec![];
                if self.eat(b'}') {
                    return Some(Json::Obj(m));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    m.push((k, self.value(depth + 1)?));
                    if self.eat(b'}') {
                        return Some(Json::Obj(m));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            _ => {
                let s = self.i;
                while self.b.get(self.i).is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c)) {
                    self.i += 1;
                }
                std::str::from_utf8(&self.b[s..self.i]).ok()?.parse().ok().map(Json::Num)
            }
        }
    }
    fn hex(&mut self) -> Option<u32> {
        let v = u32::from_str_radix(std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?, 16).ok()?;
        self.i += 4;
        Some(v)
    }
    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut o = String::new();
        loop {
            let s = self.i;
            while !matches!(self.b.get(self.i)?, b'"' | b'\\') {
                self.i += 1;
            }
            o.push_str(std::str::from_utf8(&self.b[s..self.i]).ok()?);
            self.i += 1;
            if self.b[self.i - 1] == b'"' {
                return Some(o);
            }
            let c = *self.b.get(self.i)?;
            self.i += 1;
            o.push(match c {
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'u' => {
                    let mut v = self.hex()?;
                    if (0xd800..0xdc00).contains(&v) && self.b[self.i..].starts_with(b"\\u") {
                        self.i += 2;
                        let l = self.hex()?;
                        v = 0x10000 + ((v - 0xd800) << 10) + (l.wrapping_sub(0xdc00) & 0x3ff);
                    }
                    char::from_u32(v).unwrap_or('\u{fffd}')
                }
                c @ (b'"' | b'\\' | b'/') => c as char,
                _ => return None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let t = r#"{"a":[1,-2.5,true,null],"b":"x\n\"é😀","c":{}}"#;
        assert_eq!(parse(t).unwrap().to_string(), t);
        assert_eq!(parse(r#""\ud83d\ude00\u00e9""#), Some(Json::Str("😀é".into())));
        for bad in ["", "{", "[1,]", "{\"a\"}", "tru", "1 2", "\"a"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(read(t).unwrap().to_string(), t);
        for (bad, why) in [("{", "ends"), ("{\"a\": 1,\n }", "line 2, column 2: there is a comma too many"), ("{\"a\" \"b\"}", "column 6: a comma or a colon"), ("{'a': 1}", "column 2: texts are"), ("{\"é\": x}", "column 7"), ("1 2", "column 3")] {
            assert!(read(bad).unwrap_err().contains(why), "{bad}: {:?}", read(bad));
        }
        assert_eq!(obj! {"n": 3usize, "s": "q"}.to_string(), r#"{"n":3,"s":"q"}"#);
    }
}
