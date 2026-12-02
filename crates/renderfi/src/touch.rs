//! Touch screens and pens: [`Input::Pointer`] events become the plain
//! pointer events, and the engine treats a finger the way a phone's
//! browser does.
//!
//! - **One press.** The first finger down is the press: an
//!   [`Input::PointerDown`], moves and an [`Input::PointerUp`], as from a
//!   mouse. Other fingers are tracked by their id.
//! - **Scroll, not select.** A finger that moves more than
//!   [`crate::TOUCH_SLOP`] drags the scroll container under it (every
//!   container, not only `scroll-drag: mouse` ones), as far as
//!   `touch-action` allows. It does not matter what is under the finger:
//!   a button, a link, a video, a node with `on-click`. Only what uses
//!   the drag itself keeps it (`on-drag`, a `draggable` node, a pan
//!   recognizer, a pointer capture, a native widget that used the
//!   press). The slop is not scrolled, and a drag that starts mostly
//!   along one axis stays on it. It flings on when the finger leaves. A
//!   press that turns into a scroll is not a click and loses `:active`,
//!   and its `on-release` gets "cancel" (the web's `pointercancel`).
//!   Plain text is not selected, and a drag on a text field scrolls.
//! - **Tap.** A finger that goes up without moving clicks at once (no
//!   wait for a double tap). The focus moves on the tap, not on the touch,
//!   so a touch that scrolls keeps the focus. A tap on a text field gives
//!   it the focus: the platform then shows the on-screen keyboard
//!   ([`Ui::takes_text`]).
//! - **Long press.** A finger held still for
//!   [`crate::gesture::LONG_PRESS_TIME`] sends `on-long-press`, or else a
//!   right click ("press" and "release" with
//!   [`PointerButton::Secondary`]): the context menu. No click follows.
//!   Menus that no action opens (the edit menu of a text field) take it
//!   from [`Ui::take_context_menu`], as a right click.
//! - **Hover.** A finger hovers only while it is down: when the last
//!   finger leaves, nothing has `:hover` (`on-hover` gets "leave"). A pen
//!   hovers like a mouse.
//! - **Two fingers.** Over a node with `on-pinch` or `on-rotate` they
//!   pinch and turn it ([`Input::Pinch`]), and the press is cancelled.
//!   Elsewhere the middle of the two fingers moves the press: a
//!   two-finger pan scrolls, or drives `on-pan`. A press that had two
//!   fingers is never a click.
//!
//! Cost: a few comparisons per event, nothing per frame.

use crate::input::{PointerEvent, PointerKind, PointerPhase};
use crate::{Action, Input, PinchPhase, PointerButton, Ui, atoms};

/// The fingers (or the pen) that are down, in the order they touched.
#[derive(Clone, Debug, Default)]
pub(crate) struct Touches {
    /// (id, x, y) of each pointer that is down.
    down: Vec<(u32, f32, f32)>,
    /// Where the press is minus the middle of the fingers: so the press
    /// does not jump when a finger comes or goes.
    offset: (f32, f32),
    /// Where the press is now.
    at: (f32, f32),
    /// Two fingers were down during this press: it is not a tap.
    multi: bool,
    /// The fingers pinch a node: the distance and the angle of the first
    /// two fingers at the last move.
    pinch: Option<(f32, f32)>,
    /// A pinch took this press: the fingers that are left move nothing.
    pinched: bool,
    /// A press of another button than the primary one (a pen's barrel
    /// button): its pointer and button.
    other: Option<(u32, PointerButton)>,
}

impl Touches {
    /// The middle of the first two fingers, or the one finger.
    fn middle(&self) -> (f32, f32) {
        match self.down[..] {
            [] => self.at,
            [(_, x, y)] => (x, y),
            [(_, ax, ay), (_, bx, by), ..] => ((ax + bx) / 2.0, (ay + by) / 2.0),
        }
    }

    /// The distance and the angle (radians) of the first two fingers.
    fn span(&self) -> Option<(f32, f32)> {
        match self.down[..] {
            [(_, ax, ay), (_, bx, by), ..] => Some(((bx - ax).hypot(by - ay), (by - ay).atan2(bx - ax))),
            _ => None,
        }
    }

    /// A finger came or went: the press keeps its place.
    fn keep_place(&mut self) {
        let m = self.middle();
        self.offset = (self.at.0 - m.0, self.at.1 - m.1);
    }

    /// Where the press is for the fingers now.
    fn follow(&mut self) -> (f32, f32) {
        let m = self.middle();
        self.at = (m.0 + self.offset.0, m.1 + self.offset.1);
        self.at
    }
}

impl Ui {
    /// An [`Input::Pointer`] event: the mouse as it is, a finger or a pen
    /// through the touch model (see the module docs).
    pub(crate) fn pointer_input(&mut self, e: PointerEvent) -> Vec<Action> {
        if e.kind == PointerKind::Mouse {
            return self.input(mouse_event(&e));
        }
        let mut out = Vec::new();
        for input in self.touch_events(&e) {
            self.input.source = e.kind;
            out.extend(self.input(input));
            self.input.source = PointerKind::Mouse;
        }
        out
    }

    /// The plain events of a finger's or a pen's event.
    fn touch_events(&mut self, e: &PointerEvent) -> Vec<Input> {
        let t = &mut self.input.touches;
        let mut out = Vec::new();
        match e.phase {
            // a pen's barrel button: a plain press of that button
            PointerPhase::Down if e.button != PointerButton::Primary => {
                if t.down.is_empty() && t.other.is_none() {
                    t.other = Some((e.id, e.button));
                    out.push(Input::PointerDown { x: e.x, y: e.y, button: e.button, mods: e.mods });
                }
            }
            PointerPhase::Up | PointerPhase::Cancel if t.other.is_some_and(|(id, _)| id == e.id) => {
                let (_, button) = t.other.take().unwrap_or((e.id, e.button));
                out.push(if e.phase == PointerPhase::Up { Input::PointerUp { x: e.x, y: e.y, button } } else { Input::PointerCancel });
            }
            PointerPhase::Down => {
                if t.down.iter().any(|d| d.0 == e.id) || t.other.is_some() {
                    return out; // (a second down of the same pointer)
                }
                t.down.push((e.id, e.x, e.y));
                match t.down.len() {
                    1 => {
                        (t.at, t.offset, t.multi, t.pinch, t.pinched) = ((e.x, e.y), (0.0, 0.0), false, None, false);
                        out.push(Input::PointerDown { x: e.x, y: e.y, button: PointerButton::Primary, mods: e.mods });
                    }
                    2 if !t.pinched => {
                        t.multi = true;
                        t.keep_place();
                        let (mx, my) = t.middle();
                        let span = t.span();
                        // a node that pinches or turns takes both fingers: the press ends
                        let hit = self.hit_test(mx, my);
                        let pinches = hit.is_some_and(|h| self.find_handler(h, atoms::ON_PINCH).is_some() || self.find_handler(h, atoms::ON_ROTATE).is_some());
                        if pinches {
                            let t = &mut self.input.touches;
                            (t.pinch, t.pinched) = (span, true);
                            out.push(Input::PointerCancel);
                            out.push(Input::Pinch { x: mx, y: my, scale: 1.0, rotation: 0.0, phase: PinchPhase::Begin });
                        }
                    }
                    _ => {}
                }
            }
            PointerPhase::Move => {
                let Some(i) = t.down.iter().position(|d| d.0 == e.id) else {
                    // a pen that hovers moves the pointer (a finger that is up does not exist)
                    if e.kind == PointerKind::Pen && t.down.is_empty() && t.other.is_none() {
                        out.push(Input::PointerMove { x: e.x, y: e.y });
                    }
                    return out;
                };
                t.down[i] = (e.id, e.x, e.y);
                if i >= 2 {
                    return out; // (only the first two fingers count)
                }
                if let Some((dist, angle)) = t.pinch {
                    let Some((d, a)) = t.span() else { return out };
                    t.pinch = Some((d, a));
                    let (mx, my) = t.middle();
                    let scale = if dist > 0.0 && d > 0.0 { d / dist } else { 1.0 };
                    let turn = (a - angle).to_degrees();
                    let turn = if turn > 180.0 { turn - 360.0 } else if turn < -180.0 { turn + 360.0 } else { turn };
                    out.push(Input::Pinch { x: mx, y: my, scale, rotation: turn, phase: PinchPhase::Change });
                } else if !t.pinched {
                    let (x, y) = t.follow();
                    out.push(Input::PointerMove { x, y });
                }
            }
            PointerPhase::Up | PointerPhase::Cancel => {
                let Some(i) = t.down.iter().position(|d| d.0 == e.id) else { return out };
                let cancel = e.phase == PointerPhase::Cancel;
                if cancel {
                    t.down.clear();
                } else {
                    t.down.remove(i);
                }
                if t.pinch.is_some() && t.down.len() < 2 {
                    let (mx, my) = t.middle();
                    t.pinch = None;
                    out.push(Input::Pinch { x: mx, y: my, scale: 1.0, rotation: 0.0, phase: PinchPhase::End });
                }
                if !t.down.is_empty() {
                    if i < 2 && !t.pinched {
                        t.keep_place();
                    }
                    return out;
                }
                let ((x, y), multi, pinched) = (t.at, t.multi, t.pinched);
                if pinched {
                    // the press ended when the pinch began
                } else if cancel || (multi && !self.drag_scrolling() && !self.gesture_panning()) {
                    // two fingers that did not scroll are not a click
                    out.push(Input::PointerCancel);
                } else {
                    out.push(Input::PointerUp { x, y, button: PointerButton::Primary });
                }
                // a finger hovers only while it is down
                if e.kind == PointerKind::Touch {
                    out.push(Input::PointerLeave);
                }
            }
            PointerPhase::Leave => {
                if e.kind == PointerKind::Pen && t.down.is_empty() {
                    out.push(Input::PointerLeave);
                }
            }
        }
        out
    }

    /// The device of the last press: a finger or a pen taps and scrolls,
    /// the mouse clicks and selects.
    pub fn press_kind(&self) -> PointerKind {
        self.input.press_kind
    }

    /// The number of fingers (or pens) that are down now.
    pub fn touch_count(&self) -> usize {
        self.input.touches.down.len()
    }
}

/// The plain event of a mouse's [`Input::Pointer`].
fn mouse_event(e: &PointerEvent) -> Input {
    match e.phase {
        PointerPhase::Move => Input::PointerMove { x: e.x, y: e.y },
        PointerPhase::Down => Input::PointerDown { x: e.x, y: e.y, button: e.button, mods: e.mods },
        PointerPhase::Up => Input::PointerUp { x: e.x, y: e.y, button: e.button },
        PointerPhase::Cancel => Input::PointerCancel,
        PointerPhase::Leave => Input::PointerLeave,
    }
}
