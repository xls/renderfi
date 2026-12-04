//! Scroll physics: smooth wheel scrolling, kinetic scrolling (fling), the
//! rubber band at the edges, scroll snapping, smooth programmatic scrolling
//! and scrolling with keys.
//!
//! - **Wheel notches** glide to their target in [`WHEEL_TIME`]. A notch that
//!   comes while the view still glides adds to the target, and the glide
//!   to the new target starts at the speed the view has: a quick spin of
//!   the wheel scrolls at an even speed, without a jolt at each notch (as
//!   browsers do). Every notch goes the same distance.
//! - **Touchpads** (and fingers on a touch screen) move the view by exactly
//!   their deltas. When the fingers leave ([`ScrollPhase::Ended`]) the view
//!   flings on with the speed of the last [`SAMPLE_TIME`] and slows down
//!   exponentially. A new touch stops it.
//! - **Rubber band**: with [`ScrollConfig::rubber_band`] a touchpad can pull
//!   the view past its edge (with growing resistance); it springs back when
//!   the fingers leave. A fling that hits an edge bounces the same way.
//! - **Mouse drags**: in a scroll container with `scroll-drag: mouse` the
//!   content follows a pressed mouse once it has moved 4 pixels, and
//!   flings on when the button goes up, like a touchpad. A press that moves
//!   less stays a click.
//! - **Finger and pen drags** ([`crate::Input::Pointer`]): the same for
//!   every scroll container, after [`crate::TOUCH_SLOP`] pixels (see the
//!   `touch` module), which are not scrolled. `touch-action` says which
//!   pans a container may take, and the drag moves it only along those
//!   axes. A drag that starts mostly along one axis stays on it
//!   ([`AXIS_LOCK`]).
//! - **Snapping**: a scroll container with `scroll-snap-type` comes to rest
//!   where an item (`scroll-snap-align`) lines up, after a fling, a burst of
//!   wheel notches or a key.
//!
//! Only scroll offsets change: a scroll frame does no style and no layout
//! work, only a new display list. Every motion is a curve of time
//! ([`Ui::now`]), so the result does not depend on the frame rate, and tests
//! set the time ([`Ui::set_time`]) instead of sleeping.

use crate::{Key, Modifiers, NodeId, Ui};
use rf_core::style::{Overscroll, ScrollStyle, SnapAlign, TouchAction};
use std::collections::VecDeque;

/// What made a scroll ([`crate::Input::Scroll`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollSource {
    /// Not known: steps of [`UNKNOWN_NOTCH`] pixels or more count as wheel
    /// notches, smaller ones as a touchpad.
    #[default]
    Unknown,
    /// A mouse wheel with notches: the view glides to the new place.
    Wheel,
    /// A touchpad or a precise wheel: the view follows exactly. Between
    /// [`ScrollPhase::Began`] and [`ScrollPhase::Ended`] the fingers are on
    /// the pad: the scroll stays on one container, may pull a rubber band,
    /// and flings on when they leave.
    Touchpad,
    /// A finger dragging on a touch screen: like a touchpad (send the
    /// phases too). The deltas are the finger's moves, negated: dragging up
    /// scrolls down.
    Touch,
}

/// Fingers on a touchpad or a touch screen ([`crate::Input::ScrollPhase`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    /// The fingers touched: a running fling or bounce stops.
    Began,
    /// The fingers left: the view flings on, springs back from the rubber
    /// band, or snaps.
    Ended,
    /// The system took the gesture: like `Ended` without a fling.
    Cancelled,
    /// The system scrolls on by itself after the fingers left (macOS): its
    /// deltas follow as touchpad scrolls, and no fling of our own runs.
    MomentumBegan,
    /// The system's momentum scroll ended.
    MomentumEnded,
}

/// How [`Ui::scroll_to`] and [`Ui::scroll_into_view`] move the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollBehavior {
    /// As the scroll container's `scroll-behavior` says.
    #[default]
    Auto,
    /// Glide (a jump with reduced motion).
    Smooth,
    /// Jump.
    Instant,
}

/// Where [`Ui::scroll_into_view`] puts a node in a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAlign {
    /// Move as little as possible: not at all when the node shows already.
    #[default]
    Nearest,
    /// At the start (top or left) of the view.
    Start,
    /// In the middle.
    Center,
    /// At the end (bottom or right).
    End,
}

/// Where [`Ui::scroll_to`] scrolls. `None` keeps that axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollOptions {
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub behavior: ScrollBehavior,
}

/// How [`Ui::scroll_into_view`] shows a node: `block` is the vertical
/// place, `inline` the horizontal one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollIntoView {
    pub block: ScrollAlign,
    pub inline: ScrollAlign,
    pub behavior: ScrollBehavior,
}

/// How scrolling feels. See [`Ui::set_scroll_config`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollConfig {
    /// Touchpads can pull the view past its edges, and flings bounce.
    /// On by default on macOS only, like the system's own apps.
    pub rubber_band: bool,
    /// Wheel notches glide to their target (else they jump). On by default.
    pub smooth_wheel: bool,
    /// The user asked for less motion (`rf_platform::Appearance::reduced_motion`):
    /// nothing glides, flings or bounces; the view jumps to where it would
    /// have come to rest.
    pub reduced_motion: bool,
    /// A click on a scroll bar's track jumps the thumb to the pointer
    /// (Shift+click then pages). Off: a click pages towards the pointer
    /// (Shift+click jumps). rf-app follows the system: macOS "Click in the
    /// scroll bar to: Jump to the spot", or `RF_SCROLLBAR_JUMP=1`.
    pub jump_to_click: bool,
}

impl Default for ScrollConfig {
    fn default() -> Self {
        ScrollConfig { rubber_band: cfg!(any(target_os = "macos", target_os = "ios")), smooth_wheel: true, reduced_motion: false, jump_to_click: false }
    }
}

/// How long a wheel notch glides (seconds). Browsers take 0.1 to 0.2 s.
pub const WHEEL_TIME: f64 = 0.15;
/// A burst of wheel notches ends, and the view snaps, this long after its
/// last event (after the glide of its last notch).
pub const BURST_GAP: f64 = 0.2;
/// The fling speed is measured over the touchpad moves of this last time (seconds).
pub const SAMPLE_TIME: f64 = 0.1;
/// A fling slows down as e^(-t / FLING_TAU): it travels speed * FLING_TAU.
pub const FLING_TAU: f64 = 0.35;
/// Slower than this (px/s) when the fingers leave: no fling.
const MIN_FLING: f32 = 60.0;
/// How stiff the spring of a rubber band and of snapping is (1/s). It is
/// critically damped: it does not swing.
const SPRING: f32 = 14.0;
/// The rubber band never stretches further than this part of the view.
const RUBBER_LIMIT: f32 = 0.4;
/// `proximity` snapping: a snap place counts when it is within this part of the view.
const PROXIMITY: f32 = 0.3;
/// Arrow keys scroll this far (px).
const KEY_STEP: f32 = 40.0;
/// [`ScrollSource::Unknown`]: a step this big (px) or bigger is a wheel notch.
pub const UNKNOWN_NOTCH: f32 = 24.0;
/// Close enough to stop (px).
const SETTLED: f32 = 0.5;

/// One axis of a motion: a position as a function of time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Curve {
    #[default]
    Still,
    /// From `from` to `to` in `time` seconds: a cubic that starts with the
    /// slope `lead` (px per `time`) and ends at rest. `lead` = 3 (to - from)
    /// is the plain ease-out, `lead` = to - from starts at the mean speed;
    /// a glide that takes over a moving one starts at that one's speed.
    Glide { from: f32, to: f32, lead: f32, start: f64, time: f64 },
    /// A fling that rests at `to`: to - speed * TAU * e^(-t / TAU). It
    /// starts at to - speed * TAU.
    Fling { to: f32, speed: f32, start: f64 },
    /// A critically damped spring to `to`: to + (a + b t) e^(-SPRING t).
    Spring { to: f32, a: f32, b: f32, start: f64 },
    /// From `from` to `to` with the times and the curve of a CSS
    /// transition.
    Timed { from: f32, to: f32, start: f64, timing: crate::TransitionTiming },
}

impl Curve {
    /// Move the curve and its target by `delta`.
    fn shift(&mut self, delta: f32) {
        match self {
            Curve::Still => {}
            Curve::Glide { from, to, .. } | Curve::Timed { from, to, .. } => (*from, *to) = (*from + delta, *to + delta),
            Curve::Fling { to, .. } | Curve::Spring { to, .. } => *to += delta,
        }
    }

    /// The same curve, resting at `to` instead.
    fn retarget(&mut self, new: f32) {
        match self {
            Curve::Still => {}
            Curve::Glide { to, .. } | Curve::Timed { to, .. } | Curve::Fling { to, .. } | Curve::Spring { to, .. } => *to = new,
        }
    }

    /// Position and speed at `now`, and whether the curve has ended (then the
    /// position is where it rests). None for `Still`.
    fn at(&self, now: f64) -> Option<(f32, f32, bool)> {
        Some(match *self {
            Curve::Still => return None,
            Curve::Glide { from, to, lead, start, time } => {
                let s = ((now - start) / time).clamp(0.0, 1.0) as f32;
                if s >= 1.0 {
                    return Some((to, 0.0, true));
                }
                // cubic Hermite: from with slope `lead` to `to` with slope 0
                let (d, r) = (to - from, 1.0 - s);
                let pos = from + d * s * s * (3.0 - 2.0 * s) + lead * s * r * r;
                let speed = (6.0 * d * s * r + lead * r * (1.0 - 3.0 * s)) / time as f32;
                (pos, speed, false)
            }
            Curve::Fling { to, speed, start } => {
                let e = (-(now - start).max(0.0) as f32 / FLING_TAU as f32).exp();
                let left = speed * FLING_TAU as f32 * e;
                if left.abs() < SETTLED { (to, 0.0, true) } else { (to - left, speed * e, false) }
            }
            Curve::Timed { from, to, start, timing } => {
                let (p, ended) = timing.progress(now - start);
                if ended {
                    return Some((to, 0.0, true));
                }
                // (the speed: from the place a moment later)
                let h = 1.0 / 240.0;
                let ahead = timing.progress(now - start + h).0;
                (from + (to - from) * p, (to - from) * (ahead - p) / h as f32, false)
            }
            Curve::Spring { to, a, b, start } => {
                let t = (now - start).max(0.0) as f32;
                let e = (-SPRING * t).exp();
                let off = (a + b * t) * e;
                let speed = (b - SPRING * (a + b * t)) * e;
                if off.abs() < SETTLED && speed.abs() < 10.0 { (to, 0.0, true) } else { (to + off, speed, false) }
            }
        })
    }

    /// Where the curve comes to rest. None for `Still`.
    fn rest(&self) -> Option<f32> {
        match *self {
            Curve::Still => None,
            Curve::Glide { to, .. } | Curve::Spring { to, .. } | Curve::Fling { to, .. } | Curve::Timed { to, .. } => Some(to),
        }
    }

    /// An ease-out glide from `from` to `to` in `time` seconds.
    fn glide(from: f32, to: f32, start: f64, time: f64) -> Curve {
        Curve::Glide { from, to, lead: 3.0 * (to - from), start, time }
    }

    /// A glide of a scroll container (a wheel notch, a key, `scroll_to`)
    /// that takes over from a curve moving at `speed` (px/s, 0 at rest).
    /// It starts at that speed, so the motion has no jolt when a notch
    /// comes during a glide; but at least at the mean speed of the glide
    /// (from rest it starts at once), and at most at the plain ease-out's
    /// start speed (so it never goes past `to`).
    fn glide_on(from: f32, to: f32, speed: f32, start: f64, time: f64) -> Curve {
        let (least, most) = (to - from, 3.0 * (to - from));
        Curve::Glide { from, to, lead: (speed * time as f32).clamp(least.min(most), least.max(most)), start, time }
    }

    /// A fling from `from` at `speed` (px/s), slowing down.
    fn fling(from: f32, speed: f32, now: f64) -> Curve {
        Curve::Fling { to: from + speed * FLING_TAU as f32, speed, start: now }
    }

    /// A spring to `to` from `pos`, moving at `speed` now.
    fn spring(to: f32, pos: f32, speed: f32, now: f64) -> Curve {
        let a = pos - to;
        Curve::Spring { to, a, b: speed + SPRING * a, start: now }
    }
}

/// The scroll physics for a native widget that moves its own content
/// along one line (a carousel, a picker wheel): the same drag speed, fling
/// and spring curves scroll containers use. Positions are in pixels and
/// times are the UI clock (`WidgetCx::time`), so the motion does not
/// depend on the frame rate.
///
/// The widget keeps the position. While the pointer drags it adds each
/// move itself and tells [`Kinetic::drag`]. On release it calls
/// [`Kinetic::release`], and then reads [`Kinetic::at`] in every frame
/// until the motion has ended.
#[derive(Clone, Debug, Default)]
pub struct Kinetic {
    /// Moves of the last `SAMPLE_TIME`: (time, delta, 0).
    samples: VecDeque<(f64, f32, f32)>,
    curve: Curve,
}

impl Kinetic {
    /// The content was dragged by `delta` at `now`. Stops a running motion.
    pub fn drag(&mut self, now: f64, delta: f32) {
        self.curve = Curve::Still;
        self.samples.push_back((now, delta, 0.0));
        while self.samples.front().is_some_and(|s| now - s.0 > SAMPLE_TIME * 2.0) {
            self.samples.pop_front();
        }
    }

    /// The drag ended at `pos`. `snap` gets the place a fling from here
    /// would come to rest at and returns the place to rest at (a snap
    /// point). Returns that place: the motion goes there, as a fling when
    /// the drag was fast and as a spring when not. With `reduced` (the
    /// user asked for less motion) nothing moves: jump to the result.
    pub fn release(&mut self, now: f64, pos: f32, reduced: bool, snap: impl FnOnce(f32) -> f32) -> f32 {
        let speed = velocity(&self.samples, now).0;
        self.samples.clear();
        let fling = speed.abs() >= MIN_FLING;
        let to = snap(if fling { Curve::fling(pos, speed, now).rest().unwrap_or(pos) } else { pos });
        self.curve = if reduced || (to - pos).abs() < SETTLED {
            Curve::Still
        } else if fling && (to - pos) * speed > 0.0 {
            // a fling that ends on the snap point
            Curve::Fling { to, speed: (to - pos) / FLING_TAU as f32, start: now }
        } else {
            Curve::spring(to, pos, speed, now)
        };
        to
    }

    /// Glide from `pos` to `to` (a key, a button, the index set from
    /// code). `timing` gives the times and the curve, like a CSS
    /// transition (see [`crate::native::WidgetCx::transition`]); `None`:
    /// an ease-out glide whose time grows with the distance, as scroll
    /// containers do. With `reduced` nothing moves: jump to `to`.
    pub fn glide(&mut self, now: f64, pos: f32, to: f32, timing: Option<crate::TransitionTiming>, reduced: bool) {
        self.samples.clear();
        self.curve = if reduced || (to - pos).abs() < SETTLED {
            Curve::Still
        } else {
            match timing {
                Some(timing) => Curve::Timed { from: pos, to, start: now, timing },
                None => Curve::glide(pos, to, now, glide_time((to - pos).abs())),
            }
        };
    }

    /// The position at `now` and whether the motion has ended (then the
    /// position is where it rests). `None`: nothing moves.
    pub fn at(&mut self, now: f64) -> Option<(f32, bool)> {
        let (pos, _, ended) = self.curve.at(now)?;
        if ended {
            self.curve = Curve::Still;
        }
        Some((pos, ended))
    }

    /// Where the running motion comes to rest. `None`: nothing moves.
    pub fn target(&self) -> Option<f32> {
        self.curve.rest()
    }

    /// Move the running motion and its target by `delta` (the content
    /// wrapped around: a carousel that loops).
    pub fn shift(&mut self, delta: f32) {
        self.curve.shift(delta);
    }

    pub fn is_moving(&self) -> bool {
        self.curve != Curve::Still
    }

    pub fn stop(&mut self) {
        self.curve = Curve::Still;
        self.samples.clear();
    }
}

/// A scroll container that moves by itself.
#[derive(Clone, Debug)]
struct Motion {
    node: NodeId,
    axes: [Curve; 2],
    /// Snap when the curves have ended, but not before `snap_at` (the end of
    /// a wheel burst).
    snap: bool,
    snap_at: f64,
    /// Where the gesture or burst started: snapping goes on in its direction.
    origin: [f32; 2],
    /// A fling that hits an edge bounces (else it stops there), per axis.
    bounce: [bool; 2],
}

impl Motion {
    fn curves_run(&self) -> bool {
        self.axes.iter().any(|c| *c != Curve::Still)
    }
}

/// A primary button press in a scroll container with `scroll-drag: mouse`.
#[derive(Clone, Copy, Debug)]
struct MouseDrag {
    /// The node under the press: the walk up to the container starts here.
    start: NodeId,
    /// Where the button went down.
    press: (f32, f32),
    /// The pointer at the last move.
    last: (f32, f32),
    /// The container that follows the pointer, once the drag has started.
    node: Option<NodeId>,
    /// The press came down on a container that still moved (a fling, a
    /// snap) and stopped it. The press is not a click. The container
    /// follows the pointer at once along an axis that it scrolls; a move
    /// along the other axis is a new drag, with its slop.
    caught: Option<NodeId>,
    /// The axes along which the drag moves the container: those that
    /// `touch-action` allows, less the one that the axis lock took away.
    may: TouchAction,
}

/// The scroll physics state of a UI.
#[derive(Default)]
pub(crate) struct Physics {
    pub config: ScrollConfig,
    motions: Vec<Motion>,
    /// Fingers are on the touchpad (between `Began` and `Ended`).
    touching: bool,
    /// The system's momentum scroll runs (macOS).
    momentum: bool,
    /// The momentum hit an edge and bounces: its other deltas are dropped.
    bounced: bool,
    /// The container the fingers (and the momentum after them) scroll.
    latched: Option<NodeId>,
    /// The node that was under the fingers when they latched the
    /// container: the later moves of the gesture start from it, with no
    /// hit test (the page moves below the fingers; as on the web, what a
    /// touch may pan is decided where it began).
    latched_from: Option<NodeId>,
    /// A press that may drag a container (`scroll-drag: mouse`).
    mouse: Option<MouseDrag>,
    /// Touchpad (or mouse drag) moves of the last `SAMPLE_TIME`: (time, dx, dy).
    samples: VecDeque<(f64, f32, f32)>,
}

impl Physics {
    /// Keep a direct move for the fling speed ([`velocity`]).
    fn sample(&mut self, now: f64, dx: f32, dy: f32) {
        self.samples.push_back((now, dx, dy));
        while self.samples.front().is_some_and(|s| now - s.0 > SAMPLE_TIME * 2.0) {
            self.samples.pop_front();
        }
    }
}

/// The axis lock of a finger's drag: a drag whose move along one axis is
/// at least this many times its move along the other, when it passes the
/// slop, scrolls only along that axis until the finger leaves.
pub(crate) const AXIS_LOCK: f32 = 2.0;

/// Who takes a drag ([`Ui::drag_owner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DragOwner {
    /// This scroll container scrolls.
    Scroll(NodeId),
    /// A pan recognizer of the press's arena (gesture.rs).
    Pan,
}

enum Pick {
    /// A container that can move this way.
    Move(NodeId),
    /// None can move, the innermost one that could take a rubber band.
    Edge(NodeId),
    None,
}

/// The ease-out curve of glides (cubic): 0 at `s` = 0, 1 at `s` = 1.
pub(crate) fn ease_out(s: f64) -> f64 {
    let r = 1.0 - s;
    1.0 - r * r * r
}

/// How long a programmatic, key or scroll bar page scroll over `distance` px glides.
pub(crate) fn glide_time(distance: f32) -> f64 {
    (0.15 + distance as f64 / 4000.0).min(0.35)
}

/// One axis of a direct (touchpad) move: `pos + d`, clamped to `0..=max`,
/// or with `rubber` (the length of the view) pulled past the edge with
/// growing resistance.
fn pull(pos: f32, d: f32, max: f32, rubber: Option<f32>) -> f32 {
    let next = pos + d;
    let Some(view) = rubber else { return next.clamp(0.0, max) };
    let outward = (d < 0.0 && next < 0.0) || (d > 0.0 && next > max);
    if !outward {
        return next;
    }
    let edge = if d < 0.0 { 0.0 } else { max };
    // the part inside the range moves fully, the rest pulls the band
    let (over, rest) = if (0.0..=max).contains(&pos) { (0.0, (next - edge).abs()) } else { ((pos - edge).abs(), d.abs()) };
    let limit = (view * RUBBER_LIMIT).max(1.0);
    let give = (1.0 - over / limit).max(0.0);
    edge + d.signum() * (over + rest * 0.5 * give * give).min(limit)
}

impl Ui {
    // ---- settings ---------------------------------------------------------

    /// How scrolling feels: rubber band, gliding wheel, reduced motion.
    pub fn scroll_config(&self) -> ScrollConfig {
        self.input.physics.config
    }

    pub fn set_scroll_config(&mut self, config: ScrollConfig) {
        let was = std::mem::replace(&mut self.input.physics.config, config);
        if config.reduced_motion {
            self.finish_motions();
        }
        if config.reduced_motion != was.reduced_motion {
            self.reduced_motion_changed();
        }
    }

    /// Follow the system's "reduce motion" setting
    /// (`rf_platform::Appearance::reduced_motion`): scrolls jump instead of
    /// gliding, flinging and bouncing, and the rules in
    /// `@media (prefers-reduced-motion: reduce)` blocks hold. CSS animations
    /// and transitions keep running: a stylesheet stops or changes them in
    /// such a block, like on the web. rf-app's `AppWindow` sets it.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        let config = ScrollConfig { reduced_motion: reduced, ..self.input.physics.config };
        self.set_scroll_config(config);
    }

    /// Follow the system's scroll bar setting
    /// (`rf_platform::Appearance::scroll_jump`): a click on a scroll bar's
    /// track jumps there instead of paging. rf-app's `AppWindow` sets it.
    pub fn set_jump_to_click(&mut self, jump: bool) {
        self.input.physics.config.jump_to_click = jump;
    }

    /// True when the user asked for less motion ([`Ui::set_reduced_motion`]).
    /// Widgets that animate from code then jump to the end.
    pub fn reduced_motion(&self) -> bool {
        self.input.physics.config.reduced_motion
    }

    /// True while a scroll container moves by itself (a glide, a fling, a
    /// bounce or a snap). [`Ui::is_animating`] includes it.
    pub fn is_scrolling(&self) -> bool {
        let now = self.now();
        self.input.physics.motions.iter().any(|m| m.curves_run() || (m.snap && now >= m.snap_at))
    }

    /// Where `node` will come to rest when its motion ends (its scroll
    /// offset when it does not move).
    pub fn scroll_target(&self, node: NodeId) -> (f32, f32) {
        let cur = self.scroll_offset(node);
        match self.input.physics.motions.iter().find(|m| m.node == node) {
            Some(m) => {
                let (mx, my) = self.frame.max_scroll(node);
                (m.axes[0].rest().unwrap_or(cur.0).clamp(0.0, mx), m.axes[1].rest().unwrap_or(cur.1).clamp(0.0, my))
            }
            None => cur,
        }
    }

    /// Seconds until a waiting snap (the end of a wheel burst) is due; for
    /// [`Ui::next_frame_in`]. None when nothing waits.
    pub(crate) fn scroll_wait(&self) -> Option<f64> {
        let now = self.now();
        let snaps = self.input.physics.motions.iter().filter(|m| !m.curves_run() && m.snap).map(|m| (m.snap_at - now).max(0.0));
        // and the next page of a held scroll bar track
        snaps.chain(self.bar_wait()).reduce(f64::min)
    }

    // ---- programmatic scrolling ------------------------------------------

    /// Scroll a scroll container (`overflow: scroll`) to an offset, gliding
    /// or jumping as `options.behavior` says. Needs a layout (call it after
    /// the first update). Returns false when `node` is not a scroll container.
    pub fn scroll_to(&mut self, node: NodeId, options: ScrollOptions) -> bool {
        let Some(l) = self.scroller(node) else { return false };
        let smooth = match options.behavior {
            ScrollBehavior::Auto => l.style.scroll.smooth,
            ScrollBehavior::Smooth => true,
            ScrollBehavior::Instant => false,
        };
        let (px, py) = self.scroll_target(node);
        let (mx, my) = self.frame.max_scroll(node);
        let to = (options.x.unwrap_or(px).clamp(0.0, mx), options.y.unwrap_or(py).clamp(0.0, my));
        let cur = self.scroll_offset(node);
        let time = if smooth { glide_time((to.0 - cur.0).abs().max((to.1 - cur.1).abs())) } else { 0.0 };
        self.glide(node, to, time, None);
        true
    }

    /// Scroll every scroll container around `node` so that it shows,
    /// aligned as `options` says, leaving each container's `scroll-padding`
    /// free. Needs a layout (call it after an update).
    pub fn scroll_into_view(&mut self, node: NodeId, options: ScrollIntoView) {
        let Some(l) = self.frame.layout(node) else { return };
        // the node's box grown by its `scroll-margin` ([top, right, bottom,
        // left]), moved by the scrolling of the containers inside the current one
        let m = l.style.scroll.margin();
        let (mut x, mut y, w, h) = (l.rect.x - m[3], l.rect.y - m[0], (l.rect.width + m[1] + m[3]).max(0.0), (l.rect.height + m[0] + m[2]).max(0.0));
        // a sticky node (or one inside it) is where it sticks now
        let (sx, sy) = self.frame.sticky_shift(&self.ctx, &self.input.scroll, node);
        (x, y) = (x + sx, y + sy);
        let mut below = node;
        while let Some(c) = self.ctx.node(below).and_then(|n| n.parent) {
            // nothing above a fixed node scrolls it
            if self.frame.is_fixed(below) {
                return;
            }
            below = c;
            let Some(cl) = self.scroller(c) else { continue };
            let (r, pad, smooth) = (cl.rect, cl.style.scroll.padding, cl.style.scroll.smooth);
            let now = self.scroll_target(c);
            let (mx, my) = self.frame.max_scroll(c);
            // [top, right, bottom, left] padding: x uses left/right, y top/bottom
            let tx = align_to(options.inline, x - r.x, w, r.width, pad[3], pad[1], now.0).clamp(0.0, mx);
            let ty = align_to(options.block, y - r.y, h, r.height, pad[0], pad[2], now.1).clamp(0.0, my);
            let smooth = match options.behavior {
                ScrollBehavior::Auto => smooth,
                ScrollBehavior::Smooth => true,
                ScrollBehavior::Instant => false,
            };
            let off = self.scroll_offset(c);
            let time = if smooth { glide_time((tx - off.0).abs().max((ty - off.1).abs())) } else { 0.0 };
            self.glide(c, (tx, ty), time, None);
            x -= tx;
            y -= ty;
        }
    }

    // ---- the keyboard on the screen (keyboard.rs) --------------------------

    /// Scroll the containers around `node` so that it is above `top` (the
    /// keyboard's top, window coordinates), with [`crate::KEYBOARD_MARGIN`]
    /// below it: the innermost container first. A short page that cannot
    /// scroll so far gets room past the end of the container that the
    /// keyboard covers. With `timing` the scroll runs with the keyboard's
    /// slide; without it, it is a plain smooth scroll.
    pub(crate) fn scroll_above_keyboard(&mut self, node: NodeId, top: f32, timing: Option<(crate::TransitionTiming, f64)>) {
        let Some(r) = self.screen_rect(node) else { return };
        let Some(l) = self.frame.layout(node) else { return };
        let m = l.style.scroll.margin();
        let mut field_top = r.y - m[0];
        // never past the top of the window (the safe area kept free): a
        // field taller than the room keeps its top in view
        let limit = self.keyboard.target.safe_area[0];
        let mut need = (r.y + r.height + m[2].max(crate::KEYBOARD_MARGIN) - top).min(field_top - limit);
        if need <= SETTLED {
            return;
        }
        let mut moves: Vec<(NodeId, f32, f32)> = Vec::new();
        // the innermost container whose box goes under the keyboard
        let mut covered: Option<(NodeId, f32)> = None;
        let mut below = node;
        while let Some(c) = self.ctx.node(below).and_then(|n| n.parent) {
            // nothing above a fixed node scrolls it
            if self.frame.is_fixed(below) {
                break;
            }
            below = c;
            let Some(pad_top) = self.scroller(c).map(|l| l.style.scroll.padding[0]) else { continue };
            let Some(cr) = self.screen_rect(c) else { continue };
            let view_top = cr.y + pad_top;
            if covered.is_none() && cr.y + cr.height > top {
                covered = Some((c, view_top));
            }
            let (x, y) = self.scroll_target(c);
            let room = self.frame.max_scroll(c).1 - y;
            // (the field stays below the container's own top)
            let d = need.min(room).min(field_top - view_top).max(0.0);
            if d > 0.0 {
                moves.push((c, x, y + d));
                need -= d;
                field_top -= d;
            }
            if need <= SETTLED {
                break;
            }
        }
        // a short page: room past the end of the container the keyboard covers
        if need > SETTLED
            && let Some((c, view_top)) = covered
        {
            let d = need.min(field_top - view_top).max(0.0);
            if d > 0.0 {
                let had = self.frame.keyboard_room.filter(|r| r.0 == c).map_or(0.0, |r| r.1);
                self.frame.keyboard_room = Some((c, had + d));
                match moves.iter_mut().find(|m| m.0 == c) {
                    Some(m) => m.2 += d,
                    None => {
                        let (x, y) = self.scroll_target(c);
                        moves.push((c, x, y + d));
                    }
                }
            }
        }
        for (c, x, y) in moves {
            self.keyboard_glide(c, (x, y), timing);
        }
    }

    /// The keyboard went: a container with room past its end scrolls back
    /// to its real end with the keyboard's slide (the room goes with it,
    /// see [`Ui::keyboard_room_follow`]).
    pub(crate) fn keyboard_room_back(&mut self, timing: Option<(crate::TransitionTiming, f64)>) {
        let Some((c, room)) = self.frame.keyboard_room else { return };
        let end = self.frame.max_scroll(c).1 - room;
        let (x, y) = self.scroll_target(c);
        if y > end {
            self.keyboard_glide(c, (x, end), timing);
        }
    }

    /// While no keyboard shows, the room past the end of a container is as
    /// much as its scroll offset needs, so it goes as the container
    /// scrolls back (or the user scrolls up), and nothing jumps.
    pub(crate) fn keyboard_room_follow(&mut self) {
        if self.keyboard_top().is_some() {
            return;
        }
        let Some((c, room)) = self.frame.keyboard_room else { return };
        if self.frame.layout(c).is_none() {
            self.frame.keyboard_room = None;
            return;
        }
        let end = self.frame.max_scroll(c).1 - room;
        let need = (self.scroll_offset(c).1.max(self.scroll_target(c).1) - end).clamp(0.0, room);
        self.frame.keyboard_room = (need > SETTLED).then_some((c, need));
    }

    /// Scroll `node` to `to` with the keyboard's slide (`timing`, from the
    /// time the slide started), or with a plain smooth scroll without one.
    fn keyboard_glide(&mut self, node: NodeId, to: (f32, f32), timing: Option<(crate::TransitionTiming, f64)>) {
        let Some((timing, start)) = timing.filter(|_| !self.input.physics.config.reduced_motion) else {
            let cur = self.scroll_offset(node);
            let time = glide_time((to.0 - cur.0).abs().max((to.1 - cur.1).abs()));
            self.glide(node, to, time, None);
            return;
        };
        let now = self.now();
        let cur = self.scroll_offset(node);
        let p = &mut self.input.physics;
        p.motions.retain(|m| m.node != node);
        let axis = |from: f32, to: f32| if (to - from).abs() >= SETTLED { Curve::Timed { from, to, start: start.min(now), timing } } else { Curve::Still };
        let m = Motion { node, axes: [axis(cur.0, to.0), axis(cur.1, to.1)], snap: false, snap_at: now, origin: [cur.0, cur.1], bounce: [false; 2] };
        if m.curves_run() {
            p.motions.push(m);
        } else {
            self.place(node, to);
        }
    }

    // ---- input (called from input.rs) -------------------------------------

    /// A wheel or touchpad scroll at the pointer.
    pub(crate) fn scroll_input(&mut self, dx: f32, dy: f32, source: ScrollSource) {
        let Some((x, y)) = self.input.pointer else { return };
        // (a hit test of a large page costs more than the scroll itself:
        // a gesture that holds a container does it once)
        let p = &self.input.physics;
        let held = p.latched_from.filter(|&n| (p.touching || p.momentum) && p.latched.is_some_and(|l| self.scroller(l).is_some()) && self.ctx.node(n).is_some());
        let Some(start) = held.or_else(|| self.hit_test_any(x, y)) else { return };
        let source = match source {
            ScrollSource::Unknown if dx.abs().max(dy.abs()) >= UNKNOWN_NOTCH => ScrollSource::Wheel,
            ScrollSource::Unknown => ScrollSource::Touchpad,
            s => s,
        };
        // a finger scrolls only the pans the `touch-action` of the nodes under it allow
        let (dx, dy) = match source {
            ScrollSource::Touch => {
                let mut allowed = TouchAction::AUTO;
                let mut cur = Some(start);
                while let Some(n) = cur.filter(|_| allowed != TouchAction::NONE) {
                    allowed = allowed.and(self.touch_action(n));
                    cur = self.ctx.node(n).and_then(|x| x.parent);
                }
                if allowed == TouchAction::NONE {
                    return;
                }
                (if allowed.pan_x { dx } else { 0.0 }, if allowed.pan_y { dy } else { 0.0 })
            }
            _ => (dx, dy),
        };
        let now = self.now();
        if source == ScrollSource::Wheel {
            self.wheel_notch(start, dx, dy, now);
        } else {
            self.direct(start, dx, dy, now);
        }
    }

    /// A notch: glide the container to a target that adds up.
    fn wheel_notch(&mut self, start: NodeId, dx: f32, dy: f32, now: f64) {
        let Pick::Move(n) = self.pick(start, dx, dy, true) else { return };
        let (px, py) = self.scroll_target(n);
        let (mx, my) = self.frame.max_scroll(n);
        let to = ((px + dx).clamp(0.0, mx), (py + dy).clamp(0.0, my));
        let time = if self.input.physics.config.smooth_wheel { WHEEL_TIME } else { 0.0 };
        self.glide(n, to, time, Some(now + BURST_GAP));
    }

    /// A touchpad (or touch) move: follow it exactly.
    fn direct(&mut self, start: NodeId, dx: f32, dy: f32, now: f64) {
        let p = &self.input.physics;
        let gesture = p.touching || p.momentum;
        if p.momentum && p.bounced {
            return; // the momentum hit an edge: the bounce runs
        }
        let latched = p.latched.filter(|&n| gesture && self.scroller(n).is_some());
        let rubber_on = p.config.rubber_band && !p.config.reduced_motion;
        let n = match latched {
            Some(n) => n,
            None => match self.pick(start, dx, dy, false) {
                Pick::Move(n) => n,
                Pick::Edge(n) if gesture && rubber_on => n,
                _ => return,
            },
        };
        if gesture {
            if self.input.physics.latched != Some(n) {
                self.input.physics.latched_from = Some(start);
            }
            self.input.physics.latched = Some(n);
        }
        let style = self.scroller(n).unwrap().style.scroll;
        let rubber = style.overscroll.map(|o| gesture && rubber_on && o != Overscroll::None);
        let (mx, my) = self.frame.max_scroll(n);
        let (px, py) = self.scroll_offset(n);
        let origin = self.input.physics.motions.iter().find(|m| m.node == n).map_or([px, py], |m| m.origin);
        self.input.physics.motions.retain(|m| m.node != n);
        let (nx, ny) = self.follow(n, dx, dy, rubber);
        let p = &mut self.input.physics;
        if p.touching {
            p.sample(now, dx, dy);
        } else if p.momentum {
            // the system's momentum went past the edge: bounce back from here
            let speed = |d: f32| d / (1.0 / 60.0);
            let out = |v: f32, m: f32| v < 0.0 || v > m;
            if (rubber[0] && out(nx, mx)) || (rubber[1] && out(ny, my)) {
                p.bounced = true;
                self.release(n, (speed(dx), speed(dy)), false);
            } else if out(nx, mx) || out(ny, my) {
                p.bounced = true;
            }
        } else {
            // no phases (a precise wheel, Windows, X11): snap after the burst
            self.rehover();
            if style.snap_x || style.snap_y {
                self.input.physics.motions.push(Motion { node: n, axes: [Curve::Still; 2], snap: true, snap_at: now + BURST_GAP, origin, bounce: [false; 2] });
            }
        }
    }

    /// Fingers touched or left the touchpad, or the system's momentum
    /// started or ended.
    pub(crate) fn scroll_phase(&mut self, phase: ScrollPhase) {
        let now = self.now();
        let p = &mut self.input.physics;
        match phase {
            ScrollPhase::Began => {
                // a touch stops what moves (a rubber band stays where it is: the finger holds it)
                p.touching = true;
                p.momentum = false;
                p.latched = None;
                p.latched_from = None;
                p.samples.clear();
                p.motions.clear();
            }
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                p.touching = false;
                let speed = if phase == ScrollPhase::Ended { velocity(&p.samples, now) } else { (0.0, 0.0) };
                p.samples.clear();
                if let Some(n) = p.latched.filter(|&n| self.scroller(n).is_some()) {
                    self.release(n, speed, true);
                }
            }
            ScrollPhase::MomentumBegan => {
                // the system flings: ours stops
                p.momentum = true;
                p.bounced = false;
                if let Some(n) = p.latched {
                    p.motions.retain(|m| m.node != n);
                }
            }
            ScrollPhase::MomentumEnded => {
                p.momentum = false;
                let bounced = std::mem::take(&mut p.bounced);
                if let Some(n) = p.latched.take().filter(|&n| self.scroller(n).is_some())
                    && !bounced
                {
                    self.release(n, (0.0, 0.0), false);
                }
            }
        }
    }

    /// Keys that scroll the scroll container around `from`: arrows, Page
    /// Up/Down, Space, Home and End. Returns false when nothing scrolls.
    pub(crate) fn scroll_key(&mut self, from: NodeId, key: &Key, mods: Modifiers) -> bool {
        enum Step {
            By(f32),
            Start,
            End,
        }
        let (axis, step) = match key {
            Key::Up => (1, Step::By(-KEY_STEP)),
            Key::Down => (1, Step::By(KEY_STEP)),
            Key::Left => (0, Step::By(-KEY_STEP)),
            Key::Right => (0, Step::By(KEY_STEP)),
            Key::PageUp => (1, Step::By(-1.0)),
            Key::PageDown => (1, Step::By(1.0)),
            Key::Char(' ') if !mods.ctrl && !mods.alt => (1, Step::By(if mods.shift { -1.0 } else { 1.0 })),
            Key::Home => (1, Step::Start),
            Key::End => (1, Step::End),
            _ => return false,
        };
        let pages = matches!(key, Key::PageUp | Key::PageDown | Key::Char(' '));
        // the nearest scroll container that can scroll on this axis
        let mut cur = Some(from);
        let n = loop {
            let Some(c) = cur else { return false };
            if self.scroller(c).is_some() && [self.frame.max_scroll(c).0, self.frame.max_scroll(c).1][axis] > 0.0 {
                break c;
            }
            cur = self.ctx.node(c).and_then(|x| x.parent);
        };
        let l = self.scroller(n).unwrap();
        let (view, style) = ([l.rect.width, l.rect.height][axis], l.style.scroll);
        let max = [self.frame.max_scroll(n).0, self.frame.max_scroll(n).1];
        let now = self.scroll_offset(n);
        let target = self.scroll_target(n);
        let (pos, aim) = ([now.0, now.1], [target.0, target.1]);
        let mut to = aim;
        to[axis] = match step {
            // a page keeps a little of the old view in sight
            Step::By(d) if pages => aim[axis] + d * view * 0.875,
            Step::By(d) => aim[axis] + d,
            Step::Start => 0.0,
            Step::End => max[axis],
        }
        .clamp(0.0, max[axis]);
        // in a snapping container the key goes to the next snap place that way
        if [style.snap_x, style.snap_y][axis]
            && let Some(s) = self.snap_point(n, to, Some(aim))
        {
            to[axis] = s[axis];
        }
        let time = glide_time((to[axis] - pos[axis]).abs());
        self.glide(n, (to[0], to[1]), time, None);
        true
    }

    /// The primary button went down on `hit`. When a container with
    /// `scroll-drag: mouse` is above it (any scroll container for a finger
    /// or a pen), remember the press: a move past [`Ui::drag_slop`] drags
    /// that container. A press on such a container that still moves (a
    /// fling, a snap) stops it and holds it: see [`MouseDrag::caught`].
    pub(crate) fn drag_scroll_press(&mut self, hit: Option<NodeId>, x: f32, y: f32) {
        self.input.physics.mouse = None;
        let Some(start) = hit else { return };
        let mut found = false;
        let mut moving = None;
        for (n, _) in self.drag_scrollers(start) {
            found = true;
            if self.input.physics.motions.iter().any(|m| m.node == n) {
                moving = Some(n);
                break;
            }
        }
        if found {
            self.input.physics.mouse = Some(MouseDrag { start, press: (x, y), last: (x, y), node: None, caught: moving, may: TouchAction::AUTO });
        }
        if let Some(n) = moving {
            self.drag_scroll_begin(n);
        }
    }

    /// True after a press that may become a drag scroll: plain text under
    /// it is then not selected.
    pub(crate) fn drag_scroll_armed(&self) -> bool {
        self.input.physics.mouse.is_some()
    }

    /// True while a mouse drag moves a container.
    pub(crate) fn drag_scrolling(&self) -> bool {
        self.input.physics.mouse.is_some_and(|d| d.node.is_some())
    }

    /// True while a drag moves a container, or the press holds one that
    /// it stopped: the press is not a click, and nothing looks pressed.
    pub(crate) fn drag_scroll_holds(&self) -> bool {
        self.input.physics.mouse.is_some_and(|d| d.node.or(d.caught).is_some())
    }

    /// The container a running drag scroll moves.
    pub(crate) fn drag_scroll_node(&self) -> Option<NodeId> {
        self.input.physics.mouse.and_then(|d| d.node)
    }

    /// The pointer moved with the button down. True when a drag scroll
    /// runs: the content follows the pointer.
    pub(crate) fn drag_scroll_move(&mut self, x: f32, y: f32) -> bool {
        let Some(mut d) = self.input.physics.mouse else { return false };
        let n = match d.node {
            Some(n) => n,
            None => {
                let (dx, dy) = (x - d.press.0, y - d.press.1);
                let slop = self.drag_slop();
                // a container that the press stopped follows at once, when
                // the move goes along an axis that it may and can scroll
                let again = d.caught.filter(|&c| (dx, dy) != (0.0, 0.0) && self.holds_drag(c, d.start, dx, dy) && self.pan_claimant(dx, dy).is_none());
                if again.is_none() && dx.hypot(dy) < slop {
                    return false;
                }
                // a recognizer of the press took the pointer (gesture.rs),
                // or the app gave it to a node (`Ui::set_pointer_capture`)
                // (a press that stopped a container keeps it to the end:
                // its release is not a click)
                if again.is_none() && (self.gesture_has_pointer() || self.input.capture.is_some()) {
                    if d.caught.is_none() {
                        self.input.physics.mouse = None;
                    }
                    return false;
                }
                // the drag goes up the tree to the first one that takes it
                // (scroll chaining): a container that can scroll this way,
                // or a pan recognizer around the containers that cannot
                let owner = match again {
                    Some(c) => Some(DragOwner::Scroll(c)),
                    None => self.drag_owner(d.start, dx, dy, self.pan_candidate(dx, dy)),
                };
                match owner {
                    Some(DragOwner::Scroll(n)) => {
                        if let Some(c) = d.caught.take().filter(|&c| c != n) {
                            self.release(c, (0.0, 0.0), true);
                        }
                        // a finger does not scroll the way it went to
                        // pass the slop (as in a browser): the content
                        // does not jump when the drag starts
                        let finger = self.input.press_kind != crate::PointerKind::Mouse;
                        if again.is_none() && finger {
                            let k = slop / dx.hypot(dy).max(slop);
                            d.last = (d.press.0 + dx * k, d.press.1 + dy * k);
                        }
                        // the drag moves the container only along the axes
                        // that `touch-action` allows (`pan-y`: up and down)
                        d.may = self.drag_scrollers(d.start).iter().find(|s| s.0 == n).map_or(TouchAction::AUTO, |s| s.1);
                        // the axis lock of a finger, as in a browser: a drag
                        // that starts mostly along one axis stays on it, so
                        // a page that is pulled up does not drift sideways
                        if finger {
                            if dy.abs() >= AXIS_LOCK * dx.abs() {
                                d.may.pan_x = false;
                            } else if dx.abs() >= AXIS_LOCK * dy.abs() {
                                d.may.pan_y = false;
                            }
                        }
                        self.drag_scroll_begin(n);
                        n
                    }
                    // the recognizer takes it once its threshold is passed
                    Some(DragOwner::Pan) => return false,
                    None => {
                        if d.caught.is_none() {
                            self.input.physics.mouse = None;
                        }
                        return false;
                    }
                }
            }
        };
        let Some(style) = self.scroller(n).map(|l| l.style.scroll) else {
            self.input.physics.mouse = None;
            return false;
        };
        let config = self.input.physics.config;
        let rubber = style.overscroll.map(|o| config.rubber_band && !config.reduced_motion && o != Overscroll::None);
        // the content moves with the pointer: the view moves the other way
        let (dx, dy) = (if d.may.pan_x { d.last.0 - x } else { 0.0 }, if d.may.pan_y { d.last.1 - y } else { 0.0 });
        self.follow(n, dx, dy, rubber);
        d.last = (x, y);
        d.node = Some(n);
        let now = self.now();
        let p = &mut self.input.physics;
        p.mouse = Some(d);
        p.sample(now, dx, dy);
        true
    }

    /// The container `c`, stopped by the press on `start`, takes a move
    /// by (dx, dy) of that press: it may take this pan (`touch-action`,
    /// no recognizer or widget inside it claims it) and it has a range
    /// on the main axis of the move.
    fn holds_drag(&self, c: NodeId, start: NodeId, dx: f32, dy: f32) -> bool {
        let (mx, my) = self.frame.max_scroll(c);
        let range = if dy.abs() > dx.abs() { my } else { mx };
        range > 0.0 && self.drag_scrollers(start).iter().any(|&(n, may)| n == c && may.allows(dx, dy))
    }

    /// The button went up (`fling`) or the press was cancelled. True when
    /// a drag scroll ran, or the press stopped a container that moved:
    /// then the release is not a click. The container flings on with the
    /// speed of the last moves, springs back from a rubber band, or snaps.
    pub(crate) fn drag_scroll_release(&mut self, fling: bool) -> bool {
        let Some(d) = self.input.physics.mouse.take() else { return false };
        let Some(n) = d.node.or(d.caught) else { return false };
        let now = self.now();
        let p = &mut self.input.physics;
        let speed = if fling && d.node.is_some() { velocity(&p.samples, now) } else { (0.0, 0.0) };
        p.samples.clear();
        self.release(n, speed, true);
        true
    }

    /// A drag (or the press that stops it) takes `node`: what moved it
    /// by itself stops.
    fn drag_scroll_begin(&mut self, node: NodeId) {
        let p = &mut self.input.physics;
        p.motions.retain(|m| m.node != node);
        p.samples.clear();
    }

    /// The containers with `scroll-drag: mouse` at or above `start`,
    /// innermost first, each with the pans it may take: those that the
    /// `touch-action` of every node from `start` up to it allows, and that
    /// no node inside it takes for itself (a pan recognizer, a native
    /// widget: `drag_claim` in gesture.rs). The walk stops at a node that
    /// takes every drag (a text field, `on-drag`). Containers that may
    /// take no pan are left out.
    fn drag_scrollers(&self, start: NodeId) -> Vec<(NodeId, TouchAction)> {
        let mut out = Vec::new();
        let (mut allowed, mut claimed) = (TouchAction::AUTO, TouchAction::NONE);
        // a finger or a pen drags every scroll container, the mouse only `scroll-drag: mouse` ones
        let touch = self.input.press_kind != crate::PointerKind::Mouse;
        let mut cur = Some(start);
        while let Some(n) = cur {
            if self.takes_every_drag(n) {
                break;
            }
            allowed = allowed.and(self.touch_action(n));
            if self.scroller(n).is_some_and(|l| touch || l.style.scroll.mouse_drag) {
                let may = TouchAction { pan_x: allowed.pan_x && !claimed.pan_x, pan_y: allowed.pan_y && !claimed.pan_y };
                if may != TouchAction::NONE {
                    out.push((n, may));
                }
            }
            claimed = claimed.or(self.drag_claim(n));
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        out
    }

    /// Who takes a drag from `start` by (dx, dy) (pointer moves), as
    /// browsers chain a scroll: the walk goes up from `start`. A container
    /// that may take this pan (`touch-action`) and can scroll in the drag's
    /// direction takes it. One at its edge that way passes it on, unless its
    /// `overscroll-behavior` on that axis is `contain` or `none`: then it
    /// keeps it for its rubber band. `pan` is the innermost pan recognizer
    /// that may take the drag: it takes it when the walk reaches it first.
    /// When nothing takes it, the innermost container that may take this
    /// pan does (its rubber band). A recognizer that claims the drag
    /// (`gesture-claim`: the page's `preventDefault`) takes it before
    /// every container.
    pub(crate) fn drag_owner(&self, start: NodeId, dx: f32, dy: f32, pan: Option<NodeId>) -> Option<DragOwner> {
        if pan.is_some() && self.pan_claimant(dx, dy).is_some() {
            return Some(DragOwner::Pan);
        }
        let tree = self.ctx.tree();
        let vertical = dy.abs() > dx.abs();
        let mut edge = None;
        for (s, may) in self.drag_scrollers(start) {
            if pan.is_some_and(|m| tree.is_ancestor(s, m)) {
                return Some(DragOwner::Pan);
            }
            if !may.allows(dx, dy) {
                continue;
            }
            // (the content follows the pointer: the view moves the other way)
            if self.can_scroll_toward(s, -dx, -dy) {
                return Some(DragOwner::Scroll(s));
            }
            let first = *edge.get_or_insert(s);
            let (mx, my) = self.frame.max_scroll(s);
            let ranged = if vertical { my > 0.0 } else { mx > 0.0 };
            let o = self.scroller(s).map_or(Overscroll::Auto, |l| l.style.scroll.overscroll[usize::from(vertical)]);
            if ranged && o != Overscroll::Auto {
                return Some(DragOwner::Scroll(first)); // no chaining past this container
            }
        }
        match pan {
            Some(_) => Some(DragOwner::Pan),
            None => edge.map(DragOwner::Scroll),
        }
    }

    /// `node` can scroll by (dx, dy) (a scroll delta) along the main axis
    /// of the move: it is not at its edge that way.
    fn can_scroll_toward(&self, node: NodeId, dx: f32, dy: f32) -> bool {
        let (mx, my) = self.frame.max_scroll(node);
        let (x, y) = self.scroll_offset(node);
        let (d, at, max) = if dy.abs() > dx.abs() { (dy, y, my) } else { (dx, x, mx) };
        (d > 0.0 && at < max - 0.01) || (d < 0.0 && at > 0.01)
    }

    /// Who takes the drag of the running press by (dx, dy) when the
    /// recognizer `pan` wants it. `None`: no container under the press.
    pub(crate) fn press_drag_owner(&self, dx: f32, dy: f32, pan: NodeId) -> Option<DragOwner> {
        let d = self.input.physics.mouse?;
        self.drag_owner(d.start, dx, dy, Some(pan))
    }

    // ---- frames -----------------------------------------------------------

    /// Move what moves to where it is at `now`. Called at the start of each update.
    pub(crate) fn scroll_tick(&mut self) {
        self.bar_tick(); // a held scroll bar track pages on (scrollbar.rs)
        if self.input.physics.motions.is_empty() {
            return;
        }
        rf_trace::zone!("ui.scroll");
        let now = self.now();
        let mut motions = std::mem::take(&mut self.input.physics.motions);
        let before = motions.len();
        motions.retain_mut(|m| self.step(m, now));
        // (stepping may have started motions: snaps)
        motions.append(&mut self.input.physics.motions);
        let ended = motions.len() < before;
        self.input.physics.motions = motions;
        if ended {
            self.rehover();
        }
    }

    /// After a layout: every scroll offset in [0, max] of its container,
    /// as in a browser when the content gets shorter or the box larger
    /// (a page that switches to a short one goes up to the new end, and
    /// its fixed boxes take presses where they show). A glide, a fling or
    /// a snap that is past the new end stops at it; a bounce back to an
    /// edge that is still there goes on, and so does a container that a
    /// finger or the mouse holds (it may be pulled past an edge).
    pub(crate) fn clamp_scroll_offsets(&mut self) {
        if self.input.scroll.is_empty() {
            return;
        }
        let p = &self.input.physics;
        let held = |n: NodeId| (p.latched == Some(n) && (p.touching || p.momentum)) || p.mouse.and_then(|d| d.node.or(d.caught)) == Some(n);
        let mut fix = Vec::new();
        for (&n, &(x, y)) in &self.input.scroll {
            // (a node with no layout now, one not shown, keeps its offset)
            if self.frame.layout(n).is_none() || held(n) {
                continue;
            }
            let (mx, my) = self.frame.max_scroll(n);
            let motion = p.motions.iter().find(|m| m.node == n);
            let mut to = [x, y];
            let mut stop = [false; 2];
            for (i, max) in [mx, my].into_iter().enumerate() {
                if (0.0..=max).contains(&to[i]) {
                    continue;
                }
                let bounce = motion.is_some_and(|m| matches!(m.axes[i], Curve::Spring { .. }) && m.axes[i].rest().is_some_and(|r| (0.0..=max + SETTLED).contains(&r)));
                if !bounce {
                    to[i] = to[i].clamp(0.0, max);
                    stop[i] = motion.is_some();
                }
            }
            if to != [x, y] {
                fix.push((n, (to[0], to[1]), stop));
            }
        }
        for (n, to, stop) in fix {
            if let Some(m) = self.input.physics.motions.iter_mut().find(|m| m.node == n) {
                for (axis, stop) in m.axes.iter_mut().zip(stop) {
                    if stop {
                        *axis = Curve::Still;
                    }
                }
            }
            self.place(n, to);
        }
    }

    /// One motion at `now`. False when it has ended.
    fn step(&mut self, m: &mut Motion, now: f64) -> bool {
        if self.scroller(m.node).is_none() {
            return false;
        }
        let (mx, my) = self.frame.max_scroll(m.node);
        let max = [mx, my];
        let view = self.scroller(m.node).map_or([0.0; 2], |l| [l.rect.width, l.rect.height]);
        let (cx, cy) = self.scroll_offset(m.node);
        let mut pos = [cx, cy];
        let mut moving = false;
        for i in 0..2 {
            let Some((mut p, speed, done)) = m.axes[i].at(now) else { continue };
            if matches!(m.axes[i], Curve::Fling { .. }) && !(0.0..=max[i]).contains(&p) {
                // a fling left the content: bounce, or stop at the edge
                let edge = p.clamp(0.0, max[i]);
                if m.bounce[i] {
                    // the band stretches no further than it would by hand
                    let limit = view[i] * RUBBER_LIMIT;
                    p = p.clamp(-limit, max[i] + limit);
                    let fast = limit * SPRING * std::f32::consts::E;
                    m.axes[i] = Curve::spring(edge, p, speed.clamp(-fast, fast), now);
                    moving = true;
                } else {
                    p = edge;
                    m.axes[i] = Curve::Still;
                }
            } else if done {
                m.axes[i] = Curve::Still;
            } else {
                moving = true;
            }
            pos[i] = p;
        }
        self.place(m.node, (pos[0], pos[1]));
        if moving {
            return true;
        }
        if !m.snap {
            return false;
        }
        if now < m.snap_at {
            return true; // the burst may go on
        }
        m.snap = false;
        let Some(to) = self.snap_point(m.node, pos, Some(m.origin)) else { return false };
        if (to[0] - pos[0]).abs() < SETTLED && (to[1] - pos[1]).abs() < SETTLED {
            return false;
        }
        if self.input.physics.config.reduced_motion {
            self.place(m.node, (to[0], to[1]));
            return false;
        }
        m.axes = [0, 1].map(|i| if (to[i] - pos[i]).abs() < SETTLED { Curve::Still } else { Curve::spring(to[i], pos[i], 0.0, now) });
        true
    }

    /// Jump every motion to where it rests (reduced motion turned on).
    fn finish_motions(&mut self) {
        let rests: Vec<_> = self.input.physics.motions.iter().map(|m| (m.node, self.scroll_target(m.node))).collect();
        self.input.physics.motions.clear();
        for (node, rest) in rests {
            if self.scroller(node).is_some() {
                self.place(node, rest);
            }
        }
    }

    // ---- helpers ----------------------------------------------------------

    /// The layout of `node` when it is a scroll container.
    pub(crate) fn scroller(&self, node: NodeId) -> Option<&crate::NodeLayout> {
        self.frame.layout(node).filter(|l| l.style.layout.overflow == rf_layout::Overflow::Scroll)
    }

    /// Set a scroll offset as it is (it may be past an edge: the rubber band).
    fn place(&mut self, node: NodeId, pos: (f32, f32)) {
        if self.input.scroll.insert(node, pos) != Some(pos) {
            // only a new display list: no style, no layout
            self.frame.scrolled(&self.ctx, node);
        }
    }

    /// A direct move (touchpad, touch, mouse drag) of `node` by (dx, dy):
    /// clamped to the content, or with `rubber` pulled past the edge.
    /// Returns the new offset.
    fn follow(&mut self, node: NodeId, dx: f32, dy: f32, rubber: [bool; 2]) -> (f32, f32) {
        let view = self.scroller(node).map_or((0.0, 0.0), |l| (l.rect.width, l.rect.height));
        let (mx, my) = self.frame.max_scroll(node);
        let (px, py) = self.scroll_offset(node);
        let to = (pull(px, dx, mx, (rubber[0] && mx > 0.0).then_some(view.0)), pull(py, dy, my, (rubber[1] && my > 0.0).then_some(view.1)));
        self.place(node, to);
        to
    }

    /// The pointer may be over another node after a scroll (not while a
    /// node holds the pointer: then the hover stays).
    fn rehover(&mut self) {
        if let Some((x, y)) = self.input.pointer {
            let hit = self.hover_target(self.hit_test(x, y));
            self.set_hovered(hit);
            self.bar_hover(hit, x, y); // the thumb may have moved under it
        }
    }

    /// A scroll bar's thumb drag: `node` shows `pos` at once, and what
    /// moved it by itself stops.
    pub(crate) fn scroll_hold(&mut self, node: NodeId, pos: (f32, f32)) {
        self.input.physics.motions.retain(|m| m.node != node);
        self.place(node, pos);
    }

    /// Move the scroll offset of `node` and what moves it by (dx, dy): the
    /// content moved under the view (scroll anchoring of virtual lists).
    pub(crate) fn scroll_shift(&mut self, node: NodeId, dx: f32, dy: f32) {
        let (x, y) = self.scroll_offset(node);
        for m in self.input.physics.motions.iter_mut().filter(|m| m.node == node) {
            m.axes[0].shift(dx);
            m.axes[1].shift(dy);
            m.origin = [m.origin[0] + dx, m.origin[1] + dy];
        }
        self.place(node, ((x + dx).max(0.0), (y + dy).max(0.0)));
    }

    /// Let the motion of `node` along one axis (`x`, else y) come to rest
    /// at `to` instead. False when nothing moves `node` along it.
    pub(crate) fn scroll_retarget(&mut self, node: NodeId, x: bool, to: f32) -> bool {
        let axis = usize::from(!x);
        match self.input.physics.motions.iter_mut().find(|m| m.node == node && m.axes[axis] != Curve::Still) {
            Some(m) => {
                m.axes[axis].retarget(to);
                true
            }
            None => false,
        }
    }

    /// True while `node` moves by itself or under the fingers.
    pub(crate) fn scroll_moving(&self, node: NodeId) -> bool {
        let p = &self.input.physics;
        p.touching || p.momentum || p.motions.iter().any(|m| m.node == node && m.curves_run())
    }

    /// A scroll bar let go of `node`: a snapping container snaps.
    pub(crate) fn scroll_settle(&mut self, node: NodeId) {
        self.release(node, (0.0, 0.0), false);
    }

    /// Glide `node` to `to` in `time` seconds (a jump for 0 or with reduced
    /// motion). `snap_at`: snap when the glide ends, not before this time.
    fn glide(&mut self, node: NodeId, to: (f32, f32), time: f64, snap_at: Option<f64>) {
        let now = self.now();
        let time = if self.input.physics.config.reduced_motion { 0.0 } else { time };
        let snaps = self.scroller(node).is_some_and(|l| l.style.scroll.snap_x || l.style.scroll.snap_y);
        let shown = self.scroll_offset(node);
        let p = &mut self.input.physics;
        // A motion that runs goes on from where it is now (not from where
        // the last frame showed it: that would stop the view for a frame at
        // each notch) and at the speed it has. A burst keeps the place where
        // it started, for the snap direction.
        let old = p.motions.iter().find(|m| m.node == node);
        let now_at = [0, 1].map(|i| old.and_then(|m| m.axes[i].at(now)));
        let cur = (now_at[0].map_or(shown.0, |a| a.0), now_at[1].map_or(shown.1, |a| a.0));
        let speed = now_at.map(|a| a.map_or(0.0, |a| a.1));
        let origin = old.map_or([cur.0, cur.1], |m| m.origin);
        p.motions.retain(|m| m.node != node);
        let curve = |from: f32, to: f32, speed: f32| if time > 0.0 && (to - from).abs() >= SETTLED { Curve::glide_on(from, to, speed, now, time) } else { Curve::Still };
        let axes = [curve(cur.0, to.0, speed[0]), curve(cur.1, to.1, speed[1])];
        let m = Motion { node, axes, snap: snaps && snap_at.is_some(), snap_at: snap_at.unwrap_or(now), origin, bounce: [false; 2] };
        if !m.curves_run() {
            self.place(node, to);
            self.rehover();
        }
        if m.curves_run() || m.snap {
            self.input.physics.motions.push(m);
        }
    }

    /// The fingers (or the system's momentum) left `node` moving at `speed`
    /// (px/s): spring back from a rubber band, fling, or snap.
    fn release(&mut self, node: NodeId, speed: (f32, f32), fling: bool) {
        let now = self.now();
        let Some(l) = self.scroller(node) else { return };
        let (style, view): (ScrollStyle, _) = (l.style.scroll, [l.rect.width, l.rect.height]);
        let config = self.input.physics.config;
        let (mx, my) = self.frame.max_scroll(node);
        let (cx, cy) = self.scroll_offset(node);
        let (max, pos, speed) = ([mx, my], [cx, cy], [speed.0, speed.1]);
        let mut axes = [Curve::Still; 2];
        for i in 0..2 {
            let edge = pos[i].clamp(0.0, max[i]);
            axes[i] = if pos[i] != edge {
                // (the band stretches no further than it would by hand)
                let fast = view[i] * RUBBER_LIMIT * SPRING * std::f32::consts::E;
                Curve::spring(edge, pos[i], if fling { 0.0 } else { speed[i].clamp(-fast, fast) }, now)
            } else if fling && !config.reduced_motion && speed[i].abs() >= MIN_FLING && max[i] > 0.0 {
                Curve::fling(pos[i], speed[i], now)
            } else {
                Curve::Still
            };
        }
        // a fling in a snapping container ends on the snap place nearest to where it would stop
        if style.snap_x || style.snap_y {
            let aim = [0, 1].map(|i| axes[i].rest().unwrap_or(pos[i]).clamp(0.0, max[i]));
            if let Some(s) = self.snap_point(node, aim, Some(pos)) {
                for i in 0..2 {
                    if let Curve::Fling { .. } = axes[i] {
                        axes[i] = Curve::Fling { to: s[i], speed: (s[i] - pos[i]) / FLING_TAU as f32, start: now };
                    }
                }
            }
        }
        let bounce = style.overscroll.map(|o| config.rubber_band && o != Overscroll::None);
        let mut m = Motion { node, axes, snap: style.snap_x || style.snap_y, snap_at: now, origin: pos, bounce };
        if config.reduced_motion {
            // jump to where it would rest
            let rest = [0, 1].map(|i| m.axes[i].rest().unwrap_or(pos[i]).clamp(0.0, max[i]));
            m.axes = [Curve::Still; 2];
            self.place(node, (rest[0], rest[1]));
        }
        self.input.physics.motions.retain(|x| x.node != node);
        if m.curves_run() || m.snap {
            self.input.physics.motions.push(m);
        } else {
            self.rehover();
        }
    }

    /// Walk up from `start` to the scroll container that takes a scroll of
    /// (dx, dy). `planned`: judge by where running glides will rest.
    /// `overscroll-behavior: contain` and `none` stop the walk.
    fn pick(&self, start: NodeId, dx: f32, dy: f32, planned: bool) -> Pick {
        let mut edge = None;
        let mut cur = Some(start);
        while let Some(n) = cur {
            cur = self.ctx.node(n).and_then(|x| x.parent);
            let Some(l) = self.scroller(n) else { continue };
            let (mx, my) = self.frame.max_scroll(n);
            let (sx, sy) = if planned { self.scroll_target(n) } else { self.scroll_offset(n) };
            let can = (dy > 0.0 && sy < my - 0.01) || (dy < 0.0 && sy > 0.01) || (dx > 0.0 && sx < mx - 0.01) || (dx < 0.0 && sx > 0.01);
            if can {
                return Pick::Move(n);
            }
            let ranged = (dy != 0.0 && my > 0.0) || (dx != 0.0 && mx > 0.0);
            if ranged && edge.is_none() {
                edge = Some(n);
            }
            // (each axis of the move asks the behavior of its own axis)
            let o = l.style.scroll.overscroll;
            if (dx != 0.0 && o[0] != Overscroll::Auto) || (dy != 0.0 && o[1] != Overscroll::Auto) {
                break; // no chaining past this container
            }
        }
        edge.map_or(Pick::None, Pick::Edge)
    }

    /// The snap place of `node` (a container with `scroll-snap-type`)
    /// nearest to `aim`, per snapping axis. With `from`, an axis that moved
    /// (aim differs from from) only takes places in that direction.
    /// `proximity` drops places further than [`PROXIMITY`] of the view. None:
    /// no snapping, or no place.
    fn snap_point(&self, node: NodeId, aim: [f32; 2], from: Option<[f32; 2]>) -> Option<[f32; 2]> {
        let l = self.scroller(node)?;
        let (r, s) = (l.rect, l.style.scroll);
        let snaps = [s.snap_x, s.snap_y];
        if !snaps[0] && !snaps[1] {
            return None;
        }
        let (mx, my) = self.frame.max_scroll(node);
        let max = [mx, my];
        let view = [r.width, r.height];
        // the snapport: the view less scroll-padding ([top, right, bottom, left])
        let pad_start = [s.padding[3], s.padding[0]];
        let pad_end = [s.padding[1], s.padding[2]];
        let mut best: [Option<f32>; 2] = [None, None];
        // the nearest `scroll-snap-stop: always` place passed on the way
        let mut stop: [Option<f32>; 2] = [None, None];
        let mut stack: Vec<NodeId> = self.ctx.node(node)?.children.iter().rev().copied().collect();
        while let Some(c) = stack.pop() {
            let Some(cl) = self.frame.layout(c) else { continue };
            let align = cl.style.scroll.snap_align;
            // the snap area: the box grown by `scroll-margin` [top, right, bottom, left]
            let m = if align == (SnapAlign::None, SnapAlign::None) { [0.0; 4] } else { cl.style.scroll.margin() };
            for i in 0..2 {
                // block is vertical (y), inline horizontal (x)
                let a = if i == 1 { align.0 } else { align.1 };
                if !snaps[i] || a == SnapAlign::None {
                    continue;
                }
                let (start, len) = if i == 1 { (cl.rect.y - r.y - m[0], cl.rect.height + m[0] + m[2]) } else { (cl.rect.x - r.x - m[3], cl.rect.width + m[1] + m[3]) };
                let port = (view[i] - pad_start[i] - pad_end[i]).max(0.0);
                let place = match a {
                    SnapAlign::Start => start - pad_start[i],
                    SnapAlign::End => start + len - pad_start[i] - port,
                    SnapAlign::Center => start + len / 2.0 - pad_start[i] - port / 2.0,
                    SnapAlign::None => unreachable!(),
                }
                .clamp(0.0, max[i]);
                if let Some(f) = from
                    && (aim[i] - f[i]).abs() >= SETTLED
                {
                    let dir = (aim[i] - f[i]).signum();
                    if (place - f[i]) * dir < SETTLED {
                        continue; // behind the direction of the move
                    }
                    // `scroll-snap-stop: always`: a move does not pass it
                    if cl.style.scroll.snap_stop && (aim[i] - place) * dir > SETTLED && stop[i].is_none_or(|s| (place - s) * dir < 0.0) {
                        stop[i] = Some(place);
                    }
                }
                if best[i].is_none_or(|b| (place - aim[i]).abs() < (b - aim[i]).abs()) {
                    best[i] = Some(place);
                }
            }
            // items of a scroll container inside snap to that one
            if cl.style.layout.overflow != rf_layout::Overflow::Scroll
                && let Some(n) = self.ctx.node(c)
            {
                stack.extend(n.children.iter().rev().copied());
            }
        }
        for i in 0..2 {
            if stop[i].is_some() {
                best[i] = stop[i];
            }
        }
        let mut out = aim;
        let mut any = false;
        for i in 0..2 {
            if let Some(b) = best[i]
                && (s.snap_mandatory || stop[i].is_some() || (b - aim[i]).abs() <= view[i] * PROXIMITY)
            {
                out[i] = b;
                any = true;
            }
        }
        any.then_some(out)
    }
}

/// Where `align` puts an item at `start` (length `len`) in a view of
/// `view` px with padding at both ends, scrolled to `now` now.
fn align_to(align: ScrollAlign, start: f32, len: f32, view: f32, pad_start: f32, pad_end: f32, now: f32) -> f32 {
    let port = (view - pad_start - pad_end).max(0.0);
    let at_start = start - pad_start;
    let at_end = start + len - pad_start - port;
    match align {
        ScrollAlign::Start => at_start,
        ScrollAlign::End => at_end,
        ScrollAlign::Center => start + len / 2.0 - pad_start - port / 2.0,
        // already showing: stay; too big for the view: its start
        ScrollAlign::Nearest if now <= at_start && now >= at_end => now,
        ScrollAlign::Nearest if len > port || now > at_start => at_start,
        ScrollAlign::Nearest => at_end,
    }
}

/// The speed (px/s) of the touchpad (or mouse drag) moves of the last [`SAMPLE_TIME`] before `now`.
pub(crate) fn velocity(samples: &VecDeque<(f64, f32, f32)>, now: f64) -> (f32, f32) {
    let recent: Vec<_> = samples.iter().filter(|s| now - s.0 <= SAMPLE_TIME).collect();
    let (Some(first), Some(last)) = (recent.first(), recent.last()) else { return (0.0, 0.0) };
    // each move happened over the time since the one before it, so the
    // first move's own time is not known: leave it out
    let span = (last.0 - first.0) as f32;
    if recent.len() < 2 || span <= 0.0 {
        return (0.0, 0.0);
    }
    let (dx, dy) = recent[1..].iter().fold((0.0, 0.0), |a, s| (a.0 + s.1, a.1 + s.2));
    (dx / span, dy / span)
}
