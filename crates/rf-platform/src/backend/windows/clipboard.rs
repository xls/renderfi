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
//!
//! Which MIME type is which Windows format: see `formats.rs`.
//!
//! Windows has no primary selection (the Linux "select to copy, middle
//! click to paste"): setting it does nothing, asking for it gives `None`.

use std::time::Duration;

use super::ffi::*;
use super::formats::{format_of, from_windows, global_alloc, global_bytes, mime_of, to_windows};
use super::last_error;
use crate::backend::clipboard::{Answer, Want, pick};
use crate::{Error, Event, MimeData, Selection, WindowId};

/// The open clipboard. Closed on drop.
struct Clipboard(());

impl Clipboard {
    /// Opens the clipboard for `owner`. Another program may have it open
    /// for a moment (clipboard managers do that after every copy), so try
    /// a few times.
    fn open(owner: HWND) -> Result<Clipboard, Error> {
        for attempt in 0..10 {
            // SAFETY: `owner` is our window.
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(Clipboard(()));
            }
            if attempt < 9 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        Err(last_error("OpenClipboard"))
    }

    /// The formats on the clipboard that we can read, with their MIME
    /// types, in the order the owner put them (best first).
    fn offers(&self) -> Vec<(u32, String)> {
        let mut offers = Vec::new();
        let mut format = 0;
        loop {
            // SAFETY: the clipboard is open. Gives the format after
            // `format`, 0 at the end.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                return offers;
            }
            if let Some(mime) = mime_of(format) {
                offers.push((format, mime));
            }
        }
    }

    /// The data of one format, or `None` when the clipboard does not
    /// have it.
    fn get(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open. The handle stays the
        // clipboard's: we only copy its bytes.
        unsafe {
            let mem = GetClipboardData(format);
            if mem == 0 { None } else { global_bytes(mem) }
        }
    }

    /// Removes everything and makes the window given to `open` the owner.
    /// Call before the first `set`.
    fn clear(&self) -> Result<(), Error> {
        // SAFETY: the clipboard is open.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(last_error("EmptyClipboard"));
        }
        Ok(())
    }

    /// Puts `bytes` on the clipboard as `format`.
    fn set(&self, format: u32, bytes: &[u8]) -> Result<(), Error> {
        let mem = global_alloc(bytes).ok_or_else(|| last_error("GlobalAlloc"))?;
        // SAFETY: the clipboard is open. After a successful
        // SetClipboardData the clipboard owns the block; on failure it is
        // still ours to free.
        unsafe {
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

/// Copies `data` to the clipboard, in all its formats. (Windows itself
/// adds the old 8 bit text formats to `CF_UNICODETEXT`.)
pub fn set(owner: HWND, selection: Selection, data: &MimeData) -> Result<(), Error> {
    if selection != Selection::Clipboard {
        return Ok(());
    }
    let clipboard = Clipboard::open(owner)?;
    clipboard.clear()?;
    for item in &data.items {
        let format = format_of(&item.mime);
        if let (true, Some(bytes)) = (format != 0, to_windows(&item.mime, &item.bytes)) {
            clipboard.set(format, &bytes)?;
        }
    }
    Ok(())
}

/// Reads what the app asked for and makes the answer event. Always gives
/// an event: without a matching format (or when the clipboard cannot be
/// opened) the event says "nothing".
pub fn request(owner: HWND, window: WindowId, selection: Selection, want: &Want) -> Event {
    let nothing = || Answer::for_want(window, selection, want).event(None);
    if selection != Selection::Clipboard {
        return nothing();
    }
    let Ok(clipboard) = Clipboard::open(owner) else { return nothing() };
    let offers = clipboard.offers();
    match pick(&offers, |offer| offer.1.as_str(), want) {
        Some(choice) => {
            let (format, mime) = &choice.offer;
            let bytes = clipboard.get(*format).and_then(|bytes| from_windows(mime, &bytes));
            Answer::for_pick(window, selection, want, &choice).event(bytes)
        }
        None => nothing(),
    }
}
