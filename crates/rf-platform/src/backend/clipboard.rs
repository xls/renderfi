//! Clipboard text formats, shared by all backends.
//!
//! Wayland names formats with MIME types, X11 with atom names. Both lists
//! are in [`TextFormat`], so every backend offers and picks formats the same
//! way.

use std::borrow::Cow;
use std::time::Duration;

/// A paste gives up when the other app has not sent everything after this
/// long. The app then gets `Event::Clipboard { text: None }`.
pub const PASTE_TIMEOUT: Duration = Duration::from_secs(5);

/// A text format of the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextFormat {
    /// `text/plain;charset=utf-8` (Wayland and modern X11 apps).
    Utf8Mime,
    /// `UTF8_STRING` (the usual X11 name).
    Utf8String,
    /// `text/plain`. The charset is not given; we read it as UTF-8.
    Plain,
    /// `STRING`: Latin-1 (ISO 8859-1).
    Latin1,
}

impl TextFormat {
    /// All formats, best first. This is the order we offer them in.
    pub const ALL: [TextFormat; 4] = [TextFormat::Utf8Mime, TextFormat::Utf8String, TextFormat::Plain, TextFormat::Latin1];

    pub fn name(self) -> &'static str {
        match self {
            TextFormat::Utf8Mime => "text/plain;charset=utf-8",
            TextFormat::Utf8String => "UTF8_STRING",
            TextFormat::Plain => "text/plain",
            TextFormat::Latin1 => "STRING",
        }
    }

    /// The format with this name. MIME types match without case and
    /// spaces (`text/plain; charset=UTF-8` is the same as ours).
    pub fn from_name(name: &str) -> Option<TextFormat> {
        match name {
            "UTF8_STRING" => return Some(TextFormat::Utf8String),
            "STRING" => return Some(TextFormat::Latin1),
            _ => {}
        }
        let mime: String = name.chars().filter(|c| !c.is_ascii_whitespace()).collect::<String>().to_ascii_lowercase();
        match mime.as_str() {
            "text/plain;charset=utf-8" => Some(TextFormat::Utf8Mime),
            "text/plain" => Some(TextFormat::Plain),
            _ => None,
        }
    }

    /// The bytes to send for `text`. Latin-1 turns characters it cannot
    /// hold into `?`.
    pub fn encode(self, text: &str) -> Cow<'_, [u8]> {
        match self {
            TextFormat::Latin1 if !text.is_ascii() => {
                Cow::Owned(text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect())
            }
            _ => Cow::Borrowed(text.as_bytes()),
        }
    }

    /// The text in received bytes. Bad UTF-8 becomes U+FFFD. Trailing NUL
    /// bytes (some apps add one) are dropped.
    pub fn decode(self, bytes: &[u8]) -> String {
        let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let bytes = &bytes[..end];
        match self {
            TextFormat::Latin1 => bytes.iter().map(|&b| b as char).collect(),
            _ => String::from_utf8_lossy(bytes).into_owned(),
        }
    }
}

/// Picks the best text format among what the other app offers. `format`
/// tells which of our formats an offer is (or `None` for other data).
/// Returns the chosen offer and its format.
pub fn best_offer<T>(offers: impl IntoIterator<Item = T>, format: impl Fn(&T) -> Option<TextFormat>) -> Option<(T, TextFormat)> {
    offers.into_iter().filter_map(|o| format(&o).map(|f| (o, f))).min_by_key(|(_, f)| *f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for f in TextFormat::ALL {
            assert_eq!(TextFormat::from_name(f.name()), Some(f));
        }
        assert_eq!(TextFormat::from_name("text/plain;charset=UTF-8"), Some(TextFormat::Utf8Mime));
        assert_eq!(TextFormat::from_name("text/plain; charset=utf-8"), Some(TextFormat::Utf8Mime));
        assert_eq!(TextFormat::from_name("TEXT/PLAIN"), Some(TextFormat::Plain));
        assert_eq!(TextFormat::from_name("text/html"), None);
        assert_eq!(TextFormat::from_name("TEXT"), None);
        assert_eq!(TextFormat::from_name("string"), None);
    }

    #[test]
    fn best_offer_prefers_utf8() {
        let pick = |offers: &[&'static str]| best_offer(offers.iter().copied(), |m| TextFormat::from_name(m));
        // A typical GTK offer list.
        let gtk = ["text/html", "STRING", "TEXT", "text/plain", "UTF8_STRING", "text/plain;charset=utf-8"];
        assert_eq!(pick(&gtk), Some(("text/plain;charset=utf-8", TextFormat::Utf8Mime)));
        assert_eq!(pick(&["STRING", "UTF8_STRING"]), Some(("UTF8_STRING", TextFormat::Utf8String)));
        assert_eq!(pick(&["STRING", "text/plain"]), Some(("text/plain", TextFormat::Plain)));
        assert_eq!(pick(&["image/png", "STRING"]), Some(("STRING", TextFormat::Latin1)));
        // Not text at all.
        assert_eq!(pick(&["image/png", "text/uri-list"]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn encode_and_decode() {
        let s = "héllo ✓";
        assert_eq!(TextFormat::Utf8Mime.encode(s).as_ref(), s.as_bytes());
        assert_eq!(TextFormat::Latin1.encode(s).as_ref(), b"h\xe9llo ?");
        assert!(matches!(TextFormat::Latin1.encode("plain"), Cow::Borrowed(_)));
        assert_eq!(TextFormat::Latin1.decode(b"h\xe9llo"), "héllo");
        assert_eq!(TextFormat::Utf8String.decode("✓\0".as_bytes()), "✓");
        assert_eq!(TextFormat::Plain.decode(b"a\xffb"), "a\u{fffd}b");
        assert_eq!(TextFormat::Plain.decode(b""), "");
        assert_eq!(TextFormat::Plain.decode(b"\0\0"), "");
    }
}
