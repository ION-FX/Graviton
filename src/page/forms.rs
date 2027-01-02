//! Form control state helpers.
use crate::css::select::{control_value, is_checked, is_disabled};
use crate::dom::*;

pub fn options(d: &Dom, select: NodeId) -> Vec<NodeId> {
    let mut v = vec![];
    let mut o = d.next_in(select, select);
    while o != 0 {
        if d.is_html(o, "option") {
            v.push(o);
        }
        o = d.next_in(o, select);
    }
    v
}

/// How many lines a `<select>` shows if it is a list and no button for one.
pub fn list_rows(d: &Dom, select: NodeId) -> Option<u32> {
    let size = d.attr(select, "size").and_then(|s| s.trim().parse::<u32>().ok()).filter(|s| *s > 0);
    d.is_html(select, "select").then(|| size.or(d.attr(select, "multiple").map(|_| 4))).flatten().filter(|n| *n > 1)
}
/// The `<select>` that an option or a group of them belongs to, or 0.
pub fn list_of(d: &Dom, option: NodeId) -> NodeId {
    std::iter::successors(Some(d.n(option).parent), |&n| Some(d.n(n).parent)).take_while(|&n| n != 0).take(3).find(|&n| d.is_html(n, "select")).unwrap_or(0)
}
/// What an option is called.
pub fn option_text(d: &Dom, o: NodeId) -> String {
    let own = d.attr(o, "label").filter(|l| !l.is_empty());
    own.map_or_else(|| d.text_content(o), str::to_string).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the option is selected, honouring script-set state over the attribute.
pub fn option_on(d: &Dom, o: NodeId) -> bool {
    d.el(o).is_some_and(|e| e.checked.unwrap_or_else(|| d.attr(o, "selected").is_some()))
}

/// The option a `<select>` shows (0 if it has none), the first one if there are several.
pub fn selected_option(d: &Dom, select: NodeId) -> NodeId {
    let o = options(d, select);
    let many = d.attr(select, "multiple").is_some();
    if many || d.attr(select, "size").and_then(|s| s.trim().parse::<u32>().ok()).is_some_and(|s| s > 1) {
        return if many { o.iter().find(|&&x| option_on(d, x)) } else { o.iter().rev().find(|&&x| option_on(d, x)) }.copied().unwrap_or(0);
    }
    // A script has chosen none of them.
    if d.el(select).is_some_and(|e| e.checked == Some(false)) && o.iter().all(|&x| d.el(x).is_some_and(|e| e.checked == Some(false))) {
        return 0;
    }
    o.iter().rev().find(|&&x| option_on(d, x)).or(o.iter().find(|&&x| d.attr(x, "disabled").is_none())).copied().unwrap_or(0)
}

/// The values that a number field or a slider can have.
pub struct Steps {
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub step: f64,
    /// Where the steps are counted from. Without steps, that is where it stands.
    base: f64,
    any: bool,
    pub now: f64,
    /// Where a slider stands if nobody has said so.
    pub middle: f64,
}
impl Steps {
    pub fn of(d: &Dom, n: NodeId) -> Steps {
        let num = |v: Option<&str>| v.and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite());
        let range = lower(d, n, "type") == "range";
        let (lo, hi) = (num(d.attr(n, "min")).or(range.then_some(0.)), num(d.attr(n, "max")).or(range.then_some(100.)));
        let any = lower(d, n, "step") == "any";
        let middle = if range { lo.unwrap_or(0.).midpoint(hi.unwrap_or(0.).max(lo.unwrap_or(0.))) } else { 0. };
        let now = num(Some(&control_value(d, n))).unwrap_or(middle);
        let base = if any { now } else { lo.or(num(d.attr(n, "value"))).unwrap_or(0.) };
        let step = num(d.attr(n, "step")).filter(|s| *s > 0.).unwrap_or(if any && range { (hi.unwrap_or(0.) - lo.unwrap_or(0.)).abs().max(1e-9) / 100. } else { 1. });
        Steps { lo, hi, step, base, any, now, middle }
    }
    fn at(&self, mut k: f64) -> String {
        let steps = |v: f64| (v - self.base) / self.step;
        if let Some(hi) = self.hi {
            k = k.min((steps(hi) + 1e-7).floor());
        }
        if let Some(lo) = self.lo {
            k = k.max((steps(lo) - 1e-7).ceil());
        }
        // No more digits than the parts have: 0.1 and 0.2 make 0.3.
        let digits = |v: f64| format!("{v}").split_once('.').map_or(0, |p| p.1.len());
        let v = format!("{:.*}", digits(self.step).max(digits(self.base)), self.base + k * self.step);
        v.parse::<f64>().map_or(v, |v| format!("{}", v + 0.))
    }
    /// The value closest to `v`.
    pub fn near(&self, v: f64) -> String {
        if self.any {
            let v = v.min(self.hi.unwrap_or(v)).max(self.lo.unwrap_or(v));
            let v = format!("{v:.6}").parse::<f64>().unwrap_or(v);
            return format!("{}", v + 0.);
        }
        self.at(((v - self.base) / self.step).round())
    }
    /// The value some steps away from now.
    pub fn go(&self, by: f64) -> String {
        let k = (self.now - self.base) / self.step;
        // From between two of them it goes to the next one first.
        self.at(if (k - k.round()).abs() < 1e-7 { k.round() + by } else if by > 0. { k.floor() + by } else { k.ceil() + by })
    }
}

/// Whether a number is not where it should be, if it is one and there are limits.
pub fn outside(d: &Dom, n: NodeId) -> Option<bool> {
    if d.tag(n) != "input" || !matches!(lower(d, n, "type").as_str(), "number" | "range") || d.attr(n, "min").or(d.attr(n, "max")).is_none() {
        return None;
    }
    let (s, v) = (Steps::of(d, n), control_value(d, n));
    Some(!v.is_empty() && lower(d, n, "type") == "number" && (s.lo.is_some_and(|l| s.now < l) || s.hi.is_some_and(|h| s.now > h)))
}
/// Whether style sheets see a control, or a form with one, as filled in wrongly. Patterns and what scripts
/// say about it are not looked at.
pub fn wrong(d: &Dom, n: NodeId) -> bool {
    let tag = d.tag(n);
    if matches!(tag, "form" | "fieldset") {
        let mut c = d.next_in(n, n);
        while c != 0 && !(matches!(d.tag(c), "input" | "select" | "textarea") && wrong(d, c)) {
            c = d.next_in(c, n);
        }
        return c != 0;
    }
    if !matches!(tag, "input" | "select" | "textarea") {
        return false;
    }
    let (ty, must) = (if tag == "input" { lower(d, n, "type") } else { String::new() }, d.attr(n, "required").is_some());
    if !must && !matches!(ty.as_str(), "email" | "url" | "number") || matches!(ty.as_str(), "hidden" | "button" | "reset" | "submit" | "image") || is_disabled(d, n) || d.attr(n, "readonly").is_some() && tag != "select" {
        return false;
    }
    if tag == "select" {
        let o = selected_option(d, n);
        return o == 0 || d.attr(o, "value").map_or_else(|| d.text_content(o).trim().is_empty(), str::is_empty);
    }
    match ty.as_str() {
        "checkbox" => return !is_checked(d, n),
        "radio" => return !super::input::radios(d, n).into_iter().any(|r| is_checked(d, r)),
        _ => {}
    }
    let v = control_value(d, n);
    let v = v.trim();
    if v.is_empty() {
        return must;
    }
    match ty.as_str() {
        "email" => v.split(',').any(|a| a.trim().split_once('@').is_none_or(|(a, b)| a.is_empty() || b.is_empty() || v.contains(char::is_whitespace) || b.contains('@') || b.starts_with('.') || b.ends_with('.'))),
        "url" => crate::net::url::Url::parse(v).is_none(),
        "number" => v.parse::<f64>().map_or(d.el(n).is_some_and(|e| e.value.is_some()) || must, |_| outside(d, n) == Some(true)),
        _ => false,
    }
}

fn lower(d: &Dom, n: NodeId, k: &str) -> String {
    d.attr(n, k).unwrap_or("").trim().to_ascii_lowercase()
}

/// Whether people search with this control.
pub fn searches(d: &Dom, n: NodeId) -> bool {
    lower(d, n, "type") == "search" || matches!(lower(d, n, "role").as_str(), "combobox" | "searchbox") || lower(d, n, "name").contains("search") || matches!(lower(d, n, "name").as_str(), "q" | "query")
}

/// Whether a text field is for signing in: `Some(false)` for a user name or password, `Some(true)` for a
/// one-time code. `path` is the page's address after the host.
pub fn login_field(d: &Dom, n: NodeId, scope: NodeId, path: &str) -> Option<bool> {
    let (ty, auto) = (lower(d, n, "type"), lower(d, n, "autocomplete"));
    let name = [lower(d, n, "name"), lower(d, n, "id"), lower(d, n, "placeholder"), lower(d, n, "aria-label")].join(" ");
    let has = |w: &[&str]| w.iter().any(|w| name.contains(w));
    if d.tag(n) != "input" || !matches!(ty.as_str(), "" | "text" | "email" | "tel" | "number" | "password") || auto.contains("new-password") {
        return None;
    }
    let tight: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let word = |w: &str| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w);
    if auto.contains("one-time-code") || has(&["totp", "2fa", "mfa", "one-time", "onetime", "authenticator", "otpcode"]) || word("otp") || ["verificationcode", "authenticationcode", "authcode", "twofactor"].iter().any(|w| tight.contains(w)) {
        return Some(true);
    }
    if ty == "password" || auto.contains("username") {
        return Some(false);
    }
    let named = ty == "email" || has(&["user", "login", "email", "e-mail", "account", "identifier"]);
    if !named || !matches!(ty.as_str(), "" | "text" | "email" | "tel") {
        return None;
    }
    let path = path.to_ascii_lowercase();
    let door = ["login", "logon", "signin", "sign-in", "sign_in", "auth", "session"].iter().any(|w| path.contains(w));
    let passwords = inputs(d, scope).into_iter().filter(|&i| lower(d, i, "type") == "password");
    let kinds: Vec<bool> = passwords.map(|i| lower(d, i, "autocomplete").contains("new-password")).collect();
    // A name next to a password to be made up is for a new account.
    (kinds.iter().any(|new| !new) || kinds.is_empty() && door).then_some(false)
}

/// All input fields in there, those of components included.
pub fn inputs(d: &Dom, scope: NodeId) -> Vec<NodeId> {
    fn walk(d: &Dom, n: NodeId, v: &mut Vec<NodeId>) {
        for c in d.children(n) {
            if d.is_html(c, "input") {
                v.push(c);
            }
            walk(d, c, v);
        }
        let shadow = d.el(n).map_or(0, |e| e.shadow);
        if shadow != 0 {
            walk(d, shadow, v);
        }
    }
    let mut v = vec![];
    walk(d, scope, &mut v);
    v
}

/// The fields for user name and password that belong with `n`, out of `fields`, which are in order.
pub fn login_pair(d: &Dom, n: NodeId, fields: &[NodeId]) -> (Option<NodeId>, Option<NodeId>) {
    let secret = |i: NodeId| lower(d, i, "type") == "password";
    let text = |i: NodeId| matches!(lower(d, i, "type").as_str(), "" | "text" | "email" | "tel") && login_field(d, i, 0, "") != Some(true) && !searches(d, i);
    let at = fields.iter().position(|&i| i == n).unwrap_or(0);
    if secret(n) {
        return (fields[..at].iter().rev().copied().find(|&i| text(i)), Some(n));
    }
    let next = fields.iter().skip(at + 1).copied().find(|&i| secret(i)).filter(|&i| !lower(d, i, "autocomplete").contains("new-password"));
    (Some(n), next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_for_signing_in() {
        let d = crate::html::parse_document("<input id=a name=q><input id=b type=password><input id=c name=code placeholder='Verification code'><input id=d name=twoFactorCode><input id=e name=security_code placeholder='Security code'><input id=f type=email>".into());
        let at = |s: &str| d.by_id(s);
        let kind = |s: &str| login_field(&d, at(s), d.body(), "account/login");
        assert_eq!(["a", "b", "c", "d", "e", "f"].map(kind), [None, Some(false), Some(true), Some(true), None, Some(false)]);
        // A box to search in is not for the user name.
        assert_eq!(login_pair(&d, at("b"), &[at("a"), at("b")]), (None, Some(at("b"))));
        assert_eq!(login_pair(&d, at("f"), &[at("f"), at("b")]), (Some(at("f")), Some(at("b"))));
    }
    #[test]
    fn steps() {
        let d = crate::html::parse_document("<input id=a type=number value=4 min=0 max=10 step=2><input id=b type=number step=.1 value=.2><input id=c type=range max=1 step=any value=.5><input id=d type=range min=5 max=20 step=4><input id=e type=number min=2 max=10 step=3 value=6><input id=f type=number>".into());
        let of = |i: &str| Steps::of(&d, d.by_id(i));
        assert_eq!((of("a").go(1.), of("a").go(9.), of("a").go(-9.)), ("6".into(), "10".into(), "0".into()));
        assert_eq!((of("b").go(1.), of("b").go(-3.)), ("0.3".into(), "-0.1".into()));
        assert_eq!((of("c").near(0.314), of("c").near(9.), of("c").go(1.)), ("0.314".into(), "1".into(), "0.51".into()));
        assert_eq!((of("d").near(f64::MAX), of("d").near(12.), of("d").near(-9.)), ("17".into(), "13".into(), "5".into()));
        assert_eq!((of("e").go(1.), of("e").go(-1.), of("f").go(1.), of("f").go(-1.)), ("8".into(), "5".into(), "1".into(), "-1".into()));
    }
}
