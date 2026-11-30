//! Windows pointer messages (`WM_POINTERDOWN`, `WM_POINTERUPDATE`,
//! `WM_POINTERUP`, `WM_POINTERLEAVE`, `WM_POINTERCAPTURECHANGED`, Windows 8
//! and later) to [`Event::Pointer`]: every finger with its own id, and
//! pens with their hover and their barrel button.
//!
//! The window code reads the device (`GetPointerType`) and the position
//! (the `lParam`, in screen pixels) and gives them here with the message's
//! `wParam`: its low word is the pointer id, its high word the
//! `POINTER_MESSAGE_FLAG_*` bits. The mouse (and a touchpad) never comes
//! here: the window gives those messages to `DefWindowProc`, which makes
//! the normal mouse messages of them.
//!
//! This file has no OS code, so its tests run on every OS.

// Only the Windows backend and the tests use this file.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use super::touch::Touches;
use crate::{Event, Modifiers, MouseButton, PointerKind, PointerPhase, WindowId};

pub const WM_POINTERUPDATE: u32 = 0x0245;
pub const WM_POINTERDOWN: u32 = 0x0246;
pub const WM_POINTERUP: u32 = 0x0247;
pub const WM_POINTERLEAVE: u32 = 0x024A;
pub const WM_POINTERCAPTURECHANGED: u32 = 0x024C;

/// `POINTER_INPUT_TYPE` values of `GetPointerType`.
pub const PT_TOUCH: u32 = 2;
pub const PT_PEN: u32 = 3;

/// `POINTER_MESSAGE_FLAG_*`: the high word of the `wParam`.
pub const FLAG_INRANGE: u32 = 0x0002;
pub const FLAG_INCONTACT: u32 = 0x0004;
/// A pen touched with its barrel button held.
pub const FLAG_SECONDBUTTON: u32 = 0x0020;
pub const FLAG_CANCELED: u32 = 0x8000;

/// The pointer id of a pointer message (`GET_POINTERID_WPARAM`).
pub fn pointer_id(wparam: usize) -> u32 {
    (wparam & 0xFFFF) as u32
}

/// The flags of a pointer message (`HIWORD(wParam)`).
pub fn pointer_flags(wparam: usize) -> u32 {
    ((wparam >> 16) & 0xFFFF) as u32
}

/// The device of a `GetPointerType` value: `None` for the mouse and a
/// touchpad (they stay mouse messages).
pub fn pointer_kind(pointer_type: u32) -> Option<PointerKind> {
    match pointer_type {
        PT_TOUCH => Some(PointerKind::Touch),
        PT_PEN => Some(PointerKind::Pen),
        _ => None,
    }
}

/// One pointer message: its event, or `None` (a finger that moves while
/// it is not down here, the leave of a finger).
///
/// `kind` is the device; `None` when it is not known any more (the
/// pointer ended before `WM_POINTERCAPTURECHANGED` came): only pointers
/// that are down are handled then. `x`, `y` are logical client pixels.
#[allow(clippy::too_many_arguments)]
pub fn translate(
    touches: &mut Touches,
    window: WindowId,
    msg: u32,
    wparam: usize,
    kind: Option<PointerKind>,
    x: f32,
    y: f32,
    mods: Modifiers,
) -> Option<Event> {
    let id = pointer_id(wparam);
    let flags = pointer_flags(wparam);
    // the system took it: a palm, an edge swipe, another window's capture
    if (msg == WM_POINTERCAPTURECHANGED || flags & FLAG_CANCELED != 0) && touches.is_down(id) {
        return touches.up(id, Some((x, y)), true, mods);
    }
    match msg {
        WM_POINTERDOWN => {
            let kind = kind?;
            let button = if flags & FLAG_SECONDBUTTON != 0 { MouseButton::Right } else { MouseButton::Left };
            Some(touches.down(window, id, kind, button, x, y, mods))
        }
        WM_POINTERUPDATE => match touches.moved(id, x, y, mods) {
            Some(e) => Some(e),
            // a pen over the window that does not touch: it hovers
            None if kind == Some(PointerKind::Pen) && flags & FLAG_INRANGE != 0 && flags & FLAG_INCONTACT == 0 => {
                Some(Event::Pointer { window, x, y, phase: PointerPhase::Moved, kind: PointerKind::Pen, id, button: MouseButton::Left, mods })
            }
            None => None,
        },
        WM_POINTERUP => touches.up(id, Some((x, y)), false, mods),
        // a pen out of range or out of the window (a finger's leave
        // follows its up: nothing to say)
        WM_POINTERLEAVE if kind == Some(PointerKind::Pen) && !touches.is_down(id) => {
            Some(Event::Pointer { window, x, y, phase: PointerPhase::Left, kind: PointerKind::Pen, id, button: MouseButton::Left, mods })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: WindowId = WindowId(3);
    const M: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

    /// A `wParam`: the pointer id and the flags.
    fn wp(id: u32, flags: u32) -> usize {
        (id as usize) | ((flags as usize) << 16)
    }

    fn ev(phase: PointerPhase, kind: PointerKind, id: u32, button: MouseButton, x: f32, y: f32) -> Option<Event> {
        Some(Event::Pointer { window: W, x, y, phase, kind, id, button, mods: M })
    }

    const TOUCH: Option<PointerKind> = Some(PointerKind::Touch);
    const PEN: Option<PointerKind> = Some(PointerKind::Pen);
    const DOWN_FLAGS: u32 = FLAG_INRANGE | FLAG_INCONTACT | 0x0010 | 0x0001; // FIRSTBUTTON, NEW

    #[test]
    fn the_word_parts_of_the_wparam() {
        let w = wp(0x1234, 0x8006);
        assert_eq!(pointer_id(w), 0x1234);
        assert_eq!(pointer_flags(w), 0x8006);
        assert_eq!(pointer_kind(PT_TOUCH), TOUCH);
        assert_eq!(pointer_kind(PT_PEN), PEN);
        assert_eq!(pointer_kind(4), None, "the mouse stays on the mouse messages");
        assert_eq!(pointer_kind(5), None, "a touchpad too");
    }

    #[test]
    fn two_fingers_come_with_their_own_ids() {
        let mut t = Touches::default();
        let mut tr = |msg, wparam, x, y| translate(&mut t, W, msg, wparam, TOUCH, x, y, M);
        let l = MouseButton::Left;
        assert_eq!(tr(WM_POINTERDOWN, wp(101, DOWN_FLAGS), 10.0, 10.0), ev(PointerPhase::Down, PointerKind::Touch, 101, l, 10.0, 10.0));
        assert_eq!(tr(WM_POINTERDOWN, wp(102, DOWN_FLAGS), 50.0, 10.0), ev(PointerPhase::Down, PointerKind::Touch, 102, l, 50.0, 10.0));
        let moving = FLAG_INRANGE | FLAG_INCONTACT | 0x0010;
        assert_eq!(tr(WM_POINTERUPDATE, wp(101, moving), 12.0, 11.0), ev(PointerPhase::Moved, PointerKind::Touch, 101, l, 12.0, 11.0));
        assert_eq!(tr(WM_POINTERUPDATE, wp(102, moving), 48.0, 11.0), ev(PointerPhase::Moved, PointerKind::Touch, 102, l, 48.0, 11.0));
        assert_eq!(tr(WM_POINTERUP, wp(102, 0), 48.0, 12.0), ev(PointerPhase::Up, PointerKind::Touch, 102, l, 48.0, 12.0));
        assert_eq!(tr(WM_POINTERLEAVE, wp(102, 0), 48.0, 12.0), None, "a finger's leave says nothing");
        assert_eq!(tr(WM_POINTERUPDATE, wp(102, moving), 1.0, 1.0), None, "a finger that is up does not move");
        assert_eq!(tr(WM_POINTERUP, wp(101, 0), 12.0, 11.0), ev(PointerPhase::Up, PointerKind::Touch, 101, l, 12.0, 11.0));
    }

    #[test]
    fn a_cancelled_up_and_a_lost_capture_cancel() {
        let mut t = Touches::default();
        let l = MouseButton::Left;
        translate(&mut t, W, WM_POINTERDOWN, wp(7, DOWN_FLAGS), TOUCH, 1.0, 1.0, M);
        translate(&mut t, W, WM_POINTERDOWN, wp(8, DOWN_FLAGS), TOUCH, 2.0, 2.0, M);
        let e = translate(&mut t, W, WM_POINTERUP, wp(7, FLAG_CANCELED), TOUCH, 3.0, 3.0, M);
        assert_eq!(e, ev(PointerPhase::Cancelled, PointerKind::Touch, 7, l, 3.0, 3.0));
        // the pointer may be gone when the capture message comes: no kind
        let e = translate(&mut t, W, WM_POINTERCAPTURECHANGED, wp(8, 0), None, 4.0, 4.0, M);
        assert_eq!(e, ev(PointerPhase::Cancelled, PointerKind::Touch, 8, l, 4.0, 4.0));
        assert_eq!(translate(&mut t, W, WM_POINTERCAPTURECHANGED, wp(8, 0), None, 4.0, 4.0, M), None);
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn a_pen_hovers_touches_and_leaves() {
        let mut t = Touches::default();
        let (pen, l, r) = (PointerKind::Pen, MouseButton::Left, MouseButton::Right);
        let hover = FLAG_INRANGE;
        assert_eq!(translate(&mut t, W, WM_POINTERUPDATE, wp(2, hover), PEN, 5.0, 6.0, M), ev(PointerPhase::Moved, pen, 2, l, 5.0, 6.0));
        assert_eq!(translate(&mut t, W, WM_POINTERDOWN, wp(2, DOWN_FLAGS), PEN, 5.0, 6.0, M), ev(PointerPhase::Down, pen, 2, l, 5.0, 6.0));
        assert_eq!(translate(&mut t, W, WM_POINTERUP, wp(2, hover), PEN, 7.0, 6.0, M), ev(PointerPhase::Up, pen, 2, l, 7.0, 6.0));
        // with the barrel button held: a right press, and its up is right too
        let barrel = FLAG_INRANGE | FLAG_INCONTACT | FLAG_SECONDBUTTON;
        assert_eq!(translate(&mut t, W, WM_POINTERDOWN, wp(2, barrel), PEN, 8.0, 6.0, M), ev(PointerPhase::Down, pen, 2, r, 8.0, 6.0));
        assert_eq!(translate(&mut t, W, WM_POINTERUPDATE, wp(2, barrel), PEN, 9.0, 6.0, M), ev(PointerPhase::Moved, pen, 2, r, 9.0, 6.0));
        assert_eq!(translate(&mut t, W, WM_POINTERUP, wp(2, hover), PEN, 9.0, 6.0, M), ev(PointerPhase::Up, pen, 2, r, 9.0, 6.0));
        assert_eq!(translate(&mut t, W, WM_POINTERLEAVE, wp(2, 0), PEN, 9.0, 6.0, M), ev(PointerPhase::Left, pen, 2, l, 9.0, 6.0));
        // a finger that is not down here (it touched another window) says nothing
        assert_eq!(translate(&mut t, W, WM_POINTERUPDATE, wp(9, FLAG_INRANGE | FLAG_INCONTACT), TOUCH, 1.0, 1.0, M), None);
    }
}
