//! Links: OSC 8 hyperlinks and URLs written in the text.
//!
//! The link under the mouse is underlined ([`Hover`]); Ctrl+click opens it
//! with `xdg-open`. Only http, https, file and mailto links are opened, and
//! the program is started directly with the link as its one argument (no
//! shell), so a link cannot run commands.

/// The link under the mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub url: String,
    /// The OSC 8 link (every cell of it is underlined), or 0 for a URL
    /// found in the text.
    pub link: u32,
    /// For a URL in the text: where it is (start, end) in line numbers and
    /// columns, the end exclusive.
    pub span: Option<(rf_term::selection::Point, rf_term::selection::Point)>,
}

impl Hover {
    /// True when the hover covers the cell at `col` of line `line` with link `link`.
    pub fn covers(&self, line: u64, col: usize, link: u32) -> bool {
        if self.link != 0 {
            return link == self.link;
        }
        let Some((a, b)) = self.span else { return false };
        let p = rf_term::selection::Point { line, col };
        p >= a && p < b
    }
}

/// The schemes that are opened.
const SCHEMES: [&str; 4] = ["http:", "https:", "file:", "mailto:"];

/// True when `url` may be opened: one of the allowed schemes, and no
/// control characters.
pub fn allowed(url: &str) -> bool {
    let lower = url.get(..7.min(url.len())).unwrap_or("").to_ascii_lowercase();
    SCHEMES.iter().any(|s| lower.starts_with(s)) && !url.chars().any(char::is_control) && url.len() <= rf_term::MAX_URI
}

/// Open `url` with `xdg-open` (`open` on macOS) (another process, not waited for). Fails for
/// links that are not [`allowed`].
pub fn open(url: &str) -> std::io::Result<()> {
    if !allowed(url) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "this kind of link is not opened"));
    }
    let mut child = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()?;
    // reap it on a thread, so it does not stay a zombie
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_some_schemes_are_opened() {
        assert!(allowed("https://example.com/a?b=1"));
        assert!(allowed("HTTP://example.com"));
        assert!(allowed("file:///home/me/notes.txt"));
        assert!(allowed("mailto:me@example.com"));
        assert!(!allowed("javascript:alert(1)"));
        assert!(!allowed("ssh://host"));
        assert!(!allowed("/etc/passwd"));
        assert!(!allowed("https://x\n; rm -rf ~"));
        assert!(!allowed(""));
    }
}
