//! URLs: the scheme, and `file://` URLs to and from paths.

use std::path::{Path, PathBuf};

/// The scheme of a URL (`https` in `https://x`), or None when `url` does
/// not start with one. Single letters are not schemes (`C:\x` is a path).
pub fn scheme(url: &str) -> Option<&str> {
    let (s, _) = url.split_once(':')?;
    let mut chars = s.chars();
    let ok = s.len() > 1 && chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    ok.then_some(s)
}

/// A `file://` URL for an absolute path. Bytes other than letters, digits,
/// `-._~/` are written as `%XX`. On Windows `C:\a b` becomes
/// `file:///C:/a%20b`.
pub fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() };
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') || (cfg!(windows) && b == b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The path of a `file://` URL (`%XX` undone), or None for other URLs and
/// for files on other hosts.
pub fn path_from_file_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://").or_else(|| url.strip_prefix("FILE://"))?;
    let path = match rest.find('/') {
        Some(0) => rest,
        Some(i) if rest[..i].eq_ignore_ascii_case("localhost") => &rest[i..],
        _ => return None,
    };
    let bytes = percent_decode(path);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    {
        let s = String::from_utf8_lossy(&bytes).into_owned();
        // /C:/x is C:/x on Windows
        let s = if cfg!(windows) && s.len() > 2 && s.as_bytes()[2] == b':' { s[1..].to_string() } else { s };
        Some(PathBuf::from(s))
    }
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes() {
        assert_eq!(scheme("https://example.org"), Some("https"));
        assert_eq!(scheme("mailto:a@b.c"), Some("mailto"));
        assert_eq!(scheme("my-app+x.y://open"), Some("my-app+x.y"));
        assert_eq!(scheme("C:\\Users"), None);
        assert_eq!(scheme("/home/x:y"), None);
        assert_eq!(scheme("1abc:x"), None);
        assert_eq!(scheme("nothing"), None);
    }

    #[cfg(unix)]
    #[test]
    fn file_urls_round_trip() {
        let p = Path::new("/home/me/a b/ü%#?.txt");
        let u = file_url(p);
        assert_eq!(u, "file:///home/me/a%20b/%C3%BC%25%23%3F.txt");
        assert_eq!(path_from_file_url(&u).unwrap(), p);
        assert_eq!(path_from_file_url("file://localhost/tmp/x").unwrap(), Path::new("/tmp/x"));
        assert_eq!(path_from_file_url("file://server/share"), None);
        assert_eq!(path_from_file_url("https://x/y"), None);
        // a broken escape stays as it is
        assert_eq!(path_from_file_url("file:///a%2").unwrap(), Path::new("/a%2"));
    }
}
