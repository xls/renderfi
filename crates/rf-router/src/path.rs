//! Locations (a path, a query and a hash) and route patterns
//! (`/users/:id`, `/files/*`), as React Router and the web's URL rules
//! have them.

use std::fmt;

/// Where the app is: `/users/3?tab=posts#top` is the path `/users/3`, the
/// query `tab=posts` and the hash `top`. The path always starts with `/`
/// and has no `.` or `..` parts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Location {
    pub path: String,
    /// Without the `?`; still encoded.
    pub query: String,
    /// Without the `#`; still encoded.
    pub hash: String,
}

impl Location {
    /// Parse a URL without a scheme and host (`/a/b?x=1#y`). A relative
    /// path is taken from the root. Use [`Location::resolve`] for links.
    pub fn parse(url: &str) -> Location {
        Location::root().resolve(url)
    }

    /// The location `/`.
    pub fn root() -> Location {
        Location { path: "/".into(), query: String::new(), hash: String::new() }
    }

    /// A link from this location, as a browser follows `<a href>`: `/x`
    /// from the root, `x` and `../x` from this path's folder, `?q=1` keeps
    /// the path, `#part` keeps the path and the query.
    pub fn resolve(&self, href: &str) -> Location {
        let href = href.trim();
        let (rest, hash) = match href.split_once('#') {
            Some((r, h)) => (r, Some(h)),
            None => (href, None),
        };
        let (path, query) = match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        };
        if path.is_empty() {
            // `?q` or `#h` (or nothing): the same path
            return Location {
                path: self.path.clone(),
                query: query.map_or_else(|| if hash.is_some() { self.query.clone() } else { String::new() }, str::to_string),
                hash: hash.unwrap_or("").to_string(),
            };
        }
        let joined = if path.starts_with('/') {
            path.to_string()
        } else {
            let dir = match self.path.rfind('/') {
                Some(i) => &self.path[..=i],
                None => "/",
            };
            format!("{dir}{path}")
        };
        Location { path: normalize(&joined), query: query.unwrap_or("").to_string(), hash: hash.unwrap_or("").to_string() }
    }

    /// A link of the app's own (`<nav-link to>`, [`crate::Router::navigate`]),
    /// as React Router's `relative="path"`: a relative path is below this
    /// path (`ann` from `/users` is `/users/ann`, `..` is `/`).
    pub fn resolve_route(&self, href: &str) -> Location {
        let h = href.trim();
        if h.starts_with('/') || h.starts_with('?') || h.starts_with('#') || h.is_empty() || self.path.ends_with('/') {
            return self.resolve(h);
        }
        let dir = Location { path: format!("{}/", self.path), query: self.query.clone(), hash: self.hash.clone() };
        let mut l = dir.resolve(h);
        if l.path.len() > 1 && l.path.ends_with('/') && !h.ends_with('/') {
            l.path.pop();
        }
        l
    }

    /// The URL: the path, then `?query` and `#hash` when they are there.
    pub fn href(&self) -> String {
        let mut s = self.path.clone();
        if !self.query.is_empty() {
            s.push('?');
            s.push_str(&self.query);
        }
        if !self.hash.is_empty() {
            s.push('#');
            s.push_str(&self.hash);
        }
        s
    }

    /// The query as decoded pairs (`URLSearchParams`), in order.
    pub fn query_pairs(&self) -> Vec<(String, String)> {
        self.query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(&k.replace('+', " ")), decode(&v.replace('+', " ")))
            })
            .collect()
    }

    /// The first value of a query key (`searchParams.get(key)`).
    pub fn query_value(&self, key: &str) -> Option<String> {
        self.query_pairs().into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.href())
    }
}

/// `/a//b/./c/../d/` is `/a/b/d/`. `..` never leaves the root.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut s = String::from("/");
    s.push_str(&parts.join("/"));
    // a trailing slash stays: `/docs/` is a folder for relative links
    if !parts.is_empty() && (path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..")) {
        s.push('/');
    }
    s
}

/// Decode `%XX` (as `decodeURIComponent`; a bad escape stays as it is).
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Encode a value for a path part or a query (`encodeURIComponent`).
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// One part of a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Segment {
    Static(String),
    /// `:name`, or `:name?` (it may be missing).
    Param(String, bool),
    /// `*`: the rest of the path (the param `*`).
    Splat,
}

/// A route pattern: `/users/:id`, `/docs/:page?`, `/files/*`. Static parts
/// match without case, as in React Router.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pattern {
    segments: Vec<Segment>,
}

impl Pattern {
    /// Parse a pattern. Empty parts and a trailing `/` do not count; a `*`
    /// is only allowed at the end (a `*` before the end is a static part).
    pub fn parse(pattern: &str) -> Pattern {
        let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
        let n = parts.len();
        let segments = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                if *p == "*" && i + 1 == n {
                    Segment::Splat
                } else if let Some(name) = p.strip_prefix(':') {
                    match name.strip_suffix('?') {
                        Some(n) => Segment::Param(n.to_string(), true),
                        None => Segment::Param(name.to_string(), false),
                    }
                } else {
                    Segment::Static(p.to_string())
                }
            })
            .collect();
        Pattern { segments }
    }

    /// This pattern followed by `child` (a nested route's path).
    pub fn join(&self, child: &Pattern) -> Pattern {
        let mut segments = self.segments.clone();
        segments.extend(child.segments.iter().cloned());
        Pattern { segments }
    }

    /// The names of the params, in order (`*` for a splat).
    pub fn params(&self) -> Vec<&str> {
        self.segments
            .iter()
            .filter_map(|s| match s {
                Segment::Param(n, _) => Some(n.as_str()),
                Segment::Splat => Some("*"),
                Segment::Static(_) => None,
            })
            .collect()
    }

    /// How specific the pattern is: a static part counts more than a param,
    /// a param more than an optional one, and a splat least (React Router's
    /// ranking). Among equal scores the first route wins.
    pub fn score(&self) -> i32 {
        let mut s = self.segments.len() as i32 * 4;
        for seg in &self.segments {
            s += match seg {
                Segment::Static(_) => 10,
                Segment::Param(_, false) => 3,
                Segment::Param(_, true) => 2,
                Segment::Splat => -6,
            };
        }
        s
    }

    /// Match the whole of `path`. The params are decoded.
    pub fn matches(&self, path: &str) -> Option<Vec<(String, String)>> {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let mut params = Vec::new();
        if self.match_from(0, &parts, 0, &mut params) { Some(params) } else { None }
    }

    fn match_from(&self, si: usize, parts: &[&str], pi: usize, params: &mut Vec<(String, String)>) -> bool {
        let Some(seg) = self.segments.get(si) else { return pi == parts.len() };
        match seg {
            Segment::Splat => {
                params.push(("*".into(), parts[pi.min(parts.len())..].iter().map(|p| decode(p)).collect::<Vec<_>>().join("/")));
                true
            }
            Segment::Static(s) => pi < parts.len() && parts[pi].eq_ignore_ascii_case(s) && self.match_from(si + 1, parts, pi + 1, params),
            Segment::Param(name, optional) => {
                let mark = params.len();
                if pi < parts.len() {
                    params.push((name.clone(), decode(parts[pi])));
                    if self.match_from(si + 1, parts, pi + 1, params) {
                        return true;
                    }
                    params.truncate(mark);
                }
                *optional && self.match_from(si + 1, parts, pi, params)
            }
        }
    }

    /// Fill the params into the pattern (`/users/:id` with id=3 is
    /// `/users/3`): for redirects. A missing optional param is left out; a
    /// missing param that is not optional is left as an empty part.
    pub fn fill(&self, params: &[(String, String)]) -> String {
        let get = |n: &str| params.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        let mut s = String::new();
        for seg in &self.segments {
            match seg {
                Segment::Static(p) => {
                    s.push('/');
                    s.push_str(p);
                }
                Segment::Param(n, optional) => match get(n) {
                    Some(v) => {
                        s.push('/');
                        s.push_str(&encode(v));
                    }
                    None if *optional => {}
                    None => s.push('/'),
                },
                Segment::Splat => {
                    if let Some(v) = get("*").filter(|v| !v.is_empty()) {
                        s.push('/');
                        s.push_str(&v.split('/').map(encode).collect::<Vec<_>>().join("/"));
                    }
                }
            }
        }
        if s.is_empty() {
            s.push('/');
        }
        s
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.segments.is_empty() {
            return f.write_str("/");
        }
        for s in &self.segments {
            f.write_str("/")?;
            match s {
                Segment::Static(p) => f.write_str(p)?,
                Segment::Param(n, false) => write!(f, ":{n}")?,
                Segment::Param(n, true) => write!(f, ":{n}?")?,
                Segment::Splat => f.write_str("*")?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn links_resolve_as_in_a_browser() {
        let here = Location::parse("/users/3?tab=posts#top");
        assert_eq!((here.path.as_str(), here.query.as_str(), here.hash.as_str()), ("/users/3", "tab=posts", "top"));
        assert_eq!(here.resolve("/a/b").href(), "/a/b");
        assert_eq!(here.resolve("7").href(), "/users/7");
        assert_eq!(here.resolve("../teams/./x").href(), "/teams/x");
        assert_eq!(here.resolve("../../../..").href(), "/");
        assert_eq!(here.resolve("?tab=likes").href(), "/users/3?tab=likes");
        assert_eq!(here.resolve("#bottom").href(), "/users/3?tab=posts#bottom");
        assert_eq!(Location::parse("/docs/").resolve("intro").href(), "/docs/intro");
        assert_eq!(Location::parse("a//b/").path, "/a/b/");
        assert_eq!(Location::parse("").href(), "/");
        // links of the app: below the current path
        let users = Location::parse("/users");
        assert_eq!(users.resolve_route("ann").href(), "/users/ann");
        assert_eq!(Location::parse("/users/ann").resolve_route("..").href(), "/users");
        assert_eq!(Location::parse("/users/ann").resolve_route("../bo").href(), "/users/bo");
        assert_eq!(users.resolve_route("/x").href(), "/x");
    }

    #[test]
    fn queries_decode() {
        let l = Location::parse("/s?q=red+shoes&size=42&q=x&e=%C3%A9");
        assert_eq!(l.query_value("q").as_deref(), Some("red shoes"));
        assert_eq!(l.query_value("e").as_deref(), Some("é"));
        assert_eq!(l.query_pairs().len(), 4);
        assert_eq!(encode("a b/é"), "a%20b%2F%C3%A9");
        assert_eq!(decode("100%"), "100%");
    }

    #[test]
    fn patterns_match_params_optionals_and_splats() {
        let users = Pattern::parse("/users/:id");
        assert_eq!(users.matches("/users/3"), Some(p(&[("id", "3")])));
        assert_eq!(users.matches("/Users/3/"), Some(p(&[("id", "3")])));
        assert_eq!(users.matches("/users/a%20b"), Some(p(&[("id", "a b")])));
        assert_eq!(users.matches("/users"), None);
        assert_eq!(users.matches("/users/3/x"), None);
        let opt = Pattern::parse("/docs/:lang?/:page");
        assert_eq!(opt.matches("/docs/en/intro"), Some(p(&[("lang", "en"), ("page", "intro")])));
        assert_eq!(opt.matches("/docs/intro"), Some(p(&[("page", "intro")])));
        let files = Pattern::parse("/files/*");
        assert_eq!(files.matches("/files/a/b.txt"), Some(p(&[("*", "a/b.txt")])));
        assert_eq!(files.matches("/files"), Some(p(&[("*", "")])));
        assert_eq!(Pattern::parse("/").matches("/"), Some(vec![]));
        assert_eq!(Pattern::parse("*").matches("/any/thing"), Some(p(&[("*", "any/thing")])));
        // ranking: static, then a param, then a splat
        assert!(Pattern::parse("/users/new").score() > users.score());
        assert!(users.score() > Pattern::parse("/users/*").score());
        assert!(Pattern::parse("/users/*").score() > Pattern::parse("*").score());
        // filling a redirect
        assert_eq!(Pattern::parse("/people/:id/*").fill(&p(&[("id", "a b"), ("*", "x/y")])), "/people/a%20b/x/y");
        assert_eq!(Pattern::parse("/docs/:lang?").fill(&[]), "/docs");
        assert_eq!(Pattern::parse("/users").join(&Pattern::parse(":id")).to_string(), "/users/:id");
    }
}
