//! C types and function tables for libwayland-client and libxkbcommon.
//! Both libraries are loaded at run time (see `linux_sys::dylib`).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

use crate::backend::linux_sys::dylib;

/// Opaque object of libwayland. `wl_display` is also a proxy.
#[repr(C)]
pub struct wl_proxy {
    _opaque: [u8; 0],
}
pub type wl_display = wl_proxy;

#[repr(C)]
pub struct wl_message {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub types: *const *const wl_interface,
}

#[repr(C)]
pub struct wl_interface {
    pub name: *const c_char,
    pub version: c_int,
    pub method_count: c_int,
    pub methods: *const wl_message,
    pub event_count: c_int,
    pub events: *const wl_message,
}

#[repr(C)]
pub struct wl_array {
    pub size: usize,
    pub alloc: usize,
    pub data: *mut c_void,
}

/// One request or event argument (`union wl_argument` in C).
#[repr(C)]
#[derive(Clone, Copy)]
pub union wl_argument {
    pub i: i32,
    pub u: u32,
    /// 24.8 fixed point.
    pub f: i32,
    pub s: *const c_char,
    pub o: *mut wl_proxy,
    pub n: u32,
    pub a: *mut wl_array,
    pub h: i32,
}

/// `wl_dispatcher_func_t`: one callback for all events of a proxy.
pub type Dispatcher = unsafe extern "C" fn(
    implementation: *const c_void,
    target: *mut c_void,
    opcode: u32,
    message: *const wl_message,
    args: *mut wl_argument,
) -> c_int;

/// Flag for `wl_proxy_marshal_array_flags`: destroy the proxy after sending.
pub const WL_MARSHAL_FLAG_DESTROY: u32 = 1;

dylib! {
    /// libwayland-client. Needs version 1.20 or newer (`*_flags` functions).
    pub struct WaylandLib {
        fn wl_display_connect(*const c_char) -> *mut wl_display;
        fn wl_display_connect_to_fd(c_int) -> *mut wl_display;
        fn wl_display_disconnect(*mut wl_display);
        fn wl_display_get_fd(*mut wl_display) -> c_int;
        fn wl_display_dispatch_pending(*mut wl_display) -> c_int;
        fn wl_display_prepare_read(*mut wl_display) -> c_int;
        fn wl_display_read_events(*mut wl_display) -> c_int;
        fn wl_display_cancel_read(*mut wl_display);
        fn wl_display_flush(*mut wl_display) -> c_int;
        fn wl_display_roundtrip(*mut wl_display) -> c_int;
        fn wl_display_get_error(*mut wl_display) -> c_int;
        fn wl_proxy_marshal_array_flags(
            *mut wl_proxy, u32, *const wl_interface, u32, u32, *mut wl_argument) -> *mut wl_proxy;
        fn wl_proxy_add_dispatcher(*mut wl_proxy, Dispatcher, *const c_void, *mut c_void) -> c_int;
        fn wl_proxy_destroy(*mut wl_proxy);
        fn wl_proxy_get_version(*mut wl_proxy) -> u32;
    }
}

#[repr(C)]
pub struct xkb_context {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct xkb_keymap {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct xkb_state {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct xkb_compose_table {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct xkb_compose_state {
    _opaque: [u8; 0],
}

pub const XKB_KEYMAP_FORMAT_TEXT_V1: c_int = 1;
pub const XKB_STATE_MODS_EFFECTIVE: c_int = 1 << 3;
pub const XKB_COMPOSE_COMPOSING: c_int = 1;
pub const XKB_COMPOSE_COMPOSED: c_int = 2;
pub const XKB_COMPOSE_CANCELLED: c_int = 3;

dylib! {
    /// libxkbcommon: keymaps, modifier state, text and compose.
    pub struct XkbLib {
        fn xkb_context_new(c_int) -> *mut xkb_context;
        fn xkb_context_unref(*mut xkb_context);
        fn xkb_keymap_new_from_buffer(*mut xkb_context, *const c_char, usize, c_int, c_int) -> *mut xkb_keymap;
        fn xkb_keymap_unref(*mut xkb_keymap);
        fn xkb_keymap_key_repeats(*mut xkb_keymap, u32) -> c_int;
        fn xkb_keymap_key_get_syms_by_level(*mut xkb_keymap, u32, u32, u32, *mut *const u32) -> c_int;
        fn xkb_state_new(*mut xkb_keymap) -> *mut xkb_state;
        fn xkb_state_unref(*mut xkb_state);
        fn xkb_state_update_mask(*mut xkb_state, u32, u32, u32, u32, u32, u32) -> c_int;
        fn xkb_state_key_get_one_sym(*mut xkb_state, u32) -> u32;
        fn xkb_state_key_get_utf8(*mut xkb_state, u32, *mut c_char, usize) -> c_int;
        fn xkb_state_key_get_layout(*mut xkb_state, u32) -> u32;
        fn xkb_state_mod_name_is_active(*mut xkb_state, *const c_char, c_int) -> c_int;
        fn xkb_keysym_to_utf32(u32) -> u32;
        fn xkb_compose_table_new_from_locale(*mut xkb_context, *const c_char, c_int) -> *mut xkb_compose_table;
        fn xkb_compose_table_unref(*mut xkb_compose_table);
        fn xkb_compose_state_new(*mut xkb_compose_table, c_int) -> *mut xkb_compose_state;
        fn xkb_compose_state_unref(*mut xkb_compose_state);
        fn xkb_compose_state_feed(*mut xkb_compose_state, u32) -> c_int;
        fn xkb_compose_state_get_status(*mut xkb_compose_state) -> c_int;
        fn xkb_compose_state_get_utf8(*mut xkb_compose_state, *mut c_char, usize) -> c_int;
        fn xkb_compose_state_reset(*mut xkb_compose_state);
    }
}
