//! URL parsing for http(s) and RFC 3986 reference resolution.

use crate::Error;
use std::borrow::Cow;

/// The parts of an `http://` or `https://` URL that a request needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url<'a> {
    /// "http" or "https", lower case.
    pub scheme: Cow<'a, str>,
    /// Host name or address. IPv6 addresses have no brackets.
    pub host: &'a str,
    /// The given port, or 80 / 443.
    pub port: u16,
    /// Path and query, always starting with "/". No fragment.
    pub path_and_query: Cow<'a, str>,
}

impl Url<'_> {
    /// The port of the scheme when none is given.
    pub fn default_port(&self) -> u16 {
        if self.scheme == "https" { 443 } else { 80 }
    }

    /// The host as written in a URL or Host header: IPv6 gets brackets,
    /// and the port is added when it is not the default.
    pub fn authority(&self) -> String {
        let host = self.url_host();
        if self.port == self.default_port() { host } else { format!("{host}:{}", self.port) }
    }

    /// The host as written in a URL: IPv6 gets brackets.
    fn url_host(&self) -> String {
        if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.to_string() }
    }
}

/// Parses an absolute `http://` or `https://` URL.
pub fn parse_url(s: &str) -> Result<Url<'_>, Error> {
    let bad = |why: &str| Error::InvalidUrl(format!("{why}: {s:?}"));
    let p = split(s);
    let scheme = p.scheme.ok_or_else(|| bad("no scheme"))?;
    let scheme: Cow<str> = if scheme.chars().all(|c| c.is_ascii_lowercase()) {
        Cow::Borrowed(scheme)
    } else {
        Cow::Owned(scheme.to_ascii_lowercase())
    };
    if scheme != "http" && scheme != "https" {
        return Err(bad("not http or https"));
    }
    let auth = p.authority.ok_or_else(|| bad("no host"))?;
    if auth.contains('@') {
        return Err(bad("user info is not supported"));
    }
    let (host, port) = if let Some(rest) = auth.strip_prefix('[') {
        let end = rest.find(']').ok_or_else(|| bad("missing ]"))?;
        (&rest[..end], &rest[end + 1..])
    } else {
        match auth.rfind(':') {
            Some(i) => (&auth[..i], &auth[i..]),
            None => (auth, ""),
        }
    };
    if host.is_empty() || host.chars().any(|c| c.is_ascii_whitespace() || c.is_ascii_control()) {
        return Err(bad("bad host"));
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let port = match port {
        "" | ":" => default,
        p => p
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p != 0)
            .ok_or_else(|| bad("bad port"))?,
    };
    let path = &s[p.path_start..p.fragment_start];
    if path.chars().any(|c| c.is_ascii_whitespace() || c.is_ascii_control()) {
        return Err(bad("space or control character in path"));
    }
    let path_and_query = if path.starts_with('/') { Cow::Borrowed(path) } else { Cow::Owned(format!("/{path}")) };
    Ok(Url { scheme, host, port, path_and_query })
}

/// The origin of an http(s) URL: "scheme://host:port", always with the
/// port. `None` when the URL does not parse.
pub fn origin(url: &str) -> Option<String> {
    let u = parse_url(url).ok()?;
    Some(format!("{}://{}:{}", u.scheme, u.url_host(), u.port))
}

/// Resolves `relative` against `base_url` (RFC 3986, section 5.2). The
/// base must have a scheme. Works for any scheme.
pub fn join(base_url: &str, relative: &str) -> Result<String, Error> {
    let b = split(base_url);
    let base_scheme = b.scheme.ok_or_else(|| Error::InvalidUrl(format!("base has no scheme: {base_url:?}")))?;
    let r = split(relative);
    let (r_path, r_query) = (r.path(relative), r.query(relative));

    let (scheme, authority, path, query) = if let Some(s) = r.scheme {
        (s, r.authority, remove_dots(r_path), r_query)
    } else if r.authority.is_some() {
        (base_scheme, r.authority, remove_dots(r_path), r_query)
    } else {
        let b_path = b.path(base_url);
        let path = if r_path.is_empty() {
            b_path.to_string()
        } else if r_path.starts_with('/') {
            remove_dots(r_path)
        } else if b.authority.is_some() && b_path.is_empty() {
            remove_dots(&format!("/{r_path}"))
        } else {
            let dir = &b_path[..b_path.rfind('/').map_or(0, |i| i + 1)];
            remove_dots(&format!("{dir}{r_path}"))
        };
        let query = if r_path.is_empty() { r_query.or(b.query(base_url)) } else { r_query };
        (base_scheme, b.authority, path, query)
    };

    let mut out = String::with_capacity(base_url.len() + relative.len());
    out.push_str(scheme);
    out.push(':');
    if let Some(a) = authority {
        out.push_str("//");
        out.push_str(a);
    }
    out.push_str(&path);
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    if let Some(f) = r.fragment(relative) {
        out.push('#');
        out.push_str(f);
    }
    Ok(out)
}

/// Removes "." and ".." segments (RFC 3986, section 5.2.4).
fn remove_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let absolute = path.starts_with('/');
    let segments: Vec<&str> = path.split('/').skip(usize::from(absolute)).collect();
    for (i, seg) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        match *seg {
            "." => {
                if last {
                    out.push("");
                }
            }
            ".." => {
                out.pop();
                if last {
                    out.push("");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if absolute { format!("/{joined}") } else { joined }
}

/// Byte ranges of a URI reference (RFC 3986, appendix B).
struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path_start: usize,
    query_start: Option<usize>,
    fragment_start: usize,
    has_fragment: bool,
}

impl<'a> Parts<'a> {
    fn path<'s>(&self, s: &'s str) -> &'s str {
        &s[self.path_start..self.query_start.unwrap_or(self.fragment_start)]
    }
    fn query<'s>(&self, s: &'s str) -> Option<&'s str> {
        self.query_start.map(|q| &s[q + 1..self.fragment_start])
    }
    fn fragment<'s>(&self, s: &'s str) -> Option<&'s str> {
        self.has_fragment.then(|| &s[self.fragment_start + 1..])
    }
}

fn split(s: &str) -> Parts<'_> {
    let fragment_start = s.find('#').unwrap_or(s.len());
    let has_fragment = fragment_start < s.len();
    let head = &s[..fragment_start];
    let query_start = head.find('?');
    let before_query = &head[..query_start.unwrap_or(head.len())];

    // A scheme is letters, digits, "+", "-", "." before the first ":",
    // starting with a letter, with no "/" before it.
    let mut pos = 0;
    let scheme = before_query.find(':').and_then(|i| {
        let sch = &before_query[..i];
        let ok = sch.starts_with(|c: char| c.is_ascii_alphabetic())
            && sch.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        ok.then(|| {
            pos = i + 1;
            sch
        })
    });
    let authority = before_query[pos..].strip_prefix("//").map(|rest| {
        let end = rest.find('/').unwrap_or(rest.len());
        pos += 2 + end;
        &rest[..end]
    });
    Parts { scheme, authority, path_start: pos, query_start, fragment_start, has_fragment }
}
