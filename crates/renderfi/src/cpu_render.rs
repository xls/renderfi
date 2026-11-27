//! Drawing a UI on the CPU with fatmap: `Ui::render` and friends. Builds
//! without fatmap (the web, which draws with WebGPU) do not have this file.

use crate::{FrameStats, PixelRect, Surface, Ui};
use rf_render::FatmapRenderer;
use std::sync::Arc;

/// How [`Ui`] renders a frame on the CPU.
enum Draw<'a> {
    /// Everything, on the clear color.
    Full(u32),
    /// Everything, over what the target shows.
    Over,
    /// Only what changed since the last frame; the boxes go to the list.
    Changes(u32, &'a mut Vec<PixelRect>),
}

impl Ui {
    /// Update, then render into `target` with the CPU backend (fatmap).
    /// The surface size sets the viewport: `surface size / scale`.
    pub fn render_into(&mut self, target: &mut Surface, scale: f32) -> FrameStats {
        self.render_with(target, scale, Draw::Full(self.clear_color))
    }

    /// Update, then render into `target`, which still shows the frame this
    /// UI rendered into it last: only what changed is drawn (see
    /// `FatmapRenderer::render_changes`). The pixels are the same as after
    /// [`Ui::render_into`]. `damage` gets the boxes that were drawn, in
    /// device pixels: what a window has to show again. Empty: nothing
    /// changed. A window's renderer does this for every frame.
    pub fn render_changes_into(&mut self, target: &mut Surface, scale: f32, damage: &mut Vec<PixelRect>) -> FrameStats {
        self.render_with(target, scale, Draw::Changes(self.clear_color, damage))
    }

    /// Like [`Ui::render_into`], drawn on top of what `target` shows: an
    /// overlay UI (a tool over an app) is drawn after the app's.
    pub fn render_over(&mut self, target: &mut Surface, scale: f32) -> FrameStats {
        self.render_with(target, scale, Draw::Over)
    }

    fn render_with(&mut self, target: &mut Surface, scale: f32, draw: Draw) -> FrameStats {
        let (w, h) = (target.width() as f32 / scale, target.height() as f32 / scale);
        self.set_pixel_scale(scale);
        self.fill_cpu_targets();
        let threads = self.threads;
        let mut renderer = self.renderer.take().unwrap_or_else(|| FatmapRenderer::new(threads));
        let (dl, fonts) = self.prepare_frame(w, h);
        match draw {
            Draw::Full(clear) => renderer.render(dl, fonts, target, scale, clear),
            Draw::Over => renderer.render_over(dl, fonts, target, scale),
            Draw::Changes(clear, damage) => {
                damage.clear();
                damage.extend_from_slice(renderer.render_changes(dl, fonts, target, scale, clear));
            }
        }
        self.frame.stats.render_micros = renderer.stats().micros;
        self.frame.stats.glyphs = renderer.stats().glyphs;
        self.renderer = Some(renderer);
        self.frame.stats
    }

    /// The CPU path: draw the waiting render-target lists
    /// (`Ui::render_node_to_target`) into the pixels of their targets now.
    /// `render_into` does this by itself. A host that draws the display
    /// list with its own `FatmapRenderer` (rf-app's render thread) calls
    /// it before `prepare_frame`, on the UI thread: the targets' pixels
    /// are images of the UI.
    pub fn fill_cpu_targets(&mut self) {
        if self.target_jobs.is_empty() {
            return;
        }
        rf_trace::zone!("targets.fill");
        let threads = self.threads;
        let mut renderer = self.renderer.take().unwrap_or_else(|| FatmapRenderer::new(threads));
        self.run_target_jobs(&mut renderer);
        self.renderer = Some(renderer);
    }

    /// Update, then render to a new surface (`width x height` logical pixels).
    pub fn render(&mut self, width: u32, height: u32, scale: f32) -> Surface {
        let mut s = Surface::new(((width as f32 * scale).round() as u32).max(1), ((height as f32 * scale).round() as u32).max(1));
        self.render_into(&mut s, scale);
        s
    }

    pub fn render_to_png(&mut self, path: &std::path::Path, width: u32, height: u32, scale: f32) -> std::io::Result<FrameStats> {
        let s = self.render(width, height, scale);
        s.write_png(path)?;
        Ok(self.frame.stats)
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
            self.frame.repaint_outside();
        }
    }
}
