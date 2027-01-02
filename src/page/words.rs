//! What `Intl` needs from the browser: the words of the languages, and how each of them sorts.
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// One line for each locale: its name, its words and patterns, and its names of regions and languages (JSON).
const LOCALES: &str = include_str!("js/locales.txt");

/// The words for exactly the locale `name`, or with `names` those for regions and languages.
pub fn locale(name: &str, names: bool) -> Option<&'static str> {
    static ALL: OnceLock<HashMap<&'static str, [&'static str; 2]>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        LOCALES.lines().filter_map(|l| {
            let mut p = l.split('\t');
            Some((p.next()?, [p.next()?, p.next()?]))
        }).collect()
    });
    all.get(name).map(|l| l[names as usize])
}

/// Letters that a language has in places of their own: after which letter, and those that follow it, in
/// order. Those with `=` between them differ only as with an accent, and those that begin with it are only
/// that far from the letter that they follow. Accents are marks of their own (NFD).
fn own_letters(lang: &str) -> &'static [(char, &'static str)] {
    match lang {
        "sv" | "fi" => &[('y', "=u\u{308}"), ('z', "a\u{30a} a\u{308}=æ o\u{308}=ø")],
        "da" | "nb" => &[('y', "=u\u{308}"), ('z', "æ=a\u{308} ø=o\u{308}=o\u{30b} a\u{30a}=aa")],
        "et" => &[('s', "s\u{30c} z z\u{30c}"), ('w', "o\u{303} a\u{308} o\u{308} u\u{308}")],
        "lv" => &[('c', "c\u{30c}"), ('g', "g\u{327}"), ('i', "=y"), ('k', "k\u{327}"), ('l', "l\u{327}"), ('n', "n\u{327}"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "lt" => &[('c', "c\u{30c}"), ('i', "=y"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "pl" => &[('a', "a\u{328}"), ('c', "c\u{301}"), ('e', "e\u{328}"), ('l', "ł"), ('n', "n\u{301}"), ('o', "o\u{301}"), ('s', "s\u{301}"), ('z', "z\u{301} z\u{307}")],
        "cs" => &[('c', "c\u{30c}"), ('h', "ch"), ('r', "r\u{30c}"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "sk" => &[('a', "a\u{308}"), ('c', "c\u{30c}"), ('h', "ch"), ('o', "o\u{302}"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "hu" => &[('c', "cs"), ('d', "dz dzs"), ('g', "gy"), ('l', "ly"), ('n', "ny"), ('o', "o\u{308}=o\u{30b}"), ('s', "sz"), ('t', "ty"), ('u', "u\u{308}=u\u{30b}"), ('z', "zs")],
        "hr" => &[('c', "c\u{30c} c\u{301}"), ('d', "dz\u{30c} đ"), ('l', "lj"), ('n', "nj"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "sl" => &[('c', "c\u{30c} c\u{301}"), ('d', "đ"), ('s', "s\u{30c}"), ('z', "z\u{30c}")],
        "ro" => &[('a', "a\u{306} a\u{302}"), ('i', "i\u{302}"), ('s', "s\u{326}=s\u{327}"), ('t', "t\u{326}=t\u{327}")],
        "tr" => &[('c', "c\u{327}"), ('g', "g\u{306}"), ('h', "ı"), ('o', "o\u{308}"), ('s', "s\u{327}"), ('u', "u\u{308}")],
        "es" => &[('n', "n\u{303}")],
        "vi" => &[('a', "a\u{306} a\u{302}"), ('d', "đ"), ('e', "e\u{302}"), ('o', "o\u{302} o\u{31b}"), ('u', "u\u{31b}")],
        _ => &[],
    }
}

/// The letters of its own that a language has, by their first character: each with its place, and how far it
/// is from the first one there. `plain` if none of them is ASCII.
#[derive(Default)]
struct Own {
    by: HashMap<char, Vec<(Vec<char>, u32, u16)>>,
    plain: bool,
}
/// The place of every ASCII character in lower case, and 0 for those that do not count.
type Places = [u8; 128];
thread_local! {
    static OWN: RefCell<HashMap<String, Rc<Own>>> = RefCell::default();
}
fn table(lang: &str) -> Rc<Own> {
    OWN.with_borrow_mut(|all| {
        if let Some(t) = all.get(lang) {
            return t.clone();
        }
        let mut t = Own { plain: true, ..Default::default() };
        for (after, l) in own_letters(lang) {
            for (i, same) in l.split(' ').enumerate() {
                let place = if same.starts_with('=') { letter(*after) } else { letter(*after) + 1 + i as u32 };
                for (k, s) in same.split('=').enumerate().filter(|s| !s.1.is_empty()) {
                    let s: Vec<char> = s.chars().collect();
                    t.plain &= !s.iter().all(char::is_ascii);
                    t.by.entry(s[0]).or_default().push((s, place, k as u16));
                }
            }
        }
        // The longest go first.
        t.by.values_mut().for_each(|l| l.sort_by_key(|x| std::cmp::Reverse(x.0.len())));
        let t = Rc::new(t);
        if all.len() < 64 {
            all.insert(lang.into(), t.clone());
        }
        t
    })
}

const SIGNS: &str = "\t\n\u{b}\u{c}\r \u{a0}_-\u{2010}\u{2011}\u{2013}\u{2014},;:!¡?¿.…'‘’\"“”«»()[]{}§¶@*/\\&#%‰†‡•`´^¯°©®+±÷×<=>|¦~¤¢$£¥€";
const DIGITS: u32 = 0x20_0000;
const LATIN: u32 = 0x30_0000;
const OTHERS: u32 = 0x40_0000;
fn letter(c: char) -> u32 {
    LATIN + (c as u32 - 'a' as u32) * 0x100
}
/// How `c`, in lower case, sorts among all other characters.
fn weight(c: char) -> u32 {
    match c {
        'a'..='z' => letter(c),
        '0'..='9' => DIGITS + c as u32 - 48,
        _ if c.is_alphanumeric() => OTHERS + c as u32 * 4,
        _ => SIGNS.chars().position(|s| s == c).map_or(0x1000 + c as u32, |i| i as u32 + 1),
    }
}

/// What text is compared by: letters first, then accents, then small and capital ones.
#[derive(Default)]
struct Key {
    letters: Vec<u32>,
    marks: Vec<u16>,
    large: Vec<bool>,
}
impl Key {
    fn new(s: &str, own: &Own, numeric: bool, skip_signs: bool) -> Key {
        let c: Vec<char> = s.chars().collect();
        let low: Vec<char> = c.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
        let (mut k, mut i) = (Key { letters: Vec::with_capacity(c.len()), marks: Vec::with_capacity(c.len()), large: Vec::with_capacity(c.len()) }, 0);
        while i < c.len() {
            let (l, large) = (low[i], c[i] != low[i]);
            if let Some((s, w, mark)) = own.by.get(&l).and_then(|o| o.iter().find(|o| low[i..].starts_with(&o.0))) {
                k.add(*w, *mark, large);
                i += s.len();
                continue;
            }
            i += 1;
            match l {
                '\u{300}'..='\u{36f}' => k.marks.push(ACCENTS.iter().position(|a| *a == l).map_or(l as u16, |i| 2 + i as u16)),
                '0'..='9' if numeric => {
                    let mut end = i;
                    while end < c.len() && c[end].is_ascii_digit() {
                        end += 1;
                    }
                    let zeros = c[i - 1..end].iter().take_while(|c| **c == '0').count().min(end - i);
                    // Those with more digits are larger.
                    k.add(DIGITS + 0x100 + (end - i - zeros).min(0xffff) as u32, 0, false);
                    c[i - 1 + zeros..end].iter().for_each(|d| k.add(weight(*d), 0, false));
                    i = end;
                }
                'æ' | 'œ' | 'ß' => {
                    let (a, b) = match l {
                        'æ' => ('a', 'e'),
                        'œ' => ('o', 'e'),
                        _ => ('s', 's'),
                    };
                    k.add(letter(a), 1, large);
                    k.add(letter(b), 1, large);
                }
                'ø' => k.add(letter('o'), 1, large),
                'đ' => k.add(letter('d'), 1, large),
                'ł' => k.add(letter('l'), 1, large),
                'ð' => k.add(letter('d') + 0x80, 0, large),
                'ħ' => k.add(letter('h'), 1, large),
                'ı' => k.add(letter('i') + 0x80, 0, large),
                'ŋ' => k.add(letter('n') + 0x80, 0, large),
                'þ' => k.add(letter('t') + 0x80, 0, large),
                // A letter of its own in Cyrillic, not one with an accent.
                'и' if c.get(i) == Some(&'\u{306}') => {
                    k.add(weight(l) + 1, 0, large);
                    i += 1;
                }
                _ if c[i - 1].is_control() && !c[i - 1].is_whitespace() => {}
                _ => {
                    let w = weight(l);
                    if !(skip_signs && w < DIGITS) {
                        k.add(w, 0, large);
                    }
                }
            }
        }
        k
    }
    fn add(&mut self, letter: u32, mark: u16, large: bool) {
        self.letters.push(letter);
        self.marks.push(1 + mark);
        self.large.push(large);
    }
}

/// In the order of Unicode's table. Others come after them.
const ACCENTS: [char; 13] = ['\u{301}', '\u{300}', '\u{306}', '\u{302}', '\u{30c}', '\u{30a}', '\u{308}', '\u{30b}', '\u{303}', '\u{307}', '\u{327}', '\u{328}', '\u{304}'];

/// Compares text without joined accents (NFD) as in the language `lang`. The lowest bits of `how` say what
/// counts besides the letters (1: accents, 2: capitals); then come numbers by their size (4), no signs (8)
/// and capitals first (16).
pub fn collate(a: &str, b: &str, lang: &str, how: u32) -> Ordering {
    let own = table(lang);
    // Nearly all text that is sorted is like this, and long lists are compared a million times.
    if how & 12 == 0 && a.is_ascii() && b.is_ascii() && own.plain {
        return plain(a.as_bytes(), b.as_bytes(), how);
    }
    let [a, b] = [a, b].map(|s| Key::new(s, &own, how & 4 != 0, how & 8 != 0));
    let large = || if how & 16 != 0 { b.large.cmp(&a.large) } else { a.large.cmp(&b.large) };
    let mut r = a.letters.cmp(&b.letters);
    if how & 1 != 0 {
        r = r.then_with(|| a.marks.cmp(&b.marks));
    }
    if how & 2 != 0 {
        r = r.then_with(large);
    }
    r
}

/// The places of all ASCII characters.
pub fn places() -> &'static Places {
    static PLACES: OnceLock<Places> = OnceLock::new();
    PLACES.get_or_init(|| {
        let w: [u32; 128] = std::array::from_fn(|i| (i as u8 as char).to_ascii_lowercase()).map(|c: char| if c.is_control() && !c.is_whitespace() { 0 } else { weight(c) });
        let mut all = w.to_vec();
        all.push(0);
        all.sort_unstable();
        all.dedup();
        w.map(|x| all.binary_search(&x).unwrap_or(0) as u8)
    })
}
/// Whether ASCII text goes by those alone in a language.
pub fn is_plain(lang: &str) -> bool {
    table(lang).plain
}

/// The same for ASCII text, without letters that stand for others.
fn plain(a: &[u8], b: &[u8], how: u32) -> Ordering {
    let places = places();
    let [mut x, mut y] = [a, b].map(|s| s.iter().map(|c| (places[*c as usize], c.is_ascii_uppercase())).filter(|c| c.0 != 0));
    let mut large = Ordering::Equal;
    loop {
        match (x.next(), y.next()) {
            (None, None) => return if how & 2 == 0 { Ordering::Equal } else if how & 16 != 0 { large.reverse() } else { large },
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(a), Some(b)) => {
                if a.0 != b.0 {
                    return a.0.cmp(&b.0);
                }
                large = large.then(a.1.cmp(&b.1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(lang: &str, how: u32, l: &str) -> String {
        let mut v: Vec<&str> = l.split(' ').collect();
        v.sort_by(|a, b| collate(a, b, lang, how));
        v.join(" ")
    }
    #[test]
    fn sorts_as_the_language_does() {
        // With the accents as marks of their own.
        assert_eq!(sorted("sv", 3, "zebra A\u{30a}sa a\u{308}rta apa O\u{308} o\u{308}l Adam e\u{301} e f"), "Adam apa e e\u{301} f zebra A\u{30a}sa a\u{308}rta O\u{308} o\u{308}l");
        assert_eq!(sorted("en", 3, "zebra A\u{30a}sa a\u{308}rta apa b B a A"), "a A apa a\u{308}rta A\u{30a}sa b B zebra");
        assert_eq!(sorted("da", 3, "a\u{30a} æ ø z a aa"), "a z æ ø a\u{30a} aa");
        assert_eq!(sorted("cs", 3, "d ch c h i c\u{30c}"), "c c\u{30c} d h ch i");
        assert_eq!(sorted("de", 3, "a\u{308} z a b ß ss st"), "a a\u{308} b ss ß st z");
        assert_eq!(sorted("en", 7, "a10 a9 a1 B2 a010x"), "a1 a9 a10 a010x B2");
        assert_eq!(sorted("en", 3, "b 10 9 _x -y"), "_x -y 10 9 b");
    }
    #[test]
    fn plain_text_is_sorted_alike() {
        let l = ["", "a", "A", "ab", "Ab", "aB", "a b", "a-b", "b", "B1", "b10", "b9", "_", "\u{1}a", "zebra", "Zebra", "zeBra"];
        for (a, b, how) in l.iter().flat_map(|a| l.iter().map(move |b| (a, b))).flat_map(|(a, b)| [0, 1, 2, 3, 19].map(|h| (a, b, h))) {
            let [x, y] = [a, b].map(|s| Key::new(s, &table("en"), false, false));
            let long = x.letters.cmp(&y.letters).then(if how & 2 == 0 { Ordering::Equal } else if how & 16 != 0 { y.large.cmp(&x.large) } else { x.large.cmp(&y.large) });
            assert_eq!(collate(a, b, "en", how), long, "{a:?} {b:?} {how}");
        }
    }
    #[test]
    fn some_differences_do_not_count() {
        let same = |a, b, lang, how| collate(a, b, lang, how) == Ordering::Equal;
        assert!(same("a", "A", "en", 0) && same("a", "a\u{301}", "en", 0) && !same("a", "a\u{308}", "sv", 0));
        assert!(same("a", "A", "en", 1) && !same("a", "a\u{301}", "en", 1));
        assert!(!same("a", "A", "en", 2) && same("a", "a\u{301}", "en", 2));
        assert!(same("a-b", "ab", "en", 3 | 8) && same("007", "7", "en", 3 | 4));
    }
    #[test]
    fn every_locale_has_words() {
        for l in LOCALES.lines() {
            let p: Vec<_> = l.split('\t').collect();
            assert!(p.len() == 3 && p[1].starts_with('{') && p[2].ends_with('}'), "{}", p[0]);
        }
        assert!(locale("sv", false).unwrap().contains("onsdag") && locale("sv", true).unwrap().contains("Sverige") && locale("xx", false).is_none());
    }
    #[test]
    fn any_text_can_be_compared() {
        let l = ["", "\u{301}", "0", "000", "ß", "\u{0}", "\u{fffd}", "a\u{30a}\u{301}", "c", "ch", "и\u{306}", "и", "😀", "I\u{307}", "123456789012345678901234567890"];
        for lang in ["sv", "cs", "tr", "hu", "en", ""] {
            for how in 0..32 {
                for a in l {
                    for b in l {
                        assert_eq!(collate(a, b, lang, how), collate(b, a, lang, how).reverse(), "{a:?} {b:?} {lang} {how}");
                    }
                }
            }
        }
    }
}
