//! Object transforms in the timeline (rf-timeline): keyframes and playback.
//!
//! Every object of the scene has a layer in the timeline with three
//! properties: Location, Rotation (degrees, x y z) and Scale. K in a 3D
//! view (Object > Insert Keyframe) puts a key at the playhead on each of
//! them for the selected objects. When the playhead moves (playback,
//! scrubbing, the Frame field), every property that has keys gives its
//! value at that frame to its object, and the 3D views show it.
//!
//! The timeline's own editing (move keys, change curves, delete) works on
//! these keys as on any others, and undoes through the same stack.

use crate::doc::Doc;
use mesh::{ObjectId, Quat, Vec3};
use renderfi::Ui;
use rf_timeline::edit::Target;
use rf_timeline::{Edit, LayerKind, Property, Timeline, TimelineView, Track};
use rf_widgets::Widgets;

/// The properties of an object's layer, in this order.
const PROPERTIES: [&str; 3] = ["Location", "Rotation", "Scale"];
const COLORS: [u32; 4] = [0xFFD0_6A8C, 0xFF6C_B46A, 0xFF5A_8CD8, 0xFFC0_9050];

#[derive(Default)]
pub struct Anim {
    /// The object of each track, in track order, with the name the track has.
    links: Vec<(ObjectId, String)>,
}

fn layer(name: &str, index: usize, end: f64) -> Track {
    Track::layer(name, LayerKind::Null, COLORS[index % COLORS.len()], 0.0, end)
        .with(Property::new(PROPERTIES[0], 3).unit(" m").precision(2).step(0.1))
        .with(Property::new(PROPERTIES[1], 3).unit("°").precision(1).step(1.0))
        .with(Property::new(PROPERTIES[2], 3).precision(2).step(0.1).value(&[1.0, 1.0, 1.0]))
        .expanded(true)
}

impl Anim {
    /// Replace the timeline's layers with one per object of `doc`.
    pub fn new(ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &Doc) -> Anim {
        timeline.tracks.clear();
        timeline.markers.clear();
        timeline.playhead = 1.0;
        let mut anim = Anim::default();
        anim.frame(ui, widgets, view, timeline, doc);
        // also when the scene is empty: the demo layers are gone
        view.sync(ui, widgets, timeline).expect("timeline");
        anim
    }

    /// Make the layers follow the scene: a layer for each new object, none
    /// for a deleted one, the object's name. Cheap when nothing changed.
    pub fn frame(&mut self, ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &Doc) {
        let scene = doc.scene();
        let wanted: Vec<(ObjectId, &str)> = scene.hierarchy().into_iter().filter_map(|(id, _)| Some((id, scene.get(id)?.name.as_str()))).collect();
        if wanted.len() == self.links.len() && wanted.iter().zip(&self.links).all(|(w, l)| w.0 == l.0 && w.1 == l.1) {
            return;
        }
        // keep the layers (and their keys) of objects that are still there
        let mut old: Vec<(ObjectId, Track)> = self.links.drain(..).map(|l| l.0).zip(timeline.tracks.drain(..)).collect();
        for (i, (id, name)) in wanted.into_iter().enumerate() {
            let mut track = match old.iter().position(|(o, _)| *o == id) {
                Some(p) => old.swap_remove(p).1,
                None => layer(name, i, timeline.end),
            };
            track.name = name.to_string();
            timeline.tracks.push(track);
            self.links.push((id, name.to_string()));
        }
        view.sync(ui, widgets, timeline).expect("timeline");
    }

    /// Put a key at the playhead on location, rotation and scale of the
    /// selected objects. Returns the edit for the undo stack.
    pub fn insert_keys(&mut self, ui: &mut Ui, widgets: &Widgets, view: &mut TimelineView, timeline: &mut Timeline, doc: &Doc) -> Option<Edit> {
        self.frame(ui, widgets, view, timeline, doc);
        let scene = doc.scene();
        let tracks: Vec<usize> = self.links.iter().enumerate().filter(|(_, l)| scene.is_selected(l.0)).map(|(i, _)| i).collect();
        if tracks.is_empty() {
            return None;
        }
        let targets: Vec<Target> = tracks.iter().flat_map(|&t| (0..PROPERTIES.len()).map(move |p| Target::Property(t, p))).collect();
        let mut edit = Edit::begin("timeline.undo.add-keyframe", timeline, &targets);
        let frame = timeline.playhead;
        for &t in &tracks {
            let Some(fields) = doc.transform_fields(self.links[t].0) else { continue };
            for (property, v) in timeline.tracks[t].properties.iter_mut().zip(fields) {
                property.set_key(frame, [v[0], v[1], v[2], 0.0]);
            }
        }
        edit.finish(timeline);
        view.sync(ui, widgets, timeline).expect("timeline");
        Some(edit)
    }

    /// Give every object the values its keyed properties have at `frame`.
    /// Not an undo step: the keys are the data, the pose follows them.
    pub fn apply(&self, timeline: &Timeline, frame: f64, doc: &mut Doc) {
        if doc.editing() {
            return; // a drag in a view owns the transforms until it ends
        }
        let mut changed = false;
        for ((id, _), track) in self.links.iter().zip(&timeline.tracks) {
            let Some(object) = doc.state.scene.get_mut(*id) else { continue };
            let mut t = object.transform;
            for (row, property) in track.properties.iter().enumerate().filter(|(_, p)| p.animated()) {
                let v = property.evaluate(frame);
                let v = Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32);
                match row {
                    0 => t.translation = v,
                    1 => t.rotation = Quat::from_euler_xyz(v.x.to_radians(), v.y.to_radians(), v.z.to_radians()),
                    _ => t.scale = v,
                }
            }
            if t != object.transform {
                object.transform = t;
                changed = true;
            }
        }
        if changed {
            doc.touch();
        }
    }
}
