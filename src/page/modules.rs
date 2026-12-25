//! Finds the static imports of a module without a full parser.

fn is_id(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// Skips a quoted string starting at `i`; returns the index after it.
fn quoted(b: &[u8], mut i: usize) -> usize {
    let q = b[i];
    i += 1;
    while i < b.len() && b[i] != q && b[i] != b'\n' {
        i += 1 + (b[i] == b'\\') as usize;
    }
    (i + 1).min(b.len())
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b[i.min(b.len())..].starts_with(b"/*") {
            i = b[i + 2..].windows(2).position(|w| w == b"*/").map_or(b.len(), |p| i + p + 4);
        } else if b[i.min(b.len())..].starts_with(b"//") {
            i = b[i..].iter().position(|c| *c == b'\n').map_or(b.len(), |p| i + p);
        } else {
            return i;
        }
    }
}

/// The module that an `import` or `export` names whose keyword ends at `i`.
fn specifier(src: &str, i: usize, import: bool) -> Option<String> {
    let b = src.as_bytes();
    let j = skip_ws(b, i);
    match b.get(j)? {
        b'"' | b'\'' if import => src.get(j + 1..quoted(b, j) - 1).map(Into::into),
        c if *c == b'{' || *c == b'*' || import && is_id(*c) => from_clause(src, j),
        _ => None,
    }
}

/// Where the last thing starts that looks like the import of a module, be it code or not. Bundles have
/// their imports at the start, so that most of their text need not be read as code. Looks at every byte
/// only once or twice, whatever the text is.
fn last_import(src: &str) -> Option<usize> {
    let b = src.as_bytes();
    // The first closing brace after what was looked at last.
    let (mut brace, mut seen) = (b.len(), b.len());
    src.rmatch_indices("port").map(|(i, _)| i).find(|&i| {
        let import = src[..i].ends_with("im");
        if !import && !src[..i].ends_with("ex") {
            return false;
        }
        let space = |i: usize| b[i..].iter().position(|c| !c.is_ascii_whitespace()).map_or(b.len(), |p| i + p);
        let j = space(i + 4);
        match b.get(j) {
            Some(b'{') => {
                brace = b[j..seen.max(j)].iter().position(|c| *c == b'}').map_or(brace, |p| j + p);
                seen = j;
                let k = space((brace + 1).min(b.len()));
                b[k..].starts_with(b"from") || b[k..].starts_with(b"/")
            }
            Some(b'*' | b'/') => true,
            Some(b'"' | b'\'') => import,
            Some(c) => import && j > i + 4 && is_id(*c),
            None => false,
        }
    })
}

/// The specifiers of `import … from "x"`, `import "x"` and `export … from "x"`.
pub fn imports(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let Some(end) = last_import(src) else { return vec![] };
    let mut out = vec![];
    // Open brackets; `true` marks a `${` inside a template literal.
    let mut stack: Vec<(u8, bool)> = vec![];
    let mut i = 0;
    // Whether a `/` here would start a regular expression.
    let mut regex = true;
    let mut prev = 0u8;
    while i < end {
        let c = b[i];
        match c {
            _ if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'/' if matches!(b.get(i + 1), Some(b'/' | b'*')) => {
                i = skip_ws(b, i);
                continue;
            }
            b'"' | b'\'' => {
                i = quoted(b, i);
                regex = false;
            }
            b'`' => {
                i = template(b, i + 1, &mut stack);
                regex = stack.last().is_some_and(|s| s.1) && b[i - 1] == b'{';
            }
            b'/' if regex => {
                let mut class = false;
                i += 1;
                while i < b.len() && b[i] != b'\n' && (class || b[i] != b'/') {
                    match b[i] {
                        b'\\' => i += 1,
                        b'[' => class = true,
                        b']' => class = false,
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
                while i < b.len() && is_id(b[i]) {
                    i += 1;
                }
                regex = false;
            }
            b'(' | b'[' | b'{' => {
                stack.push((c, false));
                i += 1;
                regex = true;
            }
            b')' | b']' => {
                stack.pop();
                i += 1;
                regex = false;
            }
            b'}' => {
                i += 1;
                if stack.pop().is_some_and(|s| s.1) {
                    i = template(b, i, &mut stack);
                    regex = b[i - 1] == b'{';
                } else {
                    regex = true;
                }
            }
            _ if is_id(c) => {
                let s = i;
                while i < b.len() && is_id(b[i]) {
                    i += 1;
                }
                let w = &src[s..i];
                regex = matches!(w, "return" | "typeof" | "case" | "in" | "of" | "delete" | "void" | "throw" | "new" | "else" | "do" | "instanceof" | "yield" | "await");
                if prev != b'.' && stack.is_empty() && (w == "import" || w == "export") {
                    out.extend(specifier(src, i, w == "import"));
                }
                prev = b'a';
                continue;
            }
            _ => {
                regex = !matches!((prev, c), (b'+', b'+') | (b'-', b'-'));
                i += 1;
            }
        }
        prev = c;
    }
    out
}

/// Skips template text; stops after the closing backtick or after a `${`.
fn template(b: &[u8], mut i: usize, stack: &mut Vec<(u8, bool)>) -> usize {
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => return i + 1,
            b'$' if b.get(i + 1) == Some(&b'{') => {
                stack.push((b'{', true));
                return i + 2;
            }
            _ => i += 1,
        }
    }
    b.len()
}

/// Reads `{a as b}, * as c, d from "x"` starting at `i`.
fn from_clause(src: &str, mut i: usize) -> Option<String> {
    let b = src.as_bytes();
    // `a, * as b from` has the most words that there can be outside of braces.
    let (mut depth, mut words) = (0, 0);
    while i < b.len() && words < 5 {
        i = skip_ws(b, i);
        match b.get(i)? {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
            }
            b'"' | b'\'' if depth > 0 => i = quoted(b, i),
            b',' | b'*' => i += 1,
            c if is_id(*c) => {
                let s = i;
                while i < b.len() && is_id(b[i]) {
                    i += 1;
                }
                words += (depth == 0) as u32;
                if depth == 0 && &src[s..i] == "from" {
                    let j = skip_ws(b, i);
                    if matches!(b.get(j), Some(b'"' | b'\'')) {
                        return src.get(j + 1..quoted(b, j) - 1).map(Into::into);
                    }
                }
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn imports() {
        let s = r#"import a,{b as c}from"./x.js";import"./y.js";import*as q from './z.js';export{r}from"./w.js";export*from"./v.js";export const k=1;
            const re=/import("no")/g, t=`import("no") ${await import("./dyn.js")} import("no")`;// import("no")
            obj.import("no");x=a/b/import.meta.url;"import('no')";export default function(){return/["'`]/.test(`${`a`}`)?import(e):0}"#;
        assert_eq!(super::imports(s), ["./x.js", "./y.js", "./z.js", "./w.js", "./v.js"]);
        assert!(super::imports("a=import('q');import.meta;export{a};export const from='x'").is_empty());
        assert_eq!(super::imports("import a,{b}from'x';/*import{*/var c={}\nexport/**/{c}/**/from'y';export{a}"), ["x", "y"]);
        for s in ["import\"", "import 'é", "export{", "import{a}from'", "import /*", "export *from\"é"] {
            super::imports(s);
        }
        let t = std::time::Instant::now();
        for s in ["import/*", "import{", "export{}", "import ", "import*as "] {
            super::imports(&s.repeat(200_000));
        }
        assert!(t.elapsed().as_secs() < 5);
    }
}
