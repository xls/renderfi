//! [`FrameCounter`]: the numbers of GPU frames without a GPU.
//!
//! A test harness that runs headless (no GPU, the CPU renderer or none)
//! still wants to know what its pages cost on a GPU: draw calls, render
//! passes, pictures made, bytes uploaded. All of that is decided by the
//! [`Builder`], which touches no GPU API. A `FrameCounter` runs the builder
//! for each frame and does the bookkeeping of
//! [`GpuRenderer`](super::GpuRenderer) for one image that keeps its
//! picture (the offscreen image, or a window with one image): it "uploads"
//! the atlas, keeps track of what the buffers of the frame slots hold, and
//! counts the calls of the frame's steps. It draws nothing.
//!
//! The counts are those of a GPU frame of the same lists in the same
//! order with the same options (`crates/rf-render/tests/gpu/counts.rs`
//! compares them on a real GPU). Times are not counted: there is no GPU.
//!
//! ```ignore
//! let mut counter = FrameCounter::new(BuilderOptions::default(), true);
//! // each frame:
//! let (list, fonts) = ui.prepare_frame(width, height);
//! let stats = counter.frame(list, fonts, device_width, device_height, scale, clear);
//! assert!(stats.render_passes <= 3 && stats.pictures_made_again == 0);
//! ```

use super::keep::Changed;
use super::{Builder, BuilderOptions, Coverage, FRAMES_IN_FLIGHT, Frame, FrameRing, FrameStats, PageRef, PageUpload, PipelineKind, RenderStats, Step, draws, plan_uploads};
use crate::DisplayList;
use crate::damage::PixelRect;
use rf_text::FontCollection;

/// The calls of the steps of a frame (see [`count_steps`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepCounts {
    pub draws: usize,
    pub passes: usize,
    pub pipelines: usize,
    pub textures: usize,
    pub copies: usize,
}

/// Count what a renderer records for the steps of `frame`: the same rules
/// as `GpuRenderer` (a pass binds its pipeline and its textures anew; a
/// draw call binds what differs from the call before). `parts`: the boxes
/// of the frame's target that are drawn (`None`: all of it); a batch that
/// touches none of them is left out.
pub fn count_steps(frame: &Frame, parts: Option<&[PixelRect]>) -> StepCounts {
    let mut c = StepCounts::default();
    for step in frame.steps {
        let (to, first, count) = match *step {
            Step::Copy { .. } => {
                c.copies += 1;
                continue;
            }
            Step::Draw { target, first, count, .. } => (target, first, count),
        };
        c.passes += 1;
        let batches = &frame.batches[first as usize..(first + count) as usize];
        let parts = parts.filter(|_| to.is_none());
        let mut bound: [Option<PageRef>; 2] = [None; 2];
        let mut pipeline: Option<PipelineKind> = None;
        for part in 0..parts.map_or(1, <[PixelRect]>::len) {
            let rect = parts.map(|rects| {
                let r = rects[part];
                [r.x0, r.y0, r.x1, r.y1].map(|v| v as f32)
            });
            for (index, batch) in batches.iter().enumerate().filter(|(_, b)| b.count > 0 && rect.is_none_or(|r| b.touches(r))) {
                let Some(draw) = draws(std::slice::from_ref(batch)).next() else { continue };
                if super::Background::without(frame.background, first as usize + index, draw.first, draw.count).1 == 0 {
                    continue;
                }
                if pipeline.replace(draw.pipeline) != Some(draw.pipeline) {
                    c.pipelines += 1;
                }
                for (index, page) in [draw.mask, draw.color].into_iter().enumerate() {
                    if bound[index] != Some(page) {
                        bound[index] = Some(page);
                        c.textures += 1;
                    }
                }
                c.draws += 1;
            }
        }
    }
    c
}

/// Counts GPU frames without a GPU: see the module text.
pub struct FrameCounter {
    builder: Builder,
    lcd: bool,
    ring: FrameRing,
    uploads: Vec<PageUpload>,
    /// The size, scale and clear color of the last frame.
    last: Option<((u32, u32), u32, u32)>,
    /// For each slot: what changed since its buffers were written.
    slots: [Option<Changed>; FRAMES_IN_FLIGHT],
    stats: FrameStats,
}

impl FrameCounter {
    /// `options`: those of the renderer to count for (a picture budget of
    /// `None` is [`PICTURE_BUDGET`](super::PICTURE_BUDGET): there is no
    /// GPU to ask for its memory). `lcd`: the GPU would draw LCD text as
    /// such (every desktop GPU does; a phone has gray text anyway).
    pub fn new(options: BuilderOptions, lcd: bool) -> FrameCounter {
        FrameCounter { builder: Builder::new(options), lcd, ring: FrameRing::default(), uploads: Vec::new(), last: None, slots: [None; FRAMES_IN_FLIGHT], stats: FrameStats::default() }
    }

    /// Count one frame of `list` for a target of `width x height` device
    /// pixels (`scale`: device pixels per logical pixel, `clear`: straight
    /// alpha 0xAARRGGBB). Returns the numbers a GPU renderer gives for it.
    pub fn frame(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32, clear: u32) -> RenderStats {
        let slot = self.ring.advance();
        self.builder.set_lcd(self.lcd && clear >> 24 == 0xFF);
        self.builder.set_clear(clear);
        self.builder.build(list, fonts, width, height, scale);
        let build = self.builder.stats();
        // the one image has the picture of the frame before, when that
        // frame had the same view
        let this = Some(((width, height), scale.to_bits(), clear));
        let follows = self.last == this;
        self.last = this;
        let damage: Option<Vec<PixelRect>> = self.builder.damage().filter(|_| follows).map(<[PixelRect]>::to_vec);
        let changed = self.builder.changed();
        let join = |a: (u32, u32), b: (u32, u32)| (a.0.min(b.0), a.1.max(b.1));
        for slot in self.slots.iter_mut().flatten() {
            *slot = Changed { instances: join(slot.instances, changed.instances), clips: join(slot.clips, changed.clips) };
        }
        // the atlas "goes to the GPU"
        let atlas_bytes = plan_uploads(self.builder.atlas(), 1, 1, &mut self.uploads);
        let atlas_uploads = if atlas_bytes > 0 { self.uploads.len() } else { 0 };
        if atlas_bytes > 0 {
            self.builder.uploads_done();
        }
        let frame = self.builder.frame();
        let (instances, clips) = (std::mem::size_of_val(frame.instances), std::mem::size_of_val(frame.clips));
        let written = match self.slots[slot].replace(Changed { instances: (u32::MAX, 0), clips: (u32::MAX, 0) }) {
            Some(changed) => {
                let bytes = |range: (u32, u32), size: usize, len: usize| ((range.1 as usize).saturating_mul(size).min(len)).saturating_sub((range.0 as usize).saturating_mul(size).min(len));
                bytes(changed.instances, size_of::<super::Instance>(), instances) + bytes(changed.clips, size_of::<super::Clip>(), clips)
            }
            None => instances + clips,
        };
        let counts = count_steps(&frame, damage.as_deref());
        let mut stats = FrameStats { build, draws: super::draw_count(frame.batches), buffer_bytes: instances + clips, atlas_bytes, atlas_uploads, ..FrameStats::default() };
        (stats.bytes_written, stats.draws_recorded) = (written, counts.draws);
        (stats.passes, stats.pipeline_binds, stats.texture_binds, stats.copies) = (counts.passes, counts.pipelines, counts.textures, counts.copies);
        stats.drawn_pixels = match &damage {
            Some(rects) => rects.iter().map(PixelRect::area).sum(),
            None => width as u64 * height as u64,
        };
        self.stats = stats;
        stats.render()
    }

    /// The numbers of the last frame ([`FrameCounter::frame`] returned them).
    pub fn render_stats(&self) -> RenderStats {
        self.stats.render()
    }

    /// All numbers of the last frame (the times of a GPU are 0).
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// How many pixels the quads of the last frame cover (overdraw).
    pub fn coverage(&self) -> Coverage {
        self.builder.coverage()
    }

    /// Build and count every frame in full (`false`), as
    /// `GpuRenderer::set_keep` does.
    pub fn set_keep(&mut self, on: bool) {
        self.builder.set_keep(on);
        self.last = None;
        self.slots = [None; FRAMES_IN_FLIGHT];
    }

    /// The builder, for its options and its atlas.
    pub fn builder(&self) -> &Builder {
        &self.builder
    }

    /// The builder, to set how it builds (`Builder::set_shadow_holes` and
    /// the like: to count a frame in two ways).
    pub fn builder_mut(&mut self) -> &mut Builder {
        &mut self.builder
    }
}
