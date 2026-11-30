#!/usr/bin/env python3
"""Regenerates src/backend/wayland/protocol.rs from the installed protocol XML.

Not part of the build: run by hand when a protocol is added, then commit the
output.  usage: python3 tools/gen_wayland.py > src/backend/wayland/protocol.rs
"""
import sys
import xml.etree.ElementTree as ET

WL = "/usr/share/wayland/wayland.xml"
WP = "/usr/share/wayland-protocols/"
# (file, interfaces we use). Core interfaces come from libwayland-client's own
# exported tables (dlsym), so only opcodes are emitted for them.
CORE = (WL, ["wl_display", "wl_registry", "wl_callback", "wl_compositor", "wl_shm_pool", "wl_shm",
             "wl_buffer", "wl_surface", "wl_seat", "wl_pointer", "wl_keyboard", "wl_touch", "wl_output",
             "wl_data_offer", "wl_data_source", "wl_data_device", "wl_data_device_manager"])
EXT = [
    (WP + "stable/xdg-shell/xdg-shell.xml", ["xdg_wm_base", "xdg_positioner", "xdg_surface", "xdg_toplevel",
                                              "xdg_popup"]),
    (WP + "stable/viewporter/viewporter.xml", ["wp_viewporter", "wp_viewport"]),
    (WP + "stable/presentation-time/presentation-time.xml", ["wp_presentation", "wp_presentation_feedback"]),
    (WP + "staging/fractional-scale/fractional-scale-v1.xml",
     ["wp_fractional_scale_manager_v1", "wp_fractional_scale_v1"]),
    (WP + "unstable/xdg-decoration/xdg-decoration-unstable-v1.xml",
     ["zxdg_decoration_manager_v1", "zxdg_toplevel_decoration_v1"]),
    (WP + "staging/cursor-shape/cursor-shape-v1.xml",
     ["wp_cursor_shape_manager_v1", "wp_cursor_shape_device_v1"]),
    (WP + "unstable/text-input/text-input-unstable-v3.xml",
     ["zwp_text_input_manager_v3", "zwp_text_input_v3"]),
    (WP + "unstable/primary-selection/primary-selection-unstable-v1.xml",
     ["zwp_primary_selection_device_manager_v1", "zwp_primary_selection_device_v1",
      "zwp_primary_selection_offer_v1", "zwp_primary_selection_source_v1"]),
    (WP + "unstable/xdg-foreign/xdg-foreign-unstable-v2.xml", ["zxdg_exporter_v2", "zxdg_exported_v2"]),
    (WP + "unstable/pointer-constraints/pointer-constraints-unstable-v1.xml",
     ["zwp_pointer_constraints_v1", "zwp_locked_pointer_v1"]),
    (WP + "unstable/relative-pointer/relative-pointer-unstable-v1.xml",
     ["zwp_relative_pointer_manager_v1", "zwp_relative_pointer_v1"]),
]
# Hand-written constants added to an interface's module (enum values we use).
EXTRA = {
    "wl_output": """    /// `subpixel` argument of the geometry event.
    pub const SUBPIXEL_NONE: i32 = 1;
    pub const SUBPIXEL_HORIZONTAL_RGB: i32 = 2;
    pub const SUBPIXEL_HORIZONTAL_BGR: i32 = 3;
    pub const SUBPIXEL_VERTICAL_RGB: i32 = 4;
    pub const SUBPIXEL_VERTICAL_BGR: i32 = 5;
    /// `transform` argument of the geometry event: not rotated or flipped.
    pub const TRANSFORM_NORMAL: i32 = 0;""",
    "wl_data_device_manager": """    /// `dnd_action` bits.
    pub const DND_ACTION_COPY: u32 = 1;
    pub const DND_ACTION_MOVE: u32 = 2;
    pub const DND_ACTION_ASK: u32 = 4;""",
    "zwp_pointer_constraints_v1": """    /// `lifetime` values: the lock ends for good when the compositor ends
    /// it, or comes back by itself.
    pub const LIFETIME_ONESHOT: u32 = 1;
    pub const LIFETIME_PERSISTENT: u32 = 2;""",
    "xdg_positioner": """    /// `anchor` and `gravity` values.
    pub const BOTTOM_LEFT: u32 = 6;
    pub const BOTTOM_RIGHT: u32 = 8;
    /// `constraint_adjustment` bits: slide x, slide y, flip x, flip y.
    pub const ADJUST_SLIDE_FLIP: u32 = 1 | 2 | 4 | 8;""",
}
TYPES = {"int": "i", "uint": "u", "fixed": "f", "string": "s", "object": "o", "array": "a", "fd": "h"}


def signature(msg):
    sig = msg.get("since", "")
    if sig == "1":
        sig = ""
    for a in msg.findall("arg"):
        if a.get("allow-null") == "true":
            sig += "?"
        t = a.get("type")
        if t == "new_id":
            sig += "n" if a.get("interface") else "sun"
        else:
            sig += TYPES[t]
    return sig


def types(msg):
    """The argument type list of a message, when it creates an object in an
    event (libwayland makes the proxy from it). None means NO_TYPES."""
    args = msg.findall("arg")
    if not any(a.get("type") == "new_id" and a.get("interface") for a in args):
        return None
    out = []
    for a in args:
        iface = a.get("interface")
        if a.get("type") == "new_id" and iface:
            out.append(f"&super::{iface}::INTERFACE.0 as *const super::wl_interface")
        else:
            out.append("std::ptr::null()")
    return "&[" + ", ".join(out) + "]"


def message(m, events):
    t = types(m) if events else None
    t = f", {t}" if t else ""
    return f'(c"{m.get("name")}", c"{signature(m)}"{t})'


def emit(path, names, tables):
    root = ET.parse(path).getroot()
    for iface in root.findall("interface"):
        name = iface.get("name")
        if name not in names:
            continue
        reqs, evs = iface.findall("request"), iface.findall("event")
        print(f"\n/// `{name}` version {iface.get('version')}.")
        print(f"pub mod {name} {{")
        for i, r in enumerate(reqs):
            since = f" // since {r.get('since')}" if r.get("since") else ""
            print(f"    pub const REQ_{r.get('name').upper()}: u32 = {i};{since}")
        for i, e in enumerate(evs):
            since = f" // since {e.get('since')}" if e.get("since") else ""
            print(f"    pub const EV_{e.get('name').upper()}: u32 = {i};{since}")
        if name in EXTRA:
            print(EXTRA[name])
        if tables:
            print(f"    super::interface!(c\"{name}\", {iface.get('version')},")
            print("        [" + ", ".join(message(r, False) for r in reqs) + "],")
            print("        [" + ", ".join(message(e, True) for e in evs) + "]);")
        print("}")


print("""//! Wayland protocol tables and opcodes.
//!
//! GENERATED by tools/gen_wayland.py from the protocol XML; do not edit by hand.
//!
//! Core interfaces (`wl_*`) only get opcode constants: their `wl_interface`
//! tables are exported by libwayland-client and looked up with dlsym. Extension
//! interfaces get a full static table (`INTERFACE`), which is what
//! wayland-scanner would have generated as C.
#![allow(dead_code)]

use super::ffi::{wl_interface, wl_message};

/// A `wl_interface` that can live in a `static`.
#[repr(transparent)]
pub struct StaticInterface(pub wl_interface);
// SAFETY: the table is immutable and only points at other immutable statics.
unsafe impl Sync for StaticInterface {}

/// Argument type table shared by most messages. Entries are only consulted
/// for object/new_id arguments, where null means "any interface": we always
/// pass the interface of new objects explicitly when marshalling. Events
/// that create objects get their own list (libwayland makes the new proxy
/// from it).
const NO_TYPES: &[*const wl_interface] = &[std::ptr::null(); 8];

macro_rules! interface {
    ($name:literal, $version:literal, [$(($m:literal, $ms:literal)),*], [$(($e:literal, $es:literal $(, $et:expr)?)),*]) => {
        const METHODS: &[super::wl_message] = &[$(super::wl_message {
            name: $m.as_ptr(), signature: $ms.as_ptr(), types: super::NO_TYPES.as_ptr() }),*];
        const EVENTS: &[super::wl_message] = &[$(super::wl_message {
            name: $e.as_ptr(), signature: $es.as_ptr(), types: super::types!($($et)?).as_ptr() }),*];
        pub static INTERFACE: super::StaticInterface = super::StaticInterface(super::wl_interface {
            name: $name.as_ptr(),
            version: $version,
            method_count: METHODS.len() as i32,
            methods: METHODS.as_ptr(),
            event_count: EVENTS.len() as i32,
            events: EVENTS.as_ptr(),
        });
    };
}
use interface;

/// The type list of an event: the given one, or NO_TYPES.
macro_rules! types {
    () => { super::NO_TYPES };
    // a const item, so the list lives as long as the program
    ($t:expr) => {{ const T: &[*const super::wl_interface] = $t; T }};
}
use types;""")
emit(CORE[0], CORE[1], False)
for path, names in EXT:
    emit(path, names, True)
