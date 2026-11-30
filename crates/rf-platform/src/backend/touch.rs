//! The fingers and pens that are down, for the backends that get them
//! from the OS one by one (Windows `WM_POINTER`, Wayland `wl_touch`, X11
//! XInput2 touch events). It turns down, move and up into
//! [`Event::Pointer`] and remembers for each pointer its window, its
//! device, its button and where it was: Wayland's `up` and `cancel` have
//! no position, and a cancel ends every finger at once.
//!
//! This file has no OS code, so its tests run on every OS.

// The Linux and Windows backends and the tests use this file (Windows not all of it).
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::{Event, Modifiers, MouseButton, PointerKind, PointerPhase, WindowId};

/// One pointer that is down.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Down {
    /// The id the app sees (`Event::Pointer::id`).
    id: u32,
    window: WindowId,
    kind: PointerKind,
    button: MouseButton,
    x: f32,
    y: f32,
}

/// The pointers that are down, in the order they touched.
#[derive(Default, Debug)]
pub struct Touches {
    down: Vec<Down>,
}

impl Touches {
    /// True when the pointer `id` is down.
    pub fn is_down(&self, id: u32) -> bool {
        self.down.iter().any(|d| d.id == id)
    }

    /// How many pointers are down.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.down.len()
    }

    /// The device of the pointer `id`, while it is down.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn kind(&self, id: u32) -> Option<PointerKind> {
        self.down.iter().find(|d| d.id == id).map(|d| d.kind)
    }

    /// A finger or a pen touched (or a pen's button went down) at the
    /// logical position `x`, `y` of `window`. A pointer with the same id
    /// that is still down (its up was lost) is forgotten first.
    #[allow(clippy::too_many_arguments)]
    pub fn down(&mut self, window: WindowId, id: u32, kind: PointerKind, button: MouseButton, x: f32, y: f32, mods: Modifiers) -> Event {
        self.down.retain(|d| d.id != id);
        self.down.push(Down { id, window, kind, button, x, y });
        Event::Pointer { window, x, y, phase: PointerPhase::Down, kind, id, button, mods }
    }

    /// The pointer `id` moved. `None` when it is not down.
    pub fn moved(&mut self, id: u32, x: f32, y: f32, mods: Modifiers) -> Option<Event> {
        let d = self.down.iter_mut().find(|d| d.id == id)?;
        (d.x, d.y) = (x, y);
        Some(Event::Pointer { window: d.window, x, y, phase: PointerPhase::Moved, kind: d.kind, id, button: d.button, mods })
    }

    /// The pointer `id` left the screen (or its button went up), at `at`
    /// or, without a position, where it was last. `cancelled`: the system
    /// took it (a palm, a gesture of the system). `None` when it is not
    /// down.
    pub fn up(&mut self, id: u32, at: Option<(f32, f32)>, cancelled: bool, mods: Modifiers) -> Option<Event> {
        let i = self.down.iter().position(|d| d.id == id)?;
        let d = self.down.remove(i);
        let (x, y) = at.unwrap_or((d.x, d.y));
        let phase = if cancelled { PointerPhase::Cancelled } else { PointerPhase::Up };
        Some(Event::Pointer { window: d.window, x, y, phase, kind: d.kind, id, button: d.button, mods })
    }

    /// The system took every pointer of `kind` (`None`: of every kind):
    /// one `Cancelled` for each, where it was last.
    pub fn cancel_all(&mut self, kind: Option<PointerKind>, mods: Modifiers, out: &mut Vec<Event>) {
        self.down.retain(|d| {
            if kind.is_some_and(|k| k != d.kind) {
                return true;
            }
            out.push(Event::Pointer { window: d.window, x: d.x, y: d.y, phase: PointerPhase::Cancelled, kind: d.kind, id: d.id, button: d.button, mods });
            false
        });
    }

    /// A window closed: its pointers are forgotten (no events: the app
    /// drops the window anyway).
    pub fn forget_window(&mut self, window: WindowId) {
        self.down.retain(|d| d.window != window);
    }
}

/// Puts a finger's move into `events`. When the events at the end are
/// all moves of fingers and one of them is of the same pointer, that one
/// takes the new position (only the newest position counts, like
/// `push_event` does for the mouse). Downs, ups and other events are
/// never passed over, so their order stays.
pub fn push_move(events: &mut Vec<Event>, event: Event) {
    if let Event::Pointer { window, id, phase: PointerPhase::Moved, x: nx, y: ny, mods: nmods, .. } = event {
        for last in events.iter_mut().rev() {
            let Event::Pointer { window: w, id: i, phase: PointerPhase::Moved, x, y, mods, .. } = last else { break };
            if *w == window && *i == id {
                (*x, *y, *mods) = (nx, ny, nmods);
                return;
            }
        }
    }
    events.push(event);
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: WindowId = WindowId(1);
    const M: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

    fn ev(phase: PointerPhase, id: u32, x: f32, y: f32) -> Event {
        Event::Pointer { window: W, x, y, phase, kind: PointerKind::Touch, id, button: MouseButton::Left, mods: M }
    }

    #[test]
    fn two_fingers_keep_their_ids_and_an_up_without_a_position_ends_where_it_was() {
        let mut t = Touches::default();
        assert_eq!(t.down(W, 5, PointerKind::Touch, MouseButton::Left, 1.0, 2.0, M), ev(PointerPhase::Down, 5, 1.0, 2.0));
        assert_eq!(t.down(W, 6, PointerKind::Touch, MouseButton::Left, 10.0, 20.0, M), ev(PointerPhase::Down, 6, 10.0, 20.0));
        assert_eq!(t.moved(6, 11.0, 21.0, M), Some(ev(PointerPhase::Moved, 6, 11.0, 21.0)));
        assert_eq!(t.up(6, None, false, M), Some(ev(PointerPhase::Up, 6, 11.0, 21.0)));
        assert_eq!(t.up(6, None, false, M), None, "a second up of the same finger is dropped");
        assert_eq!(t.moved(6, 0.0, 0.0, M), None, "a finger that is not down does not move");
        assert_eq!(t.up(5, Some((3.0, 4.0)), true, M), Some(ev(PointerPhase::Cancelled, 5, 3.0, 4.0)));
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn cancel_all_ends_every_finger_where_it_was_and_keeps_the_pen() {
        let mut t = Touches::default();
        t.down(W, 1, PointerKind::Touch, MouseButton::Left, 1.0, 1.0, M);
        t.down(W, 2, PointerKind::Pen, MouseButton::Right, 5.0, 5.0, M);
        t.down(W, 3, PointerKind::Touch, MouseButton::Left, 2.0, 2.0, M);
        t.moved(3, 7.0, 8.0, M);
        let mut out = Vec::new();
        t.cancel_all(Some(PointerKind::Touch), M, &mut out);
        assert_eq!(out, [ev(PointerPhase::Cancelled, 1, 1.0, 1.0), ev(PointerPhase::Cancelled, 3, 7.0, 8.0)]);
        assert_eq!(t.kind(2), Some(PointerKind::Pen));
        // the pen's button comes back on its up
        let up = t.up(2, None, false, M);
        assert!(matches!(up, Some(Event::Pointer { button: MouseButton::Right, phase: PointerPhase::Up, .. })), "{up:?}");
    }

    #[test]
    fn moves_of_fingers_merge_but_never_pass_a_down_or_an_up() {
        let mut events = Vec::new();
        // two fingers that move together: one move of each is left
        for i in 0..100 {
            push_move(&mut events, ev(PointerPhase::Moved, 1, i as f32, 0.0));
            push_move(&mut events, ev(PointerPhase::Moved, 2, i as f32, 9.0));
        }
        push_move(&mut events, ev(PointerPhase::Up, 1, 99.0, 0.0));
        push_move(&mut events, ev(PointerPhase::Moved, 2, 200.0, 9.0));
        push_move(&mut events, ev(PointerPhase::Moved, 2, 201.0, 9.0));
        assert_eq!(
            events,
            [
                ev(PointerPhase::Moved, 1, 99.0, 0.0),
                ev(PointerPhase::Moved, 2, 99.0, 9.0),
                ev(PointerPhase::Up, 1, 99.0, 0.0),
                ev(PointerPhase::Moved, 2, 201.0, 9.0),
            ]
        );
    }
}
