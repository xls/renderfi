//! A UI node that stays at a 3D point: a label next to an object, a small
//! toolbar at a selection, a name tag over a player.
//!
//! The node is a normal child of the 3D view's node with
//! `position: absolute; left: 0; top: 0`. [`Anchor3d::update`] moves it
//! with a CSS `transform`, which never runs layout: a frame in which the
//! camera moved costs one property per anchor, and a frame in which
//! nothing moved costs nothing. Behind the camera (or outside the depth
//! range) the node is hidden and takes no input.
//!
//! ```ignore
//! // once: a label that is a child of the view's node
//! let mut tag = Anchor3d::new(label, [0.0, 1.5, 0.0]);
//! // each frame the camera or the point changed:
//! tag.update(&mut ui, &camera);
//! ```

use crate::{NodeId, Ui};
use rf_render::camera::Camera;

/// Keeps `node` at a 3D point of a view (see the module text).
#[derive(Clone, Debug)]
pub struct Anchor3d {
    pub node: NodeId,
    /// The point in the world.
    pub point: [f32; 3],
    /// Added on screen, in pixels: where the node's top left goes
    /// relative to the point (`(8.0, -10.0)`: to the right and a little up).
    pub offset: (f32, f32),
    /// What the node was last set to: its place in device-pixel steps,
    /// `None` while hidden. Unknown before the first update.
    shown: Option<Option<(i32, i32)>>,
}

impl Anchor3d {
    pub fn new(node: NodeId, point: [f32; 3]) -> Anchor3d {
        Anchor3d { node, point, offset: (0.0, 0.0), shown: None }
    }

    /// The same anchor with its top left `offset` pixels from the point.
    pub fn with_offset(mut self, x: f32, y: f32) -> Anchor3d {
        self.offset = (x, y);
        self
    }

    /// Put the node where `camera` sees the point. `camera.width` and
    /// `camera.height` are the size of the view's node in logical pixels.
    /// Returns true when the node is shown. Nothing is set when the node
    /// is already there.
    pub fn update(&mut self, ui: &mut Ui, camera: &Camera) -> bool {
        // quarter pixels: fine enough to look smooth, coarse enough that a
        // resting camera sets nothing
        let place = camera.project(self.point).filter(|p| (0.0..=1.0).contains(&p[2])).map(|p| (((p[0] + self.offset.0) * 4.0).round() as i32, ((p[1] + self.offset.1) * 4.0).round() as i32));
        if self.shown == Some(place) {
            return place.is_some();
        }
        let was_shown = matches!(self.shown, Some(Some(_)));
        if let Some((x, y)) = place {
            let _ = ui.set(self.node, "transform", format!("translate({}px, {}px)", x as f32 / 4.0, y as f32 / 4.0));
        }
        if self.shown.is_none() || was_shown != place.is_some() {
            let _ = ui.set(self.node, "opacity", if place.is_some() { 1.0 } else { 0.0 });
            let _ = ui.set(self.node, "pointer-events", if place.is_some() { "auto" } else { "none" });
        }
        self.shown = Some(place);
        place.is_some()
    }
}
