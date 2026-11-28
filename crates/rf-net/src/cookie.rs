//! Cookies (RFC 6265): what `Set-Cookie` stores and what `Cookie` sends.
//! One jar per [`crate::Client`], in memory.

use std::sync::Mutex;

/// One stored cookie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Lower case, without a leading dot.
    pub domain: String,
    /// True when the server gave no `Domain`: the cookie goes only to this
    /// exact host.
    pub host_only: bool,
    pub path: String,
    /// Only over https.
    pub secure: bool,
    pub http_only: bool,
    /// Seconds since 1970; `None` for a session cookie.
    pub expires: Option<u64>,
}

/// Cookies of one client. Safe to share between threads.
#[derive(Debug, Default)]
pub struct CookieJar {
    cookies: Mutex<Vec<Cookie>>,
}

/// The most cookies a jar keeps; the oldest go first.
const MAX_COOKIES: usize = 3000;
/// The longest `Set-Cookie` value that is stored.
const MAX_COOKIE_BYTES: usize = 4096;

/// The parts of a URL that cookies need: (https, lower case host, path).
fn split_url(url: &str) -> Option<(bool, String, String)> {
    let u = rf_http::parse_url(url).ok()?;
    let path = u.path_and_query.split('?').next().unwrap_or("/").to_string();
    Some((u.scheme == "https", u.host.to_ascii_lowercase(), path))
}

fn now() -> u64 {
    rf_util::time::unix_time().as_secs()
}

/// `host` is `domain` or a name below it (and not an IP address).
fn domain_match(host: &str, domain: &str) -> bool {
    host == domain || (host.ends_with(domain) && host[..host.len() - domain.len()].ends_with('.') && host.parse::<std::net::IpAddr>().is_err())
}

/// The cookie path `path` covers `request` (RFC 6265, 5.1.4).
fn path_match(request: &str, path: &str) -> bool {
    request == path || (request.starts_with(path) && (path.ends_with('/') || request[path.len()..].starts_with('/')))
}

impl CookieJar {
    pub fn new() -> CookieJar {
        CookieJar::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Cookie>> {
        self.cookies.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Store a `Set-Cookie` header value that came from `url`. Cookies a
    /// server may not set (another domain, a `Secure` one over http) are
    /// dropped.
    pub fn set(&self, url: &str, set_cookie: &str) {
        let Some((https, host, req_path)) = split_url(url) else { return };
        if set_cookie.len() > MAX_COOKIE_BYTES {
            return;
        }
        let mut parts = set_cookie.split(';');
        let Some((name, value)) = parts.next().and_then(|nv| nv.split_once('=')) else { return };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() {
            return;
        }
        let default_path = match req_path.rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(i) => req_path[..i].to_string(),
        };
        let mut c = Cookie { name: name.into(), value: value.into(), domain: host.clone(), host_only: true, path: default_path, secure: false, http_only: false, expires: None };
        let mut max_age = None;
        for attr in parts {
            let (k, v) = attr.split_once('=').map_or((attr.trim(), ""), |(k, v)| (k.trim(), v.trim()));
            match k.to_ascii_lowercase().as_str() {
                "domain" if !v.is_empty() => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    // the server's own domain or one above it, never a bare
                    // top level name like "com"
                    if !domain_match(&host, &d) || (!d.contains('.') && d != host) {
                        return;
                    }
                    c.domain = d;
                    c.host_only = false;
                }
                "path" if v.starts_with('/') => c.path = v.to_string(),
                "secure" => c.secure = true,
                "httponly" => c.http_only = true,
                "max-age" => max_age = v.parse::<i64>().ok(),
                "expires" => {
                    if max_age.is_none() {
                        c.expires = parse_http_date(v);
                    }
                }
                _ => {}
            }
        }
        if let Some(age) = max_age {
            c.expires = Some(if age <= 0 { 0 } else { now().saturating_add(age as u64) });
        }
        if c.secure && !https {
            return;
        }
        let mut jar = self.lock();
        jar.retain(|o| !(o.name == c.name && o.domain == c.domain && o.path == c.path));
        if c.expires.is_some_and(|e| e <= now()) {
            return; // a deletion
        }
        if jar.len() >= MAX_COOKIES {
            jar.remove(0);
        }
        jar.push(c);
    }

    /// The `Cookie` header value for a request to `url`, or `None`.
    pub fn header(&self, url: &str) -> Option<String> {
        let (https, host, path) = split_url(url)?;
        let t = now();
        let mut jar = self.lock();
        jar.retain(|c| c.expires.is_none_or(|e| e > t));
        let mut found: Vec<&Cookie> = jar
            .iter()
            .filter(|c| if c.host_only { c.domain == host } else { domain_match(&host, &c.domain) })
            .filter(|c| path_match(&path, &c.path) && (https || !c.secure))
            .collect();
        // longer paths first (RFC 6265, 5.4)
        found.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        (!found.is_empty()).then(|| found.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; "))
    }

    /// Every cookie that has not expired.
    pub fn cookies(&self) -> Vec<Cookie> {
        let t = now();
        self.lock().iter().filter(|c| c.expires.is_none_or(|e| e > t)).cloned().collect()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }
}

/// Seconds since 1970 of an HTTP date: "Sun, 06 Nov 1994 08:49:37 GMT",
/// the old forms "Sunday, 06-Nov-94 08:49:37 GMT" and asctime too.
pub(crate) fn parse_http_date(s: &str) -> Option<u64> {
    let mut day = None;
    let mut month = None;
    let mut year = None;
    let mut time = None;
    for tok in s.split(|c: char| c == ' ' || c == ',' || c == '-').filter(|t| !t.is_empty()) {
        if tok.contains(':') {
            let mut it = tok.split(':').map(|n| n.parse::<u64>().ok());
            time = Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)));
        } else if let Ok(n) = tok.parse::<u64>() {
            if day.is_none() && tok.len() <= 2 {
                day = Some(n);
            } else {
                year = Some(if tok.len() <= 2 { if n < 70 { 2000 + n } else { 1900 + n } } else { n });
            }
        } else if let Some(m) = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| tok.len() >= 3 && tok[..3].eq_ignore_ascii_case(m)) {
            month = Some(m as u64 + 1);
        }
    }
    let (d, m, y, (hh, mm, ss)) = (day?, month?, year?, time?);
    if !(1..=31).contains(&d) || y < 1970 || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // days from 1970-01-01 (the civil-from-days algorithm, backwards)
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146097 + doe).checked_sub(719468)?;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), Some(784111777));
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("garbage"), None);
    }

    #[test]
    fn jar_rules() {
        let jar = CookieJar::new();
        jar.set("http://shop.example.com/cart/add", "id=7; Path=/cart");
        jar.set("http://shop.example.com/", "theme=dark; Domain=example.com");
        jar.set("http://shop.example.com/", "evil=1; Domain=other.com");
        jar.set("http://shop.example.com/", "tld=1; Domain=com");
        jar.set("http://shop.example.com/", "sec=1; Secure");
        jar.set("https://shop.example.com/", "sec2=1; Secure; HttpOnly");
        assert_eq!(jar.header("http://shop.example.com/cart/view").as_deref(), Some("id=7; theme=dark"));
        assert_eq!(jar.header("http://www.example.com/").as_deref(), Some("theme=dark"));
        assert_eq!(jar.header("http://shop.example.com/cartoon").as_deref(), Some("theme=dark"));
        assert_eq!(jar.header("https://shop.example.com/").as_deref(), Some("theme=dark; sec2=1"));
        assert_eq!(jar.header("http://other.com/"), None);
        // a deletion, and a cookie set again
        jar.set("http://shop.example.com/", "theme=x; Domain=example.com; Max-Age=0");
        jar.set("http://shop.example.com/cart/", "id=8; Path=/cart");
        assert_eq!(jar.header("http://shop.example.com/cart/").as_deref(), Some("id=8"));
        jar.set("http://shop.example.com/", "old=1; Expires=Thu, 01 Jan 1970 00:00:01 GMT");
        assert_eq!(jar.cookies().len(), 2);
    }
}
