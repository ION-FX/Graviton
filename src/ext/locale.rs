//! The texts of an extension in several languages (`_locales/en/messages.json`).
use crate::json::{self, Json};
use std::collections::HashMap;

/// The language of Graviton's own interface, and what it is called on the web.
pub const LANGUAGE: &str = "en-US";

/// By their names in small letters: `$1` to `$9` stand for what is put in, and `$$` for a dollar sign.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texts(pub HashMap<String, String>);

/// Where the texts for a language may be, the best last.
pub fn folders(default: &str) -> Vec<String> {
    let mut l: Vec<String> = vec![];
    for n in [default, LANGUAGE.split('-').next().unwrap_or(LANGUAGE), &LANGUAGE.replace('-', "_")] {
        if !n.is_empty() && !l.iter().any(|x| x == n) {
            l.push(n.into());
        }
    }
    l
}

impl Texts {
    /// Adds those of a file. They take the place of those that are there.
    pub fn add(&mut self, file: &str) -> Result<(), String> {
        let j = json::read(file)?;
        let Json::Obj(l) = &j else { return Err("it is not an object".into()) };
        for (name, m) in l {
            let Some(text) = m.get("message").and_then(Json::as_str) else { return Err(format!("\u{201c}{name}\u{201d} has no \u{201c}message\u{201d}")) };
            let holders: HashMap<String, &str> = match m.get("placeholders") {
                Some(Json::Obj(p)) => p.iter().map(|(k, v)| (k.to_lowercase(), v.s("content"))).collect(),
                _ => HashMap::new(),
            };
            self.0.insert(name.to_lowercase(), settle(text, &holders));
        }
        Ok(())
    }

    /// The text with this name. `id` is that of the extension.
    pub fn get(&self, name: &str, id: &str) -> Option<String> {
        Some(match name.to_lowercase().as_str() {
            "@@extension_id" => id.into(),
            "@@ui_locale" => LANGUAGE.replace('-', "_"),
            "@@bidi_dir" => "ltr".into(),
            "@@bidi_reversed_dir" => "rtl".into(),
            "@@bidi_start_edge" => "left".into(),
            "@@bidi_end_edge" => "right".into(),
            n => fill(self.0.get(n)?, &[]),
        })
    }
    /// Puts texts where `__MSG_name__` is. What there is no text for stays as it is.
    pub fn put(&self, t: &str, id: &str) -> String {
        let (mut out, mut rest) = (String::with_capacity(t.len()), t);
        while let Some(i) = rest.find("__MSG_") {
            let name = &rest[i + 6..];
            let end = name.find("__").filter(|e| name[..*e].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'@'));
            match end.and_then(|e| Some((e, self.get(&name[..e], id)?))) {
                Some((e, m)) => {
                    out += &rest[..i];
                    out += &m;
                    rest = &name[e + 2..];
                }
                None => {
                    out += &rest[..i + 6];
                    rest = name;
                }
            }
        }
        out + rest
    }
}

/// Puts what a file says about its placeholders in their place: `$NAME$`.
fn settle(t: &str, holders: &HashMap<String, &str>) -> String {
    let (mut out, mut rest) = (String::new(), t);
    while let Some(i) = rest.find('$') {
        out += &rest[..i];
        let r = &rest[i + 1..];
        let end = r.find('$').filter(|e| *e > 0 && r[..*e].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'@'));
        if let Some((e, h)) = end.and_then(|e| Some((e, holders.get(&r[..e].to_lowercase())?))) {
            out += h;
            rest = &r[e + 1..];
        } else if let Some(r) = r.strip_prefix('$') {
            out += "$$";
            rest = r;
        } else {
            out.push('$');
            rest = r;
        }
    }
    out + rest
}
/// Puts in what somebody wants to have in there.
pub fn fill(t: &str, with: &[&str]) -> String {
    let mut out = String::new();
    let mut l = t.chars().peekable();
    while let Some(c) = l.next() {
        match (c, l.peek().copied()) {
            ('$', Some('$')) => {
                l.next();
                out.push('$');
            }
            ('$', Some(d @ '1'..='9')) => {
                l.next();
                out += with.get(d as usize - '1' as usize).copied().unwrap_or("");
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn texts_in_languages() {
        let mut t = Texts::default();
        t.add(r#"{"Name": {"message": "Old"}, "hi": {"message": "Hi $USER$, $$5 for $COUNT$ $x", "placeholders": {"user": {"content": "$1", "example": "Ann"}, "Count": {"content": "3"}}}}"#).unwrap();
        t.add(r#"{"name": {"message": "New"}}"#).unwrap();
        assert_eq!(t.get("NAME", "x").as_deref(), Some("New"));
        assert_eq!(t.0["hi"], "Hi $1, $$5 for 3 $x");
        assert_eq!(fill(&t.0["hi"], &["Bo"]), "Hi Bo, $5 for 3 $x");
        assert_eq!(t.put("a { b: url(chrome-extension://__MSG_@@extension_id__/x) } __MSG_none__ __MSG_name__!__MSG_", "abc"), "a { b: url(chrome-extension://abc/x) } __MSG_none__ New!__MSG_");
        assert!(t.add("{").is_err() && t.add("[]").is_err() && t.add(r#"{"a": {}}"#).unwrap_err().contains("\u{201c}a\u{201d}"));
        assert_eq!(folders("sv"), ["sv", "en", "en_US"]);
        assert_eq!(folders("en"), ["en", "en_US"]);
    }
}
