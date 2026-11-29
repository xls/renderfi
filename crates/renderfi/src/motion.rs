//! Motion values: one number of a node (its x or y offset, scale, turn or
//! opacity) that moves by a spring, a decay or a snap, or jumps.
//!
//! [`Ui::set_motion`] starts a motion; [`Ui::motion_value`] reads the value.
//! The values of a node are its *pose*: drawn on top of its CSS transform
//! and opacity, around the middle of its box. A pose changes no style and
//! no layout: a frame of motion only makes a new display list, in which
//! the node's kept picture moves (frame.rs `poses`). Hit tests and
//! `node_to_screen` follow the pose, so a card that is dragged away is
//! also hit where it is drawn.
//!
//! A motion runs on the UI clock (`Ui::now`): the curves are functions of
//! time, so the result does not depend on the frame rate, and tests set
//! the time instead of waiting. While a motion runs, `Ui::is_animating` is
//! true; when none runs, the motions cost nothing per frame. When the user
//! asked for less motion, every motion jumps to where it would rest.
//!
//! [`Curve`] is the math on its own, for code that moves something else
//! (a native widget).

use crate::{Action, Error, NodeId, Ui};
use rf_core::Value;
use rf_util::FastMap;
use std::sync::Arc;

/// How a motion moves its value ([`MotionInfo::kind`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionKind {
    /// Jump to `to` now (a finger that drags). A running motion stops.
    #[default]
    Set,
    /// A spring to `to`, starting at the speed `velocity`.
    Spring,
    /// Slow down from the speed `velocity`, and rest where it stops (a fling).
    Decay,
    /// A fling that comes to rest on one of `points`: the one nearest to
    /// where a plain decay would rest, reached by a spring.
    Snap,
}

/// Which value of a node a motion drives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionChannel {
    /// Move right by this many logical pixels.
    #[default]
    TranslateX,
    /// Move down.
    TranslateY,
    /// Scale around the middle of the box (1: no change).
    Scale,
    /// Turn around the middle of the box, degrees clockwise.
    Rotate,
    /// Multiply the opacity (1: no change).
    Opacity,
}

impl MotionChannel {
    pub const ALL: [MotionChannel; 5] = [MotionChannel::TranslateX, MotionChannel::TranslateY, MotionChannel::Scale, MotionChannel::Rotate, MotionChannel::Opacity];

    /// The value when nothing moves it.
    pub fn rest(self) -> f32 {
        match self {
            MotionChannel::Scale | MotionChannel::Opacity => 1.0,
            _ => 0.0,
        }
    }

    /// Close enough to the goal to stop: a tenth of a pixel or degree, a
    /// thousandth of a scale or opacity.
    fn settled(self) -> f32 {
        match self {
            MotionChannel::Scale | MotionChannel::Opacity => 0.001,
            _ => 0.1,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A motion for [`Ui::set_motion`].
#[derive(Clone, Copy, Debug)]
pub struct MotionInfo<'a> {
    pub node: NodeId,
    pub channel: MotionChannel,
    pub kind: MotionKind,
    /// `Set` and `Spring`: the value to go to.
    pub to: f32,
    /// The start speed in units per second (px/s, degrees/s, or per second
    /// for scale and opacity). A `Spring` with 0 keeps the speed of a
    /// motion of the value that runs.
    pub velocity: f32,
    /// `Spring` and `Snap`: how hard the spring pulls. 0: 170.
    pub stiffness: f32,
    /// `Spring` and `Snap`: how much it slows down. Below
    /// 2 * sqrt(stiffness) it swings past the goal. 0: 26.
    pub damping: f32,
    /// Start here instead of at the value now.
    pub from: Option<f32>,
    /// `Snap`: the values it may rest at.
    pub points: &'a [f32],
    /// When the motion comes to rest, an action with this name and the
    /// event "motion-end" (payload: the value) waits for `take_actions`.
    /// Empty: none.
    pub action: &'a str,
}

impl Default for MotionInfo<'_> {
    fn default() -> Self {
        MotionInfo { node: NodeId::NULL, channel: MotionChannel::TranslateX, kind: MotionKind::Set, to: 0.0, velocity: 0.0, stiffness: 0.0, damping: 0.0, from: None, points: &[], action: "" }
    }
}

/// The default spring: as stiff and as damped as React Spring's and Framer
/// Motion's default, a short motion with no swing to speak of.
pub const STIFFNESS: f32 = 170.0;
pub const DAMPING: f32 = 26.0;

/// A decay slows down as e^(-t / DECAY_TAU): it goes on for speed *
/// DECAY_TAU. The same as the fling of scroll containers.
pub const DECAY_TAU: f32 = crate::scroll::FLING_TAU as f32;

/// A value as a function of time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// At rest at this value.
    Still(f32),
    /// A damped spring from `from` (speed `v0`) to `to`, started at `start`.
    /// The mass is 1: x'' = -stiffness (x - to) - damping x'.
    Spring { from: f32, to: f32, v0: f32, start: f64, stiffness: f32, damping: f32 },
    /// From `from` at the speed `v0`, slowing down: it rests at
    /// `from + v0 * DECAY_TAU`.
    Decay { from: f32, v0: f32, start: f64 },
}

impl Curve {
    /// A spring with the given stiffness and damping (0 for the defaults).
    pub fn spring(from: f32, to: f32, v0: f32, start: f64, stiffness: f32, damping: f32) -> Curve {
        let stiffness = if stiffness > 0.0 && stiffness.is_finite() { stiffness } else { STIFFNESS };
        let damping = if damping > 0.0 && damping.is_finite() { damping } else { DAMPING };
        Curve::Spring { from, to, v0, start, stiffness, damping }
    }

    /// The value and the speed at `now`.
    pub fn at(&self, now: f64) -> (f32, f32) {
        match *self {
            Curve::Still(v) => (v, 0.0),
            Curve::Decay { from, v0, start } => {
                let t = (now - start).max(0.0) as f32;
                let e = (-t / DECAY_TAU).exp();
                (from + v0 * DECAY_TAU * (1.0 - e), v0 * e)
            }
            Curve::Spring { from, to, v0, start, stiffness, damping } => {
                let t = (now - start).max(0.0) as f32;
                let (e, de) = spring_offset(from - to, v0, stiffness, damping, t);
                (to + e, de)
            }
        }
    }

    /// Where it comes to rest.
    pub fn rest(&self) -> f32 {
        match *self {
            Curve::Still(v) => v,
            Curve::Decay { from, v0, .. } => from + v0 * DECAY_TAU,
            Curve::Spring { to, .. } => to,
        }
    }

    /// True when the value at `now` is within `settled` of the rest and
    /// hardly moves.
    pub fn ended(&self, now: f64, settled: f32) -> bool {
        let (v, speed) = self.at(now);
        (v - self.rest()).abs() <= settled && speed.abs() <= settled * 10.0
    }
}

/// The offset from the goal and its speed, `t` seconds after a spring
/// started at the offset `a` with the speed `v0`.
fn spring_offset(a: f32, v0: f32, k: f32, c: f32, t: f32) -> (f32, f32) {
    let w0 = k.sqrt();
    let zeta = c / (2.0 * w0);
    if (zeta - 1.0).abs() < 1e-3 {
        // critically damped: (a + b t) e^(-w0 t)
        let b = v0 + w0 * a;
        let e = (-w0 * t).exp();
        ((a + b * t) * e, (b - w0 * (a + b * t)) * e)
    } else if zeta < 1.0 {
        // it swings: e^(-zeta w0 t) (a cos wd t + b sin wd t)
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let b = (v0 + zeta * w0 * a) / wd;
        let e = (-zeta * w0 * t).exp();
        let (s, co) = (wd * t).sin_cos();
        let x = e * (a * co + b * s);
        let dx = e * ((b * wd - zeta * w0 * a) * co - (a * wd + zeta * w0 * b) * s);
        (x, dx)
    } else {
        // over damped: c1 e^(r1 t) + c2 e^(r2 t)
        let root = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-w0 * (zeta - root), -w0 * (zeta + root));
        let c2 = (v0 - r1 * a) / (r2 - r1);
        let c1 = a - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }
}

/// The point of `points` nearest to `rest` (`rest` when there are none).
pub fn nearest_point(points: &[f32], rest: f32) -> f32 {
    points.iter().copied().filter(|p| p.is_finite()).min_by(|a, b| (a - rest).abs().total_cmp(&(b - rest).abs())).unwrap_or(rest)
}

/// The pose of a node: the values of its channels (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub values: [f32; 5],
    /// A motion moves it now: its picture is kept and only moved.
    pub moving: bool,
}

impl Pose {
    pub const REST: Pose = Pose { values: [0.0, 0.0, 1.0, 0.0, 1.0], moving: false };

    pub fn tx(&self) -> f32 {
        self.values[0]
    }
    pub fn ty(&self) -> f32 {
        self.values[1]
    }
    pub fn scale(&self) -> f32 {
        self.values[2]
    }
    pub fn rotate(&self) -> f32 {
        self.values[3]
    }
    pub fn opacity(&self) -> f32 {
        self.values[4].clamp(0.0, 1.0)
    }

    /// Only moved, not turned or scaled.
    pub fn only_moves(&self) -> bool {
        self.scale() == 1.0 && self.rotate() == 0.0
    }

    /// The pose as a 2D matrix for a box whose middle is at (cx, cy).
    pub fn matrix(&self, cx: f32, cy: f32) -> rf_render::Transform {
        let (s, c) = self.rotate().to_radians().sin_cos();
        let k = self.scale();
        let (a, b, cc, d) = (c * k, s * k, -s * k, c * k);
        // around the middle, then moved
        [a, b, cc, d, cx - a * cx - cc * cy + self.tx(), cy - b * cx - d * cy + self.ty()]
    }
}

/// One channel of one node that a motion moved.
#[derive(Clone, Debug)]
struct Track {
    curve: Curve,
    action: Option<Arc<str>>,
}

/// The motion values of a UI.
#[derive(Default)]
pub(crate) struct Motions {
    /// The channels of each node that a motion moved (`None`: at the value
    /// of the pose).
    tracks: FastMap<NodeId, [Option<Track>; 5]>,
    /// How many tracks run (their curve is not `Still`).
    running: usize,
}

impl Motions {
    pub fn is_running(&self) -> bool {
        self.running > 0
    }
}

impl Ui {
    /// Start a motion of one value of a node (see the motion module): its
    /// x or y offset, scale, turn or opacity moves by a spring, a decay or
    /// a snap, or jumps there. It is drawn on top of the node's CSS
    /// transform and opacity, with no style or layout work. A motion of
    /// the same value replaces the running one. An error when the node
    /// does not exist.
    pub fn set_motion(&mut self, info: &MotionInfo) -> Result<(), Error> {
        if self.ctx.node(info.node).is_none() {
            return Err(Error::InvalidHandle { node: info.node });
        }
        let now = self.now();
        let ch = info.channel;
        let (value, speed) = self.motion_now(info.node, ch, now);
        let from = info.from.filter(|f| f.is_finite()).unwrap_or(value);
        let v0 = if info.velocity.is_finite() { info.velocity } else { 0.0 };
        let curve = match info.kind {
            MotionKind::Set => Curve::Still(if info.to.is_finite() { info.to } else { from }),
            MotionKind::Spring => {
                // a spring that takes over a moving value keeps its speed
                let v = if v0 == 0.0 && info.from.is_none() { speed } else { v0 };
                Curve::spring(from, if info.to.is_finite() { info.to } else { from }, v, now, info.stiffness, info.damping)
            }
            MotionKind::Decay => Curve::Decay { from, v0, start: now },
            MotionKind::Snap => {
                let rest = Curve::Decay { from, v0, start: now }.rest();
                Curve::spring(from, nearest_point(info.points, rest), v0, now, info.stiffness, info.damping)
            }
        };
        // the user asked for less motion: rest at once
        let curve = if self.reduced_motion() || curve.ended(now, ch.settled()) { Curve::Still(curve.rest()) } else { curve };
        let action = (!info.action.is_empty()).then(|| Arc::<str>::from(info.action));
        let still = matches!(curve, Curve::Still(_));
        let tracks = self.motions.tracks.entry(info.node).or_default();
        let was = tracks[ch.index()].as_ref().is_some_and(|t| !matches!(t.curve, Curve::Still(_)));
        tracks[ch.index()] = Some(Track { curve, action: action.clone() });
        self.motions.running = self.motions.running + usize::from(!still) - usize::from(was);
        if still && info.kind != MotionKind::Set && let Some(name) = action {
            // (a motion that rests at once ends at once)
            self.motion_ended(info.node, name, curve.rest());
        }
        self.write_pose(info.node, now);
        Ok(())
    }

    /// The value of a channel of a node now, and whether a motion still
    /// moves it. A node without motions has 0 offsets and turn, and scale
    /// and opacity 1.
    pub fn motion_value(&self, node: NodeId, channel: MotionChannel) -> (f32, bool) {
        let track = self.motions.tracks.get(&node).and_then(|t| t[channel.index()].as_ref());
        match track {
            Some(t) => (t.curve.at(self.now()).0, !matches!(t.curve, Curve::Still(_))),
            None => (channel.rest(), false),
        }
    }

    /// Put every channel of a node back to rest at once (no motion), and
    /// forget its pose.
    pub fn clear_motion(&mut self, node: NodeId) {
        if let Some(tracks) = self.motions.tracks.remove(&node) {
            self.motions.running -= tracks.iter().flatten().filter(|t| !matches!(t.curve, Curve::Still(_))).count();
            self.frame.set_pose(node, None);
        }
    }

    /// True while a motion runs.
    pub(crate) fn motions_running(&self) -> bool {
        self.motions.is_running()
    }

    /// The value and speed of a channel at `now`.
    fn motion_now(&self, node: NodeId, ch: MotionChannel, now: f64) -> (f32, f32) {
        match self.motions.tracks.get(&node).and_then(|t| t[ch.index()].as_ref()) {
            Some(t) => t.curve.at(now),
            None => (ch.rest(), 0.0),
        }
    }

    /// Give the frame the pose of `node` at `now`.
    fn write_pose(&mut self, node: NodeId, now: f64) {
        let Some(tracks) = self.motions.tracks.get(&node) else { return };
        let mut pose = Pose::REST;
        for ch in MotionChannel::ALL {
            if let Some(t) = &tracks[ch.index()] {
                pose.values[ch.index()] = t.curve.at(now).0;
                pose.moving |= !matches!(t.curve, Curve::Still(_));
            }
        }
        let at_rest = !pose.moving && pose.values == Pose::REST.values;
        self.frame.set_pose(node, (!at_rest).then_some(pose));
    }

    fn motion_ended(&mut self, node: NodeId, name: Arc<str>, value: f32) {
        let a = Action { name, event: "motion-end", node, target: node, payload: Value::Float(value as f64), ..Default::default() };
        let doc = self.document_for(node);
        self.queue_action_of(doc, a);
    }

    /// In `update`: move the running motions to the UI clock. Those that
    /// came to rest end, and send their actions.
    pub(crate) fn motions_tick(&mut self) {
        if !self.motions.is_running() {
            return;
        }
        rf_trace::zone!("ui.motions");
        let now = self.now();
        let mut moved = Vec::new();
        let mut ended = Vec::new();
        let alive = |n: &NodeId| self.ctx.node(*n).is_some();
        let gone: Vec<NodeId> = self.motions.tracks.keys().copied().filter(|n| !alive(n)).collect();
        for n in gone {
            self.clear_motion(n);
        }
        for (&node, tracks) in self.motions.tracks.iter_mut() {
            let mut any = false;
            for (i, slot) in tracks.iter_mut().enumerate() {
                let Some(t) = slot else { continue };
                if matches!(t.curve, Curve::Still(_)) {
                    continue;
                }
                any = true;
                if t.curve.ended(now, MotionChannel::ALL[i].settled()) {
                    t.curve = Curve::Still(t.curve.rest());
                    if let Some(name) = t.action.clone() {
                        ended.push((node, name, t.curve.rest()));
                    }
                }
            }
            if any {
                moved.push(node);
            }
        }
        for &node in &moved {
            self.write_pose(node, now);
        }
        self.motions.running = self.motions.tracks.values().flatten().flatten().filter(|t| !matches!(t.curve, Curve::Still(_))).count();
        for (node, name, value) in ended {
            self.motion_ended(node, name, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_reach_their_goal_with_and_without_a_swing() {
        // stiff and damped: no swing past the goal
        let c = Curve::spring(0.0, 100.0, 0.0, 0.0, 170.0, 26.0);
        let mut most: f32 = 0.0;
        for i in 0..200 {
            most = most.max(c.at(i as f64 / 100.0).0);
        }
        assert!(most <= 100.05, "no swing: {most}");
        assert!((c.at(2.0).0 - 100.0).abs() < 0.01 && c.ended(2.0, 0.1));
        // little damping: it swings past the goal and back
        let c = Curve::spring(0.0, 100.0, 0.0, 0.0, 300.0, 8.0);
        let most = (0..200).map(|i| c.at(i as f64 / 100.0).0).fold(f32::MIN, f32::max);
        assert!(most > 110.0, "it swings: {most}");
        assert!((c.at(4.0).0 - 100.0).abs() < 0.1);
        // over damped: slow and no swing
        let c = Curve::spring(0.0, 100.0, 0.0, 0.0, 100.0, 60.0);
        assert!(c.at(0.3).0 < 100.0 && c.at(0.3).0 > 0.0);
        // critically damped: the same formula as the scroll containers' spring
        let c = Curve::spring(0.0, 100.0, 0.0, 0.0, 196.0, 28.0);
        let (x, v) = c.at(0.1);
        let e = (-14.0f32 * 0.1).exp();
        assert!((x - (100.0 - 100.0 * (1.0 + 1.4) * e)).abs() < 0.01, "{x}");
        assert!(v > 0.0);
    }

    #[test]
    fn the_speed_of_a_spring_is_the_slope_of_its_value() {
        for (k, c) in [(170.0, 26.0), (300.0, 8.0), (100.0, 60.0)] {
            let s = Curve::spring(10.0, 50.0, -200.0, 1.0, k, c);
            assert!((s.at(1.0).1 + 200.0).abs() < 0.01, "the start speed");
            for t in [1.05, 1.2, 1.5] {
                let h = 1e-3;
                let slope = (s.at(t + h).0 - s.at(t - h).0) / (2.0 * h as f32);
                assert!((slope - s.at(t).1).abs() < 0.5, "k {k} c {c} t {t}: {slope} {}", s.at(t).1);
            }
        }
    }

    #[test]
    fn a_decay_rests_where_a_fling_of_a_scroll_container_rests() {
        let c = Curve::Decay { from: 10.0, v0: 1000.0, start: 0.0 };
        assert!((c.rest() - (10.0 + 1000.0 * 0.35)).abs() < 1e-3);
        assert!(c.at(0.35).0 < c.rest() && c.at(5.0).0 > c.rest() - 0.1);
        assert_eq!(nearest_point(&[0.0, 300.0, 600.0], c.rest()), 300.0);
        assert_eq!(nearest_point(&[], 42.0), 42.0);
    }

    #[test]
    fn a_pose_turns_and_scales_around_the_middle() {
        let p = Pose { values: [10.0, 0.0, 2.0, 90.0, 1.0], moving: false };
        let m = p.matrix(50.0, 20.0);
        // the middle stays where it is, then moves by 10
        let at = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        let (cx, cy) = at(50.0, 20.0);
        assert!((cx - 60.0).abs() < 1e-3 && (cy - 20.0).abs() < 1e-3);
        // a point 10 px right of the middle: turned a quarter (down) and twice as far
        let (x, y) = at(60.0, 20.0);
        assert!((x - 60.0).abs() < 1e-3 && (y - 40.0).abs() < 1e-3, "{x} {y}");
    }
}
