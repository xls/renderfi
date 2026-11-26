//! Input method (XIM) for X11.
//!
//! Each window gets an input context (IC) whose style depends on
//! `set_ime_allowed`:
//!
//! - allowed: on-the-spot (`XIMPreeditCallbacks`), so the app draws the
//!   pre-edit and gets `ImePreedit` events. If the input method lacks it:
//!   over-the-spot (`XIMPreeditPosition`, the input method draws the
//!   pre-edit at the caret), then root window style. Without callbacks
//!   there are no `ImePreedit` events, only commits (`Text`).
//! - not allowed: `XIMPreeditNone`, so keys reach the app as plain keys,
//!   else root window style. fcitx5 has no `XIMPreeditNone` and no
//!   callbacks, so with it the input method stays on in root style while
//!   not allowed, and uses over-the-spot while allowed.
//!
//! The pre-edit callbacks run inside Xlib calls (mostly `XFilterEvent`).
//! They only change the window's [`XimPreedit`], which sits in its own
//! `Rc` outside the connection; the connection turns changes into events
//! after each X event (see `Conn::sync_preedits`).
//!
//! Limits: the input method must be running when the app starts (no
//! `XRegisterIMInstantiateCallback`). Pre-edit text in `char *` form is
//! read as UTF-8, so a non-UTF-8 locale gives wrong pre-edit text.

use std::cell::RefCell;
use std::ffi::{CStr, c_int, c_ulong, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::rc::Rc;

use super::Conn;
use super::ffi::*;

/// The pre-edit as the input method describes it: characters and a caret
/// (a character index).
#[derive(Default, Debug)]
pub struct XimPreedit {
    chars: Vec<char>,
    caret: usize,
    /// Changed since the last `take_change`.
    changed: bool,
}

/// The `text` of a draw callback.
#[derive(Debug)]
pub enum DrawText {
    /// No text: delete the changed range.
    Delete,
    /// Text without characters: only the look (feedback) changed.
    Same,
    /// Replace the changed range with these characters.
    Insert(Vec<char>),
}

impl XimPreedit {
    /// `XIMPreeditDrawCallbackStruct`: replace `len` characters at `first`,
    /// then put the caret at `caret`.
    pub fn draw(&mut self, caret: i32, first: i32, len: i32, text: DrawText) {
        let n = self.chars.len();
        let first = (first.max(0) as usize).min(n);
        let end = first.saturating_add(len.max(0) as usize).min(n);
        match text {
            DrawText::Delete => {
                self.chars.drain(first..end);
            }
            DrawText::Same => {}
            DrawText::Insert(new) => {
                self.chars.splice(first..end, new);
            }
        }
        self.caret = (caret.max(0) as usize).min(self.chars.len());
        self.changed = true;
    }

    /// `XIMPreeditCaretCallbackStruct`. Word and line moves are ignored.
    pub fn move_caret(&mut self, direction: c_int, position: c_int) {
        let n = self.chars.len();
        self.caret = match direction {
            XIM_ABSOLUTE_POSITION => (position.max(0) as usize).min(n),
            XIM_FORWARD_CHAR => (self.caret + 1).min(n),
            XIM_BACKWARD_CHAR => self.caret.saturating_sub(1),
            XIM_LINE_START => 0,
            XIM_LINE_END => n,
            _ => return,
        };
        self.changed = true;
    }

    /// Start or done callback: the pre-edit is empty.
    pub fn reset(&mut self) {
        self.chars.clear();
        self.caret = 0;
        self.changed = true;
    }

    /// The text and the caret as a byte range.
    pub fn current(&self) -> (String, Option<(usize, usize)>) {
        let text: String = self.chars.iter().collect();
        let caret = self.chars[..self.caret].iter().map(|c| c.len_utf8()).sum();
        (text, Some((caret, caret)))
    }

    /// `current()` if something changed since the last call.
    pub fn take_change(&mut self) -> Option<(String, Option<(usize, usize)>)> {
        std::mem::take(&mut self.changed).then(|| self.current())
    }
}

pub type SharedPreedit = Rc<RefCell<XimPreedit>>;

/// The best style the input method supports. `None`: make no IC.
///
/// The pre-edit part decides (see the module docs). For the status part
/// we take "nothing" (the IM may show it in its own window) or "none".
pub fn pick_style(supported: &[c_ulong], allowed: bool) -> Option<c_ulong> {
    let preedits: &[c_ulong] = if allowed {
        &[XIM_PREEDIT_CALLBACKS, XIM_PREEDIT_POSITION, XIM_PREEDIT_NOTHING, XIM_PREEDIT_NONE]
    } else {
        &[XIM_PREEDIT_NONE, XIM_PREEDIT_NOTHING]
    };
    let statuses = [XIM_STATUS_NOTHING, XIM_STATUS_NONE];
    preedits.iter().flat_map(|p| statuses.map(|s| p | s)).find(|s| supported.contains(s))
}

/// True when the style uses a spot location (the caret position).
pub fn uses_spot(style: c_ulong) -> bool {
    style & (XIM_PREEDIT_CALLBACKS | XIM_PREEDIT_POSITION) != 0
}

// -- callbacks (Xlib calls these) -------------------------------------------

/// Runs `f` on the pre-edit that `client` points at. Never unwinds into C.
///
/// SAFETY: `client` is `Rc::as_ptr` of a `SharedPreedit` that the window
/// keeps alive until after `XDestroyIC`.
unsafe fn with_preedit(client: *mut c_void, f: impl FnOnce(&mut XimPreedit)) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: see above. The RefCell is never borrowed across an Xlib
        // call, but if it is, the update is dropped instead of panicking.
        let cell = unsafe { &*(client as *const RefCell<XimPreedit>) };
        if let Ok(mut p) = cell.try_borrow_mut() {
            f(&mut p);
        }
    }));
}

unsafe extern "C" fn preedit_start(_ic: XIC, client: *mut c_void, _call: *mut c_void) -> c_int {
    // SAFETY: Xlib passes back the client data we registered.
    unsafe { with_preedit(client, XimPreedit::reset) };
    // No length limit.
    -1
}

unsafe extern "C" fn preedit_done(_ic: XIC, client: *mut c_void, _call: *mut c_void) {
    // SAFETY: as in `preedit_start`.
    unsafe { with_preedit(client, XimPreedit::reset) };
}

unsafe extern "C" fn preedit_draw(_ic: XIC, client: *mut c_void, call: *mut XIMPreeditDrawCallbackStruct) {
    if call.is_null() {
        return;
    }
    // SAFETY: Xlib passes a valid draw struct for this call. `text` and its
    // string are null or valid; a wide string holds `length` wchar_t
    // (32 bit on Linux), a multibyte one is NUL terminated.
    unsafe {
        let d = &*call;
        let text = if d.text.is_null() {
            DrawText::Delete
        } else {
            let t = &*d.text;
            if t.string.is_null() {
                DrawText::Same
            } else if t.encoding_is_wchar != 0 {
                let wide = std::slice::from_raw_parts(t.string as *const u32, t.length as usize);
                DrawText::Insert(wide.iter().map(|&c| char::from_u32(c).unwrap_or('\u{fffd}')).collect())
            } else {
                DrawText::Insert(CStr::from_ptr(t.string.cast()).to_string_lossy().chars().collect())
            }
        };
        with_preedit(client, |p| p.draw(d.caret, d.chg_first, d.chg_length, text));
    }
}

unsafe extern "C" fn preedit_caret(_ic: XIC, client: *mut c_void, call: *mut XIMPreeditCaretCallbackStruct) {
    if call.is_null() {
        return;
    }
    // SAFETY: Xlib passes a valid caret struct for this call.
    unsafe {
        let c = &*call;
        with_preedit(client, |p| p.move_caret(c.direction, c.position));
    }
}

impl Conn {
    /// Makes an input context for `window` in the style for `allowed`.
    /// Returns the IC (or null) and its style.
    pub(super) fn create_ic(&self, window: XID, allowed: bool, preedit: &SharedPreedit, spot: (i16, i16)) -> (XIC, c_ulong) {
        let Some(style) = (!self.im.is_null()).then(|| pick_style(&self.im_styles, allowed)).flatten() else {
            return (ptr::null_mut(), 0);
        };
        let client = Rc::as_ptr(preedit) as *mut c_void;
        let cb = |f: *const c_void| XIMCallback { client_data: client, callback: f };
        let start = cb(preedit_start as *const c_void);
        let done = cb(preedit_done as *const c_void);
        let draw = cb(preedit_draw as *const c_void);
        let caret = cb(preedit_caret as *const c_void);
        let spot = XPoint { x: spot.0, y: spot.1 };
        let null = ptr::null_mut::<c_void>();
        // SAFETY: the IM is open and `window` is live. Each name/value list
        // ends with a null pointer. Xlib copies the callback structs and the
        // point before returning.
        unsafe {
            let attrs = if style & XIM_PREEDIT_CALLBACKS != 0 {
                (self.x.XVaCreateNestedList)(
                    0,
                    c"preeditStartCallback".as_ptr(),
                    &start,
                    c"preeditDoneCallback".as_ptr(),
                    &done,
                    c"preeditDrawCallback".as_ptr(),
                    &draw,
                    c"preeditCaretCallback".as_ptr(),
                    &caret,
                    c"spotLocation".as_ptr(),
                    &spot,
                    null,
                )
            } else if style & XIM_PREEDIT_POSITION != 0 {
                (self.x.XVaCreateNestedList)(0, c"spotLocation".as_ptr(), &spot, null)
            } else {
                null
            };
            let common = (c"inputStyle".as_ptr(), style, c"clientWindow".as_ptr(), window, c"focusWindow".as_ptr(), window);
            let ic = if attrs.is_null() {
                (self.x.XCreateIC)(self.im, common.0, common.1, common.2, common.3, common.4, common.5, null)
            } else {
                let ic = (self.x.XCreateIC)(
                    self.im,
                    common.0,
                    common.1,
                    common.2,
                    common.3,
                    common.4,
                    common.5,
                    c"preeditAttributes".as_ptr(),
                    attrs,
                    null,
                );
                (self.x.XFree)(attrs);
                ic
            };
            (ic, if ic.is_null() { 0 } else { style })
        }
    }

    /// Tells the input method where the caret is (device pixels).
    pub(super) fn set_spot(&self, ic: XIC, style: c_ulong, spot: (i16, i16)) {
        if ic.is_null() || !uses_spot(style) {
            return;
        }
        let point = XPoint { x: spot.0, y: spot.1 };
        let null = ptr::null_mut::<c_void>();
        // SAFETY: live IC; null-terminated lists; Xlib copies the point.
        unsafe {
            let attrs = (self.x.XVaCreateNestedList)(0, c"spotLocation".as_ptr(), &point, null);
            if !attrs.is_null() {
                (self.x.XSetICValues)(ic, c"preeditAttributes".as_ptr(), attrs, null);
                (self.x.XFree)(attrs);
            }
        }
    }
}

/// The input styles the IM supports.
///
/// SAFETY: `im` is an open input method of a library loaded as `x`.
pub(super) unsafe fn query_styles(x: &Xlib, im: XIM) -> Vec<c_ulong> {
    if im.is_null() {
        return Vec::new();
    }
    let mut styles: *mut XIMStyles = ptr::null_mut();
    // SAFETY: null-terminated list; on success Xlib gives us an XIMStyles
    // that we free with XFree.
    unsafe {
        let failed = (x.XGetIMValues)(im, c"queryInputStyle".as_ptr(), &mut styles, ptr::null_mut::<c_void>());
        if !failed.is_null() || styles.is_null() {
            return Vec::new();
        }
        let s = &*styles;
        let list = if s.supported_styles.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(s.supported_styles, s.count_styles as usize).to_vec()
        };
        (x.XFree)(styles.cast());
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ins(s: &str) -> DrawText {
        DrawText::Insert(s.chars().collect())
    }

    #[test]
    fn draw_edits_and_caret() {
        let mut p = XimPreedit::default();
        assert_eq!(p.take_change(), None);
        p.draw(1, 0, 0, ins("に"));
        assert_eq!(p.take_change(), Some(("に".into(), Some((3, 3)))));
        assert_eq!(p.take_change(), None);
        p.draw(2, 1, 0, ins("ほ"));
        assert_eq!(p.current(), ("にほ".into(), Some((6, 6))));
        // Replace both characters (a conversion).
        p.draw(2, 0, 2, ins("日本"));
        assert_eq!(p.current(), ("日本".into(), Some((6, 6))));
        // Only the look changes.
        p.draw(0, 0, 2, DrawText::Same);
        assert_eq!(p.take_change(), Some(("日本".into(), Some((0, 0)))));
        // Delete the last character.
        p.draw(1, 1, 1, DrawText::Delete);
        assert_eq!(p.current(), ("日".into(), Some((3, 3))));
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let mut p = XimPreedit::default();
        p.draw(99, 5, 3, ins("ab"));
        assert_eq!(p.current(), ("ab".into(), Some((2, 2))));
        p.draw(-1, -4, 99, DrawText::Delete);
        assert_eq!(p.current(), (String::new(), Some((0, 0))));
    }

    #[test]
    fn caret_moves() {
        let mut p = XimPreedit::default();
        p.draw(3, 0, 0, ins("aéb"));
        p.move_caret(XIM_BACKWARD_CHAR, 0);
        assert_eq!(p.current().1, Some((3, 3)));
        p.move_caret(XIM_LINE_START, 0);
        p.move_caret(XIM_BACKWARD_CHAR, 0);
        assert_eq!(p.current().1, Some((0, 0)));
        p.move_caret(XIM_FORWARD_CHAR, 0);
        assert_eq!(p.current().1, Some((1, 1)));
        p.move_caret(XIM_ABSOLUTE_POSITION, 2);
        assert_eq!(p.current().1, Some((3, 3)));
        p.move_caret(XIM_LINE_END, 0);
        assert_eq!(p.current().1, Some((4, 4)));
        p.take_change();
        // Word moves (2) are ignored and change nothing.
        p.move_caret(2, 0);
        assert_eq!(p.take_change(), None);
        p.reset();
        assert_eq!(p.take_change(), Some((String::new(), Some((0, 0)))));
    }

    #[test]
    fn style_choice() {
        let on = XIM_PREEDIT_CALLBACKS | XIM_STATUS_NOTHING;
        let over = XIM_PREEDIT_POSITION | XIM_STATUS_NOTHING;
        let root = XIM_PREEDIT_NOTHING | XIM_STATUS_NOTHING;
        let off = XIM_PREEDIT_NONE | XIM_STATUS_NONE;
        // What fcitx5 and ibus offer.
        let all = [over, on, root, off];
        assert_eq!(pick_style(&all, true), Some(on));
        assert_eq!(pick_style(&all, false), Some(off));
        // Xlib's built-in compose-only method.
        assert_eq!(pick_style(&[root, off], true), Some(root));
        assert_eq!(pick_style(&[over, root], true), Some(over));
        assert_eq!(pick_style(&[over, root], false), Some(root));
        assert_eq!(pick_style(&[over], false), None);
        assert_eq!(pick_style(&[], true), None);
        // fcitx5 through XWayland: no callbacks, status "none" variants too.
        let fcitx = [0x104, 0x404, 0x804, 0x408, 0x808];
        assert_eq!(pick_style(&fcitx, true), Some(over));
        assert_eq!(pick_style(&fcitx, false), Some(root));
        assert_eq!(pick_style(&[0x802, 0x808], true), Some(XIM_PREEDIT_CALLBACKS | XIM_STATUS_NONE));
        assert!(uses_spot(on) && uses_spot(over) && !uses_spot(root) && !uses_spot(off));
    }
}
