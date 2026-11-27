//! Render targets on the UI side: `<image src="name"/>` shows a texture the
//! renderer fills, instead of pixels from `set_image`.
//!
//! The UI does not know which renderer draws it, so it only records what
//! must happen:
//! - `create_target` makes the image of a target (a name and a size). A GPU
//!   backend makes the texture when a frame shows it and fills it with a
//!   3D scene or app code (`rf_render::gpu::RenderTargets`).
//! - `render_to_target` and `render_node_to_target` queue a display list for
//!   a target (UI to texture). The CPU renderer draws the queue in
//!   `render_into`; a GPU app takes it with `take_target_jobs` and gives each
//!   job to its backend's `run_target_job`.
//! - `destroy_target` queues the end of a target the same way: the job
//!   tells the backend to free the texture. The app calls nothing else.

use crate::{DisplayList, Error, NodeId, Ui};
use rf_render::gpu::TargetJob;
use rf_render::{FatmapRenderer, Image, Surface};
use std::sync::Arc;

impl Ui {
    /// Make `<image src="name"/>` show the render target `name`, a texture of
    /// `width x height` device pixels, or give the target a new size (its
    /// content is lost). The same size again does nothing.
    ///
    /// The image node behaves like one with app pixels (fit, clip, corner
    /// radius). Its natural size is `width x height` logical pixels.
    pub fn create_target(&mut self, name: &str, width: u32, height: u32) {
        let same = self.images.get(name).is_some_and(|i| i.target_name().is_some() && (i.width, i.height) == (width, height));
        if !same {
            self.images.insert(name.to_string(), Arc::new(Image::target(name, width, height)));
            self.frame.invalidate(); // the natural size may change the layout
        }
    }

    /// Size of the render target `name` in device pixels.
    pub fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.images.get(name).filter(|i| i.target_name().is_some()).map(|i| (i.width, i.height))
    }

    /// Forget the target: the image node shows nothing, and the renderer
    /// frees the texture. That goes through the jobs a GPU app hands to its
    /// backend anyway (`take_target_jobs`, `run_target_job`), so this is
    /// the one call that ends a target.
    pub fn destroy_target(&mut self, name: &str) {
        // lists still waiting for it are not drawn
        self.target_jobs.retain(|j| j.name != name);
        if self.target_size(name).is_some() {
            self.remove_image(name);
            self.target_jobs.push(TargetJob::destroy(name));
            self.frame.invalidate_paint(); // a frame hands the job on
        }
    }

    /// Draw `list` into the target `name` before the next frame.
    /// `scale` = device pixels per logical pixel; `clear` is straight alpha
    /// 0xAARRGGBB. A newer list for the same target replaces a waiting one.
    pub fn render_to_target(&mut self, name: &str, list: DisplayList, scale: f32, clear: u32) -> Result<(), Error> {
        let Some((width, height)) = self.target_size(name) else {
            return Err(Error::InvalidArgument("no render target with this name (create_target makes one)"));
        };
        // (a waiting `destroy` stays: it ends the texture this target had before)
        self.target_jobs.retain(|j| j.name != name || j.destroy);
        self.target_jobs.push(TargetJob { name: name.to_string(), width, height, list, scale, clear, destroy: false });
        self.frame.invalidate_paint(); // a new frame is needed
        Ok(())
    }

    /// Draw `node` and its subtree into the target `name` (a thumbnail, a
    /// cached panel), with the node's top left corner at the target's.
    /// Uses the layout of the last `update`.
    pub fn render_node_to_target(&mut self, name: &str, node: NodeId, scale: f32, clear: u32) -> Result<(), Error> {
        let list = self.node_display_list(node)?;
        self.render_to_target(name, list, scale, clear)
    }

    /// The display list of `node` and its subtree, with the node's top left
    /// corner at 0,0. Uses the layout of the last `update`.
    pub fn node_display_list(&mut self, node: NodeId) -> Result<DisplayList, Error> {
        if self.frame.layout(node).is_none() {
            return Err(Error::InvalidArgument("the node has no layout (call update first)"));
        }
        let edit = self.edit_view();
        let native = crate::native::PaintHook::new(&self.native, &self.fonts, self.font_set, &self.vectors, self.now(), self.input.focused);
        Ok(self.frame.subtree_list(node, &self.ctx, &self.input.scroll, edit, &self.images, &self.drawings, native))
    }

    /// The display lists waiting for their targets. A GPU app calls this
    /// before each frame and gives every job to its backend
    /// (`RenderTargets::run_target_job`).
    pub fn take_target_jobs(&mut self) -> Vec<TargetJob> {
        std::mem::take(&mut self.target_jobs)
    }

    /// The CPU path: draw the waiting lists into the pixels of their targets.
    pub(crate) fn run_target_jobs(&mut self, renderer: &mut FatmapRenderer) {
        // (a destroyed target has no image any more: nothing to free here)
        for job in std::mem::take(&mut self.target_jobs).into_iter().filter(|j| !j.destroy) {
            let Some(image) = self.images.get(&job.name).filter(|i| i.target_name().is_some()) else { continue };
            let (width, height) = (image.width.max(1), image.height.max(1));
            let mut surface = Surface::new(width, height);
            renderer.render(&job.list, &self.fonts, &mut surface, job.scale, job.clear);
            let pixels = surface.rows().flat_map(|row| row[..width as usize].iter().copied()).collect();
            let filled = image.next(width, height, pixels);
            self.images.insert(job.name, Arc::new(filled));
            self.frame.invalidate_paint();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;
    use rf_render::Cmd;

    fn ui() -> Ui {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(
                r##"<box style="flex-direction: column; align-items: flex-start; padding: 10; gap: 10; background-color: #000000">
                  <box id="card" style="width: 40; height: 20; background-color: #ff0000"><box style="width: 10; height: 10; background-color: #0000ff"/></box>
                  <image id="thumb" src="copy" style="width: 40; height: 20"/>
                </box>"##,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        ui
    }

    #[test]
    fn a_subtree_drawn_into_a_target_shows_in_its_image() {
        let mut ui = ui();
        ui.create_target("copy", 40, 20);
        assert_eq!(ui.target_size("copy"), Some((40, 20)));
        // no content yet: the image shows nothing
        let s = ui.render(100, 80, 1.0);
        assert_eq!((s.pixel(15, 15), s.pixel(15, 45)), (0xFF00_00FF, 0xFF00_0000));
        assert!(ui.take_warnings().is_empty());

        let card = ui.find("card").unwrap();
        ui.render_node_to_target("copy", card, 1.0, 0xFF00_0000).unwrap();
        assert!(ui.needs_render(100.0, 80.0), "a waiting target needs a frame");
        // the CPU renderer draws the card into the target, then the frame
        let s = ui.render(100, 80, 1.0);
        assert_eq!((s.pixel(15, 45), s.pixel(40, 55)), (0xFF00_00FF, 0xFFFF_0000), "the thumb shows the card");
        assert!(!ui.needs_render(100.0, 80.0));
        // unknown targets and nodes are errors
        assert!(ui.render_node_to_target("nothing", card, 1.0, 0).is_err());
        ui.destroy_target("copy");
        assert_eq!(ui.target_size("copy"), None);
    }

    #[test]
    fn a_gpu_app_takes_the_waiting_lists() {
        let mut ui = ui();
        ui.create_target("copy", 80, 40);
        ui.update(100.0, 80.0);
        let frame_cmds = ui.display_list().len();
        // the frame's list shows the target by name
        let shown = ui.display_list().cmds.iter().find_map(|c| if let Cmd::Image { image, .. } = c { image.target_name().cloned() } else { None });
        assert_eq!(shown.as_deref(), Some("copy"));

        let card = ui.find("card").unwrap();
        ui.render_node_to_target("copy", card, 2.0, 0xFF00_0000).unwrap();
        let jobs = ui.take_target_jobs();
        assert_eq!((jobs.len(), jobs[0].name.as_str(), jobs[0].scale), (1, "copy", 2.0));
        // the card and its child, moved to the corner
        let rects: Vec<_> = jobs[0].list.cmds.iter().filter_map(|c| if let Cmd::Rect { rect, .. } = c { Some((rect.x, rect.y, rect.width)) } else { None }).collect();
        assert_eq!(rects, [(0.0, 0.0, 40.0), (0.0, 0.0, 10.0)]);
        assert!(ui.take_target_jobs().is_empty());
        assert_eq!(ui.display_list().len(), frame_cmds, "the frame's own list is kept");

        // destroying the target tells the backend through the same queue
        ui.render_node_to_target("copy", card, 2.0, 0xFF00_0000).unwrap();
        ui.destroy_target("copy");
        assert!(ui.needs_render(100.0, 80.0), "a frame hands the job on");
        let jobs = ui.take_target_jobs();
        assert_eq!(jobs.iter().map(|j| (j.name.as_str(), j.destroy)).collect::<Vec<_>>(), [("copy", true)], "the waiting list is dropped");
        // made again right away: the old texture goes first, then the new list is drawn
        ui.create_target("copy", 80, 40);
        ui.destroy_target("copy");
        ui.create_target("copy", 20, 10);
        ui.update(100.0, 80.0);
        ui.render_node_to_target("copy", card, 1.0, 0xFF00_0000).unwrap();
        let jobs = ui.take_target_jobs();
        assert_eq!(jobs.iter().map(|j| (j.destroy, j.width)).collect::<Vec<_>>(), [(true, 0), (false, 20)]);
        // a target that never was: nothing to do
        ui.destroy_target("nothing");
        assert!(ui.take_target_jobs().is_empty());
    }
}
