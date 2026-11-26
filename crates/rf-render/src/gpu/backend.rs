//! What every GPU backend does the same way, written once.
//!
//! A backend (rf-vulkan, rf-d3d12, Metal later) keeps only the calls of its
//! API. The rules that are the same everywhere are here:
//!
//! - [`FrameStats`]: the numbers of a frame;
//! - [`FrameRing`]: which frame in flight a new frame uses;
//! - [`PipelineKind`] and [`draws`]: which pipeline and which textures each
//!   batch needs, one draw call per batch;
//! - [`clear_color`] and [`rgba`]: colors as the GPU wants them;
//! - [`plan_uploads`]: where the changed atlas texels go in a staging buffer;
//! - [`read_back`]: GPU pixels into a [`Surface`].
//!
//! Render target bookkeeping is in `targets.rs`, the 3D pipeline's in
//! `mesh3d.rs` and GPU timing in `timing.rs`.

use super::{Atlas, Batch, BuildStats, Frame, NO_PAGE, Page, TARGET_PAGE};
use crate::Surface;
use std::time::Instant;

/// Frames the CPU can record while the GPU still draws older ones.
pub const FRAMES_IN_FLIGHT: usize = 2;
/// Most atlas pages with a texture at one time.
pub const MAX_PAGE_TEXTURES: u32 = 256;

/// Numbers of the last frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// The CPU work of `rf-render::gpu` (batching, new sprites).
    pub build: BuildStats,
    /// Draw calls.
    pub draws: usize,
    /// Bytes of instance and clip data uploaded (every frame).
    pub buffer_bytes: usize,
    /// Bytes of atlas texels uploaded (0 in a steady frame).
    pub atlas_bytes: usize,
    /// Render targets filled by a scene or a custom renderer in this frame
    /// (0 when no shown target was dirty).
    pub target_fills: usize,
    /// CPU time to upload buffers and atlas regions and to record the draw
    /// calls, without `build.micros`.
    pub record_micros: u128,
    /// CPU time of the submit call.
    pub submit_micros: u128,
    /// Offscreen only: time from submit until the GPU finished the frame
    /// (includes `submit_micros`).
    pub gpu_micros: u128,
    /// Offscreen only: time to copy the pixels into the `Surface`.
    pub readback_micros: u128,
}

impl FrameStats {
    /// The stats of a frame that was just recorded (since `started`). Also
    /// gives the frame's counters to the profiler.
    pub fn recorded(build: BuildStats, frame: &Frame, atlas_bytes: usize, target_fills: usize, started: Instant) -> FrameStats {
        let draws = draw_count(frame.batches);
        let buffer_bytes = std::mem::size_of_val(frame.instances) + std::mem::size_of_val(frame.clips);
        rf_trace::counter!("draw calls", draws);
        rf_trace::counter!("upload bytes", buffer_bytes);
        rf_trace::counter!("atlas bytes", atlas_bytes);
        rf_trace::counter!("target fills", target_fills);
        FrameStats { build, draws, buffer_bytes, atlas_bytes, target_fills, record_micros: started.elapsed().as_micros(), ..FrameStats::default() }
    }
}

/// Frame pacing: the CPU records at most [`FRAMES_IN_FLIGHT`] frames ahead
/// of the GPU. Each frame in flight has a slot with its own buffers. A new
/// frame takes the oldest slot and first waits until the GPU finished the
/// frame that used it.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameRing {
    next: usize,
}

impl FrameRing {
    /// The slot of a new frame. The caller waits for the slot's last frame
    /// before it writes the slot's buffers.
    pub fn advance(&mut self) -> usize {
        let slot = self.next;
        self.next = (slot + 1) % FRAMES_IN_FLIGHT;
        slot
    }
}

/// What a batch needs from its pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipelineKind {
    /// Nearly everything: the plain fragment shader and blend.
    Plain,
    /// The fragment shader built with `TRANSFORMS`.
    Transforms,
    /// The blend per color channel, for LCD text.
    Lcd,
}

impl PipelineKind {
    pub const ALL: [PipelineKind; 3] = [PipelineKind::Plain, PipelineKind::Transforms, PipelineKind::Lcd];

    /// The builder never sets `lcd` and `transformed` on one batch.
    pub fn of(batch: &Batch) -> PipelineKind {
        match (batch.lcd, batch.transformed) {
            (true, _) => PipelineKind::Lcd,
            (false, true) => PipelineKind::Transforms,
            (false, false) => PipelineKind::Plain,
        }
    }

    /// True when a batch of the frame needs this pipeline. The plain one is
    /// always made; the others only when a frame first needs them.
    pub fn needed(self, batches: &[Batch]) -> bool {
        self == PipelineKind::Plain || batches.iter().any(|b| b.count > 0 && PipelineKind::of(b) == self)
    }
}

/// The texture a batch reads in one of its two slots (mask, color).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageRef {
    /// The batch uses no texture here: bind an empty one.
    None,
    /// An atlas page, by index.
    Page(usize),
    /// A render target, by index into `Builder::targets`.
    Target(usize),
}

impl PageRef {
    pub fn of(page: u32) -> PageRef {
        match page {
            NO_PAGE => PageRef::None,
            p if p & TARGET_PAGE != 0 => PageRef::Target((p & !TARGET_PAGE) as usize),
            p => PageRef::Page(p as usize),
        }
    }
}

/// One draw call: 4 vertices (a triangle strip) times `count` instances,
/// starting at instance `first`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub pipeline: PipelineKind,
    /// The pipeline differs from the one of the draw call before: bind it.
    pub bind_pipeline: bool,
    pub mask: PageRef,
    pub color: PageRef,
    pub first: u32,
    pub count: u32,
}

/// The draw calls of a frame, in order: one per batch that is not empty.
pub fn draws(batches: &[Batch]) -> impl Iterator<Item = Draw> + '_ {
    let mut bound = None;
    batches.iter().filter(|b| b.count > 0).map(move |b| {
        let pipeline = PipelineKind::of(b);
        let bind_pipeline = bound.replace(pipeline) != Some(pipeline);
        Draw { pipeline, bind_pipeline, mask: PageRef::of(b.mask_page), color: PageRef::of(b.color_page), first: b.first, count: b.count }
    })
}

/// How many draw calls [`draws`] gives.
pub fn draw_count(batches: &[Batch]) -> usize {
    batches.iter().filter(|b| b.count > 0).count()
}

/// A straight alpha 0xAARRGGBB color as r, g, b, a in 0..1.
pub fn rgba(color: u32) -> [f32; 4] {
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    [channel(16), channel(8), channel(0), channel(24)]
}

/// A straight alpha 0xAARRGGBB color as the premultiplied r, g, b, a a
/// target is cleared to.
pub fn clear_color(clear: u32) -> [f32; 4] {
    let [r, g, b, a] = rgba(clear);
    [r * a, g * a, b * a, a]
}

/// The changed region of one atlas page and its place in a staging buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageUpload {
    /// Index of the page in `Atlas::pages`.
    pub page: usize,
    /// The region in texels: x0, y0, x1, y1.
    pub rect: [u32; 4],
    /// Where the region's first row starts in the staging buffer.
    pub offset: usize,
    /// Bytes from one row to the next in the staging buffer.
    pub row_pitch: usize,
}

impl PageUpload {
    pub fn width(&self) -> u32 {
        self.rect[2] - self.rect[0]
    }

    pub fn height(&self) -> u32 {
        self.rect[3] - self.rect[1]
    }

    /// Copy the region's texels from `page` into the staging buffer.
    pub fn write(&self, page: &Page, staging: &mut [u8]) {
        let [x0, y0, x1, y1] = self.rect;
        for (i, y) in (y0..y1).enumerate() {
            let row = page.row(y, x0, x1);
            let at = self.offset + i * self.row_pitch;
            staging[at..at + row.len()].copy_from_slice(row);
        }
    }
}

/// Lay out the changed regions of all atlas pages in one staging buffer.
/// `uploads` gets one entry per page with a change (it is cleared first).
/// Rows start at multiples of `row_align` bytes from the region's start and
/// regions at multiples of `offset_align`: what the GPU API asks for.
/// Returns the size the staging buffer needs (0: nothing changed).
pub fn plan_uploads(atlas: &Atlas, row_align: usize, offset_align: usize, uploads: &mut Vec<PageUpload>) -> usize {
    uploads.clear();
    let mut offset = 0;
    for (index, page) in atlas.pages().iter().enumerate() {
        let Some(rect) = page.dirty() else { continue };
        let row_pitch = ((rect[2] - rect[0]) as usize * page.format().bytes_per_pixel()).next_multiple_of(row_align);
        uploads.push(PageUpload { page: index, rect, offset, row_pitch });
        offset = (offset + row_pitch * (rect[3] - rect[1]) as usize).next_multiple_of(offset_align);
    }
    offset
}

/// Copy pixels the GPU wrote into a surface. `bytes` holds rows of B G R A
/// pixels (a little-endian 0xAARRGGBB, premultiplied), `row_pitch` bytes
/// from one row to the next.
pub fn read_back(surface: &mut Surface, bytes: &[u8], row_pitch: usize) {
    let width = surface.width() as usize;
    let (pixels, stride) = surface.pixels_mut();
    for (row, from) in pixels.chunks_mut(stride as usize).zip(bytes.chunks(row_pitch)) {
        for (to, px) in row.iter_mut().zip(from[..width * 4].as_chunks::<4>().0) {
            *to = u32::from_le_bytes(*px);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(first: u32, count: u32, mask_page: u32, color_page: u32, transformed: bool, lcd: bool) -> Batch {
        Batch { first, count, mask_page, color_page, transformed, lcd }
    }

    #[test]
    fn draws_skip_empty_batches_and_bind_a_pipeline_only_when_it_changes() {
        let batches = [
            batch(0, 3, NO_PAGE, NO_PAGE, false, false),
            batch(3, 0, NO_PAGE, NO_PAGE, false, false),
            batch(3, 2, 1, TARGET_PAGE | 2, false, false),
            batch(5, 1, 0, 4, true, false),
            batch(6, 1, 0, 4, false, true),
        ];
        let all: Vec<Draw> = draws(&batches).collect();
        assert_eq!(all.len(), draw_count(&batches));
        assert_eq!(all.iter().map(|d| d.bind_pipeline).collect::<Vec<_>>(), [true, false, true, true]);
        assert_eq!(all.iter().map(|d| d.pipeline).collect::<Vec<_>>(), [PipelineKind::Plain, PipelineKind::Plain, PipelineKind::Transforms, PipelineKind::Lcd]);
        assert_eq!((all[0].mask, all[0].color), (PageRef::None, PageRef::None));
        assert_eq!((all[1].mask, all[1].color, all[1].first, all[1].count), (PageRef::Page(1), PageRef::Target(2), 3, 2));
        assert!(PipelineKind::Lcd.needed(&batches) && PipelineKind::Transforms.needed(&batches));
        assert!(PipelineKind::Plain.needed(&[]) && !PipelineKind::Lcd.needed(&batches[..3]));
    }

    #[test]
    fn frames_take_the_slots_in_turn() {
        let mut ring = FrameRing::default();
        let slots: Vec<usize> = (0..FRAMES_IN_FLIGHT * 2).map(|_| ring.advance()).collect();
        assert_eq!(slots[..FRAMES_IN_FLIGHT], slots[FRAMES_IN_FLIGHT..]);
        assert_eq!(slots[0], 0);
    }

    #[test]
    fn colors() {
        assert_eq!(rgba(0xFF00_FF00), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(clear_color(0x0000_FF00), [0.0; 4]);
        assert_eq!(clear_color(0xFFFF_0000), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn read_back_skips_the_padding_of_each_row() {
        let mut surface = Surface::new(2, 2);
        let mut bytes = vec![0u8; 32];
        bytes[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        bytes[16..24].copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
        read_back(&mut surface, &bytes, 16);
        let rows: Vec<Vec<u32>> = surface.rows().map(|r| r[..2].to_vec()).collect();
        assert_eq!(rows, [[0x0403_0201, 0x0807_0605], [0x0C0B_0A09, 0x100F_0E0D]]);
    }
}
