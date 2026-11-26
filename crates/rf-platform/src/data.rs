//! Data that moves between apps: the clipboard, the primary selection and
//! drag and drop. Formats are named by MIME types (`text/html`, `image/png`).
//! The X11 names of text (`UTF8_STRING`, `STRING`) are handled inside the
//! backends: apps only see `text/plain;charset=utf-8` ([`mime::TEXT`]).

use std::path::{Path, PathBuf};

/// MIME types the backends know.
pub mod mime {
    /// UTF-8 text. Asking for it also finds the other text formats
    /// (`text/plain`, X11's `UTF8_STRING` and `STRING`); the answer is
    /// always UTF-8.
    pub const TEXT: &str = "text/plain;charset=utf-8";
    pub const HTML: &str = "text/html";
    pub const PNG: &str = "image/png";
    /// Files and links, one URI per line (see [`DataItem::paths`]).
    pub const URI_LIST: &str = "text/uri-list";
}

/// Which system clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Selection {
    /// Ctrl+C and Ctrl+V.
    Clipboard,
    /// The selected text, pasted with the middle mouse button (Linux).
    /// Set it whenever the selection changes. Backends without one ignore
    /// it.
    Primary,
}

/// What happens to dragged data: the source keeps it (copy), deletes it
/// (move), or the target links to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragAction {
    Copy,
    Move,
    Link,
}

/// Data in one format.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct DataItem {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for DataItem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        // the bytes can be a whole image: show text, or just the length
        match self.text() {
            Some(t) if t.len() <= 200 => write!(f, "DataItem({:?}, {t:?})", self.mime),
            _ => write!(f, "DataItem({:?}, {} bytes)", self.mime, self.bytes.len()),
        }
    }
}

impl DataItem {
    pub fn new(mime: impl Into<String>, bytes: impl Into<Vec<u8>>) -> DataItem {
        DataItem { mime: mime.into(), bytes: bytes.into() }
    }

    /// True for `text/*` types (any charset).
    pub fn is_text(&self) -> bool {
        self.mime.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("text/"))
    }

    /// The bytes as text, for text types (bad UTF-8 becomes U+FFFD).
    pub fn text(&self) -> Option<String> {
        self.is_text().then(|| String::from_utf8_lossy(&self.bytes).into_owned())
    }

    /// The URIs of a `text/uri-list` item (else empty).
    pub fn uris(&self) -> Vec<String> {
        if !same_mime(&self.mime, mime::URI_LIST) {
            return Vec::new();
        }
        rf_util::uri::parse_uri_list(&String::from_utf8_lossy(&self.bytes)).into_iter().map(String::from).collect()
    }

    /// The local files of a `text/uri-list` item (else empty).
    pub fn paths(&self) -> Vec<PathBuf> {
        self.uris().iter().filter_map(|u| rf_util::uri::file_uri_to_path(u)).collect()
    }
}

/// The same data in one or more formats: what is copied or dragged.
/// The receiver picks the format it likes best.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MimeData {
    pub items: Vec<DataItem>,
}

impl MimeData {
    pub fn new() -> MimeData {
        MimeData::default()
    }

    /// Just text.
    pub fn from_text(text: &str) -> MimeData {
        MimeData::new().with_text(text)
    }

    /// Adds (or replaces) the data of one format.
    pub fn with(mut self, mime: &str, bytes: impl Into<Vec<u8>>) -> MimeData {
        self.items.retain(|i| !same_mime(&i.mime, mime));
        self.items.push(DataItem::new(mime, bytes));
        self
    }

    /// UTF-8 text. Apps that want other text formats get them from this.
    pub fn with_text(self, text: &str) -> MimeData {
        self.with(mime::TEXT, text)
    }

    pub fn with_html(self, html: &str) -> MimeData {
        self.with(mime::HTML, html)
    }

    /// A PNG file in memory (see `rf_app::encode_png`).
    pub fn with_png(self, png: Vec<u8>) -> MimeData {
        self.with(mime::PNG, png)
    }

    /// Files, as `text/uri-list`. Paths should be absolute.
    pub fn with_paths<P: AsRef<Path>>(self, paths: &[P]) -> MimeData {
        self.with(mime::URI_LIST, rf_util::uri::paths_to_uri_list(paths))
    }

    /// The item of a format (MIME types match without case and spaces).
    pub fn get(&self, mime: &str) -> Option<&DataItem> {
        self.items.iter().find(|i| same_mime(&i.mime, mime))
    }

    /// The UTF-8 text, if there is any.
    pub fn text(&self) -> Option<String> {
        self.get(mime::TEXT).and_then(DataItem::text)
    }

    pub fn mimes(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|i| i.mime.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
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

/// An image shown under the pointer while dragging out of a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragIcon {
    /// Premultiplied 0xAARRGGBB, `width * height`, rows top to bottom.
    /// In buffer pixels (the backend does not scale it).
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// The pixel of the icon that sits under the pointer.
    pub hotspot: (i32, i32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_data_builds_and_finds() {
        let d = MimeData::from_text("héllo").with_html("<b>héllo</b>").with_paths(&["/tmp/a b"]);
        assert_eq!(d.mimes().collect::<Vec<_>>(), [mime::TEXT, mime::HTML, mime::URI_LIST]);
        assert_eq!(d.text().as_deref(), Some("héllo"));
        assert_eq!(d.get("TEXT/HTML").and_then(DataItem::text).as_deref(), Some("<b>héllo</b>"));
        assert_eq!(d.get("text/plain; charset=UTF-8").map(|i| i.bytes.len()), Some(6));
        let files = d.get(mime::URI_LIST).unwrap();
        assert_eq!(files.uris(), ["file:///tmp/a%20b"]);
        assert_eq!(files.paths(), [PathBuf::from("/tmp/a b")]);
        // `with` replaces a format
        let d = d.with_text("new");
        assert_eq!(d.items.len(), 3);
        assert_eq!(d.text().as_deref(), Some("new"));
        let png = DataItem::new(mime::PNG, vec![0x89, b'P']);
        assert_eq!(png.text(), None);
        assert!(png.uris().is_empty());
        assert_eq!(format!("{png:?}"), "DataItem(\"image/png\", 2 bytes)");
    }

    #[test]
    fn mime_names_compare_loosely() {
        assert!(same_mime("text/plain;charset=utf-8", "Text/Plain; charset=UTF-8"));
        assert!(!same_mime("text/plain", "text/plain;charset=utf-8"));
        assert!(!same_mime("image/png", "image/pn"));
    }
}
