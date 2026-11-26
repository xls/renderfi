//! The data layouts of Windows clipboard and drag and drop formats:
//!
//! - text: lines end with CR LF on the clipboard, with LF in the app;
//! - "HTML Format" (CF_HTML): HTML as UTF-8 behind a small text header
//!   with byte offsets. Browsers and Office use it.
//!
//! This file has no OS code, so its tests run on every OS.

// Only the Windows backend and the tests use this file.
#![cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]

const START_FRAGMENT: &str = "<!--StartFragment-->";
const END_FRAGMENT: &str = "<!--EndFragment-->";

/// Text for the clipboard: every line ends with CR LF (old Windows
/// programs show a lone LF as no line break at all).
pub fn text_to_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    let mut last = '\0';
    for c in text.chars() {
        if c == '\n' && last != '\r' {
            out.push('\r');
        }
        out.push(c);
        last = c;
    }
    out
}

/// Text from the clipboard: CR LF becomes LF. A lone CR stays.
pub fn text_from_crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Wraps an HTML fragment for the clipboard.
pub fn html_encode(fragment: &str) -> Vec<u8> {
    // The header holds four offsets as 10 digit numbers, so its length
    // does not depend on their values.
    let header = |start_html: usize, end_html: usize, start_frag: usize, end_frag: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_frag:010}\r\nEndFragment:{end_frag:010}\r\n"
        )
    };
    let before = format!("<html><body>\r\n{START_FRAGMENT}");
    let after = format!("{END_FRAGMENT}\r\n</body></html>");
    let start_html = header(0, 0, 0, 0).len();
    let start_frag = start_html + before.len();
    let end_frag = start_frag + fragment.len();
    let end_html = end_frag + after.len();
    let mut out = header(start_html, end_html, start_frag, end_frag).into_bytes();
    out.extend_from_slice(before.as_bytes());
    out.extend_from_slice(fragment.as_bytes());
    out.extend_from_slice(after.as_bytes());
    out
}

/// The HTML fragment inside clipboard data. `None` when the header is
/// broken.
pub fn html_decode(data: &[u8]) -> Option<String> {
    // Some apps add a NUL at the end.
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let data = &data[..end];
    // The header lines are ASCII (`Name:digits\r\n`) and short. Look at
    // the start only: the HTML after it may contain the same words.
    let head = String::from_utf8_lossy(&data[..data.len().min(512)]);
    let offset = |name: &str| -> Option<usize> {
        let at = head.find(name)? + name.len();
        let digits: String = head[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    let slice = |start: usize, end: usize| (start <= end && end <= data.len()).then(|| &data[start..end]);
    let fragment = match (offset("StartFragment:"), offset("EndFragment:")) {
        (Some(s), Some(e)) => slice(s, e)?,
        // no fragment offsets: the whole document
        _ => slice(offset("StartHTML:")?, offset("EndHTML:")?)?,
    };
    let html = String::from_utf8_lossy(fragment);
    // The offsets of some apps include the comment markers.
    let html = html.trim_start_matches(START_FRAGMENT).trim_end_matches(END_FRAGMENT);
    Some(html.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value of a header line.
    fn num(text: &str, name: &str) -> usize {
        let at = text.find(name).unwrap() + name.len();
        text[at..at + 10].parse().unwrap()
    }

    #[test]
    fn newlines() {
        assert_eq!(text_to_crlf("a\nb\n"), "a\r\nb\r\n");
        // already CR LF: unchanged
        assert_eq!(text_to_crlf("a\r\nb"), "a\r\nb");
        assert_eq!(text_to_crlf("\n\n"), "\r\n\r\n");
        assert_eq!(text_to_crlf("plain"), "plain");
        assert_eq!(text_from_crlf("a\r\nb\r\n"), "a\nb\n");
        assert_eq!(text_from_crlf("a\rb\nc"), "a\rb\nc");
        assert_eq!(text_from_crlf(&text_to_crlf("x\ny\r\nz")), "x\ny\nz");
    }

    #[test]
    fn html_encode_writes_correct_offsets() {
        let data = html_encode("<b>hé</b>");
        let text = String::from_utf8(data.clone()).unwrap();
        assert!(text.starts_with("Version:0.9\r\nStartHTML:0000000105\r\n"), "{text}");
        assert_eq!(&data[num(&text, "StartFragment:")..num(&text, "EndFragment:")], "<b>hé</b>".as_bytes());
        assert!(text[num(&text, "StartHTML:")..].starts_with("<html>"));
        assert_eq!(num(&text, "EndHTML:"), data.len());
    }

    #[test]
    fn html_round_trip() {
        for html in ["", "plain", "<p>日本語 😀</p>", "a<!--x-->b"] {
            assert_eq!(html_decode(&html_encode(html)).as_deref(), Some(html));
        }
        // with a NUL at the end
        let mut data = html_encode("<i>x</i>");
        data.push(0);
        assert_eq!(html_decode(&data).as_deref(), Some("<i>x</i>"));
    }

    #[test]
    fn html_of_other_apps() {
        // As a browser writes it: one more header line, and here the
        // offsets include the markers.
        let body = "<html><body><!--StartFragment--><a href=\"x\">link</a><!--EndFragment--></body></html>";
        let head = |s: usize, e: usize| format!("Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:{s:010}\r\nEndFragment:{e:010}\r\nSourceURL:about:blank\r\n");
        let base = head(0, 0).len();
        let start = base + body.find(START_FRAGMENT).unwrap();
        let end = base + body.find(END_FRAGMENT).unwrap() + END_FRAGMENT.len();
        let data = format!("{}{body}", head(start, end));
        assert_eq!(html_decode(data.as_bytes()).as_deref(), Some("<a href=\"x\">link</a>"));
        // only StartHTML and EndHTML
        let doc = "<p>x</p>";
        let head = |s: usize, e: usize| format!("Version:1.0\r\nStartHTML:{s:010}\r\nEndHTML:{e:010}\r\n");
        let base = head(0, 0).len();
        let data = format!("{}{doc}", head(base, base + doc.len()));
        assert_eq!(html_decode(data.as_bytes()).as_deref(), Some(doc));
    }

    #[test]
    fn html_with_broken_headers() {
        assert_eq!(html_decode(b""), None);
        assert_eq!(html_decode(b"<b>no header</b>"), None);
        assert_eq!(html_decode(b"Version:0.9\r\nStartFragment:0000000050\r\nEndFragment:0000009999\r\n"), None);
        assert_eq!(html_decode(b"Version:0.9\r\nStartFragment:0000000060\r\nEndFragment:0000000050\r\n"), None);
    }
}
