//! Fills the pictures of the 3D views (the `<viewport-3d>` widgets).
//!
//! Each view says what it wants drawn as a `Scene3d`
//! (`Viewport::take_scene`), and only when something changed: the
//! document, the camera, the size or the shading mode. With a GPU
//! renderer the scene goes to a render target: the GPU draws it with 4x
//! MSAA at device resolution and the widget shows the texture (no pixels
//! are copied). Without one, the CPU draws the same scene
//! (`rf_render::soft3d`) into the pixels of an image.

use crate::viewport::Viewport;
use renderfi::{NodeId, Ui};
use rf_render::gpu::RenderTargets;
use rf_render::soft3d::Soft3d;
use std::collections::HashMap;

#[derive(Default)]
pub struct Views {
    /// The CPU renderers by image name (made when there is no GPU renderer).
    soft: HashMap<String, Soft3d>,
}

impl Views {
    pub fn new() -> Views {
        Views::default()
    }

    /// The nodes of all 3D views.
    pub fn nodes(ui: &Ui) -> Vec<NodeId> {
        ui.find_by_class("view").into_iter().filter(|&n| ui.is_native(n)).collect()
    }

    /// Draw the views that changed. `scale`: device pixels per logical
    /// pixel (sharp on HiDPI). Returns true when a view changed (a new
    /// frame is needed).
    pub fn update<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, mut gpu: Option<&mut R>) -> bool {
        let mut changed = false;
        for node in Views::nodes(ui) {
            let Some(Some((name, width, height, scene))) = ui.with_native::<Viewport, _>(node, |view, cx| view.take_scene(cx, scale)) else { continue };
            changed = true;
            match gpu.as_deref_mut() {
                Some(gpu) => {
                    // the image shows the target; the GPU makes its texture
                    ui.create_target(&name, width, height);
                    gpu.set_target_scene(&name, scene);
                }
                None => {
                    let soft = self.soft.entry(name.clone()).or_insert_with(|| {
                        let mut soft = Soft3d::new(1, 1);
                        soft.set_msaa(4); // smooth edges
                        soft
                    });
                    soft.resize(width, height);
                    soft.render(&scene);
                    ui.set_image(&name, width, height, soft.pixels());
                }
            }
        }
        changed
    }
}
