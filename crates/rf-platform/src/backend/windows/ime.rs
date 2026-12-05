//! Input methods (Japanese, Chinese, Korean, ...) through IMM32.
//!
//! # How it works
//!
//! - A window has an "input context" (`HIMC`). While the app does not
//!   allow the input method (`set_ime_allowed(false)`, the start state),
//!   the window has none: keys are plain keys. Allowing gives the window
//!   its default context back.
//! - While the user composes, Windows sends `WM_IME_COMPOSITION`. We read
//!   the text being composed (the pre-edit) and the finished text (the
//!   commit) from the context and pass both to the shared
//!   [`Preedit`], which makes the `ImePreedit` and `Text` events in the
//!   same order as on every other backend.
//! - The app draws the pre-edit itself, so the system's own composition
//!   window is turned off (`WM_IME_SETCONTEXT`). The candidate list is
//!   the system's; we tell it where the caret is (`ime_place`).
//!
//! # To check when something is wrong (`RF_PLATFORM_LOG=1` prints these)
//!
//! - no `WM_IME_COMPOSITION` at all: the context is not associated
//!   (`set_ime_allowed(true)` was not called), or the keyboard language
//!   has no input method;
//! - text arrives twice: `WM_IME_COMPOSITION` reached `DefWindowProcW`,
//!   which then also sends the result as `WM_CHAR`;
//! - the candidate list is in the wrong place: see `ime_place`.
//!
//! Later work: the Text Services Framework (TSF), see `mod.rs`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::null_mut;

use super::ffi::*;
use super::window::WindowState;
use crate::backend::ime::Preedit;
use crate::backend::trace;
use crate::utf16::{from_wide, units_from_bytes, utf8_offset};

/// IME state of one window.
#[derive(Default)]
pub struct ImeData {
    /// `set_ime_allowed`.
    allowed: Cell<bool>,
    /// `set_ime_cursor_area` in device pixels: left, top, right, bottom.
    area: Cell<Option<RECT>>,
    /// The pre-edit the app shows now.
    preedit: RefCell<Preedit>,
}

/// One value of the composition (`GCS_*`) as bytes. Empty when there is
/// none.
fn composition_bytes(himc: HIMC, index: u32) -> Vec<u8> {
    // SAFETY: the first call asks for the length in bytes, the second
    // fills a buffer of that length.
    unsafe {
        let len = ImmGetCompositionStringW(himc, index, null_mut(), 0);
        if len <= 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; len as usize];
        let got = ImmGetCompositionStringW(himc, index, buf.as_mut_ptr().cast::<c_void>(), len as u32);
        buf.truncate(got.max(0) as usize);
        buf
    }
}

/// The part of the pre-edit to show as caret or selection, in UTF-16
/// units: the clause the user is converting now if there is one (`attrs`
/// has one byte per unit), else the caret.
fn preedit_cursor(attrs: &[u8], caret: Option<usize>) -> Option<(usize, usize)> {
    let is_target = |a: &u8| matches!(*a, ATTR_TARGET_CONVERTED | ATTR_TARGET_NOTCONVERTED);
    match (attrs.iter().position(is_target), attrs.iter().rposition(is_target)) {
        (Some(first), Some(last)) => Some((first, last + 1)),
        _ => caret.map(|c| (c, c)),
    }
}

impl WindowState {
    /// Runs `f` with the window's input context, when it has one.
    fn with_ime_context<R>(&self, f: impl FnOnce(HIMC) -> R) -> Option<R> {
        let hwnd = self.hwnd();
        // SAFETY: a context from ImmGetContext must be released with
        // ImmReleaseContext, which is done right after `f`.
        unsafe {
            let himc = ImmGetContext(hwnd);
            if himc == 0 {
                return None;
            }
            let result = f(himc);
            ImmReleaseContext(hwnd, himc);
            Some(result)
        }
    }

    /// Gives the window its default input context (`on`), or none.
    pub(super) fn ime_associate(&self, on: bool) {
        // SAFETY: both forms are documented uses of ImmAssociateContextEx;
        // the window belongs to this thread.
        unsafe { ImmAssociateContextEx(self.hwnd(), 0, if on { IACE_DEFAULT } else { 0 }) };
    }

    pub(super) fn ime_set_allowed(&self, allowed: bool) {
        if self.ime.allowed.replace(allowed) == allowed {
            return;
        }
        trace!("window {}: IME allowed: {allowed}", self.id().0);
        if allowed {
            self.ime_associate(true);
            self.ime_place();
        } else {
            // Drop a running composition, then take the context away.
            // SAFETY: a valid context from `with_ime_context`.
            self.with_ime_context(|himc| unsafe { ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0) });
            self.ime_associate(false);
            self.ime_clear_preedit();
        }
    }

    pub(super) fn ime_set_area(&self, x: f32, y: f32, width: f32, height: f32) {
        let scale = self.scale();
        let px = |v: f32| (v * scale).round() as i32;
        let area = RECT { left: px(x), top: px(y), right: px(x + width), bottom: px(y + height) };
        // Called every frame: only tell Windows when the caret moved.
        if self.ime.area.replace(Some(area)) != Some(area) && self.ime.allowed.get() {
            self.ime_place();
        }
    }

    /// Tells the input method where the caret is, so its candidate list
    /// opens next to the text and not over it.
    ///
    /// Two calls, because input methods differ in which one they use:
    /// the composition window position (the caret's top-left corner) and
    /// the candidate window with an area to keep free (the caret's
    /// rectangle). Coordinates are device pixels in the client area.
    pub(super) fn ime_place(&self) {
        let Some(area) = self.ime.area.get() else { return };
        self.with_ime_context(|himc| {
            let composition = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x: area.left, y: area.top }, rcArea: RECT::default() };
            let candidate = CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: area.left, y: area.bottom }, rcArea: area };
            // SAFETY: both structs are fully set; `himc` is valid.
            unsafe {
                ImmSetCompositionWindow(himc, &composition);
                ImmSetCandidateWindow(himc, &candidate);
            }
        });
    }

    /// The app kept the pre-edit as typed text: the input method cancels
    /// its composition. The pre-edit is forgotten first, so the cancel
    /// sends nothing to the app.
    pub(super) fn ime_reset(&self) {
        self.ime.preedit.borrow_mut().reset();
        // SAFETY: a valid context from `with_ime_context`.
        self.with_ime_context(|himc| unsafe { ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0) });
    }

    /// Removes the pre-edit the app shows (if any).
    fn ime_clear_preedit(&self) {
        let mut out = Vec::new();
        self.ime.preedit.borrow_mut().clear(self.id(), &mut out);
        self.shared.push_all(out);
    }

    pub(super) fn ime_focus_lost(&self) {
        // The input method ends the composition by itself when the focus
        // goes. If it commits the text, `Text` still arrives.
        self.ime_clear_preedit();
    }

    pub(super) fn on_ime(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_IME_SETCONTEXT => {
                // Sent when the window gets or loses the focus. `lparam`
                // lists the system windows that may be shown. Not the
                // composition window: the app draws the pre-edit. The
                // candidate list stays the system's.
                // SAFETY: the same call the window procedure would make,
                // with one flag less.
                Some(unsafe { DefWindowProcW(self.hwnd(), msg, wparam, lparam & !ISC_SHOWUICOMPOSITIONWINDOW) })
            }
            WM_IME_STARTCOMPOSITION => {
                trace!("window {}: IME composition starts", self.id().0);
                self.ime_place();
                // Handled: DefWindowProcW would open the system's
                // composition window.
                Some(0)
            }
            WM_IME_COMPOSITION => {
                // `lparam` says what changed (`GCS_*` flags).
                let changed = lparam as u32;
                let update = self.with_ime_context(|himc| {
                    let commit = (changed & GCS_RESULTSTR != 0).then(|| from_wide(&units_from_bytes(&composition_bytes(himc, GCS_RESULTSTR))));
                    // The text being composed, and what to mark in it.
                    let units = units_from_bytes(&composition_bytes(himc, GCS_COMPSTR));
                    let attrs = composition_bytes(himc, GCS_COMPATTR);
                    // SAFETY: for GCS_CURSORPOS the return value is the
                    // caret position (in UTF-16 units), no buffer needed.
                    let caret = unsafe { ImmGetCompositionStringW(himc, GCS_CURSORPOS, null_mut(), 0) };
                    let cursor = preedit_cursor(&attrs, usize::try_from(caret).ok()).map(|(a, b)| (utf8_offset(&units, a), utf8_offset(&units, b)));
                    (commit, from_wide(&units), cursor)
                });
                if let Some((commit, text, cursor)) = update {
                    trace!("window {}: IME pre-edit {} bytes, commit {:?} bytes", self.id().0, text.len(), commit.as_ref().map(String::len));
                    let mut out = Vec::new();
                    self.ime.preedit.borrow_mut().update(self.id(), commit, text, cursor, &mut out);
                    self.shared.push_all(out);
                    // The candidate list follows the caret.
                    self.ime_place();
                }
                // Handled: DefWindowProcW would send the result again as
                // WM_CHAR messages.
                Some(0)
            }
            WM_IME_ENDCOMPOSITION => {
                trace!("window {}: IME composition ends", self.id().0);
                self.ime_clear_preedit();
                None
            }
            _ => None,
        }
    }
}
