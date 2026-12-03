//! The web's animation and transition events (CSS Animations 1 and 2, CSS
//! Transitions 1): `animationstart`, `animationiteration`, `animationend`,
//! `animationcancel`, `transitionrun`, `transitionstart`, `transitionend`
//! and `transitioncancel`.
//!
//! The animator makes them only while some node has a handler of the kind
//! ([`Animator::set_listen`]): with no handler there is no watch, no event
//! and no work per frame. A keyframe animation or a transition that starts
//! while handlers exist is watched. Its events are found from its clock
//! (the start, the delay, the duration, the count), not from its styled
//! values: a node that sleeps (it cannot be seen) still sends them on time.

use super::{Animation, Animator, Clock, Track, FIELDS};
use rf_core::NodeId;
use std::sync::Arc;

/// The kinds of events, in the order of their handler properties in the
/// spec (`on-animationstart` up to `on-transitioncancel`): kind `k` is bit
/// `k` of [`Animator::set_listen`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MotionEventKind {
    AnimationStart,
    AnimationIteration,
    AnimationEnd,
    AnimationCancel,
    TransitionRun,
    TransitionStart,
    TransitionEnd,
    TransitionCancel,
}

impl MotionEventKind {
    #[cfg(test)]
    pub const ALL: [MotionEventKind; 8] = [
        MotionEventKind::AnimationStart,
        MotionEventKind::AnimationIteration,
        MotionEventKind::AnimationEnd,
        MotionEventKind::AnimationCancel,
        MotionEventKind::TransitionRun,
        MotionEventKind::TransitionStart,
        MotionEventKind::TransitionEnd,
        MotionEventKind::TransitionCancel,
    ];

    /// The event name, as on the web (`Action::event`).
    pub fn event(self) -> &'static str {
        match self {
            MotionEventKind::AnimationStart => "animationstart",
            MotionEventKind::AnimationIteration => "animationiteration",
            MotionEventKind::AnimationEnd => "animationend",
            MotionEventKind::AnimationCancel => "animationcancel",
            MotionEventKind::TransitionRun => "transitionrun",
            MotionEventKind::TransitionStart => "transitionstart",
            MotionEventKind::TransitionEnd => "transitionend",
            MotionEventKind::TransitionCancel => "transitioncancel",
        }
    }

    pub fn bit(self) -> u8 {
        1 << self as u8
    }

    /// An event of a keyframe animation (else of a transition).
    pub fn is_animation(self) -> bool {
        self <= MotionEventKind::AnimationCancel
    }
}

/// The bits of the animation kinds and of the transition kinds.
pub(crate) const ANIMATION_BITS: u8 = 0x0F;
pub(crate) const TRANSITION_BITS: u8 = 0xF0;

/// One event of an animation or a transition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MotionEvent {
    /// The node that animates (a `::before` or `::after` node is one of its own).
    pub node: NodeId,
    pub kind: MotionEventKind,
    /// The animation name, or the property name of a transition.
    pub name: Arc<str>,
    /// `elapsedTime`: seconds of the active time (the delay does not count).
    pub elapsed: f64,
    /// When it happened on the animation clock: the order of the events.
    pub at: f64,
}

/// What a watched keyframe animation has sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Watch {
    started: bool,
    /// The last iteration an event was made for (0: the first).
    iteration: f64,
    /// It ended or was cancelled: nothing more comes.
    done: bool,
}

impl Watch {
    pub const NEW: Watch = Watch { started: false, iteration: 0.0, done: false };
    /// Not watched (it started while no node had a handler).
    pub const OFF: Watch = Watch { started: true, iteration: 0.0, done: true };

    pub fn done(&self) -> bool {
        self.done
    }
}

/// The seconds of the active time of `a` at `now` (below 0 in the delay).
fn active_time(a: &Animation, c: &Clock, now: f64) -> f64 {
    c.paused.unwrap_or(now) - c.start - a.delay
}

/// The events that are due for animation `a` (start, iteration, end).
/// Returns true while more can come.
pub(super) fn animation_due(node: NodeId, a: &Animation, c: &Clock, w: &mut Watch, now: f64, listen: u8, out: &mut Vec<MotionEvent>) -> bool {
    if w.done {
        return false;
    }
    if a.driven() {
        // (a scroll or view timeline has no clock: no events)
        w.done = true;
        return false;
    }
    let active = active_time(a, c, now);
    if active < 0.0 {
        return true;
    }
    let begin = c.start + a.delay;
    let total = a.count.map(|n| n * a.duration);
    let mut push = |kind: MotionEventKind, elapsed: f64, at: f64| {
        if listen & kind.bit() != 0 {
            out.push(MotionEvent { node, kind, name: Arc::from(a.name.as_str()), elapsed, at });
        }
    };
    if !w.started {
        w.started = true;
        push(MotionEventKind::AnimationStart, (-a.delay).max(0.0).min(total.unwrap_or(f64::INFINITY)), begin.max(c.start));
    }
    // (the same test as `Animation::phase`)
    if let Some(t) = total
        && active / a.duration >= a.count.unwrap_or(f64::INFINITY)
    {
        w.done = true;
        push(MotionEventKind::AnimationEnd, t, begin + t);
        return false;
    }
    // (a jump over several iterations sends one event, as on the web)
    let it = (active / a.duration).floor();
    if it > w.iteration {
        w.iteration = it;
        push(MotionEventKind::AnimationIteration, it * a.duration, begin + it * a.duration);
    }
    true
}

/// Animation `a` stops before its end: the events that were due, then
/// `animationcancel`.
pub(super) fn animation_cancel(node: NodeId, a: &Animation, c: &Clock, w: &mut Watch, now: f64, listen: u8, out: &mut Vec<MotionEvent>) {
    if !animation_due(node, a, c, w, now, listen, out) {
        return;
    }
    w.done = true;
    if listen & MotionEventKind::AnimationCancel.bit() != 0 {
        let total = a.count.map_or(f64::INFINITY, |n| n * a.duration);
        out.push(MotionEvent { node, kind: MotionEventKind::AnimationCancel, name: Arc::from(a.name.as_str()), elapsed: active_time(a, c, now).clamp(0.0, total), at: now });
    }
}

/// `transitionrun` of a new transition.
pub(super) fn track_run(node: NodeId, t: &Track, listen: u8, out: &mut Vec<MotionEvent>) {
    if listen & MotionEventKind::TransitionRun.bit() != 0 {
        out.push(MotionEvent { node, kind: MotionEventKind::TransitionRun, name: Arc::from(FIELDS[t.field].name), elapsed: (-t.delay).clamp(0.0, t.duration), at: t.start });
    }
}

/// The events that are due for transition `t` (start, end). Returns true
/// while more can come.
pub(super) fn track_due(node: NodeId, t: &mut Track, now: f64, listen: u8, out: &mut Vec<MotionEvent>) -> bool {
    if !t.watch.watched {
        return false;
    }
    let active = now - t.start - t.delay;
    if active < 0.0 {
        return true;
    }
    let mut push = |kind: MotionEventKind, elapsed: f64, at: f64| {
        if listen & kind.bit() != 0 {
            out.push(MotionEvent { node, kind, name: Arc::from(FIELDS[t.field].name), elapsed, at });
        }
    };
    let begin = t.start + t.delay.max(0.0);
    if !t.watch.started {
        t.watch.started = true;
        push(MotionEventKind::TransitionStart, (-t.delay).clamp(0.0, t.duration), begin);
    }
    // (the same test as the track's own: it is dropped at once when over)
    if t.over(now) {
        t.watch.watched = false;
        push(MotionEventKind::TransitionEnd, t.duration, t.start + t.delay + t.duration);
        return false;
    }
    true
}

/// Transition `t` stops before its end: the events that were due, then
/// `transitioncancel`.
pub(super) fn track_cancel(node: NodeId, t: &mut Track, now: f64, listen: u8, out: &mut Vec<MotionEvent>) {
    if !track_due(node, t, now, listen, out) {
        return;
    }
    t.watch.watched = false;
    if listen & MotionEventKind::TransitionCancel.bit() != 0 {
        out.push(MotionEvent { node, kind: MotionEventKind::TransitionCancel, name: Arc::from(FIELDS[t.field].name), elapsed: (now - t.start - t.delay).clamp(0.0, t.duration), at: now });
    }
}

/// What a watched transition has sent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TrackWatch {
    /// Its events are made (it started while a node had a handler), and
    /// its end has not come.
    pub watched: bool,
    pub started: bool,
}

impl Animator {
    /// The kinds of events that some node has a handler for (bits of
    /// [`MotionEventKind::bit`]). 0: none, and no event is made. Animations
    /// and transitions that start from now on are watched.
    pub fn set_listen(&mut self, bits: u8) {
        self.listen = bits;
    }

    /// Events of animations and transitions wait for [`Animator::take_events`].
    pub fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    /// The events made since the last call, in the order they happened
    /// (on the animation clock; at the same time in the order of the nodes).
    pub fn take_events(&mut self) -> Vec<MotionEvent> {
        let mut out = std::mem::take(&mut self.events);
        self.events_made += out.len() as u64;
        rf_util::sort::sort_by(&mut out, |a, b| a.at.total_cmp(&b.at).then_with(|| a.node.index().cmp(&b.node.index())));
        out
    }

    /// (tests) How many events were taken since the animator began.
    #[cfg(test)]
    pub fn events_made(&self) -> u64 {
        self.events_made
    }

    /// (tests) The number of nodes with watched animations or transitions.
    #[cfg(test)]
    pub fn watched(&self) -> usize {
        self.watched_anims.len() + self.watched_tracks.len()
    }

    /// After the style pass: the events that came due at `now` for the
    /// watched nodes, also those that were not styled (they sleep). One
    /// look at each watched node; nothing at all without watches.
    pub fn tick_events(&mut self, now: f64) {
        if self.watched_anims.is_empty() && self.watched_tracks.is_empty() {
            return;
        }
        let listen = self.listen;
        let (playing, events) = (&mut self.playing, &mut self.events);
        self.watched_anims.retain(|n| {
            let Some(p) = playing.get_mut(n) else { return false };
            let mut left = false;
            for (i, w) in p.watch.iter_mut().enumerate() {
                left |= animation_due(*n, &p.list[i], &p.clocks[i], w, now, listen, events);
            }
            left
        });
        let tracks = &mut self.tracks;
        self.watched_tracks.retain(|n| {
            let Some(ts) = tracks.get_mut(n) else { return false };
            let mut left = false;
            for t in ts.iter_mut() {
                left |= track_due(*n, t, now, listen, events);
            }
            left
        });
    }

    /// The time until the next watched event is due (for
    /// `Ui::next_frame_in`): a node that sleeps sends its end on time.
    pub fn event_wait(&self, now: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        let mut at = |t: f64| best = Some(best.map_or(t, |b: f64| b.min(t)));
        for n in &self.watched_anims {
            let Some(p) = self.playing.get(n) else { continue };
            for ((a, c), w) in p.list.iter().zip(&p.clocks).zip(&p.watch) {
                if w.done || c.paused.is_some() || a.driven() {
                    continue;
                }
                let begin = c.start + a.delay;
                if !w.started {
                    at(begin);
                    continue;
                }
                let next = (w.iteration + 1.0) * a.duration;
                match a.count.map(|n| n * a.duration) {
                    Some(t) if next >= t => at(begin + t),
                    _ if self.listen & MotionEventKind::AnimationIteration.bit() != 0 => at(begin + next),
                    Some(t) => at(begin + t),
                    None => {}
                }
            }
        }
        for n in &self.watched_tracks {
            for t in self.tracks.get(n).into_iter().flatten().filter(|t| t.watch.watched) {
                at(if t.watch.started { t.start + t.delay + t.duration } else { t.start + t.delay.max(0.0) });
            }
        }
        best.map(|b| (b - now).max(0.0))
    }
}
