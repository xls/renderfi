//! The data layouts of Windows clipboard and drag and drop formats:
//!
//! - text: lines end with CR LF on the clipboard, with LF in the app;
//! - "HTML Format" (CF_HTML): HTML as UTF-8 behind a small text header
//!   with byte offsets. Browsers and Office use it;
//! - `CF_HDROP`: a list of file names behind a `DROPFILES` header. The
//!   Explorer uses it for copied and dragged files.
//!
//! This file has no OS code, so its tests run on every OS.

// Only the Windows backend and the tests use this file.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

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

/// Size of the `DROPFILES` header: the offset of the names (u32), a point
/// (two i32), a flag (i32) and "the names are UTF-16" (i32).
const DROPFILES_SIZE: usize = 20;

/// `CF_HDROP` data for these file names: the header, then each name as
/// UTF-16 with a NUL, then one more NUL.
pub fn hdrop_encode<S: AsRef<str>>(paths: &[S]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(DROPFILES_SIZE as u32).to_le_bytes()); // pFiles
    out.extend_from_slice(&[0; 12]); // pt, fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        out.extend(path.as_ref().encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// The file names in `CF_HDROP` data. Empty when the data is broken.
/// Names in the old 8 bit form are read as Latin-1.
pub fn hdrop_decode(data: &[u8]) -> Vec<String> {
    let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(start), Some(wide)) = (u32_at(0), u32_at(16)) else { return Vec::new() };
    let Some(names) = data.get(start as usize..) else { return Vec::new() };
    let units: Vec<u16> = if wide != 0 { names.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect() } else { names.iter().map(|&b| b as u16).collect() };
    // The list ends at an empty name (two NULs in a row).
    units.split(|&u| u == 0).take_while(|name| !name.is_empty()).map(String::from_utf16_lossy).collect()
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
    fn hdrop_round_trip() {
        let paths = ["C:\\Users\\me\\a b.txt", "D:\\日本語.png"];
        let data = hdrop_encode(&paths);
        assert_eq!(&data[..4], &[20, 0, 0, 0]);
        assert_eq!(&data[16..20], &[1, 0, 0, 0]);
        // the first name starts right after the header, as UTF-16
        assert_eq!(&data[20..24], &[b'C', 0, b':', 0]);
        assert_eq!(&data[data.len() - 4..], &[0, 0, 0, 0]);
        assert_eq!(hdrop_decode(&data), paths);
        assert_eq!(hdrop_decode(&hdrop_encode::<&str>(&[])), Vec::<String>::new());
        // bytes after the end of the list (the memory block is larger)
        let mut padded = data.clone();
        padded.extend_from_slice(&[b'x', 0, 0, 0]);
        assert_eq!(hdrop_decode(&padded), paths);
    }

    #[test]
    fn hdrop_of_other_apps() {
        // the 8 bit form, with the names at another offset
        let mut data = vec![24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 9, 9, 9];
        data.extend_from_slice(b"C:\\a.txt\0C:\\b\0\0");
        assert_eq!(hdrop_decode(&data), ["C:\\a.txt", "C:\\b"]);
        // broken data
        assert!(hdrop_decode(&[]).is_empty());
        assert!(hdrop_decode(&[200, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]).is_empty());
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
