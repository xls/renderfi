//! `RfView`: the `NSView` subclass that is the content of every window.
//!
//! One object plays every role AppKit asks of a window's content, so all
//! callbacks of a window arrive in this file:
//!
//! - `NSResponder`: mouse, scroll, pinch and key events;
//! - `NSTextInputClient`: input methods, dead keys, the emoji picker;
//! - `NSWindowDelegate`: close, resize, focus, screen changes;
//! - `NSDraggingDestination` and `NSDraggingSource`: drag and drop;
//! - the Edit menu actions (`copy:`, `paste:` ...).
//!
//! Each callback finds its window's [`WindowState`] through a pointer ivar
//! and turns the call into [`Event`]s. After the `Window` is dropped the
//! ivar is null and the callbacks do nothing.

use std::ffi::{CStr, c_void};
use std::rc::Rc;
use std::sync::OnceLock;

use rf_objc::encoding::{BOOL, ID, NSINTEGER, NSPOINT, NSRANGE, NSRECT, NSUINTEGER, POINTER, SEL, VOID};
use rf_objc::{
    Bool, CGFloat, Class, ClassBuilder, Id, NIL, NO, NS_NOT_FOUND, NSInteger, NSPoint, NSRange, NSRect, NSSize, NSUInteger, Obj, Sel, YES,
    class, imp, msg, msg_stret, sel, string_from, utf16_to_byte,
};

use super::ffi::*;
use super::{WindowState, app, pasteboard};
use crate::keycode::{char_key, is_apple_function_char, mac_named_key, mac_numpad_key};
use crate::backend::clipboard::Answer;
use crate::backend::trace;
use crate::{CursorIcon, DragAction, DragIcon, Event, GesturePhase, Key, MimeData, Modifiers, MouseButton, PointerKind, PointerPhase, WheelSource};

/// The ivar that holds the `Rc<WindowState>` pointer.
const STATE: &CStr = c"rfState";

/// One wheel notch in logical pixels, for mice that scroll in lines (the
/// same step as the other backends).
const WHEEL_LINE_PX: f32 = 48.0;

// ---------------------------------------------------------------------
// The state behind a view
// ---------------------------------------------------------------------

/// Ties `st` to its view. The view holds one strong reference until
/// [`detach`].
pub unsafe fn attach(st: &Rc<WindowState>) {
    // SAFETY: a live RfView, which has the ivar.
    unsafe { rf_objc::set_ivar(st.view, STATE, Rc::into_raw(st.clone()) as *mut c_void) };
}

/// Cuts the view loose from its state: later callbacks do nothing.
pub unsafe fn detach(st: &WindowState) {
    // SAFETY: the ivar holds null or the pointer made in `attach`.
    unsafe {
        let p = rf_objc::get_ivar(st.view, STATE) as *const WindowState;
        rf_objc::set_ivar(st.view, STATE, std::ptr::null_mut());
        if !p.is_null() {
            drop(Rc::from_raw(p));
        }
    }
}

/// The state of the window that `this` (an `RfView`) belongs to. The
/// returned `Rc` keeps it alive for the length of the callback.
fn state(this: Id) -> Option<Rc<WindowState>> {
    // SAFETY: AppKit calls our methods with a live RfView. The ivar holds
    // null or a pointer from `Rc::into_raw` that `detach` has not taken
    // back yet.
    unsafe {
        let p = rf_objc::get_ivar(this, STATE) as *const WindowState;
        if p.is_null() {
            return None;
        }
        Rc::increment_strong_count(p);
        Some(Rc::from_raw(p))
    }
}

impl WindowState {
    /// Queues events now, or after the `Key` event when a key press is
    /// being interpreted.
    fn emit(&self, events: Vec<Event>) {
        if self.in_key.get() {
            self.key_events.borrow_mut().extend(events);
        } else {
            for e in events {
                self.shared.push(e);
            }
        }
    }

    /// One input method update, through the shared pre-edit logic.
    fn ime_update(&self, commit: Option<String>, text: String, cursor: Option<(usize, usize)>) {
        let mut out = Vec::new();
        self.preedit.borrow_mut().update(self.id, commit, text, cursor, &mut out);
        self.emit(out);
    }

    fn has_marked_text(&self) -> bool {
        !self.preedit.borrow().text().is_empty()
    }
}

// ---------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------

fn mods_from(flags: NSUInteger) -> Modifiers {
    Modifiers { shift: flags & MOD_SHIFT != 0, ctrl: flags & MOD_CONTROL != 0, alt: flags & MOD_OPTION != 0, logo: flags & MOD_COMMAND != 0 }
}

/// The modifiers of an event; also remembered for events that carry none.
unsafe fn event_mods(st: &WindowState, event: Id) -> Modifiers {
    // SAFETY: a live NSEvent.
    let mods = mods_from(unsafe { msg![NSUInteger; event, "modifierFlags"] });
    st.mods.set(mods);
    mods
}

/// The pointer position of a mouse event in logical pixels from the view's
/// top-left corner (the view is flipped).
unsafe fn event_point(st: &WindowState, event: Id) -> (f32, f32) {
    // SAFETY: a live NSEvent and view.
    unsafe { view_point(st, msg![NSPoint; event, "locationInWindow"]) }
}

unsafe fn view_point(st: &WindowState, in_window: NSPoint) -> (f32, f32) {
    // SAFETY: a live view; a nil view means window coordinates.
    let p = unsafe { msg![NSPoint; st.view, "convertPoint:fromView:", in_window, NIL] };
    (p.x as f32, p.y as f32)
}

/// Keeps `event` as the event a drag out could start from.
unsafe fn remember_mouse(st: &WindowState, event: Id) {
    // SAFETY: a live NSEvent; we own the old one.
    unsafe { rf_objc::release(st.last_mouse.replace(rf_objc::retain(event))) };
}

fn phase_from(phase: NSUInteger) -> Option<GesturePhase> {
    match phase {
        PHASE_BEGAN => Some(GesturePhase::Began),
        PHASE_CHANGED => Some(GesturePhase::Changed),
        PHASE_ENDED => Some(GesturePhase::Ended),
        PHASE_CANCELLED => Some(GesturePhase::Cancelled),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// Mouse
// ---------------------------------------------------------------------

/// `mouseDown:`, `mouseUp:` and the right and other variants.
extern "C" fn mouse_button(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live NSEvent of a mouse button type.
    unsafe {
        // NSEventType: 1/2 left down/up, 3/4 right, 25/26 other.
        let kind = msg![NSUInteger; event, "type"];
        let pressed = matches!(kind, EVENT_LEFT_MOUSE_DOWN | EVENT_RIGHT_MOUSE_DOWN | EVENT_OTHER_MOUSE_DOWN);
        let button = match msg![NSInteger; event, "buttonNumber"] {
            0 => MouseButton::Left,
            1 => MouseButton::Right,
            2 => MouseButton::Middle,
            n => MouseButton::Other(n as u16),
        };
        if pressed {
            remember_mouse(&st, event);
        }
        let (x, y) = event_point(&st, event);
        let mods = event_mods(&st, event);
        if is_pen(event) {
            let phase = if pressed { PointerPhase::Down } else { PointerPhase::Up };
            st.shared.push(Event::Pointer { window: st.id, x, y, phase, kind: PointerKind::Pen, id: 1, button, mods });
        } else {
            st.shared.push(Event::PointerButton { window: st.id, x, y, button, pressed, mods });
        }
        // A drag that ended outside the window: the pointer left earlier
        // (see `mouse_exited`), say so now.
        if !pressed && !st.pointer_inside.get() && msg![NSUInteger; class!("NSEvent"), "pressedMouseButtons"] == 0 {
            st.shared.push(Event::PointerLeft { window: st.id });
        }
    }
}

/// `mouseMoved:` and the three `...Dragged:`.
extern "C" fn mouse_moved(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live NSEvent.
    unsafe {
        if msg![NSUInteger; class!("NSEvent"), "pressedMouseButtons"] != 0 {
            remember_mouse(&st, event);
        }
        if st.pointer_lock.get() {
            // The cursor stands still; the event still says how far the
            // mouse moved (points, positive to the right and down).
            let (dx, dy) = (msg![CGFloat; event, "deltaX"] as f32, msg![CGFloat; event, "deltaY"] as f32);
            if dx != 0.0 || dy != 0.0 {
                st.shared.push(Event::PointerDelta { window: st.id, dx, dy });
            }
            return;
        }
        let (x, y) = event_point(&st, event);
        if is_pen(event) {
            let mods = event_mods(&st, event);
            st.shared.push(Event::Pointer { window: st.id, x, y, phase: PointerPhase::Moved, kind: PointerKind::Pen, id: 1, button: MouseButton::Left, mods });
        } else {
            st.shared.push(Event::PointerMoved { window: st.id, x, y });
        }
    }
}

/// A pen on a tablet: its mouse events have the subtype
/// `NSEventSubtypeTabletPoint` (1).
///
/// # Safety
/// `event` is a live NSEvent of a mouse type.
unsafe fn is_pen(event: Id) -> bool {
    unsafe { msg![i16; event, "subtype"] == 1 }
}

/// See `Window::set_pointer_lock`. The cursor is cut loose from the mouse
/// (`CGAssociateMouseAndMouseCursorPosition`), so it stays where it is,
/// and hidden. The mouse events keep coming with their deltas
/// (`mouse_moved`).
pub fn lock_pointer(st: &WindowState) -> bool {
    if st.pointer_lock.get() {
        return true;
    }
    // SAFETY: main thread; a live window; class methods; a C function
    // that takes a number.
    unsafe {
        // The mouse events (and so the deltas) only come to the view
        // while the pointer is over it or a button is held from a press
        // in it. And only the key window can lose the key state, which is
        // what ends a lock.
        let here = st.pointer_inside.get() || msg![NSUInteger; class!("NSEvent"), "pressedMouseButtons"] != 0;
        if !here || !msg![Bool; st.window, "isKeyWindow"].get() || CGAssociateMouseAndMouseCursorPosition(0) != 0 {
            return false;
        }
        msg![(); class!("NSCursor"), "hide"];
    }
    st.pointer_lock.set(true);
    true
}

/// Ends the pointer lock, if there is one: the cursor follows the mouse
/// again and shows (one `unhide` for the one `hide`). `by_system`: the
/// app did not ask for it, so it is told.
pub fn unlock_pointer(st: &WindowState, by_system: bool) {
    if !st.pointer_lock.replace(false) {
        return;
    }
    // SAFETY: as in `lock_pointer`.
    unsafe {
        CGAssociateMouseAndMouseCursorPosition(1);
        msg![(); class!("NSCursor"), "unhide"];
    }
    if by_system {
        st.shared.push(Event::PointerLockChanged { window: st.id, locked: false });
    }
}

extern "C" fn mouse_entered(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    st.pointer_inside.set(true);
    // SAFETY: a live NSEvent.
    let (x, y) = unsafe { event_point(&st, event) };
    st.shared.push(Event::PointerMoved { window: st.id, x, y });
}

extern "C" fn mouse_exited(this: Id, _cmd: Sel, _event: Id) {
    let Some(st) = state(this) else { return };
    st.pointer_inside.set(false);
    // While a button is held the drag goes on outside the window and the
    // pointer has not really left.
    // SAFETY: a class method.
    if unsafe { msg![NSUInteger; class!("NSEvent"), "pressedMouseButtons"] } == 0 {
        st.shared.push(Event::PointerLeft { window: st.id });
    }
}

extern "C" fn scroll_wheel(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live scroll NSEvent.
    unsafe {
        let mods = event_mods(&st, event);
        // The fingers (`phase`) and the system's coasting after they lift
        // (`momentumPhase`) each begin and end.
        for (momentum, sel_phase) in [(false, msg![NSUInteger; event, "phase"]), (true, msg![NSUInteger; event, "momentumPhase"])] {
            if let Some(phase) = phase_from(sel_phase).filter(|p| *p != GesturePhase::Changed) {
                st.shared.push(Event::ScrollPhase { window: st.id, phase, momentum });
            }
        }
        let (mut dx, mut dy) = (msg![CGFloat; event, "scrollingDeltaX"] as f32, msg![CGFloat; event, "scrollingDeltaY"] as f32);
        // Trackpads and Magic Mice report points; wheels report lines.
        let precise = msg![Bool; event, "hasPreciseScrollingDeltas"].get();
        if !precise {
            dx *= WHEEL_LINE_PX;
            dy *= WHEEL_LINE_PX;
        }
        let source = if precise { WheelSource::Touchpad } else { WheelSource::Wheel };
        // AppKit: positive moves the content down and right. Ours:
        // positive scrolls down. ("Natural scrolling" is already applied.)
        if dx != 0.0 || dy != 0.0 {
            st.shared.push(Event::Wheel { window: st.id, dx: -dx, dy: -dy, mods, source });
        }
    }
}

extern "C" fn magnify(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live magnify NSEvent.
    unsafe {
        let Some(phase) = phase_from(msg![NSUInteger; event, "phase"]) else { return };
        let (x, y) = event_point(&st, event);
        let delta = msg![CGFloat; event, "magnification"] as f32;
        st.shared.push(Event::Pinch { window: st.id, x, y, delta, phase });
    }
}

// ---------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------

/// The `NSCursor` for an icon. All are public class cursors.
unsafe fn ns_cursor(icon: CursorIcon) -> Id {
    let cursor = class!("NSCursor");
    // SAFETY: class methods of NSCursor that return shared cursors.
    unsafe {
        // The diagonal resize cursors are public since macOS 15
        // (NSCursorFrameResizePosition: top 1, left 2, bottom 4, right 8;
        // NSCursorFrameResizeDirectionsAll = 3). Older systems only have
        // private ones, which we must not use: they get the arrow.
        let diagonal = |position: NSUInteger| {
            if rf_objc::responds_to(cursor, sel!("frameResizeCursorFromPosition:inDirections:")) {
                msg![Id; cursor, "frameResizeCursorFromPosition:inDirections:", position, 3usize]
            } else {
                msg![Id; cursor, "arrowCursor"]
            }
        };
        match icon {
            CursorIcon::Default => msg![Id; cursor, "arrowCursor"],
            CursorIcon::Pointer => msg![Id; cursor, "pointingHandCursor"],
            CursorIcon::Text => msg![Id; cursor, "IBeamCursor"],
            // AppKit has no four-arrow cursor; the open hand says "movable".
            CursorIcon::Move | CursorIcon::Grab => msg![Id; cursor, "openHandCursor"],
            CursorIcon::Grabbing => msg![Id; cursor, "closedHandCursor"],
            CursorIcon::ResizeHorizontal => msg![Id; cursor, "resizeLeftRightCursor"],
            CursorIcon::ResizeVertical => msg![Id; cursor, "resizeUpDownCursor"],
            CursorIcon::ResizeNwse => diagonal(1 | 2),
            CursorIcon::ResizeNesw => diagonal(1 | 8),
            CursorIcon::NotAllowed => msg![Id; cursor, "operationNotAllowedCursor"],
            CursorIcon::Crosshair => msg![Id; cursor, "crosshairCursor"],
        }
    }
}

/// Shows the window's cursor icon: now if the pointer is inside, and
/// whenever it comes back (through `resetCursorRects`).
pub fn apply_cursor(st: &WindowState) {
    // SAFETY: live window and view; main thread.
    unsafe {
        msg![(); st.window, "invalidateCursorRectsForView:", st.view];
        if st.pointer_inside.get() {
            msg![(); ns_cursor(st.cursor.get()), "set"];
        }
    }
}

/// AppKit asks which cursor belongs to which part of the view: one cursor
/// for all of it.
extern "C" fn reset_cursor_rects(this: Id, _cmd: Sel) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live view.
    unsafe { msg![(); this, "addCursorRect:cursor:", msg_stret![NSRect; this, "bounds"], ns_cursor(st.cursor.get())] };
}

// ---------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------

/// The [`Key`] of a key event: a named key by its key code, else the
/// character the key types with no modifiers on the current layout
/// (a [`Key::Numpad`] for the digits and the decimal key of the number pad).
unsafe fn event_key(event: Id) -> Key {
    // SAFETY: a live key NSEvent.
    unsafe {
        let code = msg![u16; event, "keyCode"];
        if let Some(key) = mac_named_key(code) {
            return key;
        }
        // Without Shift and Option, so shortcuts see `Char('1')` plus the
        // shift modifier, like on the other backends.
        let chars = string_from(msg![Id; event, "charactersByApplyingModifiers:", 0usize]);
        let typed = chars.chars().next();
        mac_numpad_key(code, typed).or_else(|| typed.and_then(char_key)).unwrap_or(Key::Unknown(code as u32))
    }
}

/// True for text that `Event::Text` should carry.
fn is_text(s: &str) -> bool {
    crate::keysym::is_text(s) && !s.chars().any(is_apple_function_char)
}

extern "C" fn key_down(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live key NSEvent; `this` is the view.
    unsafe {
        let mods = event_mods(&st, event);
        let key = event_key(event);
        trace!("macos: key down, code {:#x}, {key:?}, {mods:?}, input method {}", msg![u16; event, "keyCode"], st.ime_allowed.get());
        let key_event = Event::Key { window: st.id, key, pressed: true, repeat: msg![Bool; event, "isARepeat"].get(), mods };
        if st.ime_allowed.get() && !mods.logo {
            // A text field has focus: the text input system reads the key.
            // It calls back into `insertText:` (typed text, also from dead
            // keys and Option combinations), `setMarkedText:` (an input
            // method composes) or `doCommandBySelector:` (not text).
            let composing = st.has_marked_text();
            st.in_key.set(true);
            msg![(); this, "interpretKeyEvents:", rf_objc::ns_array(&[event])];
            st.in_key.set(false);
            // A key that the input method used (to compose, to pick a
            // candidate, to commit) is not a key press for the app.
            if !composing && !st.has_marked_text() {
                st.shared.push(key_event);
            }
            for e in std::mem::take(&mut *st.key_events.borrow_mut()) {
                st.shared.push(e);
            }
        } else {
            // Plain keys (shortcuts, games): the characters of the event,
            // with no composing.
            st.shared.push(key_event);
            let text = string_from(msg![Id; event, "characters"]);
            if !mods.logo && !mods.ctrl && is_text(&text) {
                st.shared.push(Event::Text { window: st.id, text });
            }
        }
    }
}

extern "C" fn key_up(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live key NSEvent.
    unsafe {
        let mods = event_mods(&st, event);
        st.shared.push(Event::Key { window: st.id, key: event_key(event), pressed: false, repeat: false, mods });
    }
}

/// A modifier key went down or up. AppKit only says which key and the new
/// flags, so we keep one bit per key to know the direction.
extern "C" fn flags_changed(this: Id, _cmd: Sel, event: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: a live flags-changed NSEvent.
    unsafe {
        let mods = event_mods(&st, event);
        let code = msg![u16; event, "keyCode"];
        // (left key code, right key code, held)
        let pairs = [(0x38, 0x3c, mods.shift), (0x3b, 0x3e, mods.ctrl), (0x3a, 0x3d, mods.alt), (0x37, 0x36, mods.logo)];
        let Some(i) = pairs.iter().position(|p| p.0 == code || p.1 == code) else { return };
        let Some(key) = mac_named_key(code) else { return };
        let bit = 1u8 << (i * 2 + usize::from(pairs[i].1 == code));
        let both = 0b11u8 << (i * 2);
        let down = st.mod_keys.get();
        // No flag: both keys of the pair are up. Else the key toggled.
        let pressed = pairs[i].2 && down & bit == 0;
        st.mod_keys.set(if !pairs[i].2 { down & !both } else if pressed { down | bit } else { down & !bit });
        st.shared.push(Event::Key { window: st.id, key, pressed, repeat: false, mods });
    }
}

/// The Edit menu's items arrive as actions, not as key events (the menu
/// takes Cmd+C before the window sees it). Hand them on as the key press
/// they stand for, so apps handle Cmd+C in one place whether it was typed
/// or picked from the menu.
fn menu_key(this: Id, c: char, shift: bool) {
    let Some(st) = state(this) else { return };
    let mods = Modifiers { logo: true, shift, ..Default::default() };
    for pressed in [true, false] {
        st.shared.push(Event::Key { window: st.id, key: Key::Char(c), pressed, repeat: false, mods });
    }
}

extern "C" fn menu_undo(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'z', false);
}
extern "C" fn menu_redo(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'z', true);
}
extern "C" fn menu_cut(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'x', false);
}
extern "C" fn menu_copy(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'c', false);
}
extern "C" fn menu_paste(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'v', false);
}
extern "C" fn menu_select_all(this: Id, _cmd: Sel, _sender: Id) {
    menu_key(this, 'a', false);
}

// ---------------------------------------------------------------------
// NSTextInputClient (input methods)
// ---------------------------------------------------------------------

/// The text of an `NSString` or `NSAttributedString`.
unsafe fn plain_string(text: Id) -> String {
    // SAFETY: `text` is one of the two classes (the protocol says so).
    unsafe {
        if msg![Bool; text, "isKindOfClass:", class!("NSAttributedString")].get() {
            string_from(msg![Id; text, "string"])
        } else {
            string_from(text)
        }
    }
}

/// Text to insert: typed characters, or what the input method commits.
extern "C" fn insert_text(this: Id, _cmd: Sel, text: Id, _replacement: NSRange) {
    let Some(st) = state(this) else { return };
    // SAFETY: see `plain_string`.
    let text = unsafe { plain_string(text) };
    let text: String = text.chars().filter(|c| !c.is_control() && !is_apple_function_char(*c)).collect();
    trace!("macos: insert text {text:?}");
    st.ime_update(Some(text), String::new(), None);
}

/// The input method's text in progress. `selected` is a UTF-16 range in it.
extern "C" fn set_marked_text(this: Id, _cmd: Sel, text: Id, selected: NSRange, _replacement: NSRange) {
    let Some(st) = state(this) else { return };
    if !st.ime_allowed.get() {
        return;
    }
    // SAFETY: see `plain_string`.
    let text = unsafe { plain_string(text) };
    let cursor = (selected.location != NS_NOT_FOUND)
        .then(|| (utf16_to_byte(&text, selected.location), utf16_to_byte(&text, selected.location.saturating_add(selected.length))));
    trace!("macos: marked text {text:?}, cursor {cursor:?}");
    st.ime_update(None, text, cursor);
}

/// The text in progress becomes normal text. The app's field holds it
/// already: it only ends the composition (`Event::ImeFinish`, which does
/// nothing when the app ended it first, so the text is never typed twice).
extern "C" fn unmark_text(this: Id, _cmd: Sel) {
    let Some(st) = state(this) else { return };
    if st.has_marked_text() {
        st.preedit.borrow_mut().reset();
        st.emit(vec![Event::ImeFinish { window: st.id }]);
    }
}

/// The app kept the text in progress as typed text: the input method
/// drops it, and the app is not told (`Window::reset_ime`).
pub fn reset_preedit(st: &WindowState) {
    st.preedit.borrow_mut().reset();
    // SAFETY: live view; main thread.
    unsafe { msg![(); msg![Id; st.view, "inputContext"], "discardMarkedText"] };
}

/// Drops the text in progress (focus lost, or the text field went away).
pub fn discard_preedit(st: &WindowState) {
    // SAFETY: live view; main thread.
    unsafe { msg![(); msg![Id; st.view, "inputContext"], "discardMarkedText"] };
    let mut out = Vec::new();
    st.preedit.borrow_mut().clear(st.id, &mut out);
    st.emit(out);
}

extern "C" fn has_marked_text(this: Id, _cmd: Sel) -> Bool {
    Bool::new(state(this).is_some_and(|st| st.has_marked_text()))
}

/// The range of the text in progress. We have no document, so it starts
/// at 0.
extern "C" fn marked_range(this: Id, _cmd: Sel) -> NSRange {
    match state(this) {
        Some(st) if st.has_marked_text() => NSRange { location: 0, length: st.preedit.borrow().text().encode_utf16().count() },
        _ => NSRange { location: NS_NOT_FOUND, length: 0 },
    }
}

/// We do not show our text to the input method (no reconversion).
extern "C" fn selected_range(_this: Id, _cmd: Sel) -> NSRange {
    NSRange { location: NS_NOT_FOUND, length: 0 }
}

extern "C" fn attributed_substring(_this: Id, _cmd: Sel, _range: NSRange, _actual: *mut NSRange) -> Id {
    NIL
}

extern "C" fn valid_attributes(_this: Id, _cmd: Sel) -> Id {
    // SAFETY: a class method that gives an empty array.
    unsafe { msg![Id; class!("NSArray"), "array"] }
}

/// Where the candidate window goes: the caret area the app gave, in screen
/// coordinates.
extern "C" fn first_rect(this: Id, _cmd: Sel, _range: NSRange, _actual: *mut NSRange) -> NSRect {
    let Some(st) = state(this) else { return NSRect::default() };
    let (x, y, w, h) = st.ime_area.get();
    let rect = NSRect::new(x as CGFloat, y as CGFloat, w as CGFloat, h as CGFloat);
    // SAFETY: live view and window; a nil view means window coordinates.
    unsafe {
        let in_window = msg_stret![NSRect; this, "convertRect:toView:", rect, NIL];
        msg_stret![NSRect; st.window, "convertRectToScreen:", in_window]
    }
}

extern "C" fn character_index(_this: Id, _cmd: Sel, _point: NSPoint) -> NSUInteger {
    NS_NOT_FOUND
}

/// A key that is not text (arrows, Return, Ctrl+A ...). The app got it as
/// a `Key` event already. Having this method also stops the beep.
extern "C" fn do_command(_this: Id, _cmd: Sel, _command: Sel) {}

// ---------------------------------------------------------------------
// NSWindowDelegate and view changes
// ---------------------------------------------------------------------

extern "C" fn window_should_close(this: Id, _cmd: Sel, _sender: Id) -> Bool {
    if let Some(st) = state(this) {
        st.shared.push(Event::CloseRequested { window: st.id });
    }
    // The app closes the window by dropping it.
    NO
}

/// `windowDidResize:`, `windowDidChangeBackingProperties:` (the scale
/// changed) and `windowDidChangeScreen:`.
extern "C" fn window_changed(this: Id, _cmd: Sel, _notification: Id) {
    if let Some(st) = state(this) {
        st.refresh_size();
    }
}

/// The view's display link fired (`WindowState::run_link`).
extern "C" fn display_frame(this: Id, _cmd: Sel, link: Id) {
    if let Some(st) = state(this) {
        st.display_frame(link);
    }
}

extern "C" fn view_changed_backing(this: Id, _cmd: Sel) {
    if let Some(st) = state(this) {
        st.refresh_size();
    }
}

extern "C" fn window_became_key(this: Id, _cmd: Sel, _notification: Id) {
    if let Some(st) = state(this) {
        st.shared.push(Event::Focused { window: st.id, focused: true });
    }
}

extern "C" fn window_resigned_key(this: Id, _cmd: Sel, _notification: Id) {
    let Some(st) = state(this) else { return };
    // Keys released while another window has the focus are never seen.
    st.mod_keys.set(0);
    st.mods.set(Modifiers::default());
    unlock_pointer(&st, true);
    discard_preedit(&st);
    st.shared.push(Event::Focused { window: st.id, focused: false });
}

/// The window can be seen now, or not any more (minimized, covered by
/// other windows, on another Space): `-[NSWindow occlusionState]`.
extern "C" fn window_occlusion_changed(this: Id, _cmd: Sel, _notification: Id) {
    let Some(st) = state(this) else { return };
    // SAFETY: live window; main thread. NSWindowOcclusionStateVisible is 1 << 1.
    let shown = unsafe { msg![NSUInteger; st.window, "occlusionState"] } & (1 << 1) != 0;
    if st.told_shown.replace(shown) != shown {
        let change = if shown { crate::Lifecycle::Shown } else { crate::Lifecycle::Hidden };
        st.shared.push(Event::Lifecycle { window: st.id, change });
        if shown {
            st.want_redraw();
        }
    }
}

/// Back from the Dock: the content may be stale.
extern "C" fn window_deminiaturized(this: Id, _cmd: Sel, _notification: Id) {
    if let Some(st) = state(this) {
        st.want_redraw();
    }
}

/// Dark mode or the accent colour changed for this view.
extern "C" fn view_changed_appearance(_this: Id, _cmd: Sel) {
    app::appearance_changed();
}

extern "C" fn answer_yes(_this: Id, _cmd: Sel) -> Bool {
    YES
}

/// `acceptsFirstMouse:` (a click on an inactive window also acts on it)
/// and `prepareForDragOperation:` (go on with the drop).
extern "C" fn answer_yes_to(_this: Id, _cmd: Sel, _arg: Id) -> Bool {
    YES
}

// ---------------------------------------------------------------------
// Screen readers (NSAccessibility)
// ---------------------------------------------------------------------
//
// The view itself is not an accessibility element. A screen reader bridge
// (rf-access) hangs the root element of the window's accessibility tree
// on the view with `rf_objc::set_accessibility_root` (an associated
// object), so rf-access needs no dependency on this crate. The view's child is then that root, and hit tests and the focus
// go to it. Without a root the view answers as a plain NSView.

/// The root element rf-access hung on the view, or nil.
fn access_root(this: Id) -> Id {
    // SAFETY: a live view.
    unsafe { rf_objc::accessibility_root(this) }
}

extern "C" fn access_children(this: Id, _cmd: Sel) -> Id {
    let root = access_root(this);
    // SAFETY: a live view, and a live root (the view retains it).
    unsafe {
        if root.is_null() {
            return rf_objc::msg_super![Id; this, class!("NSView"), "accessibilityChildren"];
        }
        rf_objc::ns_array(&[root])
    }
}

extern "C" fn access_hit_test(this: Id, _cmd: Sel, point: NSPoint) -> Id {
    let root = access_root(this);
    // SAFETY: as in `access_children`.
    unsafe {
        if root.is_null() {
            return rf_objc::msg_super![Id; this, class!("NSView"), "accessibilityHitTest:", point];
        }
        msg![Id; root, "accessibilityHitTest:", point]
    }
}

extern "C" fn access_focused(this: Id, _cmd: Sel) -> Id {
    let root = access_root(this);
    // SAFETY: as in `access_children`.
    unsafe {
        if root.is_null() {
            return rf_objc::msg_super![Id; this, class!("NSView"), "accessibilityFocusedUIElement"];
        }
        msg![Id; root, "accessibilityFocusedUIElement"]
    }
}

extern "C" fn answer_no(_this: Id, _cmd: Sel) -> Bool {
    NO
}

// ---------------------------------------------------------------------
// NSDraggingDestination (drops from other apps)
// ---------------------------------------------------------------------

fn drag_operation(action: DragAction) -> NSUInteger {
    match action {
        DragAction::Copy => DRAG_COPY,
        DragAction::Move => DRAG_MOVE,
        DragAction::Link => DRAG_LINK,
    }
}

fn drag_action(operation: NSUInteger) -> Option<DragAction> {
    if operation & DRAG_MOVE != 0 {
        Some(DragAction::Move)
    } else if operation & DRAG_COPY != 0 {
        Some(DragAction::Copy)
    } else if operation & DRAG_LINK != 0 {
        Some(DragAction::Link)
    } else {
        None
    }
}

/// What to tell the source: the action the app accepted, if the source
/// allows it, else a copy, else nothing.
unsafe fn drop_answer(st: &WindowState, info: Id) -> Option<(String, DragAction, NSUInteger)> {
    let (mime, action) = st.drop_accept.borrow().clone()?;
    // SAFETY: a live NSDraggingInfo.
    let allowed = unsafe { msg![NSUInteger; info, "draggingSourceOperationMask"] };
    let wanted = drag_operation(action);
    if allowed & wanted != 0 {
        Some((mime, action, wanted))
    } else if allowed & DRAG_COPY != 0 {
        Some((mime, DragAction::Copy, DRAG_COPY))
    } else {
        None
    }
}

unsafe fn drag_point(st: &WindowState, info: Id) -> (f32, f32) {
    // SAFETY: a live NSDraggingInfo; the location is in window coordinates.
    unsafe { view_point(st, msg![NSPoint; info, "draggingLocation"]) }
}

extern "C" fn dragging_entered(this: Id, _cmd: Sel, info: Id) -> NSUInteger {
    let Some(st) = state(this) else { return DRAG_NONE };
    // SAFETY: a live NSDraggingInfo.
    unsafe {
        *st.drop_accept.borrow_mut() = None;
        let (x, y) = drag_point(&st, info);
        st.drag_pos.set((x, y));
        let mimes = pasteboard::offers(msg![Id; info, "draggingPasteboard"]);
        st.shared.push(Event::DragEnter { window: st.id, x, y, mimes });
    }
    // The app has not answered yet. AppKit asks again (`draggingUpdated:`)
    // on every move and a few times per second while the pointer rests.
    DRAG_NONE
}

extern "C" fn dragging_updated(this: Id, _cmd: Sel, info: Id) -> NSUInteger {
    let Some(st) = state(this) else { return DRAG_NONE };
    // SAFETY: a live NSDraggingInfo.
    unsafe {
        let (x, y) = drag_point(&st, info);
        if st.drag_pos.replace((x, y)) != (x, y) {
            st.shared.push(Event::DragMove { window: st.id, x, y });
        }
        drop_answer(&st, info).map_or(DRAG_NONE, |(_, _, operation)| operation)
    }
}

extern "C" fn dragging_exited(this: Id, _cmd: Sel, _info: Id) {
    let Some(st) = state(this) else { return };
    *st.drop_accept.borrow_mut() = None;
    st.shared.push(Event::DragLeave { window: st.id });
}

/// The user let go over the window: read the accepted format now (the
/// pasteboard answers at once).
extern "C" fn perform_drag(this: Id, _cmd: Sel, info: Id) -> Bool {
    let Some(st) = state(this) else { return NO };
    // SAFETY: a live NSDraggingInfo.
    unsafe {
        let answer = drop_answer(&st, info);
        *st.drop_accept.borrow_mut() = None;
        let Some((mime, action, _)) = answer else {
            st.shared.push(Event::DragLeave { window: st.id });
            return NO;
        };
        let (x, y) = drag_point(&st, info);
        let bytes = pasteboard::read(msg![Id; info, "draggingPasteboard"], &mime);
        // `read` gives UTF-8 for text already: nothing to convert.
        st.shared.push(Answer::Drop { window: st.id, x, y, action, mime, text: None }.event(bytes));
        YES
    }
}

// ---------------------------------------------------------------------
// NSDraggingSource (drags out of the window)
// ---------------------------------------------------------------------

/// Starts a drag of `data` out of the window. AppKit runs the drag session
/// on the run loop; `drag_ended` reports the result.
pub fn start_drag(st: &Rc<WindowState>, data: &MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
    // SAFETY: live view and event; main thread. Dragging items retain
    // their writers and images; the session retains the items.
    unsafe {
        let event = st.last_mouse.get();
        let writers = pasteboard::writers(data);
        if event.is_null() || writers.is_empty() {
            // No mouse button was pressed on this window, or nothing to drag.
            st.shared.push(Event::DragEnded { window: st.id, action: None });
            return;
        }
        st.drag_out_mask.set(actions.iter().fold(DRAG_NONE, |m, a| m | drag_operation(*a)));

        // The icon sits under the pointer with its hotspot on it. Icon
        // pixels are buffer pixels; the frame is in points.
        let (x, y) = event_point(st, event);
        let scale = st.size.get().2.max(1.0) as CGFloat;
        let (frame, image) = match icon.filter(|i| i.width > 0 && i.height > 0 && i.pixels.len() >= (i.width * i.height) as usize) {
            Some(icon) => {
                let size = NSSize { width: icon.width as CGFloat / scale, height: icon.height as CGFloat / scale };
                let origin = NSPoint { x: x as CGFloat - icon.hotspot.0 as CGFloat / scale, y: y as CGFloat - icon.hotspot.1 as CGFloat / scale };
                let cg = cg_image(&icon.pixels, icon.width, icon.height, BITMAP_BGRA_PREMULTIPLIED);
                let image = msg![Id; msg![Id; class!("NSImage"), "alloc"], "initWithCGImage:size:", cg, size];
                CGImageRelease(cg);
                (NSRect { origin, size }, Obj::owned(image))
            }
            None => (NSRect::new(x as CGFloat, y as CGFloat, 1.0, 1.0), None),
        };
        let picture = image.as_ref().map_or(NIL, Obj::id);
        let items: Vec<Obj> = writers
            .iter()
            .enumerate()
            .filter_map(|(i, writer)| {
                let item = msg![Id; msg![Id; class!("NSDraggingItem"), "alloc"], "initWithPasteboardWriter:", writer.id()];
                // One picture for the whole drag: on the first item.
                msg![(); item, "setDraggingFrame:contents:", frame, if i == 0 { picture } else { NIL }];
                Obj::owned(item)
            })
            .collect();
        let ids: Vec<Id> = items.iter().map(Obj::id).collect();
        msg![Id; st.view, "beginDraggingSessionWithItems:event:source:", rf_objc::ns_array(&ids), event, st.view];
    }
}

/// What the target may do with our drag.
extern "C" fn drag_source_mask(this: Id, _cmd: Sel, _session: Id, _context: NSInteger) -> NSUInteger {
    state(this).map_or(DRAG_NONE, |st| st.drag_out_mask.get())
}

extern "C" fn drag_ended(this: Id, _cmd: Sel, _session: Id, _point: NSPoint, operation: NSUInteger) {
    let Some(st) = state(this) else { return };
    st.shared.push(Event::DragEnded { window: st.id, action: drag_action(operation) });
}

// ---------------------------------------------------------------------
// The class
// ---------------------------------------------------------------------

/// `RfView`, made once.
pub fn class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| build_class() as usize) as Class
}

fn build_class() -> Class {
    // SAFETY: NSView is a class.
    let mut b = unsafe { ClassBuilder::new(c"RfView", class!("NSView")) }.expect("the class RfView exists once");
    b.add_pointer_ivar(STATE);
    // AppKit only makes an input context for views that say they follow
    // NSTextInputClient.
    b.add_protocol(c"NSTextInputClient");
    b.add_protocol(c"NSWindowDelegate");
    b.add_protocol(c"NSDraggingSource");

    type Plain = extern "C" fn(Id, Sel);
    type WithId = extern "C" fn(Id, Sel, Id);
    type Flag = extern "C" fn(Id, Sel) -> Bool;
    type FlagWithId = extern "C" fn(Id, Sel, Id) -> Bool;
    type Operation = extern "C" fn(Id, Sel, Id) -> NSUInteger;
    type Range = extern "C" fn(Id, Sel) -> NSRange;

    // SAFETY: each function has the C signature of the selector it is
    // added for (see the AppKit headers); the encodings say the same.
    unsafe {
        // view basics
        b.add_method(sel!("acceptsFirstResponder"), imp!(answer_yes: Flag), &[BOOL]);
        // y grows downwards, like in renderfi
        b.add_method(sel!("isFlipped"), imp!(answer_yes: Flag), &[BOOL]);
        b.add_method(sel!("isOpaque"), imp!(answer_yes: Flag), &[BOOL]);
        b.add_method(sel!("acceptsFirstMouse:"), imp!(answer_yes_to: FlagWithId), &[BOOL, ID]);
        b.add_method(sel!("resetCursorRects"), imp!(reset_cursor_rects: Plain), &[VOID]);
        b.add_method(sel!("viewDidChangeBackingProperties"), imp!(view_changed_backing: Plain), &[VOID]);
        // the target of the view's CADisplayLink (the frame clock)
        b.add_method(sel!("rfDisplayFrame:"), imp!(display_frame: WithId), &[VOID, ID]);
        b.add_method(sel!("viewDidChangeEffectiveAppearance"), imp!(view_changed_appearance: Plain), &[VOID]);

        // screen readers: the root element rf-access hangs on the view
        b.add_method(sel!("isAccessibilityElement"), imp!(answer_no: Flag), &[BOOL]);
        b.add_method(sel!("accessibilityChildren"), imp!(access_children: extern "C" fn(Id, Sel) -> Id), &[ID]);
        b.add_method(sel!("accessibilityHitTest:"), imp!(access_hit_test: extern "C" fn(Id, Sel, NSPoint) -> Id), &[ID, NSPOINT]);
        b.add_method(sel!("accessibilityFocusedUIElement"), imp!(access_focused: extern "C" fn(Id, Sel) -> Id), &[ID]);

        // mouse
        for name in [sel!("mouseDown:"), sel!("mouseUp:"), sel!("rightMouseDown:"), sel!("rightMouseUp:"), sel!("otherMouseDown:"), sel!("otherMouseUp:")] {
            b.add_method(name, imp!(mouse_button: WithId), &[VOID, ID]);
        }
        for name in [sel!("mouseMoved:"), sel!("mouseDragged:"), sel!("rightMouseDragged:"), sel!("otherMouseDragged:")] {
            b.add_method(name, imp!(mouse_moved: WithId), &[VOID, ID]);
        }
        b.add_method(sel!("mouseEntered:"), imp!(mouse_entered: WithId), &[VOID, ID]);
        b.add_method(sel!("mouseExited:"), imp!(mouse_exited: WithId), &[VOID, ID]);
        b.add_method(sel!("scrollWheel:"), imp!(scroll_wheel: WithId), &[VOID, ID]);
        b.add_method(sel!("magnifyWithEvent:"), imp!(magnify: WithId), &[VOID, ID]);

        // keys
        b.add_method(sel!("keyDown:"), imp!(key_down: WithId), &[VOID, ID]);
        b.add_method(sel!("keyUp:"), imp!(key_up: WithId), &[VOID, ID]);
        b.add_method(sel!("flagsChanged:"), imp!(flags_changed: WithId), &[VOID, ID]);

        // Edit menu
        b.add_method(sel!("undo:"), imp!(menu_undo: WithId), &[VOID, ID]);
        b.add_method(sel!("redo:"), imp!(menu_redo: WithId), &[VOID, ID]);
        b.add_method(sel!("cut:"), imp!(menu_cut: WithId), &[VOID, ID]);
        b.add_method(sel!("copy:"), imp!(menu_copy: WithId), &[VOID, ID]);
        b.add_method(sel!("paste:"), imp!(menu_paste: WithId), &[VOID, ID]);
        b.add_method(sel!("selectAll:"), imp!(menu_select_all: WithId), &[VOID, ID]);

        // NSTextInputClient
        b.add_method(sel!("insertText:replacementRange:"), imp!(insert_text: extern "C" fn(Id, Sel, Id, NSRange)), &[VOID, ID, NSRANGE]);
        b.add_method(
            sel!("setMarkedText:selectedRange:replacementRange:"),
            imp!(set_marked_text: extern "C" fn(Id, Sel, Id, NSRange, NSRange)),
            &[VOID, ID, NSRANGE, NSRANGE],
        );
        b.add_method(sel!("unmarkText"), imp!(unmark_text: Plain), &[VOID]);
        b.add_method(sel!("hasMarkedText"), imp!(has_marked_text: Flag), &[BOOL]);
        b.add_method(sel!("markedRange"), imp!(marked_range: Range), &[NSRANGE]);
        b.add_method(sel!("selectedRange"), imp!(selected_range: Range), &[NSRANGE]);
        b.add_method(
            sel!("attributedSubstringForProposedRange:actualRange:"),
            imp!(attributed_substring: extern "C" fn(Id, Sel, NSRange, *mut NSRange) -> Id),
            &[ID, NSRANGE, POINTER],
        );
        b.add_method(sel!("validAttributesForMarkedText"), imp!(valid_attributes: extern "C" fn(Id, Sel) -> Id), &[ID]);
        b.add_method(
            sel!("firstRectForCharacterRange:actualRange:"),
            imp!(first_rect: extern "C" fn(Id, Sel, NSRange, *mut NSRange) -> NSRect),
            &[NSRECT, NSRANGE, POINTER],
        );
        b.add_method(sel!("characterIndexForPoint:"), imp!(character_index: extern "C" fn(Id, Sel, NSPoint) -> NSUInteger), &[NSUINTEGER, NSPOINT]);
        b.add_method(sel!("doCommandBySelector:"), imp!(do_command: extern "C" fn(Id, Sel, Sel)), &[VOID, SEL]);

        // NSWindowDelegate
        b.add_method(sel!("windowShouldClose:"), imp!(window_should_close: FlagWithId), &[BOOL, ID]);
        for name in [sel!("windowDidResize:"), sel!("windowDidChangeBackingProperties:"), sel!("windowDidChangeScreen:")] {
            b.add_method(name, imp!(window_changed: WithId), &[VOID, ID]);
        }
        b.add_method(sel!("windowDidBecomeKey:"), imp!(window_became_key: WithId), &[VOID, ID]);
        b.add_method(sel!("windowDidResignKey:"), imp!(window_resigned_key: WithId), &[VOID, ID]);
        b.add_method(sel!("windowDidDeminiaturize:"), imp!(window_deminiaturized: WithId), &[VOID, ID]);
        b.add_method(sel!("windowDidChangeOcclusionState:"), imp!(window_occlusion_changed: WithId), &[VOID, ID]);

        // NSDraggingDestination
        b.add_method(sel!("draggingEntered:"), imp!(dragging_entered: Operation), &[NSUINTEGER, ID]);
        b.add_method(sel!("draggingUpdated:"), imp!(dragging_updated: Operation), &[NSUINTEGER, ID]);
        b.add_method(sel!("draggingExited:"), imp!(dragging_exited: WithId), &[VOID, ID]);
        b.add_method(sel!("prepareForDragOperation:"), imp!(answer_yes_to: FlagWithId), &[BOOL, ID]);
        b.add_method(sel!("performDragOperation:"), imp!(perform_drag: FlagWithId), &[BOOL, ID]);

        // NSDraggingSource
        b.add_method(
            sel!("draggingSession:sourceOperationMaskForDraggingContext:"),
            imp!(drag_source_mask: extern "C" fn(Id, Sel, Id, NSInteger) -> NSUInteger),
            &[NSUINTEGER, ID, NSINTEGER],
        );
        b.add_method(
            sel!("draggingSession:endedAtPoint:operation:"),
            imp!(drag_ended: extern "C" fn(Id, Sel, Id, NSPoint, NSUInteger)),
            &[VOID, ID, NSPOINT, NSUINTEGER],
        );
    }
    b.register()
}

/// Finishes a new view: the tracking area (pointer enter, leave and move
/// over the whole visible view) and the drop formats.
pub unsafe fn configure(view: Id) {
    // SAFETY: a live RfView; main thread. The view retains the area.
    unsafe {
        let options = TRACK_ENTER_EXIT | TRACK_MOVED | TRACK_ACTIVE_IN_ACTIVE_APP | TRACK_IN_VISIBLE_RECT;
        let area = msg![Id; msg![Id; class!("NSTrackingArea"), "alloc"], "initWithRect:options:owner:userInfo:", NSRect::default(), options, view, NIL];
        msg![(); view, "addTrackingArea:", area];
        rf_objc::release(area);
        let types = rf_objc::ns_array(&[NSPasteboardTypeFileURL, NSPasteboardTypeURL, NSPasteboardTypeString, NSPasteboardTypeHTML, NSPasteboardTypePNG]);
        msg![(); view, "registerForDraggedTypes:", types];
    }
}
