//! What a page is missing, as a text that people can send to somebody who can help. It has no
//! cookies, no texts of the page and none of the values in addresses.
use super::{host::Host, js};
use crate::media::{av, Codec};
use crate::net::url::Url;
use rquickjs::Ctx;

/// Lists elements that still wait for something. Runs in the page.
const WAITING: &str = r#"(() => {
  const n = new Map(), add = k => n.set(k, (n.get(k) || 0) + 1);
  for (const e of document.querySelectorAll('*')) {
    const t = e.localName;
    if (t.includes('-') && !customElements.get(t)) add(`<${t}> has no script`);
    if (e.getAttribute('aria-busy') === 'true') add(`<${t}> is busy`);
    if (t === 'include-fragment' && e.hasAttribute('src')) add('<include-fragment> without content' + (e.classList.contains('is-error') ? ' (failed)' : ''));
    if (t === 'turbo-frame' && e.hasAttribute('busy')) add('<turbo-frame> is loading');
  }
  return [...n].slice(0, 40).map(([k, c]) => c > 1 ? `${k} (${c})` : k).join('\n');
})()"#;

/// Removes the values from addresses within a text.
pub fn discreet(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for (i, w) in t.split_inclusive(char::is_whitespace).enumerate() {
        // Also those without a host: `/api?key=…`.
        match w.find("://").or_else(|| w.find('/').filter(|p| w[*p..].contains('='))).and_then(|p| Some((p, p + w[p..].find(['?', '#'])?))) {
            Some((_, q)) => {
                // A place in a script may follow: `…?a=1:10:5)`.
                let mut end = w.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ',')).len();
                for _ in 0..2 {
                    let rest = w[..end].trim_end_matches(|c: char| c.is_ascii_digit());
                    if rest.len() < end && rest.len() > q && rest.ends_with(':') {
                        end = rest.len() - 1;
                    }
                }
                out.push_str(&w[..q]);
                out.push_str("?…");
                out.push_str(&w[end..]);
            }
            None => out.push_str(w),
        }
        if i > 200 {
            break;
        }
    }
    out
}

fn section(out: &mut String, title: &str, l: &[String]) {
    out.push_str(&format!("\n{title}: {}\n", if l.is_empty() { "none".into() } else { l.len().to_string() }));
    l.iter().for_each(|l| out.push_str(&format!("  {}\n", l.trim_end())));
}

fn head(url: &Url) -> String {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let os = os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).unwrap_or("Linux").trim_matches('"').to_string();
    format!("Graviton {} on {os}\nPage: {}\nLocked in: {}\n", env!("CARGO_PKG_VERSION"), url.discreet(), crate::lock::brief())
}
/// What the browser can say itself if the page does not: `why` tells that.
pub fn without(url: &str, why: &str) -> String {
    let url = Url::parse(url).unwrap_or_default();
    let mut o = format!("{}{why}\n", head(&url));
    section(&mut o, "Requests that failed or hang", &crate::net::net().trouble(&url.origin()));
    o
}

pub fn report(cx: &Ctx, h: &Host) -> String {
    let (url, nodes) = { let d = h.doc.borrow(); (d.url.clone(), d.d.nodes.len() - d.d.free.len()) };
    let mut o = format!("{}Open for {:.0} s, {nodes} nodes\n", head(&url), h.now() / 1000.);
    o += &format!("Videos: {}\n", av::state());
    let can: Vec<_> = [("H.264", Codec::H264), ("VP9", Codec::Vp9), ("AV1", Codec::Av1), ("AAC", Codec::Aac), ("Opus", Codec::Opus)].iter().map(|(n, c)| format!("{n} {}", if av::plays(*c) { "yes" } else { "no" })).collect();
    o += &format!("  {}\n", can.join(", "));
    let (names, urls, scoped) = h.import_rules();
    o += &format!("Import map: {names} names, {urls} addresses, {scoped} for parts of the site\n");
    let w = js::eval_text(cx, WAITING);
    section(&mut o, "Requests that failed or hang", &crate::net::net().trouble(&url.origin()));
    section(&mut o, "Script messages", &h.said.borrow().iter().cloned().collect::<Vec<_>>());
    section(&mut o, "Elements that wait", &w.lines().filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>());
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_values_out() {
        use super::discreet as d;
        assert_eq!(d("at f (https://a.b/c.js?token=9x&u=me:10:52) end"), "at f (https://a.b/c.js?…:10:52) end");
        assert_eq!(d("https://a.b/?key=SECRET4 thing, https://a.b/?p=443:"), "https://a.b/?… thing, https://a.b/?…");
        assert_eq!(d("no address? here #1"), "no address? here #1");
        assert_eq!(d("GET /api/x?key=SECRET 403, a/b?c"), "GET /api/x?… 403, a/b?c");
        assert_eq!(d("https://a.b/x#secret\nnext"), "https://a.b/x?…\nnext");
    }
}
