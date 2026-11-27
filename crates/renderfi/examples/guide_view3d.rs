//! A UI node that stays at a 3D point (`Anchor3d`), for
//! docs/guide/custom-widgets-modeler.md.
//!
//!   cargo run --release -p renderfi --example guide_view3d   # -> out/guide/anchor3d.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Anchor3d, Ui};
use rf_render::camera::Camera;
use rf_render::scene3d::Scene3d;
use rf_render::soft3d::{IDENTITY4, Mesh, Soft3d, look_at, perspective};
use std::sync::Arc;

pub fn main() {
    anchor();
}

// region: anchor3d
const TAGGED: &str = r##"
<box class="app">
  <style>
    .scene { overflow: hidden; border-radius: 6 }
    .tag { position: absolute; left: 0; top: 0; padding: 2 6; border-radius: 4; background-color: #000000b0 }
  </style>
  <box id="scene" class="scene grow">
    <image src="scene" fit="fill" class="grow"/>
    <text id="tag" class="tag">Cube</text>
  </box>
</box>"##;

/// A cube with a name tag that stays at one of its corners while the camera turns.
pub struct Tagged {
    soft: Soft3d,
    cube: Arc<Mesh>,
    tag: Anchor3d,
    /// The camera's angle around the cube.
    pub yaw: f32,
}

impl Tagged {
    /// Call it before the first `Ui::update`: an `image` needs pixels from the start.
    pub fn prepare(ui: &mut Ui) {
        ui.set_image("scene", 1, 1, vec![0xFF2C_2F36]);
    }

    /// Call it when the markup is loaded: the tag is a child of the view's node.
    pub fn new(ui: &Ui) -> Tagged {
        let label = ui.find("tag").expect("the tag");
        // the point in the world, and where the tag's top left goes from there (pixels)
        let tag = Anchor3d::new(label, [1.0, 1.0, 1.0]).with_offset(8.0, -10.0);
        Tagged { soft: Soft3d::new(1, 1), cube: Arc::new(Mesh::cube(1.0)), tag, yaw: 0.6 }
    }

    /// The camera for the view's size in logical pixels: the picture and the tag use the same one.
    pub fn camera(&self, ui: &Ui) -> Option<Camera> {
        let rect = ui.layout(ui.find("scene")?)?.rect;
        let eye = [6.0 * self.yaw.sin(), 3.0, 6.0 * self.yaw.cos()];
        let view = look_at(eye, [0.0, 0.3, 0.0], [0.0, 1.0, 0.0]);
        Some(Camera::new(view, perspective(0.8, rect.width / rect.height, 0.1, 50.0), rect.width, rect.height))
    }

    /// Call it after an update (the layout is known), each time the camera or the point changed.
    /// True while the tag shows. Moving the tag sets a CSS transform: no layout runs.
    pub fn frame(&mut self, ui: &mut Ui, scale: f32) -> bool {
        let Some(camera) = self.camera(ui) else { return false };
        let (w, h) = ((camera.width * scale).round().max(1.0) as u32, (camera.height * scale).round().max(1.0) as u32);
        let mut scene = Scene3d::new(0xFF2C_2F36, camera.view, camera.projection);
        scene.lit(&self.cube, IDENTITY4, 0xFFCC_8844);
        self.soft.resize(w, h);
        self.soft.render(&scene);
        ui.set_image("scene", w, h, self.soft.pixels());
        self.tag.update(ui, &camera)
    }
}
// endregion

fn anchor() {
    let mut ui = base_ui();
    Tagged::prepare(&mut ui);
    let mut h = Harness::new(ui, TAGGED, (520.0, 360.0));
    let mut tagged = Tagged::new(&h.ui);
    let place = |h: &Harness, t: &Tagged| {
        let scene = h.ui.screen_rect(h.ui.find("scene").unwrap()).unwrap();
        let tag = h.ui.screen_rect(h.ui.find("tag").unwrap()).unwrap();
        let want = t.camera(&h.ui).unwrap().project([1.0, 1.0, 1.0]).unwrap();
        (tag.x - scene.x - want[0], tag.y - scene.y - want[1])
    };
    assert!(tagged.frame(&mut h.ui, 1.0));
    h.frame();
    // the tag's top left is at the point plus the offset, to a quarter pixel
    let (dx, dy) = place(&h, &tagged);
    assert!((dx - 8.0).abs() < 0.3 && (dy + 10.0).abs() < 0.3, "{dx} {dy}");
    let first = h.ui.screen_rect(h.ui.find("tag").unwrap()).unwrap();
    // a resting camera sets nothing, and no layout runs when the camera turns
    assert!(tagged.frame(&mut h.ui, 1.0));
    tagged.yaw = 1.4;
    assert!(tagged.frame(&mut h.ui, 1.0));
    assert!(!h.ui.update(h.size.0, h.size.1).relayout, "moving an anchor runs no layout");
    h.frame();
    let (dx, dy) = place(&h, &tagged);
    assert!((dx - 8.0).abs() < 0.3 && (dy + 10.0).abs() < 0.3, "{dx} {dy}");
    let second = h.ui.screen_rect(h.ui.find("tag").unwrap()).unwrap();
    assert!(first.x != second.x || first.y != second.y, "the tag follows the camera");
    h.png("anchor3d");
    // a point behind the camera has no place on screen: the tag hides
    let behind = Camera::new(look_at([0.0, 1.0, -3.0], [0.0, 1.0, -9.0], [0.0, 1.0, 0.0]), perspective(0.8, 1.5, 0.1, 50.0), 300.0, 200.0);
    let label = h.ui.find("tag").unwrap();
    let mut tag = Anchor3d::new(label, [0.0, 1.0, 0.0]);
    assert!(!tag.update(&mut h.ui, &behind));
    h.frame();
    h.no_problems("anchor3d");
}
