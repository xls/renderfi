//! The scene's animations in the timeline (crates/timeline): keys,
//! curves, playback.
//!
//! The animations live in the scene (`Scene::animations`, see
//! crates/mesh/src/animation.rs); the timeline shows the active one:
//!
//! - one layer per animated object or material, in the order of the
//!   animation's channels. An object has Location, Rotation (a
//!   quaternion x y z w, as glTF has it) and Scale; a material has Base
//!   Color, Metallic, Roughness and Emissive. A property row with keys is
//!   a channel.
//! - keys sit at their real frames (seconds times the scene's frame
//!   rate). A linear key is Linear, a step key is Hold, a cubic key
//!   (glTF CUBICSPLINE) is Bezier with handles a third of the way to the
//!   next key, so the graph editor draws the same curve that plays.
//!
//! Two directions:
//!
//! - [`Anim::sync`] makes the timeline new when the active animation in
//!   the document changed by other ways (undo of a document step, a file,
//!   a new or another animation, keys inserted with I or K).
//! - [`Anim::write_back`] puts the timeline into the document after an
//!   edit in the timeline (move keys, change curves, delete, the work
//!   area). It is not a document undo step: the timeline's own edit is the
//!   undo step, and its undo writes back again.
//!
//! Limits of the round trip: a bezier handle keeps its slope but not its
//! length (glTF has tangents, not handles), so after an edit the handles
//! are a third of the way to the next key again. Easy Ease and Auto
//! Bezier keys become cubic keys with the same tangents.

use crate::doc::Doc;
use mesh::animation::{self, Animation, Channel, Interp as KeyInterp, Key, Property, Target};
use mesh::Scene;
use renderfi::Ui;
use rf_widgets::Widgets;
use timeline::{Interp, Keyframe, LayerKind, Timeline, TimelineView, Track};

const COLORS: [u32; 4] = [0xFFD0_6A8C, 0xFF6C_B46A, 0xFF5A_8CD8, 0xFFC0_9050];

/// The frames the timeline shows at least.
const MIN_FRAMES: f64 = 48.0;

/// The properties a target has rows for, in this order.
fn properties(target: Target) -> &'static [Property] {
    match target {
        Target::Object(_) => &Property::OBJECT,
        Target::Material(_) => &Property::MATERIAL,
    }
}

/// A row of the timeline as a property of the scene.
fn timeline_property(p: Property, value: [f32; 4], keys: Option<&Channel>, fps: f64) -> timeline::Property {
    let mut row = timeline::Property::new(p.label(), p.dims());
    row = match p {
        Property::Translation => row.unit(" m").precision(3).step(0.1),
        Property::Rotation => row.precision(3).step(0.01).range(-1.0, 1.0),
        Property::Scale => row.precision(3).step(0.1),
        _ => row.precision(3).step(0.05).range(0.0, if p == Property::Emissive { 100.0 } else { 1.0 }),
    };
    let v = value.map(f64::from);
    row = row.value(&v[..p.dims()]);
    if let Some(c) = keys {
        row = row.keys_from(keyframes(c, fps));
    }
    row
}

/// The keys of a channel as timeline keys.
fn keyframes(c: &Channel, fps: f64) -> Vec<Keyframe> {
    let n = c.keys.len();
    (0..n)
        .map(|i| {
            let k = &c.keys[i];
            let value: Vec<f64> = k.value.iter().map(|&v| f64::from(v)).collect();
            let mut out = Keyframe::new(f64::from(k.time) * fps, &value);
            out.interp_out = match k.interp {
                KeyInterp::Linear => Interp::Linear,
                KeyInterp::Step => Interp::Hold,
                KeyInterp::Cubic => Interp::Bezier,
            };
            // the side into this key follows the key before it
            let before = i.checked_sub(1).map(|b| &c.keys[b]);
            out.interp_in = match before.map(|b| b.interp) {
                Some(KeyInterp::Cubic) => Interp::Bezier,
                _ => Interp::Linear,
            };
            // handles a third of the way, with the slope of the tangent
            // (tangents are value per second; handles are frames and values)
            let handle = |span: f32, tangent: [f32; 4], sign: f64| {
                let dt = f64::from(span) * fps / 3.0 * sign;
                let dv: Vec<f64> = tangent.iter().map(|&t| f64::from(t) * f64::from(span) / 3.0 * sign).collect();
                timeline::Handle::new(dt, &dv)
            };
            if let Some(next) = c.keys.get(i + 1) {
                out.handle_out = handle(next.time - k.time, k.out_tangent, 1.0);
            }
            if let Some(b) = before {
                out.handle_in = handle(k.time - b.time, k.in_tangent, -1.0);
            }
            out
        })
        .collect()
}

/// The keys of a timeline row as channel keys.
fn channel_keys(row: &timeline::Property, rotation: bool, fps: f64) -> Vec<Key> {
    let keys = row.keys();
    let n = keys.len();
    (0..n)
        .map(|i| {
            let k = &keys[i];
            let mut value = [0.0f32; 4];
            for (d, v) in value.iter_mut().enumerate().take(row.dims) {
                *v = k.value[d] as f32;
            }
            if rotation {
                let len = value.iter().map(|v| v * v).sum::<f32>().sqrt();
                if len > 0.0 {
                    value = value.map(|v| v / len);
                }
            }
            let next = keys.get(i + 1);
            let interp = match (k.interp_out, next.map(|n| n.interp_in)) {
                (Interp::Hold, _) => KeyInterp::Step,
                (Interp::Linear, None | Some(Interp::Linear)) => KeyInterp::Linear,
                _ => KeyInterp::Cubic,
            };
            // tangents: the slopes of the handles, per second
            let slope = |out: bool| {
                let mut t = [0.0f32; 4];
                if let Some(h) = row.handle(i, out) {
                    for (d, v) in t.iter_mut().enumerate().take(row.dims) {
                        *v = (h.slope(d) * fps) as f32;
                    }
                }
                t
            };
            Key { time: (k.time / fps) as f32, value, interp, in_tangent: slope(false), out_tangent: slope(true) }
        })
        .collect()
}

/// A layer of the timeline for one target of the animation.
fn layer(scene: &Scene, anim: &Animation, target: Target, index: usize, (start, end): (f64, f64)) -> Track {
    let (name, kind) = match target {
        Target::Object(id) => (scene.get(id).map_or("(deleted)".to_string(), |o| o.name.clone()), LayerKind::Null),
        Target::Material(m) => (format!("Material: {}", scene.materials.get(m).map_or("(deleted)", |m| m.name.as_str())), LayerKind::Solid),
    };
    let mut track = Track::layer(&name, kind, COLORS[index % COLORS.len()], start, end);
    for &p in properties(target) {
        let value = animation::read(scene, target, p).unwrap_or_default();
        track.properties.push(timeline_property(p, value, anim.channel(target, p), f64::from(scene.fps)));
    }
    track
}

/// The UI state of a layer that a new timeline keeps: open, selected,
/// the selected properties.
struct Kept {
    target: Target,
    expanded: bool,
    selected: bool,
    properties: Vec<bool>,
}

#[derive(Default)]
pub struct Anim {
    /// The target of each layer of the timeline.
    targets: Vec<Target>,
    /// The active animation as the timeline has it (index and value): the
    /// last one shown or written.
    shown: Option<(usize, Animation)>,
    /// The document revision last looked at.
    seen: u64,
    /// The properties whose value field changed (layer, row), to write.
    values: Vec<(usize, usize)>,
}

impl Anim {
    /// Show the active animation of `doc`.
    pub fn new(ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &Doc) -> Anim {
        let mut anim = Anim::default();
        anim.rebuild(ui, widgets, view, timeline, doc.scene());
        anim.seen = doc.revision;
        anim
    }

    /// Make the timeline new from the active animation of `scene`.
    pub fn rebuild(&mut self, ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, scene: &Scene) {
        let kept: Vec<Kept> = self
            .targets
            .iter()
            .zip(&timeline.tracks)
            .map(|(&target, t)| Kept { target, expanded: t.expanded, selected: t.selected, properties: t.properties.iter().map(|p| p.selected).collect() })
            .collect();
        let fps = f64::from(scene.fps);
        let active = scene.active_animation.and_then(|i| Some((i, scene.animations.get(i)?.clone())));
        // the playhead stays at the same second when the frame rate changes
        if timeline.fps != fps && timeline.fps > 0.0 {
            timeline.playhead *= fps / timeline.fps;
        }
        timeline.fps = fps;
        timeline.tracks.clear();
        timeline.markers.clear();
        self.targets.clear();
        match &active {
            Some((_, a)) => {
                let range = (f64::from(a.range.0) * fps, f64::from(a.range.1.max(a.range.0)) * fps);
                let last = f64::from(a.duration()) * fps;
                timeline.start = 0.0f64.min(range.0);
                timeline.end = range.1.max(last).max(MIN_FRAMES).ceil();
                timeline.work_area = range;
                for (i, target) in a.targets().into_iter().enumerate() {
                    let mut track = layer(scene, a, target, i, (timeline.start, timeline.end));
                    track.expanded = true;
                    if let Some(k) = kept.iter().find(|k| k.target == target) {
                        track.expanded = k.expanded;
                        track.selected = k.selected;
                        for (p, &on) in track.properties.iter_mut().zip(&k.properties) {
                            p.selected = on;
                        }
                    }
                    timeline.tracks.push(track);
                    self.targets.push(target);
                }
            }
            None => {
                (timeline.start, timeline.end) = (0.0, 250.0);
                timeline.work_area = (0.0, 250.0);
            }
        }
        timeline.playhead = timeline.playhead.clamp(timeline.start, timeline.end);
        self.shown = active;
        self.values.clear();
        view.sync(ui, widgets, timeline).expect("timeline");
    }

    /// Follow the document: a new timeline when its active animation is
    /// not the one shown, new values for rows without keys. Cheap when the
    /// document did not change.
    pub fn sync(&mut self, ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &Doc) {
        if doc.revision == self.seen {
            return;
        }
        self.seen = doc.revision;
        let scene = doc.scene();
        let active = scene.active_animation.and_then(|i| Some((i, scene.animations.get(i)?)));
        let same = match (&self.shown, active) {
            (Some((i, a)), Some((j, b))) => *i == j && a == b,
            (None, None) => true,
            _ => false,
        } && timeline.fps == f64::from(scene.fps);
        let names_same = self.targets.iter().zip(&timeline.tracks).all(|(&t, track)| match t {
            Target::Object(id) => scene.get(id).is_some_and(|o| o.name == track.name),
            Target::Material(m) => scene.materials.get(m).is_some_and(|m| track.name.ends_with(m.name.as_str())),
        });
        if !same || !names_same {
            self.rebuild(ui, widgets, view, timeline, scene);
            return;
        }
        // rows without keys show the value the object has now
        let mut changed = false;
        for (track, &target) in timeline.tracks.iter_mut().zip(&self.targets) {
            for (row, &p) in track.properties.iter_mut().zip(properties(target)) {
                if row.animated() {
                    continue;
                }
                let Some(v) = animation::read(scene, target, p) else { continue };
                let v = v.map(f64::from);
                if row.value[..row.dims] != v[..row.dims] {
                    row.value[..row.dims].copy_from_slice(&v[..row.dims]);
                    changed = true;
                }
            }
        }
        if changed {
            view.sync(ui, widgets, timeline).expect("timeline");
        }
    }

    /// After an undo or a redo: a document step that put back another
    /// animation makes the timeline new; a timeline step changed the
    /// timeline, which goes into the document.
    pub fn after_undo(&mut self, ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &mut Doc) {
        let scene = doc.scene();
        let active = scene.active_animation.and_then(|i| Some((i, scene.animations.get(i)?)));
        let same = match (&self.shown, active) {
            (Some((i, a)), Some((j, b))) => *i == j && a == b,
            (None, None) => true,
            _ => false,
        } && timeline.fps == f64::from(scene.fps);
        if same {
            self.write_back(timeline, doc);
        } else {
            self.rebuild(ui, widgets, view, timeline, doc.scene());
            self.seen = doc.revision;
        }
    }

    /// A value field of a row changed (`Event::ValueChanged`).
    pub fn value_changed(&mut self, track: usize, property: usize) {
        if !self.values.contains(&(track, property)) {
            self.values.push((track, property));
        }
    }

    /// Put the timeline into the document's active animation (keys,
    /// curves, the work area) and the changed values of rows without
    /// keys into their objects. Not a document undo step (see the module
    /// docs).
    pub fn write_back(&mut self, timeline: &Timeline, doc: &mut Doc) {
        let Some((index, _)) = self.shown else { return };
        let fps = f64::from(doc.scene().fps);
        let scene = &mut doc.state.scene;
        let Some(anim) = scene.animations.get_mut(index) else { return };
        let mut channels = Vec::new();
        for (track, &target) in timeline.tracks.iter().zip(&self.targets) {
            for (row, &p) in track.properties.iter().zip(properties(target)) {
                if row.animated() {
                    channels.push(Channel { target, property: p, keys: channel_keys(row, p == Property::Rotation, fps) });
                }
            }
        }
        // channels of targets the timeline does not show stay
        anim.channels.retain(|c| !self.targets.contains(&c.target));
        anim.channels.extend(channels);
        anim.range = ((timeline.work_area.0 / fps) as f32, (timeline.work_area.1 / fps) as f32);
        let shown = anim.clone();
        for (track, row) in std::mem::take(&mut self.values) {
            let (Some(&target), Some(t)) = (self.targets.get(track), timeline.tracks.get(track)) else { continue };
            let (Some(&p), Some(r)) = (properties(target).get(row), t.properties.get(row)) else { continue };
            if !r.animated() {
                animation::write(scene, target, p, r.value.map(|v| v as f32));
            }
        }
        self.shown = Some((index, shown));
        doc.touch();
        self.seen = doc.revision;
    }

    /// Give every animated property its value at `frame`. Not an undo
    /// step: the keys are the data, the pose follows them.
    pub fn apply(&self, frame: f64, doc: &mut Doc) {
        if doc.editing() {
            return; // a drag in a view owns the transforms until it ends
        }
        let scene = &mut doc.state.scene;
        let (Some(index), fps) = (scene.active_animation, scene.fps) else { return };
        if scene.play(index, (frame / f64::from(fps)) as f32) {
            doc.touch();
        }
    }
}

/// Put keys at `frame` on location, rotation and scale of the selected
/// objects, in the active animation (a new one when there is none). One
/// undo step. False when nothing is selected.
pub fn insert_keys(doc: &mut Doc, frame: f64) -> bool {
    let selected = doc.scene().selected().to_vec();
    if selected.is_empty() {
        return false;
    }
    doc.edit("undo.add-keyframe", |d| {
        let scene = &mut d.state.scene;
        let index = match scene.active_animation.filter(|&i| i < scene.animations.len()) {
            Some(i) => i,
            None => new_animation(scene, "Action"),
        };
        let time = (frame / f64::from(scene.fps)) as f32;
        let mut anim = std::mem::replace(&mut scene.animations[index], Animation::new("", 0.0));
        for id in selected {
            for p in Property::OBJECT {
                anim.key_current(scene, Target::Object(id), p, time);
            }
        }
        // the range grows to the new key
        anim.range.1 = anim.range.1.max(time);
        scene.animations[index] = anim;
    });
    true
}

/// Add an empty animation (a unique name from `name`) and make it the
/// active one; returns its index.
pub fn new_animation(scene: &mut Scene, name: &str) -> usize {
    let name = scene.unique_animation_name(name);
    // 10 seconds, or as long as the active animation plays
    let end = scene.active_animation().map_or(10.0, |a| a.range.1.max(1.0));
    scene.animations.push(Animation::new(name, end));
    scene.active_animation = Some(scene.animations.len() - 1);
    scene.animations.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_keys_survive_the_round_trip() {
        let mut c = Channel::new(Target::Material(0), Property::Roughness);
        c.keys = vec![
            Key { time: 0.0, value: [0.0; 4], interp: KeyInterp::Cubic, in_tangent: [0.0; 4], out_tangent: [2.0, 0.0, 0.0, 0.0] },
            Key { time: 1.5, value: [1.0, 0.0, 0.0, 0.0], interp: KeyInterp::Step, in_tangent: [-1.0, 0.0, 0.0, 0.0], out_tangent: [0.0; 4] },
            Key::new(2.0, [0.5, 0.0, 0.0, 0.0]),
        ];
        let fps = 24.0;
        let row = timeline::Property::new("Roughness", 1).keys_from(keyframes(&c, fps));
        assert_eq!(row.keys()[1].time, 36.0, "keys sit at their frames");
        // the timeline curve is the curve that plays
        for frame in [3.0, 12.0, 30.0, 37.0, 45.0] {
            let played = c.sample((frame / fps) as f32).unwrap()[0];
            let shown = row.evaluate(frame)[0] as f32;
            assert!((played - shown).abs() < 1e-3, "frame {frame}: {played} vs {shown}");
        }
        let back = channel_keys(&row, false, fps);
        assert_eq!(back.len(), 3);
        assert_eq!(back.iter().map(|k| k.interp).collect::<Vec<_>>(), [KeyInterp::Cubic, KeyInterp::Step, KeyInterp::Linear]);
        assert!((back[0].out_tangent[0] - 2.0).abs() < 1e-4);
        assert!((back[1].in_tangent[0] + 1.0).abs() < 1e-4);
        assert!((back[1].time - 1.5).abs() < 1e-6);
    }
}
