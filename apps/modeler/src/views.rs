//! Fills the pictures of the 3D views (the `<viewport-3d>` widgets).
//!
//! Each view says what it wants drawn as a `Scene3d`
//! (`Viewport::take_scene`), and only when something changed: the
//! document, the camera, the size or the shading mode. With a GPU
//! renderer the scene goes to a render target: the GPU draws it with 4x
//! MSAA at device resolution and the widget shows the texture (no pixels
//! are copied). Without one (a build with the feature `cpu-renderer` that
//! found no GPU), the CPU draws the same scene (`rf_render::soft3d`) into
//! the pixels of an image.

use crate::viewport::Viewport;
use renderfi::{NodeId, Ui};
use rf_render::gpu::RenderTargets;
#[cfg(any(feature = "cpu-renderer", test))]
use rf_render::soft3d::Soft3d;
use std::collections::HashMap;

#[derive(Default)]
pub struct Views {
    /// The CPU renderers by image name (made when there is no GPU renderer).
    #[cfg(any(feature = "cpu-renderer", test))]
    soft: HashMap<String, Soft3d>,
    /// How many scenes each view image got (tests count draws with it).
    pub scenes: HashMap<String, u64>,
    /// The views were told that the GPU may pick for them.
    asked: bool,
}

impl Views {
    pub fn new() -> Views {
        Views::default()
    }

    /// The nodes of all 3D views.
    pub fn nodes(ui: &Ui) -> Vec<NodeId> {
        ui.find_by_class("view").into_iter().filter(|&n| ui.is_native(n)).collect()
    }

    /// The 3D views on show. A hidden view (a layout without it) has the
    /// class `hidden`: it is not drawn and takes no pointer.
    pub fn shown(ui: &Ui) -> Vec<NodeId> {
        Views::nodes(ui).into_iter().filter(|&n| !ui.has_class(n, "hidden")).collect()
    }

    /// True while a shown view has no picture yet: its widget is made by
    /// the first layout, after this frame's `update`. The app then asks
    /// for one more frame (natively the window's first events give it
    /// one; a web page sends no such events).
    pub fn waiting(&self, ui: &mut Ui) -> bool {
        Views::shown(ui).into_iter().any(|n| ui.with_native::<Viewport, _>(n, |v, _| v.name().to_string()).is_none_or(|name| !self.scenes.contains_key(&name)))
    }

    // region: views-update
    /// Draw the views that changed. `scale`: device pixels per logical
    /// pixel (sharp on HiDPI). Returns true when a view changed (a new
    /// frame is needed).
    pub fn update<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, mut gpu: Option<&mut R>) -> bool {
        let mut changed = false;
        for node in Views::shown(ui) {
            let Some(Some((name, width, height, scene))) = ui.with_native::<Viewport, _>(node, |view, cx| view.take_scene(cx, scale)) else { continue };
            changed = true;
            *self.scenes.entry(name.clone()).or_default() += 1;
            match gpu.as_deref_mut() {
                Some(gpu) => {
                    // the image shows the target; the GPU makes its texture
                    ui.create_target(&name, width, height);
                    gpu.set_target_scene(&name, scene);
                }
                #[cfg(any(feature = "cpu-renderer", test))]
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
                // no CPU renderer in this build: without a GPU nothing draws
                #[cfg(not(any(feature = "cpu-renderer", test)))]
                None => {
                    let _ = (width, height, scene);
                }
            }
        }
        changed
    }
    // endregion

    /// Picking on the GPU for the hover highlight: hand out the pixels
    /// that arrived, and send the reads the views want now. A view draws
    /// its id picture into a target of its own (no image shows it) and
    /// reads the pixel under the pointer; the answer comes with a later
    /// frame, so nothing waits. True when a read was sent: the frame that
    /// carries it must be drawn. Call it before `update`.
    // region: views-pick
    pub fn pick<R: RenderTargets>(&mut self, ui: &mut Ui, scale: f32, gpu: &mut R) -> bool {
        let nodes = Views::shown(ui);
        for read in gpu.take_target_pixels() {
            for &node in &nodes {
                if ui.with_native::<Viewport, _>(node, |view, cx| view.id_result(cx, read.ticket, &read.pixels)) == Some(true) {
                    break;
                }
            }
        }
        let mut sent = false;
        for &node in &nodes {
            if !self.asked {
                ui.with_native::<Viewport, _>(node, |view, _| view.set_gpu_picking(true));
            }
            let Some(Some(request)) = ui.with_native::<Viewport, _>(node, |view, cx| view.take_id_request(cx, scale)) else { continue };
            let ticket = gpu.create_target(&request.target, request.size.0, request.size.1).ok().and_then(|()| {
                if let Some(scene) = request.scene {
                    gpu.set_target_scene(&request.target, scene);
                }
                gpu.request_target_pixels(&request.target, request.rect)
            });
            ui.with_native::<Viewport, _>(node, |view, cx| view.id_requested(cx, ticket));
            sent |= ticket.is_some();
        }
        self.asked = true;
        sent
    }
    // endregion
}
