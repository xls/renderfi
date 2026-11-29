//! HTTP headers: names without case, values in order, and secrets that
//! are never printed.

use std::fmt;

/// HTTP headers. Names are compared without case and keep the spelling
/// they were given; a name can be there more than once (`Set-Cookie`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Headers(Vec<(String, String)>);

/// True for headers that hold secrets: they are hidden in `Debug` output
/// and in logs, and the ones the app set are dropped on a redirect to
/// another origin.
pub fn is_secret_header(name: &str) -> bool {
    ["authorization", "proxy-authorization", "cookie", "set-cookie"].iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// A header name is a token (RFC 9110): letters, digits and `!#$%&'*+-.^_`|~`.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// A value has no line breaks or other control characters (but tabs).
pub(crate) fn valid_value(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f))
}

impl Headers {
    pub fn new() -> Headers {
        Headers(Vec::new())
    }

    /// The first value of `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Every value of `name`, in order.
    pub fn get_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.0.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Sets `name` to `value`, replacing all values it had.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        self.remove(&name);
        self.0.push((name, value.into()));
    }

    /// Adds a value of `name`, after those it has.
    pub fn append(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.0.push((name.into(), value.into()));
    }

    /// Removes every value of `name`.
    pub fn remove(&mut self, name: &str) {
        self.0.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }

    /// The headers in order, as (name, value).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The first header that is not valid, as an error text.
    pub(crate) fn invalid(&self) -> Option<String> {
        self.0.iter().find_map(|(n, v)| {
            if !valid_name(n) {
                Some(format!("bad header name {n:?}"))
            } else if !valid_value(v) {
                Some(format!("the value of header {n} has a line break or a control character"))
            } else {
                None
            }
        })
    }

    /// Parses header lines ("Name: value"), as an OS stack gives them.
    /// Lines without a colon (the status line) are skipped.
    pub fn parse_lines(text: &str) -> Headers {
        let mut h = Headers::new();
        for line in text.split('\n') {
            let line = line.trim_end_matches('\r');
            if let Some((n, v)) = line.split_once(':')
                && valid_name(n.trim())
            {
                h.append(n.trim(), v.trim());
            }
        }
        h
    }
}

impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_list().entries(self.0.iter().map(|(n, v)| format!("{n}: {}", if is_secret_header(n) { "<hidden>" } else { v }))).finish()
    }
}

impl<N: Into<String>, V: Into<String>> FromIterator<(N, V)> for Headers {
    fn from_iter<T: IntoIterator<Item = (N, V)>>(iter: T) -> Headers {
        Headers(iter.into_iter().map(|(n, v)| (n.into(), v.into())).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_have_no_case_and_secrets_are_hidden() {
        let mut h = Headers::new();
        h.append("Set-Cookie", "a=1");
        h.append("set-cookie", "b=2");
        h.set("Authorization", "Bearer secret-token");
        h.set("Content-Type", "text/plain");
        assert_eq!(h.get_all("SET-COOKIE").collect::<Vec<_>>(), ["a=1", "b=2"]);
        assert_eq!(h.get("content-type"), Some("text/plain"));
        let shown = format!("{h:?}");
        assert!(!shown.contains("secret-token") && !shown.contains("a=1"), "{shown}");
        assert!(shown.contains("text/plain"));
        h.set("content-type", "x");
        assert_eq!(h.get_all("Content-Type").count(), 1);
    }

    #[test]
    fn bad_headers_are_found() {
        let mut h = Headers::new();
        h.set("X-Ok", "fine\tvalue");
        assert_eq!(h.invalid(), None);
        h.set("X-Bad", "a\r\nInjected: yes");
        assert!(h.invalid().is_some());
        let h: Headers = [("Bad Name", "x")].into_iter().collect();
        assert!(h.invalid().is_some());
    }

    #[test]
    fn lines_parse() {
        let h = Headers::parse_lines("HTTP/1.1 200 OK\r\nContent-Type: a/b\r\nX-A:  1 \r\n\r\n");
        assert_eq!(h.get("content-type"), Some("a/b"));
        assert_eq!(h.get("x-a"), Some("1"));
        assert_eq!(h.len(), 2);
    }
}
