//! Keyboard state on top of libxkbcommon: keymap, modifiers, key names,
//! typed text and compose sequences (dead keys).

use std::ffi::{CString, c_char};
use std::ptr;

use super::ffi::*;
use crate::keysym::{is_text, key_from_keysyms};
use crate::{Error, Key, Modifiers};

pub struct Keyboard {
    xkb: XkbLib,
    context: *mut xkb_context,
    /// Null until the compositor sends a keymap.
    keymap: *mut xkb_keymap,
    state: *mut xkb_state,
    /// Null when the locale has no compose table.
    compose_table: *mut xkb_compose_table,
    compose: *mut xkb_compose_state,
}

impl Keyboard {
    pub fn new() -> Result<Keyboard, Error> {
        let xkb = XkbLib::load(&["libxkbcommon.so.0", "libxkbcommon.so"])?;
        // SAFETY: plain constructor. The result is checked for null.
        let context = unsafe { (xkb.xkb_context_new)(0) };
        if context.is_null() {
            return Err(Error("xkb_context_new failed".into()));
        }
        let mut kb =
            Keyboard { xkb, context, keymap: ptr::null_mut(), state: ptr::null_mut(), compose_table: ptr::null_mut(), compose: ptr::null_mut() };
        kb.init_compose();
        Ok(kb)
    }

    fn init_compose(&mut self) {
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "C".into());
        let Ok(locale) = CString::new(locale) else { return };
        // SAFETY: context is valid, locale is a C string. Null results mean
        // "no compose support" and are handled everywhere.
        unsafe {
            self.compose_table = (self.xkb.xkb_compose_table_new_from_locale)(self.context, locale.as_ptr(), 0);
            if !self.compose_table.is_null() {
                self.compose = (self.xkb.xkb_compose_state_new)(self.compose_table, 0);
            }
        }
    }

    /// Installs a keymap in xkb text format (what `wl_keyboard.keymap` sends).
    pub fn set_keymap(&mut self, text: &[u8]) {
        // The compositor's buffer usually ends with a NUL byte. xkb wants
        // the length without it.
        let len = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        // SAFETY: `text` is valid for `len` bytes; context is valid. New
        // objects are checked for null before they replace the old ones.
        unsafe {
            let keymap = (self.xkb.xkb_keymap_new_from_buffer)(
                self.context,
                text.as_ptr() as *const c_char,
                len,
                XKB_KEYMAP_FORMAT_TEXT_V1,
                0,
            );
            if keymap.is_null() {
                return;
            }
            let state = (self.xkb.xkb_state_new)(keymap);
            if state.is_null() {
                (self.xkb.xkb_keymap_unref)(keymap);
                return;
            }
            self.free_keymap();
            self.keymap = keymap;
            self.state = state;
        }
    }

    fn free_keymap(&mut self) {
        // SAFETY: both pointers are null or own one reference.
        unsafe {
            if !self.state.is_null() {
                (self.xkb.xkb_state_unref)(self.state);
            }
            if !self.keymap.is_null() {
                (self.xkb.xkb_keymap_unref)(self.keymap);
            }
        }
        self.state = ptr::null_mut();
        self.keymap = ptr::null_mut();
    }

    /// Applies a `wl_keyboard.modifiers` event.
    pub fn update_mask(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        if !self.state.is_null() {
            // SAFETY: state is valid.
            unsafe { (self.xkb.xkb_state_update_mask)(self.state, depressed, latched, locked, 0, 0, group) };
        }
    }

    pub fn modifiers(&self) -> Modifiers {
        if self.state.is_null() {
            return Modifiers::default();
        }
        let active = |name: &std::ffi::CStr| {
            // SAFETY: state is valid, name is a C string.
            unsafe { (self.xkb.xkb_state_mod_name_is_active)(self.state, name.as_ptr(), XKB_STATE_MODS_EFFECTIVE) > 0 }
        };
        Modifiers { shift: active(c"Shift"), ctrl: active(c"Control"), alt: active(c"Mod1"), logo: active(c"Mod4") }
    }

    /// The key and its keysym for an xkb keycode (evdev code + 8).
    pub fn key(&self, keycode: u32) -> (Key, u32) {
        if self.state.is_null() {
            return (Key::Unknown(keycode), 0);
        }
        // SAFETY: state and keymap are valid. `syms` points into the keymap
        // and is read before any other xkb call.
        unsafe {
            let sym = (self.xkb.xkb_state_key_get_one_sym)(self.state, keycode);
            let layout = (self.xkb.xkb_state_key_get_layout)(self.state, keycode);
            let mut syms: *const u32 = ptr::null();
            let n = (self.xkb.xkb_keymap_key_get_syms_by_level)(self.keymap, keycode, layout, 0, &mut syms);
            let base = if n > 0 && !syms.is_null() { *syms } else { 0 };
            let key = key_from_keysyms(sym, base, |s| char::from_u32((self.xkb.xkb_keysym_to_utf32)(s)).filter(|&c| c != '\0'));
            (key, sym)
        }
    }

    /// True when holding the key should repeat it.
    pub fn repeats(&self, keycode: u32) -> bool {
        // SAFETY: keymap is valid when not null.
        !self.keymap.is_null() && unsafe { (self.xkb.xkb_keymap_key_repeats)(self.keymap, keycode) } != 0
    }

    /// The text a key press types, if any. `first` is false for repeats:
    /// they must not advance a compose sequence a second time.
    pub fn text(&mut self, keycode: u32, sym: u32, first: bool) -> Option<String> {
        if self.state.is_null() {
            return None;
        }
        if !self.compose.is_null() && first {
            // SAFETY: compose state is valid; the buffer has room for the
            // size we pass.
            unsafe {
                // feed() returns 1 when the keysym was used (not a modifier).
                if (self.xkb.xkb_compose_state_feed)(self.compose, sym) == 1 {
                    match (self.xkb.xkb_compose_state_get_status)(self.compose) {
                        XKB_COMPOSE_COMPOSING => return None,
                        XKB_COMPOSE_CANCELLED => {
                            (self.xkb.xkb_compose_state_reset)(self.compose);
                            return None;
                        }
                        XKB_COMPOSE_COMPOSED => {
                            let mut buf = [0u8; 128];
                            let n = (self.xkb.xkb_compose_state_get_utf8)(self.compose, buf.as_mut_ptr().cast(), buf.len());
                            (self.xkb.xkb_compose_state_reset)(self.compose);
                            return utf8(&buf, n);
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut buf = [0u8; 64];
        // SAFETY: state is valid; the buffer has room for the size we pass.
        let n = unsafe { (self.xkb.xkb_state_key_get_utf8)(self.state, keycode, buf.as_mut_ptr().cast(), buf.len()) };
        utf8(&buf, n)
    }

    /// Drops a half-typed compose sequence (on focus loss).
    pub fn reset_compose(&mut self) {
        if !self.compose.is_null() {
            // SAFETY: compose state is valid.
            unsafe { (self.xkb.xkb_compose_state_reset)(self.compose) };
        }
    }
}

/// Turns an xkb "bytes written" result into printable text.
fn utf8(buf: &[u8], n: i32) -> Option<String> {
    let n = usize::try_from(n).ok()?.min(buf.len() - 1);
    let s = std::str::from_utf8(&buf[..n]).ok()?;
    is_text(s).then(|| s.to_string())
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.free_keymap();
        // SAFETY: each pointer is null or owns one reference. The library
        // (`self.xkb`) is still loaded: fields drop after this function.
        unsafe {
            if !self.compose.is_null() {
                (self.xkb.xkb_compose_state_unref)(self.compose);
            }
            if !self.compose_table.is_null() {
                (self.xkb.xkb_compose_table_unref)(self.compose_table);
            }
            (self.xkb.xkb_context_unref)(self.context);
        }
    }
}
