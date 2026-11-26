//! Undo for the timeline: every change the user makes in a
//! [`TimelineView`](crate::TimelineView) is also sent as an [`Edit`]
//! ([`Event::Edit`](crate::Event::Edit)), a value that can put the model
//! back ([`Edit::revert`]) and do the change again ([`Edit::apply`]).
//!
//! An edit keeps the state before and after of the parts it changed: the
//! keys of a property, the switches and times of a track, or the work
//! area, markers and switches of the timeline. A drag (keys, a handle, a
//! clip, the work area, a marker) is one edit, sent when it ends.
//!
//! ```
//! use rf_timeline::{Edit, Part, Target, demo};
//! let mut model = demo::timeline();
//! // what the view does around a change
//! let mut edit = Edit::begin("timeline.undo.work-area", &model, &[Target::Timeline]);
//! model.work_area = (10.0, 100.0);
//! edit.finish(&model);
//! assert_eq!(edit.label(), "Change Work Area");
//! // the app keeps it on its undo stack
//! edit.revert(&mut model);
//! assert_eq!(model.work_area, (0.0, 200.0));
//! edit.apply(&mut model);
//! assert_eq!(model.work_area, (10.0, 100.0));
//! assert!(matches!(edit.parts[0], Part::Timeline { .. }));
//! ```
//!
//! After `apply` or `revert` the app calls
//! [`TimelineView::sync`](crate::TimelineView::sync). Edits name tracks
//! and properties by index: when the app adds or removes tracks it should
//! clear its undo history (or make its own edit for that change).
//!
//! Each edit has a language key ([`Edit::key`], like
//! `timeline.undo.move-keyframes`) and an English [`Edit::label`]; all
//! are in [`LABELS`], for an app's language files.
//!
//! With the undo stack of rf-app-kit, wrap the edit in a small type of the
//! app (apps/modeler/src/history.rs does this):
//!
//! ```text
//! struct TimelineEdit(rf_timeline::Edit);
//! impl Command<App> for TimelineEdit {
//!     fn apply(&mut self, app: &mut App) { self.0.apply(&mut app.scene); app.resync(); }
//!     fn revert(&mut self, app: &mut App) { self.0.revert(&mut app.scene); app.resync(); }
//!     fn label(&self) -> &str { self.0.key }
//!     fn merge_key(&self) -> Option<u64> { Some(self.0.merge_key()) }
//!     fn merge(&mut self, next: &dyn Any) -> bool { next.downcast_ref::<Self>().is_some_and(|n| self.0.merge(&n.0)) }
//!     fn is_noop(&self) -> bool { self.0.is_noop() }
//! }
//! // after each event: if let Event::Edit(e) = event { stack.record(TimelineEdit(e)) }
//! ```

use crate::model::{BlendMode, Keyframe, Marker, Timeline, Vector};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Every kind of edit the view sends: (language key, English label).
pub const LABELS: &[(&str, &str)] = &[
    ("timeline.undo.move-keyframes", "Move Keyframes"),
    ("timeline.undo.change-handle", "Change Handle"),
    ("timeline.undo.linear", "Linear"),
    ("timeline.undo.easy-ease", "Easy Ease"),
    ("timeline.undo.easy-ease-in", "Easy Ease In"),
    ("timeline.undo.easy-ease-out", "Easy Ease Out"),
    ("timeline.undo.hold", "Hold"),
    ("timeline.undo.auto-bezier", "Auto Bezier"),
    ("timeline.undo.delete-keyframes", "Delete Keyframes"),
    ("timeline.undo.add-keyframe", "Add Keyframe"),
    ("timeline.undo.remove-keyframe", "Remove Keyframe"),
    ("timeline.undo.stop-animating", "Stop Animating"),
    ("timeline.undo.change-value", "Change Value"),
    ("timeline.undo.move-layer", "Move Layer"),
    ("timeline.undo.work-area", "Change Work Area"),
    ("timeline.undo.move-marker", "Move Marker"),
    ("timeline.undo.video-switch", "Video Switch"),
    ("timeline.undo.audio-switch", "Audio Switch"),
    ("timeline.undo.solo-switch", "Solo Switch"),
    ("timeline.undo.lock-switch", "Lock Switch"),
    ("timeline.undo.shy-switch", "Shy Switch"),
    ("timeline.undo.blending-mode", "Blending Mode"),
    ("timeline.undo.track-matte", "Track Matte"),
    ("timeline.undo.parent", "Parent"),
    ("timeline.undo.preserve-transparency", "Preserve Transparency"),
    ("timeline.undo.hide-shy", "Hide Shy Layers"),
    ("timeline.undo.frame-blending", "Frame Blending"),
    ("timeline.undo.motion-blur", "Motion Blur"),
];

/// A part of the model an edit may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// The keys and the value of a property: (track, property).
    Property(usize, usize),
    /// The times, switches, parent and markers of a track.
    Track(usize),
    /// The work area, the markers and the switches of the timeline.
    Timeline,
}

/// The keys and value of a property.
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyState {
    pub keys: Vec<Keyframe>,
    pub value: Vector,
}

/// What a track edit keeps: everything but its name, kind and properties.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackState {
    pub start: f64,
    pub end: f64,
    pub visible: bool,
    pub audible: bool,
    pub solo: bool,
    pub locked: bool,
    pub shy: bool,
    pub mode: BlendMode,
    pub preserve_transparency: bool,
    pub matte: Option<usize>,
    pub parent: Option<usize>,
    pub markers: Vec<Marker>,
}

/// What a timeline edit keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineState {
    pub work_area: (f64, f64),
    pub markers: Vec<Marker>,
    pub hide_shy: bool,
    pub frame_blending: bool,
    pub motion_blur: bool,
}

/// One changed part, before and after.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Property { track: usize, property: usize, before: PropertyState, after: PropertyState },
    Track { track: usize, before: TrackState, after: TrackState },
    Timeline { before: TimelineState, after: TimelineState },
}

/// One change the user made, that can be undone and done again.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    /// What it was, as a language key: `timeline.undo.move-keyframes`, ...
    /// (see [`LABELS`] and [`Edit::label`]).
    pub key: &'static str,
    pub parts: Vec<Part>,
}

impl Edit {
    /// Start an edit of these parts: keeps their state now (also as the
    /// state after, until [`Edit::finish`]).
    pub fn begin(key: &'static str, model: &Timeline, targets: &[Target]) -> Edit {
        let parts = targets
            .iter()
            .filter_map(|&t| {
                Some(match t {
                    Target::Property(track, property) => {
                        let s = property_state(model, track, property)?;
                        Part::Property { track, property, before: s.clone(), after: s }
                    }
                    Target::Track(track) => {
                        let s = track_state(model, track)?;
                        Part::Track { track, before: s.clone(), after: s }
                    }
                    Target::Timeline => {
                        let s = timeline_state(model);
                        Part::Timeline { before: s.clone(), after: s }
                    }
                })
            })
            .collect();
        Edit { key, parts }
    }

    /// For the Edit menu, in English: "Move Keyframes", "Easy Ease"... (the
    /// key itself if it is not in [`LABELS`]).
    pub fn label(&self) -> &'static str {
        LABELS.iter().find(|l| l.0 == self.key).map_or(self.key, |l| l.1)
    }

    /// Keep the state of the parts after the change.
    pub fn finish(&mut self, model: &Timeline) {
        for part in &mut self.parts {
            match part {
                Part::Property { track, property, after, .. } => {
                    if let Some(s) = property_state(model, *track, *property) {
                        *after = s;
                    }
                }
                Part::Track { track, after, .. } => {
                    if let Some(s) = track_state(model, *track) {
                        *after = s;
                    }
                }
                Part::Timeline { after, .. } => *after = timeline_state(model),
            }
        }
    }

    /// Do the change (again).
    pub fn apply(&self, model: &mut Timeline) {
        for part in &self.parts {
            set_part(model, part, false);
        }
    }

    /// Put the model back as it was before the change.
    pub fn revert(&self, model: &mut Timeline) {
        for part in self.parts.iter().rev() {
            set_part(model, part, true);
        }
    }

    /// The parts this edit changes.
    pub fn targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.parts.iter().map(|p| match p {
            Part::Property { track, property, .. } => Target::Property(*track, *property),
            Part::Track { track, .. } => Target::Track(*track),
            Part::Timeline { .. } => Target::Timeline,
        })
    }

    /// The same for edits of the same kind and parts: such edits that
    /// come quickly after each other (a value field being dragged) may
    /// become one step.
    pub fn merge_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.key.hash(&mut h);
        for t in self.targets() {
            t.hash(&mut h);
        }
        h.finish()
    }

    /// Take in a later edit of the same kind and parts: keep the state
    /// before of this one, take the state after of `next`. False (and no
    /// change) if they are not of the same kind.
    pub fn merge(&mut self, next: &Edit) -> bool {
        if self.key != next.key || !self.targets().eq(next.targets()) {
            return false;
        }
        for (mine, theirs) in self.parts.iter_mut().zip(&next.parts) {
            match (mine, theirs) {
                (Part::Property { after, .. }, Part::Property { after: a, .. }) => *after = a.clone(),
                (Part::Track { after, .. }, Part::Track { after: a, .. }) => *after = a.clone(),
                (Part::Timeline { after, .. }, Part::Timeline { after: a, .. }) => *after = a.clone(),
                _ => {}
            }
        }
        true
    }

    /// True if it changes nothing (a drag that came back to where it began).
    pub fn is_noop(&self) -> bool {
        self.parts.iter().all(|p| match p {
            Part::Property { before, after, .. } => before == after,
            Part::Track { before, after, .. } => before == after,
            Part::Timeline { before, after } => before == after,
        })
    }
}

fn property_state(model: &Timeline, track: usize, property: usize) -> Option<PropertyState> {
    let p = model.tracks.get(track)?.properties.get(property)?;
    Some(PropertyState { keys: p.keys().to_vec(), value: p.value })
}

fn track_state(model: &Timeline, track: usize) -> Option<TrackState> {
    let t = model.tracks.get(track)?;
    Some(TrackState {
        start: t.start,
        end: t.end,
        visible: t.visible,
        audible: t.audible,
        solo: t.solo,
        locked: t.locked,
        shy: t.shy,
        mode: t.mode,
        preserve_transparency: t.preserve_transparency,
        matte: t.matte,
        parent: t.parent,
        markers: t.markers.clone(),
    })
}

fn timeline_state(model: &Timeline) -> TimelineState {
    TimelineState { work_area: model.work_area, markers: model.markers.clone(), hide_shy: model.hide_shy, frame_blending: model.frame_blending, motion_blur: model.motion_blur }
}

fn set_part(model: &mut Timeline, part: &Part, before_state: bool) {
    match part {
        Part::Property { track, property, before, after } => {
            if let Some(p) = model.tracks.get_mut(*track).and_then(|t| t.properties.get_mut(*property)) {
                let s = if before_state { before } else { after };
                p.set_keys(s.keys.clone());
                p.value = s.value;
            }
        }
        Part::Track { track, before, after } => {
            if let Some(t) = model.tracks.get_mut(*track) {
                let s = if before_state { before } else { after };
                (t.start, t.end, t.visible, t.audible, t.solo, t.locked, t.shy) = (s.start, s.end, s.visible, s.audible, s.solo, s.locked, s.shy);
                (t.mode, t.preserve_transparency, t.matte, t.parent) = (s.mode, s.preserve_transparency, s.matte, s.parent);
                t.markers = s.markers.clone();
            }
        }
        Part::Timeline { before, after } => {
            let s = if before_state { before } else { after };
            (model.work_area, model.hide_shy, model.frame_blending, model.motion_blur) = (s.work_area, s.hide_shy, s.frame_blending, s.motion_blur);
            model.markers = s.markers.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn revert_and_apply_keys_and_tracks() {
        let mut model = demo::timeline();
        let mut edit = Edit::begin("Move Layer", &model, &[Target::Track(1), Target::Property(1, 0), Target::Property(1, 1)]);
        model.tracks[1].shift(20.0);
        model.tracks[1].parent = None;
        edit.finish(&model);
        assert!(!edit.is_noop());
        let after = model.clone();
        edit.revert(&mut model);
        assert_eq!(model, demo::timeline());
        edit.apply(&mut model);
        assert_eq!(model, after);
    }

    #[test]
    fn merging_keeps_the_first_before_and_the_last_after() {
        let mut model = demo::timeline();
        let begin = |m: &Timeline| Edit::begin("Change Value", m, &[Target::Property(0, 1)]);
        let mut first = begin(&model);
        model.tracks[0].properties[1].set_key(62.0, crate::vector(&[50.0]));
        first.finish(&model);
        let mut second = begin(&model);
        model.tracks[0].properties[1].set_key(62.0, crate::vector(&[40.0]));
        second.finish(&model);
        assert_eq!(first.merge_key(), second.merge_key());
        assert!(first.merge(&second));
        first.revert(&mut model);
        assert_eq!(model.tracks[0].properties[1].keys(), demo::timeline().tracks[0].properties[1].keys());
        first.apply(&mut model);
        assert_eq!(model.tracks[0].properties[1].evaluate(62.0)[0], 40.0);
        // other parts do not merge
        let other = Edit::begin("Change Value", &model, &[Target::Property(0, 0)]);
        assert!(!first.merge(&other));
        assert_ne!(first.merge_key(), other.merge_key());
        // a change that came back is nothing
        let mut back = begin(&model);
        back.finish(&model);
        assert!(back.is_noop());
    }
}
