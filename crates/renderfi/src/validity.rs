//! The rules of a form field, as HTML has them: `required`, `min-length`,
//! `max-length`, `pattern` (see [`crate::pattern`]), `min`, `max` and
//! `step` (numbers, or dates in the ISO form). [`Ui::field_rule`] finds the
//! first rule a value breaks. The HTML preset uses it for the `validity`
//! of a page's fields (`:valid`, `:invalid`, `:user-invalid`, see
//! html_validity.rs); rf-app-kit's forms use it and add their messages.
//! An app adds a message of its own with [`Ui::set_custom_validity`].

use crate::locale::Date;
use crate::pattern::Pattern;
use crate::{NodeId, Ui, Value};
use rf_util::FastMap;

/// A rule a field's value breaks (see [`Ui::field_rule`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FieldRule {
    /// The field is `required` and empty (a checkbox: not checked).
    Required,
    /// Shorter than `min-length` (the number).
    MinLength(usize),
    /// Longer than `max-length` (the number).
    MaxLength(usize),
    /// The text is no valid email address (`type="email"`, HTML's rule;
    /// with `multiple`, a list of them split by commas).
    Email,
    /// The text is no valid absolute URL (`type="url"`).
    Url,
    /// The whole text does not match `pattern`.
    Pattern,
    /// `min`, `max` or `step` ask for a number, and the text is none.
    Number,
    /// Smaller than `min`.
    Min(f64),
    /// Larger than `max`.
    Max(f64),
    /// Not `min` (or 0) plus a whole number of `step`s.
    Step(f64),
    /// `min` or `max` is a date, and the value is none.
    Date,
    /// Before the date `min`.
    DateMin(Date),
    /// After the date `max`.
    DateMax(Date),
    /// The app's own message ([`Ui::set_custom_validity`], the web's
    /// `setCustomValidity`). [`Ui::field_rule`] never gives it.
    Custom(String),
}

/// What [`Ui::set_custom_validity`] sets on a field (the web's
/// `setCustomValidity`).
#[derive(Clone, Copy, Debug, Default)]
pub struct CustomValidity<'a> {
    /// The message. Not empty: the field is wrong (`:invalid`, a submit
    /// stops at it, and its bubble shows this text). Empty: the app's
    /// message is gone, and only the field's rules count.
    pub message: &'a str,
}

/// Compiled `pattern`s, by their text (a pattern that does not compile:
/// why).
#[derive(Default)]
pub struct Patterns(FastMap<String, Result<Pattern, String>>);

/// What [`Ui::field_rule`] checks.
#[derive(Clone, Copy, Debug)]
pub struct RuleInfo {
    /// Check `min-length` and `max-length`. HTML checks them only after
    /// the user changed the text (a page may set a longer text itself).
    pub lengths: bool,
    /// Check `min`, `max` and `step`. HTML checks them only for numbers
    /// and dates (`type="number"`, `"date"` ...), not for a text field.
    pub ranges: bool,
}

impl Default for RuleInfo {
    fn default() -> Self {
        RuleInfo { lengths: true, ranges: true }
    }
}

impl Ui {
    /// The first rule of field `node` that `value` breaks, or None. An
    /// empty field breaks only `required`. A pattern that does not compile
    /// is left out; why is pushed to `warnings`.
    pub fn field_rule(&self, node: NodeId, value: &Value, info: RuleInfo, patterns: &mut Patterns, warnings: &mut Vec<String>) -> Option<FieldRule> {
        let ctx = &self.ctx;
        let get = |name: &str| ctx.lookup_atom(name).and_then(|a| ctx.get_set(node, a)).cloned();
        let empty = match value {
            Value::String(s) => s.is_empty(),
            Value::Bool(b) => !b,
            Value::Null => true,
            _ => false,
        };
        if empty {
            return matches!(get("required"), Some(Value::Bool(true))).then_some(FieldRule::Required);
        }
        if let Value::String(text) = value {
            // the type's own rule (HTML's typeMismatch comes before the others)
            match get("type").as_ref().and_then(Value::as_str).map(|t| t.trim().to_ascii_lowercase()).as_deref() {
                Some("email") => {
                    let multiple = matches!(get("multiple"), Some(Value::Bool(true) | Value::String(_)));
                    let ok = if multiple { text.split(',').all(valid_email) } else { valid_email(text) };
                    if !ok {
                        return Some(FieldRule::Email);
                    }
                }
                Some("url") if !valid_url(text) => return Some(FieldRule::Url),
                _ => {}
            }
            let len = text.chars().count();
            let int = |name| match get(name) {
                Some(Value::Int(n)) if n > 0 => Some(n as usize),
                _ => None,
            };
            if info.lengths {
                if let Some(min) = int("min-length").filter(|&m| len < m) {
                    return Some(FieldRule::MinLength(min));
                }
                if let Some(max) = int("max-length").filter(|&m| len > m) {
                    return Some(FieldRule::MaxLength(max));
                }
            }
            if let Some(Value::String(p)) = get("pattern").filter(|p| p.as_str().is_some_and(|s| !s.is_empty())) {
                let compiled = patterns.0.entry(p.to_string()).or_insert_with(|| Pattern::new(&p).map_err(|e| e.to_string()));
                match compiled {
                    Ok(pat) if !pat.matches(text) => return Some(FieldRule::Pattern),
                    Ok(_) => {}
                    Err(e) => warnings.push(e.clone()),
                }
            }
        }
        if !info.ranges {
            return None;
        }
        // min and max as dates (a date-picker, or an input for dates)
        let date = |v: &Option<Value>| v.as_ref().and_then(Value::as_str).and_then(Date::parse);
        let (dmin, dmax) = (date(&get("min")), date(&get("max")));
        if dmin.is_some() || dmax.is_some() {
            let Some(d) = value.as_str().and_then(Date::parse) else { return Some(FieldRule::Date) };
            if let Some(m) = dmin.filter(|&m| d < m) {
                return Some(FieldRule::DateMin(m));
            }
            return dmax.filter(|&m| d > m).map(FieldRule::DateMax);
        }
        // min and max: numbers given as text (input) or numbers (number-field)
        let bound = |name| match get(name) {
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
            Some(Value::Float(v)) => Some(v),
            Some(Value::Int(v)) => Some(v as f64),
            _ => None,
        };
        let (min, max) = (bound("min"), bound("max"));
        // (`step` of a text field: "any" or empty is no step)
        let step = match get("step") {
            Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|&s| s > 0.0),
            _ => None,
        };
        if min.is_none() && max.is_none() && step.is_none() {
            return None;
        }
        let number = match value {
            Value::String(s) => self.locale().parse_number(s).or_else(|| s.trim().parse::<f64>().ok()),
            Value::Float(v) => Some(*v),
            Value::Int(v) => Some(*v as f64),
            _ => None,
        };
        let Some(number) = number else { return Some(FieldRule::Number) };
        if let Some(min) = min.filter(|&m| number < m) {
            return Some(FieldRule::Min(min));
        }
        if let Some(max) = max.filter(|&m| number > m) {
            return Some(FieldRule::Max(max));
        }
        // a whole number of steps from min (or 0)
        let step = step?;
        let k = (number - min.unwrap_or(0.0)) / step;
        ((k - k.round()).abs() > 1e-9 * k.abs().max(1.0)).then_some(FieldRule::Step(step))
    }
}

/// The value of an email or URL field as HTML reads it: without the white
/// space at its ends and without line breaks.
fn strip(text: &str) -> String {
    text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')).chars().filter(|&c| c != '\n' && c != '\r').collect()
}

/// A character HTML allows before the `@` of an email address.
fn email_local(c: char) -> bool {
    c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c)
}

/// HTML's "valid email address" (the regular expression of the standard:
/// letters, digits and `.!#$%&'*+/=?^_`{|}~-` before the `@`; after it,
/// labels of 1 to 63 letters, digits and inner hyphens, split by single
/// dots), after the white space at the ends is taken away.
pub(crate) fn valid_email(text: &str) -> bool {
    email_problem(&strip(text)).is_none()
}

/// What is wrong with an email address, as Chromium's messages say it
/// (None: it is valid). `text` has no white space at its ends.
pub(crate) fn email_problem(text: &str) -> Option<EmailProblem> {
    let Some((local, domain)) = text.split_once('@') else { return Some(EmailProblem::NoAt) };
    if local.is_empty() {
        return Some(EmailProblem::NoLocal);
    }
    if domain.is_empty() {
        return Some(EmailProblem::NoDomain);
    }
    if let Some(c) = local.chars().find(|&c| !email_local(c)) {
        return Some(EmailProblem::LocalSymbol(c));
    }
    if let Some(c) = domain.chars().find(|&c| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')) {
        return Some(EmailProblem::DomainSymbol(c));
    }
    for label in domain.split('.') {
        if label.is_empty() {
            return Some(EmailProblem::Wrong('.'));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Some(EmailProblem::Wrong('-'));
        }
        if label.len() > 63 {
            return Some(EmailProblem::Long);
        }
    }
    None
}

/// Why a text is no email address (see `email_problem`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum EmailProblem {
    /// No `@`.
    NoAt,
    /// Nothing before the `@`.
    NoLocal,
    /// Nothing after the `@`.
    NoDomain,
    /// A character that is not allowed before the `@`.
    LocalSymbol(char),
    /// A character that is not allowed after the `@`.
    DomainSymbol(char),
    /// A `.` or a `-` at a wrong place after the `@`.
    Wrong(char),
    /// A part of the domain is longer than 63 characters.
    Long,
}

/// The schemes of the URL standard that have a host (`file` may have an
/// empty one and is left out).
const SPECIAL: [&str; 5] = ["http", "https", "ws", "wss", "ftp"];

/// Is `text` an absolute URL that the URL standard can read (then
/// `type="url"` is valid, as in a browser)? A scheme and `:`; a scheme
/// with a host (`http`, `https`, `ws`, `wss`, `ftp`) needs a host without
/// the characters a host may not have (`<`, `^`, `|` ...; as in Chromium,
/// a space is allowed there), an IPv4 address when it ends in a number,
/// and a port of digits up to 65535. The rest of a URL (its path, query and fragment)
/// is always valid: a browser escapes what needs it.
pub(crate) fn valid_url(text: &str) -> bool {
    let text: String = strip(text).chars().filter(|&c| c != '\t').collect();
    let Some((scheme, rest)) = text.split_once(':') else { return false };
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return false;
    }
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "file" {
        return true;
    }
    let special = SPECIAL.contains(&scheme.as_str());
    let authority = if special {
        rest.trim_start_matches(['/', '\\'])
    } else if let Some(r) = rest.strip_prefix("//") {
        r
    } else {
        return true; // an opaque path: `mailto:a@b`, `data:...`
    };
    let end = authority.find(|c: char| c == '/' || c == '?' || c == '#' || (special && c == '\\')).unwrap_or(authority.len());
    let authority = &authority[..end];
    // (the user and the password are before the last `@`)
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = if let Some(inner) = host_port.strip_prefix('[') {
        // an IPv6 address
        let Some((addr, after)) = inner.split_once(']') else { return false };
        if addr.is_empty() || !addr.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
            return false;
        }
        match after.strip_prefix(':') {
            Some(p) => ("[]", Some(p)),
            None if after.is_empty() => ("[]", None),
            None => return false,
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (host_port, None),
        }
    };
    if let Some(p) = port
        && !(p.is_empty() || (p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u64>().is_ok_and(|n| n <= 65535)))
    {
        return false;
    }
    if host == "[]" {
        return true;
    }
    if special && host.is_empty() {
        return false;
    }
    // the code points a host may not have (Chromium lets a space through
    // in the host of `http` and the other schemes with a host)
    if host.chars().any(|c| c.is_ascii_control() || "#/:<>?@[\\]^|".contains(c) || (c == ' ' && !special)) {
        return false;
    }
    if !special {
        return true;
    }
    // (a domain: `%` only as the escape of a byte)
    let bytes = host.as_bytes();
    if bytes.iter().enumerate().any(|(i, &b)| b == b'%' && !(bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit))) {
        return false;
    }
    // a host that ends in a number is an IPv4 address: it must be one
    let host = host.strip_suffix('.').unwrap_or(host);
    let last = host.rsplit('.').next().unwrap_or("");
    let number = !last.is_empty() && (last.bytes().all(|c| c.is_ascii_digit()) || ((last.starts_with("0x") || last.starts_with("0X")) && last[2..].bytes().all(|c| c.is_ascii_hexdigit())));
    !number || ipv4(host)
}

/// The URL standard's IPv4 parser: up to four parts, each a decimal, an
/// octal (`0` first) or a hexadecimal (`0x` first) number; the last part
/// fills the bytes that are left.
fn ipv4(host: &str) -> bool {
    let mut numbers = Vec::new();
    for p in host.split('.') {
        let n = if let Some(h) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            if h.is_empty() { Some(0) } else { u64::from_str_radix(h, 16).ok() }
        } else if p.len() > 1 && p.starts_with('0') {
            u64::from_str_radix(&p[1..], 8).ok()
        } else {
            p.parse::<u64>().ok()
        };
        let Some(n) = n else { return false };
        numbers.push(n);
    }
    if numbers.len() > 4 {
        return false;
    }
    let Some((last, first)) = numbers.split_last() else { return false };
    first.iter().all(|&n| n <= 255) && *last < 256u64.pow(5 - numbers.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HTML's rule for email addresses (Chromium's `validity.valid`).
    #[test]
    fn email_addresses_follow_html() {
        for ok in ["a@b.co", "a@b", "first.last+tag@sub.example.com", "a!#$%&'*+/=?^_`{|}~-@x.com", "  a@b.co ", "a@x-y.z9"] {
            assert!(valid_email(ok), "{ok:?} is valid");
        }
        for bad in ["a@b..com", "ü@x.com", "a(b)@x.com", "a@-x.com", "a@x_y.com", "a", "@b.co", "a@", "a@b.", "a@.b", "a@x-.com", "a b@x.com", "a@b@c", "a@ü.com"] {
            assert!(!valid_email(bad), "{bad:?} is not valid");
        }
        assert!(valid_email(&format!("a@{}.com", "x".repeat(63))));
        assert!(!valid_email(&format!("a@{}.com", "x".repeat(64))));
        assert_eq!(email_problem("abc"), Some(EmailProblem::NoAt));
        assert_eq!(email_problem("a@b..com"), Some(EmailProblem::Wrong('.')));
        assert_eq!(email_problem("ü@x.com"), Some(EmailProblem::LocalSymbol('ü')));
        assert_eq!(email_problem("a@x_y.com"), Some(EmailProblem::DomainSymbol('_')));
    }

    /// The URL standard's absolute URLs (Chromium's `validity.valid` for
    /// `type="url"`).
    #[test]
    fn urls_follow_the_url_standard() {
        for ok in [
            "http://example.com", "https://a.b/c d?e#f", "HTTP://EXAMPLE.COM:8080/", "http:example.com", "mailto:a@b", "foo:bar baz", "file:///tmp/x", "file:", "x:", "ftp://u:p@host/", "http://[::1]:80/", "http://1.2.3.4/",
            "http://0x7f.1/", "http://example.com.", "wss://h", "foo://", "http://%41.com", " http://a.b ", "http://a b.com", "http://ü.com", "http://a..b", "http://-a.com", "http://a_b.com",
        ] {
            assert!(valid_url(ok), "{ok:?} is valid");
        }
        for bad in ["example.com", "http://","https://exa<mple", "http://host:99999/", "http://host:8a/", "1http://x", ":x", "http://1.2.3.256/", "http://[::1/", "http://a%zz.com", "http://a^b", "foo://a b"] {
            assert!(!valid_url(bad), "{bad:?} is not valid");
        }
    }
}
