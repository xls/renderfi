//! Gesture recognizers, the gesture arena, pinches and pointer capture.
//!
//! A node asks for gestures with handler properties: `on-pan`, `on-swipe`,
//! `on-tap`, `on-double-tap`, `on-long-press`, `on-pinch` and `on-rotate`.
//! `gesture-axis` locks a pan or swipe to one axis and `gesture-threshold`
//! says how far a press moves before it is a pan. Mouse, pen and touch
//! come in as the same pointer events, so one model serves all three.
//!
//! **The arena.** A press collects the recognizers on the nodes from the
//! one under the pointer up to the root (innermost first). Each recognizer
//! is a member of the press's arena. When the pointer moves past a
//! member's threshold, the innermost member whose axis takes the move
//! wins; the others lose. Scroll containers take part as browsers chain a
//! scroll: a container inside a member that can scroll in the drag's
//! direction wins over that member, one at its edge that way passes the
//! drag on (unless its `overscroll-behavior` is `contain` or `none`), and
//! one outside the member loses. So a horizontal swipe inside a vertical
//! list takes the sideways drags and the list takes the others, and a
//! drawer pans down from a list at its top. Whoever takes the drag keeps
//! it until the release. (A finger drags every scroll container, the mouse
//! only those with `scroll-drag: mouse`.) A node that
//! takes every drag itself (a text field, a splitter, `on-drag`, a
//! `draggable` node with `drag-data`) ends the walk: recognizers above it
//! never see its presses. Tap, double tap and long press stay possible
//! until the pointer moves past 4 px; a long press that fired wins over
//! everything (no tap, no click and no pan follow).
//!
//! **Cost.** A press with no recognizer on its path makes no arena: the
//! input works as before, at the cost of a walk up the tree per press.
//! An arena does work only on pointer events and, while a long press waits,
//! in `update`.
//!
//! **Pointer capture** ([`Ui::set_pointer_capture`]) sends the moves, the
//! release and the click of the pressed pointer to one node, wherever the
//! pointer is, like `setPointerCapture` on the web.
//!
//! [`Pan`] is the recognizer on its own, for a native widget that reads the
//! pointer itself (the carousel uses it).

use crate::input::{DRAG_THRESHOLD, DOUBLE_CLICK_TIME};
use crate::{Action, NodeId, Ui, atoms};
use rf_core::style::TouchAction;
use rf_core::{Atom, Value};
use rf_markup::state;
use std::collections::VecDeque;
use std::sync::Arc;

/// A press held this long (seconds) without moving is a long press.
pub const LONG_PRESS_TIME: f64 = 0.5;
/// A pan let go faster than this (px/s) along its axis is a swipe.
pub const SWIPE_SPEED: f32 = 300.0;

/// The axis a pan or swipe recognizer takes (`gesture-axis`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    /// Any move.
    #[default]
    Both,
    /// Moves that go more sideways than up or down.
    X,
    /// Moves that go more up or down than sideways.
    Y,
}

impl Axis {
    /// True when a move by (dx, dy) goes along this axis.
    pub fn takes(self, dx: f32, dy: f32) -> bool {
        match self {
            Axis::Both => true,
            Axis::X => dx.abs() > dy.abs(),
            Axis::Y => dy.abs() >= dx.abs(),
        }
    }

    /// The pans this axis leaves to others, as a `touch-action`.
    fn leaves(self) -> TouchAction {
        TouchAction { pan_x: self == Axis::Y, pan_y: self == Axis::X }
    }
}

/// The phase of a pinch or turn ([`crate::Input::Pinch`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinchPhase {
    /// Two fingers touched.
    Begin,
    /// The fingers moved: the scale or the angle changed.
    #[default]
    Change,
    /// The fingers left.
    End,
}

/// What [`Pan::moved`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanStep {
    /// Not far enough yet (or no press).
    Wait,
    /// The pan starts now: the move passed the threshold along the axis.
    Start,
    /// The pan goes on.
    Move,
    /// The move passed the threshold along the other axis: this pan will
    /// not start for this press.
    Rejected,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PanState {
    #[default]
    Idle,
    Possible,
    Active,
    Rejected,
}

/// One pan recognizer: a press, the moves and the release of one pointer,
/// with a distance threshold, an axis lock and the speed at the release.
/// Times are the UI clock (`Ui::now`, `WidgetCx::time`).
#[derive(Clone, Debug, Default)]
pub struct Pan {
    pub axis: Axis,
    /// Pixels the pointer must move before the pan starts.
    pub threshold: f32,
    press: (f32, f32),
    last: (f32, f32),
    state: PanState,
    /// Moves of the last moments: (time, dx, dy), for the speed.
    samples: VecDeque<(f64, f32, f32)>,
}

impl Pan {
    pub fn new(axis: Axis, threshold: f32) -> Pan {
        Pan { axis, threshold, ..Pan::default() }
    }

    /// The pointer went down at (x, y).
    pub fn press(&mut self, x: f32, y: f32) {
        self.press = (x, y);
        self.last = (x, y);
        self.state = PanState::Possible;
        self.samples.clear();
    }

    /// The pointer moved to (x, y) at `now`, with the button down.
    pub fn moved(&mut self, x: f32, y: f32, now: f64) -> PanStep {
        let (dx, dy) = (x - self.last.0, y - self.last.1);
        self.last = (x, y);
        self.samples.push_back((now, dx, dy));
        while self.samples.front().is_some_and(|s| now - s.0 > crate::scroll::SAMPLE_TIME * 2.0) {
            self.samples.pop_front();
        }
        match self.state {
            PanState::Active => PanStep::Move,
            PanState::Possible => {
                let (ox, oy) = self.offset();
                if ox.hypot(oy) < self.threshold.max(0.0) {
                    PanStep::Wait
                } else if self.axis.takes(ox, oy) {
                    self.state = PanState::Active;
                    PanStep::Start
                } else {
                    self.state = PanState::Rejected;
                    PanStep::Rejected
                }
            }
            PanState::Idle => PanStep::Wait,
            PanState::Rejected => PanStep::Rejected,
        }
    }

    /// Start the pan now, whatever the threshold says (the arena chose it).
    pub fn accept(&mut self) {
        self.state = PanState::Active;
    }

    /// The pointer went up at `now`. The speed then (px/s) when the pan
    /// was running, else `None`.
    pub fn release(&mut self, now: f64) -> Option<(f32, f32)> {
        let active = self.state == PanState::Active;
        let v = self.velocity(now);
        self.cancel();
        active.then_some(v)
    }

    /// Forget the press.
    pub fn cancel(&mut self) {
        self.state = PanState::Idle;
        self.samples.clear();
    }

    /// The pan runs.
    pub fn is_active(&self) -> bool {
        self.state == PanState::Active
    }

    /// The pan may still start (a press that did not move far yet).
    pub fn is_possible(&self) -> bool {
        self.state == PanState::Possible
    }

    /// The distance from the press to the pointer now.
    pub fn offset(&self) -> (f32, f32) {
        (self.last.0 - self.press.0, self.last.1 - self.press.1)
    }

    /// The speed of the moves of the last tenth of a second (px/s): 0 when
    /// the pointer rested before `now`.
    pub fn velocity(&self, now: f64) -> (f32, f32) {
        crate::scroll::velocity(&self.samples, now)
    }
}

/// A node with `on-pan` or `on-swipe` in an arena.
#[derive(Clone, Debug)]
struct Member {
    node: NodeId,
    pan: Option<Arc<str>>,
    swipe: Option<Arc<str>>,
    axis: Axis,
    threshold: f32,
    /// The move went past the threshold along the other axis.
    out: bool,
}

/// The recognizers of one press (see the module docs).
#[derive(Debug)]
pub(crate) struct Arena {
    /// `on-pan` and `on-swipe` nodes, innermost first.
    members: Vec<Member>,
    tap: Option<(NodeId, Arc<str>)>,
    double: Option<(NodeId, Arc<str>)>,
    long: Option<(NodeId, Arc<str>)>,
    /// A press of a finger or a pen with no `on-long-press`: held still,
    /// it is a right click on this node (the context menu).
    context: Option<NodeId>,
    /// When the press went down.
    start: f64,
    /// No move past the slop yet: tap and long press are possible.
    pub(crate) still: bool,
    /// How far the press may move and still be a tap (`Ui::drag_slop`).
    slop: f32,
    /// The long press fired: it won.
    long_fired: bool,
    /// The member that won.
    won: Option<usize>,
    /// Something outside the arena took the drag (a scroll container), or
    /// every member lost.
    lost: bool,
    /// Tracks the pointer: the offset, the speed.
    pan: Pan,
    /// The node that has `:dragging` (the winner).
    dragging: Option<NodeId>,
}

/// A running pinch or turn.
#[derive(Clone, Debug, Default)]
pub(crate) struct PinchState {
    pinch: Option<(NodeId, Arc<str>)>,
    rotate: Option<(NodeId, Arc<str>)>,
    scale: f32,
    angle: f32,
}

/// The last tap: (node, time, position), for double taps.
pub(crate) type LastTap = Option<(NodeId, f64, (f32, f32))>;

impl Ui {
    // ---- pointer capture --------------------------------------------------

    /// Send the moves, the release and the click of the pressed pointer to
    /// `node` (`None` ends it), wherever the pointer goes, like
    /// `setPointerCapture` on the web: `:hover` stays on the node, and
    /// `on-release` and `on-click` go to it. It ends by itself when the
    /// button goes up or the system takes the pointer
    /// ([`crate::Input::PointerCancel`]). Usually called for the "press"
    /// action of a node.
    pub fn set_pointer_capture(&mut self, node: Option<NodeId>) {
        self.input.capture = node.filter(|&n| self.ctx.node(n).is_some());
    }

    /// The node that has the pointer capture.
    pub fn pointer_capture(&self) -> Option<NodeId> {
        self.input.capture.filter(|&n| self.ctx.node(n).is_some())
    }

    /// Give `node` the `:dragging` state, or take it away: for a drag that
    /// the app or a widget runs itself (an item lifted with the keys). The
    /// engine sets it by itself for pans, `on-drag` drags and drags of
    /// `draggable` nodes.
    pub fn set_dragging(&mut self, node: NodeId, on: bool) {
        if on {
            self.set_state_chain_single(None, Some(node), state::DRAGGING);
        } else {
            self.set_state_chain_single(Some(node), None, state::DRAGGING);
        }
    }

    /// `hit`, or the node that has the pointer capture.
    pub(crate) fn captured_or(&self, hit: Option<NodeId>) -> Option<NodeId> {
        self.pointer_capture().or(hit)
    }

    /// The node that holds the pressed pointer: a capture
    /// ([`Ui::set_pointer_capture`]), a native widget that took the press,
    /// a running `on-drag` drag (sliders, number fields, dock tabs), a
    /// splitter, a pan or long press that won, a held scroll bar or a drag
    /// scroll. While one holds it, no other node gets `:hover`. A text
    /// selection and a drag of a `draggable` node (drag and drop) hold
    /// nothing: the hover follows the pointer.
    pub(crate) fn pointer_owner(&self) -> Option<NodeId> {
        let alive = |n: NodeId| self.ctx.node(n).is_some();
        let arena = self.input.gesture.as_ref().and_then(|a| match (a.won, a.long_fired) {
            (Some(w), _) => Some(a.members[w].node),
            (None, true) => a.long.as_ref().map(|l| l.0),
            _ => None,
        });
        let bar = self.frame.bar.filter(|b| b.bar.is_pressed()).map(|b| b.node);
        self.input
            .capture
            .or_else(|| self.native_capture())
            .or(self.input.drag.as_ref().map(|d| d.0))
            .or(self.input.split.map(|s| s.node))
            .or(arena)
            .or(bar)
            .or_else(|| self.drag_scroll_node())
            .filter(|&n| alive(n))
    }

    /// The node that gets `:hover` for a pointer over `hit`. While a node
    /// holds the pointer ([`Ui::pointer_owner`]), the hover stays on it
    /// and the nodes above it, as with `setPointerCapture` on the web: a
    /// node inside it that had the hover when it took the pointer keeps
    /// it (the knob of a slider), else the holder takes it.
    pub(crate) fn hover_target(&self, hit: Option<NodeId>) -> Option<NodeId> {
        match self.pointer_owner() {
            Some(o) => Some(self.input.hovered.filter(|&h| self.ctx.tree().is_ancestor(o, h)).unwrap_or(o)),
            None => hit,
        }
    }

    // ---- the arena --------------------------------------------------------

    /// The axis and threshold of the pan recognizer of `node`.
    fn pan_setup(&self, node: NodeId) -> (Axis, f32) {
        let axis = match self.ctx.get(node, atoms::GESTURE_AXIS) {
            Ok(Value::Atom(a)) if a == atoms::X => Axis::X,
            Ok(Value::Atom(a)) if a == atoms::Y => Axis::Y,
            _ => Axis::Both,
        };
        // (not set: 4 px for the mouse, more for a finger or a pen)
        let threshold = self.ctx.get_set(node, atoms::GESTURE_THRESHOLD).and_then(|v| v.as_f32()).filter(|t| t.is_finite()).unwrap_or(self.drag_slop());
        (axis, threshold.max(0.0))
    }

    /// The pans that `node` takes for itself, so that a scroll container
    /// or recognizer above it does not get them: all for a node that
    /// takes every drag, the axis of a pan recognizer, the pans a native
    /// widget keeps. A native widget keeps every pan while it holds the
    /// pointer (it used the press), and else the pans that its
    /// `touch-action` does not give away. One that did not use the press
    /// and has `touch-action: auto` (a video, a picture) keeps none: a
    /// finger that starts on it scrolls the page, as in a browser.
    pub(crate) fn drag_claim(&self, node: NodeId) -> TouchAction {
        if self.takes_every_drag(node) {
            return TouchAction::AUTO;
        }
        let mut claim = TouchAction::NONE;
        if self.handler_of(node, atoms::ON_PAN).is_some() || self.handler_of(node, atoms::ON_SWIPE).is_some() {
            let left = self.pan_setup(node).0.leaves();
            claim = TouchAction { pan_x: !left.pan_x, pan_y: !left.pan_y };
        }
        if self.native.borrow().has(node) {
            let touch = self.touch_action(node);
            let keeps = if self.native_capture() == Some(node) { TouchAction::AUTO } else { TouchAction { pan_x: !touch.pan_x, pan_y: !touch.pan_y } };
            claim = TouchAction { pan_x: claim.pan_x || keeps.pan_x, pan_y: claim.pan_y || keeps.pan_y };
        }
        claim
    }

    /// `node` takes every drag itself: a text field, a splitter, an
    /// `on-drag` handler or a `draggable` node with `drag-data`. (A text
    /// field does not select with a finger or a pen: their drags scroll.)
    pub(crate) fn takes_every_drag(&self, node: NodeId) -> bool {
        (self.is_input(node) && self.input.press_kind == crate::PointerKind::Mouse) || self.is_splitter(node) || self.handler_of(node, atoms::ON_DRAG).is_some() || self.drag_source_of(node)
    }

    /// The node is `draggable` and has `drag-data`.
    pub(crate) fn drag_source_of(&self, node: NodeId) -> bool {
        self.ctx.get_set(node, atoms::DRAGGABLE) == Some(&Value::Bool(true)) && matches!(self.ctx.get_set(node, atoms::DRAG_DATA), Some(Value::String(s)) if !s.trim().is_empty())
    }

    /// The `touch-action` of a node (as of the last update).
    pub(crate) fn touch_action(&self, node: NodeId) -> TouchAction {
        self.frame.layout(node).map_or(TouchAction::AUTO, |l| l.style.scroll.touch)
    }

    /// The parent for a walk of the pointer's handlers: from the top
    /// layer the walk goes on at the root (see `find_handler`).
    fn handler_parent(&self, n: NodeId) -> Option<NodeId> {
        let root = self.ctx.root();
        match self.frame.in_top_layer(n) && root != Some(n) {
            true => root,
            false => self.ctx.node(n).and_then(|x| x.parent),
        }
    }

    /// A primary press on `hit`: make the arena of its recognizers.
    pub(crate) fn gesture_press(&mut self, hit: Option<NodeId>, x: f32, y: f32) {
        self.input.gesture = None;
        let Some(hit) = hit else { return };
        let mut members = Vec::new();
        let (mut tap, mut double, mut long) = (None, None, None);
        let mut claimed = TouchAction::NONE;
        let mut cur = Some(hit);
        while let Some(n) = cur {
            let handler = |prop: Atom| self.handler_of(n, prop);
            if tap.is_none() {
                tap = handler(atoms::ON_TAP).map(|h| (n, h));
            }
            if double.is_none() {
                double = handler(atoms::ON_DOUBLE_TAP).map(|h| (n, h));
            }
            if long.is_none() {
                long = handler(atoms::ON_LONG_PRESS).map(|h| (n, h));
            }
            let (pan, swipe) = (handler(atoms::ON_PAN), handler(atoms::ON_SWIPE));
            if pan.is_some() || swipe.is_some() {
                let (axis, threshold) = self.pan_setup(n);
                // what nodes inside took already is not this one's
                let axis = match (axis, claimed.pan_x, claimed.pan_y) {
                    (_, true, true) => None,
                    (Axis::Both, true, false) => Some(Axis::Y),
                    (Axis::Both, false, true) => Some(Axis::X),
                    (Axis::X, true, _) | (Axis::Y, _, true) => None,
                    (a, ..) => Some(a),
                };
                if let Some(axis) = axis {
                    members.push(Member { node: n, pan, swipe, axis, threshold, out: false });
                }
            }
            if self.takes_every_drag(n) {
                break;
            }
            claimed = claimed.or(self.drag_claim(n));
            cur = self.handler_parent(n);
        }
        // a finger or a pen held still opens the context menu, as in browsers
        let context = (self.input.press_kind != crate::PointerKind::Mouse && long.is_none()).then_some(hit);
        if members.is_empty() && tap.is_none() && double.is_none() && long.is_none() && context.is_none() {
            return;
        }
        let mut pan = Pan::new(Axis::Both, 0.0);
        pan.press(x, y);
        let slop = self.drag_slop();
        self.input.gesture = Some(Box::new(Arena { members, tap, double, long, context, start: self.now(), still: true, slop, long_fired: false, won: None, lost: false, pan, dragging: None }));
    }

    /// True while a recognizer of the arena has the pointer (a pan runs, or
    /// a long press fired): the other drags of the press do not start.
    pub(crate) fn gesture_has_pointer(&self) -> bool {
        self.input.gesture.as_ref().is_some_and(|a| a.won.is_some() || a.long_fired)
    }

    /// The innermost pan recognizer of the press that may still take a
    /// drag by (dx, dy): it has not lost, and its axis takes the move.
    pub(crate) fn pan_candidate(&self, dx: f32, dy: f32) -> Option<NodeId> {
        let a = self.input.gesture.as_ref().filter(|a| !a.lost && a.won.is_none() && !a.long_fired)?;
        a.members.iter().find(|m| !m.out && m.axis.takes(dx, dy)).map(|m| m.node)
    }

    /// The innermost pan recognizer of the press that may still take a
    /// drag by (dx, dy) and claims it from the scroll containers inside
    /// it (`gesture-claim`).
    pub(crate) fn pan_claimant(&self, dx: f32, dy: f32) -> Option<NodeId> {
        let a = self.input.gesture.as_ref().filter(|a| !a.lost && a.won.is_none() && !a.long_fired)?;
        a.members.iter().find(|m| !m.out && m.axis.takes(dx, dy) && self.claims_drag(m.node, dx, dy)).map(|m| m.node)
    }

    /// The `gesture-claim` of `node` names the way of a move by (dx, dy):
    /// `up`, `down`, `left` or `right`, its axis (`x`, `y`) or `all`.
    /// Read now, not at the press: the app's "press" action may set it.
    fn claims_drag(&self, node: NodeId, dx: f32, dy: f32) -> bool {
        let Some(Value::String(claim)) = self.ctx.get_set(node, atoms::GESTURE_CLAIM) else { return false };
        let (way, axis) = match (dy.abs() >= dx.abs(), dx < 0.0, dy < 0.0) {
            (true, _, true) => ("up", "y"),
            (true, _, false) => ("down", "y"),
            (false, true, _) => ("left", "x"),
            (false, false, _) => ("right", "x"),
        };
        claim.split_ascii_whitespace().any(|w| w == way || w == axis || w == "all")
    }

    /// The pointer moved with the primary button down. Decides the arena
    /// and sends the pan actions. True when a pan has the pointer.
    pub(crate) fn gesture_move(&mut self, x: f32, y: f32, out: &mut Vec<Action>) -> bool {
        let now = self.now();
        let Some(arena) = self.input.gesture.as_mut() else { return false };
        arena.pan.moved(x, y, now);
        let (dx, dy) = arena.pan.offset();
        if dx.hypot(dy) >= arena.slop {
            arena.still = false;
        }
        if arena.long_fired {
            return true;
        }
        if let Some(w) = arena.won {
            let m = arena.members[w].clone();
            let (vx, vy) = arena.pan.velocity(now);
            if let Some(name) = m.pan {
                out.push(self.gesture_action(name, "pan", m.node, (x, y), (dx, dy), (vx, vy)));
            }
            return true;
        }
        if arena.lost {
            return false;
        }
        // the innermost member whose threshold and axis take the move wins
        let mut winner = None;
        for (i, m) in arena.members.iter_mut().enumerate() {
            if m.out || dx.hypot(dy) < m.threshold.max(f32::MIN_POSITIVE) {
                continue;
            }
            if m.axis.takes(dx, dy) {
                winner = Some(i);
                break;
            }
            m.out = true;
        }
        let Some(w) = winner else {
            if arena.members.iter().all(|m| m.out) && !arena.still {
                arena.lost = true;
            }
            return false;
        };
        let node = arena.members[w].node;
        // a drag scroll that runs keeps the pointer; a scroll container
        // inside the winner that can scroll this way takes the drag first
        // (scroll.rs `drag_owner`)
        if self.drag_scrolling() || matches!(self.press_drag_owner(dx, dy, node), Some(crate::scroll::DragOwner::Scroll(_))) {
            if let Some(a) = self.input.gesture.as_mut() {
                a.lost = true;
            }
            return false;
        }
        let Some(arena) = self.input.gesture.as_mut() else { return false };
        arena.won = Some(w);
        arena.pan.accept();
        arena.dragging = Some(node);
        let m = arena.members[w].clone();
        let (vx, vy) = arena.pan.velocity(now);
        // the pan has the pointer: no drag scroll, nothing looks pressed
        self.drag_scroll_release(false);
        self.set_state_chain(None, state::ACTIVE);
        self.set_state_chain_single(None, Some(node), state::DRAGGING);
        if let Some(name) = m.pan {
            out.push(self.gesture_action(name, "pan-start", node, (x, y), (dx, dy), (vx, vy)));
        }
        true
    }

    /// The primary button went up at (x, y) over `hit`. Sends pan-end and
    /// swipe, or tap and double-tap. True when the release ended a pan or
    /// followed a long press: then it is not a click.
    pub(crate) fn gesture_release(&mut self, x: f32, y: f32, hit: Option<NodeId>, out: &mut Vec<Action>) -> bool {
        let Some(mut arena) = self.input.gesture.take() else { return false };
        let now = self.now();
        self.set_state_chain_single(arena.dragging.take(), None, state::DRAGGING);
        if let Some(w) = arena.won {
            let m = arena.members[w].clone();
            let (dx, dy) = arena.pan.offset();
            let (vx, vy) = arena.pan.release(now).unwrap_or((0.0, 0.0));
            if let Some(name) = m.pan {
                out.push(self.gesture_action(name, "pan-end", m.node, (x, y), (dx, dy), (vx, vy)));
            }
            if let Some(name) = m.swipe
                && let Some(dir) = swipe_direction(m.axis, (dx, dy), (vx, vy), m.threshold)
            {
                let mut a = self.gesture_action(name, "swipe", m.node, (x, y), (dx, dy), (vx, vy));
                a.payload = Value::from(dir);
                out.push(a);
            }
            return true;
        }
        if arena.long_fired {
            return true;
        }
        if arena.still {
            let over = |ui: &Ui, n: NodeId| hit.is_some_and(|h| ui.ctx.tree().is_ancestor(n, h));
            if let Some((n, name)) = arena.tap.clone().filter(|(n, _)| over(self, *n)) {
                out.push(self.gesture_action(name, "tap", n, (x, y), (0.0, 0.0), (0.0, 0.0)));
            }
            if let Some((n, name)) = arena.double.clone().filter(|(n, _)| over(self, *n)) {
                let double = self.input.last_tap.is_some_and(|(t, at, (lx, ly))| t == n && now - at <= DOUBLE_CLICK_TIME && (x - lx).hypot(y - ly) <= arena.slop * 2.0);
                if double {
                    out.push(self.gesture_action(name, "double-tap", n, (x, y), (0.0, 0.0), (0.0, 0.0)));
                    self.input.last_tap = None;
                } else {
                    self.input.last_tap = Some((n, now, (x, y)));
                }
            }
        }
        false
    }

    /// Escape or a cancelled pointer: a running pan sends pan-cancel. True
    /// when one ran.
    pub(crate) fn gesture_cancel(&mut self, out: &mut Vec<Action>) -> bool {
        let Some(arena) = self.input.gesture.take() else { return false };
        self.set_state_chain_single(arena.dragging, None, state::DRAGGING);
        let Some(m) = arena.won.map(|w| arena.members[w].clone()) else { return false };
        let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
        if let Some(name) = m.pan {
            out.push(self.gesture_action(name, "pan-cancel", m.node, (x, y), arena.pan.offset(), (0.0, 0.0)));
        }
        true
    }

    /// True while a pan of the arena runs (Escape goes to it).
    pub(crate) fn gesture_panning(&self) -> bool {
        self.input.gesture.as_ref().is_some_and(|a| a.won.is_some())
    }

    /// In `update`: a press held long enough fires the long press. Its
    /// action waits for `take_actions` (or the next `input`).
    pub(crate) fn gesture_tick(&mut self) {
        let now = self.now();
        let Some(arena) = self.input.gesture.as_mut() else { return };
        if !arena.still || arena.long_fired || arena.won.is_some() || now - arena.start < LONG_PRESS_TIME {
            return;
        }
        let (long, context) = (arena.long.clone(), arena.context);
        if long.is_none() && context.is_none() || self.drag_scroll_holds() {
            return;
        }
        if let Some(a) = self.input.gesture.as_mut() {
            a.long_fired = true;
        }
        let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
        let mut out = Vec::new();
        if let Some((n, name)) = long {
            out.push(self.gesture_action(name, "long-press", n, (x, y), (0.0, 0.0), (0.0, 0.0)));
        } else if let Some(n) = context.filter(|&n| self.ctx.node(n).is_some()) {
            // a finger held still is a right click: "press" and "release"
            // with the secondary button, which open context menus
            self.bubble(n, atoms::ON_PRESS, "press", (x, y), &mut out);
            self.bubble(n, atoms::ON_RELEASE, "release", (x, y), &mut out);
            for a in &mut out {
                a.button = crate::PointerButton::Secondary;
            }
            // the menus that open from no action (a text field's edit menu)
            self.input.context_menu = Some(crate::ContextMenuRequest { node: n, x, y, long_press: true, answered: !out.is_empty() });
        }
        // the long press has the pointer: no drag scroll, no click
        self.drag_scroll_release(false);
        self.set_state_chain(None, state::ACTIVE);
        for a in out {
            let doc = self.document_for(a.node);
            self.queue_action_of(doc, a);
        }
    }

    /// Seconds until a long press fires, while one waits.
    pub(crate) fn gesture_wait(&self) -> Option<f64> {
        let a = self.input.gesture.as_ref()?;
        (a.still && !a.long_fired && a.won.is_none() && (a.long.is_some() || a.context.is_some())).then(|| (a.start + LONG_PRESS_TIME - self.now()).max(0.0))
    }

    fn gesture_action(&self, name: Arc<str>, event: &'static str, node: NodeId, (x, y): (f32, f32), (dx, dy): (f32, f32), (vx, vy): (f32, f32)) -> Action {
        Action { name, event, node, target: self.input.hovered.unwrap_or(node), x, y, dx, dy, vx, vy, mods: self.input.mods, ..Default::default() }
    }

    // ---- pinch and turn ---------------------------------------------------

    /// [`crate::Input::Pinch`]: `scale` is the change of the scale (a factor),
    /// `rotation` the change of the angle in degrees.
    pub(crate) fn pinch_input(&mut self, x: f32, y: f32, scale: f32, rotation: f32, phase: PinchPhase, out: &mut Vec<Action>) {
        let start = phase == PinchPhase::Begin || self.input.pinch.is_none();
        if start {
            if let Some(old) = self.input.pinch.take() {
                self.pinch_end(old, x, y, out);
            }
            let hit = self.hit_test(x, y);
            let pinch = hit.and_then(|h| self.find_handler(h, atoms::ON_PINCH));
            let rotate = hit.and_then(|h| self.find_handler(h, atoms::ON_ROTATE));
            if pinch.is_none() && rotate.is_none() {
                return;
            }
            let s = PinchState { pinch, rotate, scale: 1.0, angle: 0.0 };
            self.pinch_send(&s, "start", x, y, out);
            self.input.pinch = Some(s);
            if phase == PinchPhase::Begin {
                return;
            }
        }
        let Some(mut s) = self.input.pinch.take() else { return };
        if phase == PinchPhase::End {
            self.pinch_end(s, x, y, out);
            return;
        }
        let factor = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let turn = if rotation.is_finite() { rotation } else { 0.0 };
        s.scale *= factor;
        s.angle += turn;
        if factor != 1.0
            && let Some((n, name)) = s.pinch.clone()
        {
            let mut a = self.gesture_action(name, "pinch", n, (x, y), (0.0, 0.0), (0.0, 0.0));
            a.payload = Value::Float(s.scale as f64);
            out.push(a);
        }
        if turn != 0.0
            && let Some((n, name)) = s.rotate.clone()
        {
            let mut a = self.gesture_action(name, "rotate", n, (x, y), (0.0, 0.0), (0.0, 0.0));
            a.payload = Value::Float(s.angle as f64);
            out.push(a);
        }
        self.input.pinch = Some(s);
    }

    fn pinch_end(&mut self, s: PinchState, x: f32, y: f32, out: &mut Vec<Action>) {
        self.pinch_send(&s, "end", x, y, out);
    }

    /// "pinch-start", "rotate-start", or the "-end" ones.
    fn pinch_send(&self, s: &PinchState, phase: &str, x: f32, y: f32, out: &mut Vec<Action>) {
        let (pinch_event, rotate_event) = if phase == "start" { ("pinch-start", "rotate-start") } else { ("pinch-end", "rotate-end") };
        if let Some((n, name)) = s.pinch.clone() {
            let mut a = self.gesture_action(name, pinch_event, n, (x, y), (0.0, 0.0), (0.0, 0.0));
            a.payload = Value::Float(s.scale as f64);
            out.push(a);
        }
        if let Some((n, name)) = s.rotate.clone() {
            let mut a = self.gesture_action(name, rotate_event, n, (x, y), (0.0, 0.0), (0.0, 0.0));
            a.payload = Value::Float(s.angle as f64);
            out.push(a);
        }
    }
}

/// The direction of a swipe that went (dx, dy) and was let go at the speed
/// (vx, vy), on `axis`: `None` when it was too short or too slow.
fn swipe_direction(axis: Axis, (dx, dy): (f32, f32), (vx, vy): (f32, f32), threshold: f32) -> Option<&'static str> {
    let horizontal = match axis {
        Axis::X => true,
        Axis::Y => false,
        Axis::Both => vx.abs() > vy.abs(),
    };
    let (d, v) = if horizontal { (dx, vx) } else { (dy, vy) };
    // fast enough, far enough, and the same way it went
    if v.abs() < SWIPE_SPEED || d.abs() < threshold.max(DRAG_THRESHOLD) || d * v < 0.0 {
        return None;
    }
    Some(match (horizontal, v > 0.0) {
        (true, true) => "right",
        (true, false) => "left",
        (false, true) => "down",
        (false, false) => "up",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pan_waits_for_its_threshold_and_locks_to_its_axis() {
        let mut p = Pan::new(Axis::X, 10.0);
        p.press(0.0, 0.0);
        assert_eq!(p.moved(5.0, 1.0, 0.01), PanStep::Wait, "not far enough");
        assert_eq!(p.moved(12.0, 2.0, 0.02), PanStep::Start, "sideways past 10 px");
        assert_eq!(p.moved(20.0, 40.0, 0.03), PanStep::Move, "once it runs, any move goes on");
        let mut p = Pan::new(Axis::X, 10.0);
        p.press(0.0, 0.0);
        assert_eq!(p.moved(2.0, 12.0, 0.01), PanStep::Rejected, "down: not this pan's axis");
        assert_eq!(p.moved(40.0, 12.0, 0.02), PanStep::Rejected, "it stays out for this press");
        assert_eq!(p.release(0.03), None);
    }

    #[test]
    fn the_release_speed_comes_from_the_last_moves() {
        let mut p = Pan::new(Axis::Both, 4.0);
        p.press(0.0, 0.0);
        for i in 1..=10 {
            p.moved(i as f32 * 10.0, 0.0, i as f64 * 0.01);
        }
        let (vx, vy) = p.release(0.1).unwrap();
        assert!((vx - 1000.0).abs() < 1.0 && vy == 0.0, "10 px per 10 ms: {vx}");
        // a pointer that rested before it went up has no speed
        p.press(0.0, 0.0);
        p.moved(50.0, 0.0, 0.01);
        p.moved(60.0, 0.0, 0.02);
        assert_eq!(p.release(0.5), Some((0.0, 0.0)));
    }

    #[test]
    fn a_swipe_needs_speed_distance_and_one_direction() {
        assert_eq!(swipe_direction(Axis::X, (-80.0, 3.0), (-900.0, 0.0), 4.0), Some("left"));
        assert_eq!(swipe_direction(Axis::Y, (0.0, 50.0), (0.0, 400.0), 4.0), Some("down"));
        assert_eq!(swipe_direction(Axis::Both, (0.0, -50.0), (10.0, -400.0), 4.0), Some("up"));
        assert_eq!(swipe_direction(Axis::X, (80.0, 0.0), (200.0, 0.0), 4.0), None, "too slow");
        assert_eq!(swipe_direction(Axis::X, (80.0, 0.0), (-900.0, 0.0), 4.0), None, "flung back the other way");
    }
}
