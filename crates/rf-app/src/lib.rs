//! Glue between `rf-platform` (windows) and `renderfi` (the UI).
//!
//! Every app loop turns window events into [`renderfi::Input`] and the
//! hovered node's `cursor` into a window cursor. This crate does that in one
//! place, so apps do not copy it.
//!
//! ```
//! use rf_app::{input_from_event, map_mods};
//! use rf_platform as pf;
//! let event = pf::Event::PointerMoved { window: pf::WindowId(1), x: 3.0, y: 4.0 };
//! assert_eq!(input_from_event(&event), Some(renderfi::Input::PointerMove { x: 3.0, y: 4.0 }));
//! assert!(map_mods(pf::Modifiers { ctrl: true, ..Default::default() }).ctrl);
//! ```

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_platform as pf;

pub fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
}

pub fn map_button(b: pf::MouseButton) -> PointerButton {
    match b {
        pf::MouseButton::Left => PointerButton::Primary,
        pf::MouseButton::Right => PointerButton::Secondary,
        pf::MouseButton::Middle => PointerButton::Middle,
        pf::MouseButton::Other(n) => PointerButton::Other(n),
    }
}

/// The keys the UI knows. Others (a lone Shift, Insert...) give `None`.
pub fn map_key(k: &pf::Key) -> Option<Key> {
    Some(match k {
        pf::Key::Char(c) => Key::Char(*c),
        pf::Key::Space => Key::Char(' '),
        pf::Key::Enter => Key::Enter,
        pf::Key::Tab => Key::Tab,
        pf::Key::Backspace => Key::Backspace,
        pf::Key::Delete => Key::Delete,
        pf::Key::Escape => Key::Escape,
        pf::Key::Left => Key::Left,
        pf::Key::Right => Key::Right,
        pf::Key::Up => Key::Up,
        pf::Key::Down => Key::Down,
        pf::Key::Home => Key::Home,
        pf::Key::End => Key::End,
        pf::Key::PageUp => Key::PageUp,
        pf::Key::PageDown => Key::PageDown,
        pf::Key::F(n) => Key::F(*n),
        _ => return None,
    })
}

/// The UI input a window event stands for. `None` for events that are not
/// input (resize, redraw, close, focus, clipboard answers) and for keys the
/// UI does not know. `Text` is always returned: send it only while a field is
/// edited (`ui.editing().is_some()`).
pub fn input_from_event(event: &pf::Event) -> Option<Input> {
    Some(match event {
        pf::Event::PointerMoved { x, y, .. } => Input::PointerMove { x: *x, y: *y },
        pf::Event::PointerLeft { .. } => Input::PointerLeave,
        pf::Event::PointerButton { x, y, button, pressed: true, mods, .. } => Input::PointerDown { x: *x, y: *y, button: map_button(*button), mods: map_mods(*mods) },
        pf::Event::PointerButton { x, y, button, pressed: false, .. } => Input::PointerUp { x: *x, y: *y, button: map_button(*button) },
        pf::Event::Wheel { dx, dy, .. } => Input::Wheel { dx: *dx, dy: *dy },
        pf::Event::Key { key, pressed, mods, .. } => Input::Key { key: map_key(key)?, pressed: *pressed, mods: map_mods(*mods) },
        pf::Event::Text { text, .. } => Input::Text(text.clone()),
        pf::Event::ImePreedit { text, .. } => Input::ImePreedit(text.clone()),
        _ => return None,
    })
}

/// The `cursor` of the hovered node as a window cursor.
pub fn cursor_icon(ui: &Ui) -> pf::CursorIcon {
    match ui.context().atom_name(ui.cursor()).as_deref().unwrap_or("default") {
        "pointer" => pf::CursorIcon::Pointer,
        "text" => pf::CursorIcon::Text,
        "move" => pf::CursorIcon::Move,
        "ew-resize" => pf::CursorIcon::ResizeHorizontal,
        "ns-resize" => pf::CursorIcon::ResizeVertical,
        "grab" => pf::CursorIcon::Grab,
        "grabbing" => pf::CursorIcon::Grabbing,
        "not-allowed" => pf::CursorIcon::NotAllowed,
        "crosshair" => pf::CursorIcon::Crosshair,
        _ => pf::CursorIcon::Default,
    }
}
