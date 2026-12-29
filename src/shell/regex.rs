//! Small backtracking matcher for the regular expressions in filter lists.

enum Node {
    Byte(u8),
    Set([u64; 4]),
    Start,
    End,
    Edge(bool),
    /// With its number, if it is to be known what it has matched.
    Group(Vec<Vec<Node>>, Option<usize>),
    /// Repeats `.0` at least `.1` and at most `.2` times; `.3`: as few as possible.
    Many(Box<Node>, u32, u32, bool),
    /// Looks ahead without moving; `.1`: whether it has to match.
    Look(Vec<Vec<Node>>, bool),
}

/// With the number of its groups.
pub struct Regex(Vec<Vec<Node>>, usize);

fn has(m: &[u64; 4], b: u8) -> bool {
    m[b as usize >> 6] >> (b & 63) & 1 != 0
}
fn put(m: &mut [u64; 4], b: u8) {
    m[b as usize >> 6] |= 1 << (b & 63);
}
fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

struct Reader<'a> {
    p: &'a [u8],
    i: usize,
    /// Capital letters in the pattern match small ones; the text has no others.
    fold: bool,
    groups: usize,
}
/// What an attempt has left, and what the groups have matched so far.
struct Try {
    fuel: u32,
    /// How many more calls of `run` fit into each other. Some threads that ask have a small stack.
    deep: u32,
    groups: Vec<Option<(usize, usize)>>,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.p.get(self.i).copied()
    }
    fn eat(&mut self, s: &[u8]) -> bool {
        let r = self.p[self.i..].starts_with(s);
        self.i += if r { s.len() } else { 0 };
        r
    }
    fn alts(&mut self, depth: u32) -> Option<Vec<Vec<Node>>> {
        let mut v = vec![vec![]];
        while let Some(c) = self.peek() {
            match c {
                b')' => break,
                b'|' => {
                    self.i += 1;
                    v.push(vec![]);
                }
                _ => {
                    let n = self.node(depth)?;
                    v.last_mut()?.push(n);
                }
            }
        }
        Some(v)
    }
    fn node(&mut self, depth: u32) -> Option<Node> {
        if depth > 12 {
            return None;
        }
        let c = self.peek()?;
        self.i += 1;
        let one = match c {
            b'^' => return Some(Node::Start),
            b'$' => return Some(Node::End),
            b'.' => Node::Set([!0; 4]),
            b'[' => Node::Set(self.set()?),
            b'\\' if self.eat(b"b") => return Some(Node::Edge(true)),
            b'\\' if self.eat(b"B") => return Some(Node::Edge(false)),
            b'\\' => self.escape()?,
            b'(' => {
                let look = if self.eat(b"?=") { Some(true) } else if self.eat(b"?!") { Some(false) } else { None };
                let mut no = None;
                if look.is_none() && !self.eat(b"?:") {
                    // A name is of no use here, but the group counts.
                    if self.eat(b"?P<") || !self.p[self.i..].starts_with(b"?<=") && !self.p[self.i..].starts_with(b"?<!") && self.eat(b"?<") {
                        self.i += self.p[self.i..].iter().position(|c| *c == b'>')? + 1;
                    } else if self.peek() == Some(b'?') {
                        return None;
                    }
                    no = Some(self.groups);
                    self.groups += 1;
                }
                let a = self.alts(depth + 1)?;
                if !self.eat(b")") {
                    return None;
                }
                match look {
                    Some(want) => return Some(Node::Look(a, want)),
                    None => Node::Group(a, no),
                }
            }
            b'*' | b'+' | b'?' => return None,
            c => self.byte(c),
        };
        let (lo, hi) = match self.peek() {
            Some(b'*') => (0, u32::MAX),
            Some(b'+') => (1, u32::MAX),
            Some(b'?') => (0, 1),
            Some(b'{') => {
                let n = self.p[self.i..].iter().position(|c| *c == b'}')?;
                let t = std::str::from_utf8(&self.p[self.i + 1..self.i + n]).ok()?;
                self.i += n;
                match t.split_once(',') {
                    None => (t.parse().ok()?, t.parse().ok()?),
                    Some((a, "")) => (a.parse().ok()?, u32::MAX),
                    Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
                }
            }
            _ => return Some(one),
        };
        self.i += 1;
        let lazy = self.eat(b"?");
        Some(Node::Many(Box::new(one), lo, hi, lazy))
    }
    fn byte(&self, c: u8) -> Node {
        Node::Byte(if self.fold { c.to_ascii_lowercase() } else { c })
    }
    fn class(c: u8, m: &mut [u64; 4]) -> bool {
        let f: fn(u8) -> bool = match c.to_ascii_lowercase() {
            b'd' => |b| b.is_ascii_digit(),
            b'w' => word,
            b's' => |b| b.is_ascii_whitespace(),
            _ => return false,
        };
        (0..=255).filter(|b| f(*b) == c.is_ascii_lowercase()).for_each(|b| put(m, b));
        true
    }
    fn single(&mut self, c: u8) -> Option<u8> {
        Some(match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'x' => {
                let h = std::str::from_utf8(self.p.get(self.i..self.i + 2)?).ok()?;
                self.i += 2;
                u8::from_str_radix(h, 16).ok()?
            }
            // Back references and the like.
            c if c.is_ascii_alphanumeric() => return None,
            c => c,
        })
    }
    fn escape(&mut self) -> Option<Node> {
        let c = self.peek()?;
        self.i += 1;
        let mut m = [0; 4];
        if Self::class(c, &mut m) {
            return Some(Node::Set(m));
        }
        let c = self.single(c)?;
        Some(self.byte(c))
    }
    fn set(&mut self) -> Option<[u64; 4]> {
        let not = self.eat(b"^");
        let mut m = [0; 4];
        let mut from = None;
        loop {
            let mut c = self.peek()?;
            self.i += 1;
            if c == b']' {
                break;
            }
            if c == b'\\' {
                c = self.peek()?;
                self.i += 1;
                if Self::class(c, &mut m) {
                    from = None;
                    continue;
                }
                c = if c == b'b' { 8 } else { self.single(c)? };
            } else if c == b'-' && from.is_some() && self.peek() != Some(b']') {
                let mut to = self.peek()?;
                self.i += 1;
                if to == b'\\' {
                    let c = self.peek()?;
                    self.i += 1;
                    to = self.single(c)?;
                }
                (from.take()?..=to).for_each(|b| put(&mut m, b));
                continue;
            }
            put(&mut m, c);
            from = Some(c);
        }
        if self.fold {
            (b'A'..=b'Z').filter(|b| has(&m, *b)).collect::<Vec<_>>().into_iter().for_each(|b| put(&mut m, b + 32));
        }
        Some(if not { m.map(|x| !x) } else { m })
    }
}

/// See `Try::deep`. All of them need less than 160 KB.
const DEEP: u32 = 200;

type Then<'a> = &'a mut dyn FnMut(usize, &mut Try) -> bool;

fn step(n: &Node, s: &[u8], i: usize) -> bool {
    match n {
        Node::Byte(b) => s.get(i) == Some(b),
        Node::Set(m) => s.get(i).is_some_and(|b| has(m, *b)),
        _ => false,
    }
}

/// Matches `n` at `i`, then asks `then` about the place where it ended.
fn run(n: &[Node], s: &[u8], i: usize, t: &mut Try, then: Then) -> bool {
    if t.deep == 0 {
        // Nothing that is found after this would be right.
        t.fuel = 0;
        return false;
    }
    t.deep -= 1;
    let r = walk(n, s, i, t, then);
    t.deep += 1;
    r
}
fn walk(n: &[Node], s: &[u8], mut i: usize, t: &mut Try, then: Then) -> bool {
    for (at, x) in n.iter().enumerate() {
        if t.fuel == 0 {
            return false;
        }
        t.fuel -= 1;
        let rest = &n[at + 1..];
        let edge = |i: usize| (i > 0 && word(s[i - 1])) != s.get(i).is_some_and(|b| word(*b));
        match x {
            Node::Byte(_) | Node::Set(_) if step(x, s, i) => i += 1,
            Node::Start if i == 0 => {}
            Node::End if i == s.len() => {}
            Node::Edge(want) if edge(i) == *want => {}
            Node::Look(a, want) if a.iter().any(|a| run(a, s, i, t, &mut |_, _| true)) == *want && t.fuel > 0 => {}
            Node::Group(a, no) => return a.iter().any(|a| run(a, s, i, t, &mut |j, t| {
                let Some(no) = *no else { return run(rest, s, j, t, then) };
                let was = std::mem::replace(&mut t.groups[no], Some((i, j)));
                let r = run(rest, s, j, t, then);
                if !r {
                    t.groups[no] = was;
                }
                r
            })),
            Node::Many(x, lo, hi, lazy) if matches!(**x, Node::Byte(_) | Node::Set(_)) => {
                let most = (0..*hi as usize).take_while(|k| step(x, s, i + k)).count();
                let lo = *lo as usize;
                let mut go = |k: usize| run(rest, s, i + k, t, then);
                return lo <= most && if *lazy { (lo..=most).any(&mut go) } else { (lo..=most).rev().any(&mut go) };
            }
            Node::Many(x, lo, hi, lazy) => return many(x, (*lo, *hi, *lazy), s, i, t, &mut |j, t| run(rest, s, j, t, then)),
            _ => return false,
        }
    }
    then(i, t)
}

fn many(x: &Node, (lo, hi, lazy): (u32, u32, bool), s: &[u8], i: usize, t: &mut Try, then: Then) -> bool {
    if lo == 0 && lazy && then(i, t) {
        return true;
    }
    let less = (lo.saturating_sub(1), if hi == u32::MAX { hi } else { hi.saturating_sub(1) }, lazy);
    // An empty round would go on for ever.
    if hi > 0 && run(std::slice::from_ref(x), s, i, t, &mut |j, t| (j > i || lo > 0) && many(x, less, s, j, t, then)) {
        return true;
    }
    lo == 0 && !lazy && then(i, t)
}

impl Regex {
    /// `None` if it uses something this matcher does not know.
    pub fn new(p: &str, fold: bool) -> Option<Regex> {
        let mut r = Reader { p: p.as_bytes(), i: 0, fold, groups: 1 };
        let a = r.alts(0)?;
        (r.i == p.len()).then_some(Regex(a, r.groups))
    }
    /// Pieces of text that are in everything this matches, in their order.
    pub fn literals(&self) -> Vec<String> {
        fn collect(n: &[Node], v: &mut Vec<String>) {
            for x in n {
                match x {
                    Node::Byte(b) => v.last_mut().unwrap().push(*b as char),
                    Node::Group(a, _) if a.len() == 1 => collect(&a[0], v),
                    Node::Start | Node::Edge(_) | Node::Look(..) => {}
                    _ => v.push(String::new()),
                }
            }
        }
        let mut v = vec![String::new()];
        if let [one] = &self.0[..] {
            collect(one, &mut v);
        }
        v.retain(|s| s.len() > 1);
        v
    }
    pub fn is_match(&self, s: &str) -> bool {
        self.find(s).is_some()
    }
    /// Where the first match is, and then where each group is in there.
    pub fn find(&self, s: &str) -> Option<Vec<Option<(usize, usize)>>> {
        let s = s.as_bytes();
        let starts = if self.0.iter().all(|a| matches!(a.first(), Some(Node::Start))) { 0 } else { s.len() };
        // With a limit on each attempt and on all of them, no pattern can hold up the network.
        let mut total = 60_000u32;
        let mut t = Try { fuel: 0, deep: DEEP, groups: vec![None; self.1] };
        (0..=starts).any(|i| {
            t.fuel = total.min(2_000);
            let had = t.fuel;
            let r = self.0.iter().any(|a| run(a, s, i, &mut t, &mut |j, t| {
                t.groups[0] = Some((i, j));
                true
            }));
            total -= had - t.fuel;
            r
        }).then_some(t.groups)
    }
}

#[cfg(test)]
mod tests {
    use super::Regex;
    /// However long an address is, its end is not that of the thread.
    #[test]
    fn deep_ones_end() {
        std::thread::Builder::new().stack_size(192 << 10).spawn(|| {
            let long = "a".repeat(3000);
            for p in [r"(?:[a-z]|\d)*x", r"((([a-z]|\d)))*x", r"(?:(?=a)(?:[a-z]|\d)+?)*x", r"(?:[a-z]|\d)*?x"] {
                assert!(!Regex::new(p, true).unwrap().is_match(&long), "{p}");
            }
            assert!(Regex::new(r"^(?:[a-z]|\d)*x", true).unwrap().is_match(&("a1".repeat(30) + "x")));
        }).unwrap().join().unwrap();
    }
    #[test]
    fn regular_expressions() {
        let m = |p: &str, s: &str| Regex::new(p, true).unwrap().is_match(s);
        assert!(m(r"^https?:\/\/(?:www\.|[a-z0-9]{7,10}\.)?[-a-z0-9]{5,}\.(?:com|bid|link)\/[a-z]+\.js$", "https://abcdefg.evil-site.com/ad.js"));
        assert!(!m(r"^https?:\/\/[-a-z0-9]{5,}\.(?:com|bid)\/[a-z]+\.js$", "https://evil-site.org/ad.js"));
        assert!(m(r"\/[0-9a-f]{32}\/invoke\.js", "https://x.org/0123456789abcdef0123456789abcdef/invoke.js"));
        assert!(!m(r"\/[0-9a-f]{32}\/invoke\.js", "https://x.org/0123456789abcdef/invoke.js"));
        assert!(m(r"^(?!.*(?:good|fine)).*\.js", "http://a.com/x.js") && !m(r"^(?!.*(?:good|fine)).*\.js", "http://a.com/fine.js"));
        assert!(m(r"\bads?\b", "x/ad/y") && !m(r"\bads?\b", "x/admin/y"));
        assert!(m("(ab|a)*c", "zabaabc") && m("a.{2,}?z", "abcz") && !m("^a.{2,}z", "abz") && m(r"[^\/]+\.JS", "/a.js"));
        assert!(m(r"^[\w-]+\.x\d$", "a-b_c.x1") && !m(r"^\D+$", "ab1"));
        assert!(Regex::new(r"(a)\1", true).is_none() && Regex::new("(?<=a)b", true).is_none() && Regex::new("(a", true).is_none());
        assert_eq!(Regex::new(r"^https?:\/\/a(?:\.good\.)(x|y)\/lib\d+", true).unwrap().literals(), ["http", "://a.good.", "/lib"]);
        let g = |p: &str, s: &str| Regex::new(p, true).unwrap().find(s).unwrap().into_iter().map(|g| g.map_or("-", |(a, b)| &s[a..b]).to_string()).collect::<Vec<_>>();
        assert_eq!(g(r"^https?://(?:www\.)?([^/]+)/(a|b)?(?<rest>.*)$", "http://www.x.org/q?1"), ["http://www.x.org/q?1", "x.org", "-", "q?1"]);
        assert_eq!(g("(a)|b(c+)", "xbccd"), ["bcc", "-", "cc"]);
        // Would take ages without a limit.
        assert!(!m("(a+)+b", &"a".repeat(200)));
    }
}
