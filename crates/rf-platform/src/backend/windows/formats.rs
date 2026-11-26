//! MIME types and Windows clipboard formats. The clipboard and drag and
//! drop both use this table, so they offer and read the same formats.
//!
//! | MIME type (the app's side) | Windows format | conversion |
//! |---|---|---|
//! | `text/plain;charset=utf-8` | `CF_UNICODETEXT` | UTF-8 and LF, UTF-16 and CR LF |
//! | `text/html` | "HTML Format" | the CF_HTML header |
//! | `image/png` | "PNG" | none (the PNG file) |
//! | `text/uri-list` | `CF_HDROP` | `file:` URIs, file names |
//! | anything else | a format registered under the MIME type's name | none |
//!
//! The last row lets renderfi apps exchange their own formats with each
//! other (and with any program that registers the same name).
//!
//! Not done yet: bitmaps that other programs offer only as `CF_DIBV5`
//! (most also offer "PNG": browsers, Office, the Snipping Tool).

use std::ffi::c_void;

use super::ffi::*;
use crate::backend::clipboard::TextFormat;
use crate::backend::win_formats::{hdrop_decode, hdrop_encode, html_decode, html_encode, text_from_crlf, text_to_crlf};
use crate::utf16::{from_wide, to_wide, to_wide_bytes, units_from_bytes};
use crate::{mime, same_mime};

const HTML_FORMAT: &str = "HTML Format";
const PNG_FORMAT: &str = "PNG";

/// The number of a format with a name. The same name gives the same
/// number in every program. 0 when Windows refuses the name.
fn register(name: &str) -> u32 {
    let name = to_wide(name);
    // SAFETY: the string ends with a NUL.
    unsafe { RegisterClipboardFormatW(name.as_ptr()) }
}

/// The name of a registered format (numbers from 0xC000).
fn registered_name(format: u32) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer has room for the given number of units.
    let len = unsafe { GetClipboardFormatNameW(format, buf.as_mut_ptr(), buf.len() as i32) };
    (len > 0).then(|| from_wide(&buf[..len as usize]))
}

/// The Windows format for a MIME type (0: none).
pub fn format_of(mime_type: &str) -> u32 {
    if TextFormat::from_name(mime_type).is_some() {
        CF_UNICODETEXT
    } else if same_mime(mime_type, mime::HTML) {
        register(HTML_FORMAT)
    } else if same_mime(mime_type, mime::PNG) {
        register(PNG_FORMAT)
    } else if same_mime(mime_type, mime::URI_LIST) {
        CF_HDROP
    } else {
        register(mime_type)
    }
}

/// The MIME type of a Windows format. `None` for formats we do not read
/// (the many private formats of other programs).
pub fn mime_of(format: u32) -> Option<String> {
    match format {
        CF_UNICODETEXT => Some(mime::TEXT.to_string()),
        CF_HDROP => Some(mime::URI_LIST.to_string()),
        0xC000..=0xFFFF => match registered_name(format)?.as_str() {
            HTML_FORMAT => Some(mime::HTML.to_string()),
            PNG_FORMAT => Some(mime::PNG.to_string()),
            // a format named like a MIME type: see the table above
            name if name.contains('/') && !name.contains(' ') => Some(name.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// The app's bytes of a MIME type as Windows wants them. `None`: nothing
/// to offer (a URI list without local files).
pub fn to_windows(mime_type: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let text = || String::from_utf8_lossy(bytes);
    if TextFormat::from_name(mime_type).is_some() {
        Some(to_wide_bytes(&text_to_crlf(&text())))
    } else if same_mime(mime_type, mime::HTML) {
        Some(html_encode(&text()))
    } else if same_mime(mime_type, mime::URI_LIST) {
        // Windows programs expect backslashes in file names.
        let paths: Vec<String> = rf_util::uri::uri_list_paths(&text()).iter().map(|p| p.to_string_lossy().replace('/', "\\")).collect();
        (!paths.is_empty()).then(|| hdrop_encode(&paths))
    } else {
        Some(bytes.to_vec())
    }
}

/// Windows data as the app's bytes of `mime_type`. `None`: broken data.
///
/// A block of global memory can be larger than what was stored in it.
/// Text, HTML and file lists carry their own end; for other formats the
/// extra bytes (zeros) stay, which image decoders ignore.
pub fn from_windows(mime_type: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if TextFormat::from_name(mime_type).is_some() {
        Some(text_from_crlf(&from_wide(&units_from_bytes(bytes))).into_bytes())
    } else if same_mime(mime_type, mime::HTML) {
        html_decode(bytes).map(String::into_bytes)
    } else if same_mime(mime_type, mime::URI_LIST) {
        let paths = hdrop_decode(bytes);
        (!paths.is_empty()).then(|| rf_util::uri::paths_to_uri_list(&paths).into_bytes())
    } else {
        Some(bytes.to_vec())
    }
}

/// A copy of the bytes in a block of global memory.
///
/// # Safety
/// `mem` must be a valid `HGLOBAL`.
pub unsafe fn global_bytes(mem: HGLOBAL) -> Option<Vec<u8>> {
    // SAFETY: the block is locked while we read `GlobalSize` bytes of it.
    unsafe {
        let ptr = GlobalLock(mem) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, GlobalSize(mem)).to_vec();
        GlobalUnlock(mem);
        Some(bytes)
    }
}

/// A new block of global memory with a copy of `bytes`. The caller owns
/// it (`GlobalFree`) until it gives it to the clipboard or to OLE.
pub fn global_alloc(bytes: &[u8]) -> Option<HGLOBAL> {
    // SAFETY: the block is at least as large as `bytes`, and locked while
    // we write to it.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if mem == 0 {
            return None;
        }
        let ptr = GlobalLock(mem).cast::<u8>();
        if ptr.is_null() {
            GlobalFree(mem);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        GlobalUnlock(mem);
        Some(mem)
    }
}

/// How we ask an `IDataObject` for a format: the whole content, in
/// global memory.
pub fn format_etc(format: u32) -> FORMATETC {
    FORMATETC { cfFormat: format as u16, ptd: std::ptr::null_mut::<c_void>(), dwAspect: DVASPECT_CONTENT, lindex: -1, tymed: TYMED_HGLOBAL }
}
