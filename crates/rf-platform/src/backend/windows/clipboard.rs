//! The Windows clipboard.
//!
//! The clipboard holds blocks of global memory, one per format (a number:
//! `CF_UNICODETEXT`, or one registered by name like "HTML Format"). Only
//! one program can have it open at a time, so every use is: open, read
//! or write, close. [`Clipboard`] closes it when dropped.
//!
//! Unlike on Wayland and X11, reading does not need the other app: the
//! data is there at once. The backend still answers with an event, so
//! apps work the same everywhere.

use std::time::Duration;

use super::ffi::*;
use super::last_error;
use crate::Error;
use crate::backend::win_formats::{text_from_crlf, text_to_crlf};
use crate::utf16::{from_wide, to_wide_bytes, units_from_bytes};

/// The open clipboard. Closed on drop.
pub struct Clipboard(());

impl Clipboard {
    /// Opens the clipboard for `owner`. Another program may have it open
    /// for a moment (clipboard managers do that after every copy), so try
    /// a few times.
    pub fn open(owner: HWND) -> Result<Clipboard, Error> {
        for attempt in 0..10 {
            // SAFETY: `owner` is our window or 0.
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(Clipboard(()));
            }
            if attempt < 9 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Err(last_error("OpenClipboard"))
    }

    /// The data of one format, or `None` when the clipboard does not
    /// have it.
    pub fn get(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open. The handle belongs to the
        // clipboard: we lock it, copy its bytes and unlock it.
        unsafe {
            let mem = GetClipboardData(format);
            if mem == 0 {
                return None;
            }
            let ptr = GlobalLock(mem) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(ptr, GlobalSize(mem)).to_vec();
            GlobalUnlock(mem);
            Some(bytes)
        }
    }

    /// Removes everything and makes the window given to `open` the owner.
    /// Call before the first `set`.
    pub fn clear(&self) -> Result<(), Error> {
        // SAFETY: the clipboard is open.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(last_error("EmptyClipboard"));
        }
        Ok(())
    }

    /// Puts `bytes` on the clipboard as `format`.
    pub fn set(&self, format: u32, bytes: &[u8]) -> Result<(), Error> {
        // SAFETY: the memory block is at least as large as `bytes`. After
        // a successful SetClipboardData the clipboard owns the block; on
        // failure it is still ours to free.
        unsafe {
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if mem == 0 {
                return Err(last_error("GlobalAlloc"));
            }
            let ptr = GlobalLock(mem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(mem);
                return Err(last_error("GlobalLock"));
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            GlobalUnlock(mem);
            if SetClipboardData(format, mem) == 0 {
                let error = last_error("SetClipboardData");
                GlobalFree(mem);
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: we opened it.
        unsafe { CloseClipboard() };
    }
}

/// `CF_UNICODETEXT` data: UTF-16 with a NUL at the end, lines end with
/// CR LF.
pub fn encode_text(text: &str) -> Vec<u8> {
    to_wide_bytes(&text_to_crlf(text))
}

/// The text of `CF_UNICODETEXT` data. The memory block can be larger than
/// the text: it ends at the first NUL.
pub fn decode_text(bytes: &[u8]) -> String {
    text_from_crlf(&from_wide(&units_from_bytes(bytes)))
}

/// Copies `text` to the clipboard.
pub fn set_text(owner: HWND, text: &str) -> Result<(), Error> {
    let clipboard = Clipboard::open(owner)?;
    clipboard.clear()?;
    clipboard.set(CF_UNICODETEXT, &encode_text(text))
}

/// The clipboard's text. Windows converts the older text formats
/// (`CF_TEXT`) to `CF_UNICODETEXT` by itself.
pub fn get_text(owner: HWND) -> Option<String> {
    let clipboard = Clipboard::open(owner).ok()?;
    clipboard.get(CF_UNICODETEXT).map(|bytes| decode_text(&bytes))
}
