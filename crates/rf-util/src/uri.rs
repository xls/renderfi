//! `text/uri-list`: the format of dragged and copied files.
//!
//! One URI per line, lines end with CR LF, lines starting with `#` are
//! comments (RFC 2483). Files are `file://` URIs with `%XX` escapes:
//! `file:///home/me/my%20notes.txt`.

use std::path::{Path, PathBuf};

/// The URIs in a `text/uri-list` text, in order. Comments and empty lines
/// are skipped. Also takes plain LF line ends (some apps send them).
pub fn parse_uri_list(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// The local path of a `file:` URI: `file:///a/b%20c` and `file://localhost/a`
/// give `/a/b c` and `/a`. `None` for other schemes, other hosts and bad
/// escapes.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file:")?;
    let path = match rest.strip_prefix("//") {
        // `file://host/path`: only our own host
        Some(r) => {
            let slash = r.find('/')?;
            let host = &r[..slash];
            if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
                return None;
            }
            &r[slash..]
        }
        // `file:/path` (no authority)
        None if rest.starts_with('/') => rest,
        None => return None,
    };
    let bytes = percent_decode(path)?;
    path_from_bytes(bytes)
}

/// The paths of the `file:` URIs in a `text/uri-list` text. Other URIs are
/// left out.
pub fn uri_list_paths(text: &str) -> Vec<PathBuf> {
    parse_uri_list(text).into_iter().filter_map(file_uri_to_path).collect()
}

/// A `file://` URI for an absolute path. Bytes other than unreserved
/// characters and `/` are escaped.
pub fn path_to_file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path_bytes(path).iter() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A `text/uri-list` text for these paths (CR LF after each line).
pub fn paths_to_uri_list<P: AsRef<Path>>(paths: &[P]) -> String {
    paths.iter().map(|p| path_to_file_uri(p.as_ref()) + "\r\n").collect()
}

/// True when two MIME types are the same, ignoring case and spaces
/// (`text/plain; charset=UTF-8` is `text/plain;charset=utf-8`).
pub fn same_mime(a: &str, b: &str) -> bool {
    let mut x = a.bytes().filter(|c| !c.is_ascii_whitespace());
    let mut y = b.bytes().filter(|c| !c.is_ascii_whitespace());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if p.eq_ignore_ascii_case(&q) => {}
            _ => return false,
        }
    }
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            let hi = hex(*b.get(i + 1)?)?;
            let lo = hex(*b.get(i + 2)?)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    // `file:///C:/x` becomes `C:/x`
    let s = String::from_utf8(bytes).ok()?;
    let s = match s.as_bytes() {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => s[1..].to_string(),
        _ => s,
    };
    Some(PathBuf::from(s))
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> std::borrow::Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    std::borrow::Cow::Borrowed(path.as_os_str().as_bytes())
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> std::borrow::Cow<'_, [u8]> {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = if s.as_bytes().get(1) == Some(&b':') { format!("/{s}") } else { s };
    std::borrow::Cow::Owned(s.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_lines() {
        let list = "# a comment\r\nfile:///a/b.txt\r\n\r\nhttps://example.org/x\r\nfile:///c\n";
        assert_eq!(parse_uri_list(list), ["file:///a/b.txt", "https://example.org/x", "file:///c"]);
        assert!(parse_uri_list("").is_empty());
    }

    #[test]
    fn file_uris_to_paths() {
        assert_eq!(file_uri_to_path("file:///home/me/my%20notes.txt"), Some(PathBuf::from("/home/me/my notes.txt")));
        assert_eq!(file_uri_to_path("file://localhost/etc/hosts"), Some(PathBuf::from("/etc/hosts")));
        assert_eq!(file_uri_to_path("file:/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(file_uri_to_path("file://other-host/x"), None);
        assert_eq!(file_uri_to_path("https://example.org/x"), None);
        assert_eq!(file_uri_to_path("file:///bad%2"), None);
        assert_eq!(file_uri_to_path("file:///%C3%A9t%C3%A9"), Some(PathBuf::from("/été")));
        let list = "file:///a\r\nhttp://b\r\nfile:///c%25d\r\n";
        assert_eq!(uri_list_paths(list), [PathBuf::from("/a"), PathBuf::from("/c%d")]);
    }

    #[test]
    fn mime_names_compare_loosely() {
        assert!(same_mime("text/plain;charset=utf-8", "Text/Plain; charset=UTF-8"));
        assert!(!same_mime("text/plain", "text/plain;charset=utf-8"));
        assert!(!same_mime("image/png", "image/pn"));
    }

    #[test]
    fn paths_round_trip() {
        let paths = [Path::new("/home/me/my notes.txt"), Path::new("/tmp/été #1"), Path::new("/a-b_c.~d")];
        let list = paths_to_uri_list(&paths);
        assert_eq!(list.lines().next(), Some("file:///home/me/my%20notes.txt"));
        assert!(list.contains("file:///a-b_c.~d\r\n"));
        assert_eq!(uri_list_paths(&list), paths.map(PathBuf::from));
    }
}
