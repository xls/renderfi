//! What every GPU backend needs besides the frame, and that does not touch a
//! GPU API: the numbers of a frame, frame pacing ([`FrameRing`]), which
//! pipeline and textures a batch uses and its draw call ([`draws`]), colors,
//! where changed atlas texels go in a staging buffer ([`plan_uploads`]),
//! reading pixels back ([`read_back`]), the bookkeeping of render targets,
//! the data of the built-in 3D pipeline, and the GPU zones of the profiler
//! ([`GpuZones`]).
//!
//! A backend (rf-vulkan, rf-metal, rf-d3d12) keeps only the calls into its API.

use super::{Atlas, Batch, BuildStats, Clip, EVERYTHING, Frame, Instance, NO_PAGE, Page, TARGET_PAGE, TargetRenderer};
use crate::Surface;
use rf_trace::{Lane, LaneKind, Site};
use std::time::Instant;
use crate::scene3d::{Draw3d, Scene3d};
use crate::soft3d::{Mat4, Mesh, mat_mul, normal_matrix, unit_light};
use std::collections::HashMap;
use std::sync::Arc;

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

/// Frames the CPU can record while the GPU still draws older ones.
pub const FRAMES_IN_FLIGHT: usize = 2;
/// Most atlas pages with a texture at one time.
pub const MAX_PAGE_TEXTURES: u32 = 256;
/// Most render targets at one time.
pub const MAX_TARGETS: u32 = 64;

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

    /// The slot used longest ago: the one the next `advance` gives.
    pub fn oldest(&self) -> usize {
        self.next
    }

    /// Every slot, the one used longest ago first: the order the GPU
    /// finishes their frames in.
    pub fn oldest_first(&self) -> impl Iterator<Item = usize> + use<> {
        let oldest = self.oldest();
        (0..FRAMES_IN_FLIGHT).map(move |i| (oldest + i) % FRAMES_IN_FLIGHT)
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
    /// The kinds a backend makes only when a frame first needs them.
    pub const LAZY: [PipelineKind; 2] = [PipelineKind::Transforms, PipelineKind::Lcd];

    /// The builder never sets `lcd` and `transformed` on one batch.
    pub fn of(batch: &Batch) -> PipelineKind {
        match (batch.lcd, batch.transformed) {
            (true, _) => PipelineKind::Lcd,
            (false, true) => PipelineKind::Transforms,
            (false, false) => PipelineKind::Plain,
        }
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

/// A straight alpha 0xAARRGGBB color as r g b a in 0..1.
pub fn straight_rgba(color: u32) -> [f32; 4] {
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    [channel(16), channel(8), channel(0), channel(24)]
}

/// A straight alpha 0xAARRGGBB color as premultiplied r g b a in 0..1: what
/// a target is cleared to.
pub fn premultiplied_rgba(color: u32) -> [f32; 4] {
    let [r, g, b, a] = straight_rgba(color);
    [r * a, g * a, b * a, a]
}

// ---- atlas uploads and read-back ----------------------------------------------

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

// ---- render targets -----------------------------------------------------------

/// How a render target gets its content when it is dirty. `P` is the
/// backend's pass type (see `RenderTargets::Pass`).
#[derive(Default)]
pub enum TargetFill<P> {
    /// Only by `render_to_target`.
    #[default]
    None,
    Scene(Scene3d),
    Custom(TargetRenderer<P>),
}

/// One render target. `T` is what the backend keeps for its texture.
pub struct TargetState<T, P> {
    /// `None` until a size is known.
    pub texture: Option<T>,
    pub width: u32,
    pub height: u32,
    /// The texture has content the UI can show.
    pub ready: bool,
    pub dirty: bool,
    /// The smaller mip levels hold the content of the first one.
    pub mipmapped: bool,
    pub fill: TargetFill<P>,
}

impl<T, P> Default for TargetState<T, P> {
    fn default() -> Self {
        TargetState { texture: None, width: 0, height: 0, ready: false, dirty: false, mipmapped: false, fill: TargetFill::None }
    }
}

impl<T, P> TargetState<T, P> {
    /// A scene or a custom renderer must draw before the target is shown.
    pub fn needs_fill(&self) -> bool {
        self.dirty && !matches!(self.fill, TargetFill::None)
    }

    /// The target was drawn: its first mip level has new content.
    pub fn filled(&mut self) {
        (self.ready, self.dirty, self.mipmapped) = (true, false, false);
    }
}

/// What a target needs in this frame: given to the backend's closure by
/// [`TargetTable::fill_shown`].
pub struct FillJob<'a, T, P> {
    pub texture: &'a T,
    pub width: u32,
    pub height: u32,
    /// False the first time and after a resize: the texture has no content.
    pub ready: bool,
    pub work: TargetWork<'a, P>,
}

/// The two things a frame can do to a target before the UI pass.
pub enum TargetWork<'a, P> {
    /// Run the scene or the custom renderer (never `TargetFill::None`).
    Fill(&'a mut TargetFill<P>),
    /// Make the smaller mip levels from the first one: the frame shows the
    /// target smaller than it is.
    Mipmaps,
}

/// The render targets of a backend by name, with the rules of
/// `RenderTargets` that are the same for every API.
pub struct TargetTable<T, P> {
    pub map: HashMap<String, TargetState<T, P>>,
}

impl<T, P> Default for TargetTable<T, P> {
    fn default() -> Self {
        TargetTable { map: HashMap::new() }
    }
}

impl<T, P> TargetTable<T, P> {
    /// The target has a texture of this size: `create_target` has nothing to do.
    pub fn has_size(&self, name: &str, width: u32, height: u32) -> bool {
        self.map.get(name).is_some_and(|t| t.texture.is_some() && (t.width, t.height) == (width, height))
    }

    /// An error when `name` would be one target too many ([`MAX_TARGETS`]).
    pub fn room_for(&self, name: &str) -> Result<(), String> {
        if !self.map.contains_key(name) && self.map.len() as u32 >= MAX_TARGETS {
            return Err(format!("more than {MAX_TARGETS} render targets"));
        }
        Ok(())
    }

    /// Inside a frame, before the UI pass: run the scenes and custom
    /// renderers of the dirty targets the frame shows.
    ///
    /// - `shown` is `Builder::targets`. `bindings` gets, for each of them,
    ///   what the UI pass binds to show it: `binding(texture)`, or `empty`
    ///   (a transparent texture) for a target without content.
    /// - `minified` is `Builder::targets_minified`: which of them the frame
    ///   shows smaller than they are.
    /// - `usable(texture)` is false for the texture the frame itself draws
    ///   into: a target cannot show itself.
    /// - `work(job)` records the pass that fills one target, or the commands
    ///   that make its mipmaps. An error stops the frame; the target still
    ///   counts as drawn, so a failing scene is not tried again in every frame.
    ///
    /// Mipmaps are made only for a target that is shown smaller and whose
    /// content changed since they were last made.
    ///
    /// Returns how many targets were filled.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_shown<B: Copy, E>(
        &mut self,
        shown: &[Arc<crate::Image>],
        minified: &[bool],
        bindings: &mut Vec<B>,
        empty: B,
        usable: impl Fn(&T) -> bool,
        binding: impl Fn(&T) -> B,
        mut work: impl FnMut(FillJob<T, P>) -> Result<(), E>,
    ) -> Result<usize, E> {
        bindings.clear();
        let mut filled = 0;
        for (image, minified) in shown.iter().zip(minified) {
            let target = image.target_name().and_then(|name| self.map.get_mut(&**name));
            let Some(target) = target else {
                bindings.push(empty);
                continue;
            };
            let Some(texture) = target.texture.as_ref().filter(|t| usable(t)) else {
                bindings.push(empty);
                continue;
            };
            let (width, height) = (target.width, target.height);
            if target.needs_fill() {
                let drawn = work(FillJob { texture, width, height, ready: target.ready, work: TargetWork::Fill(&mut target.fill) });
                (target.ready, target.dirty, target.mipmapped) = (true, false, false);
                drawn?;
                filled += 1;
            }
            if *minified && target.ready && !target.mipmapped {
                target.mipmapped = true;
                work(FillJob { texture, width, height, ready: true, work: TargetWork::Mipmaps })?;
            }
            bindings.push(if target.ready { binding(texture) } else { empty });
        }
        Ok(filled)
    }

    /// The target `name`, made empty when it is new.
    pub fn entry(&mut self, name: &str) -> &mut TargetState<T, P> {
        if !self.map.contains_key(name) {
            self.map.insert(name.to_string(), TargetState::default());
        }
        self.map.get_mut(name).expect("just added")
    }

    /// Give the target a new texture: its content is lost and it is dirty.
    /// Returns the old texture for the backend to free.
    pub fn set_texture(&mut self, name: &str, texture: T, width: u32, height: u32) -> Option<T> {
        let target = self.entry(name);
        let old = target.texture.replace(texture);
        (target.width, target.height, target.ready, target.dirty, target.mipmapped) = (width, height, false, true, false);
        old
    }

    pub fn size(&self, name: &str) -> Option<(u32, u32)> {
        self.map.get(name).filter(|t| t.texture.is_some()).map(|t| (t.width, t.height))
    }

    pub fn mark_dirty(&mut self, name: &str) {
        if let Some(target) = self.map.get_mut(name) {
            target.dirty = true;
        }
    }

    /// Set how the target is filled (the target may get its texture later).
    pub fn set_fill(&mut self, name: &str, fill: TargetFill<P>) {
        let target = self.entry(name);
        (target.fill, target.dirty) = (fill, true);
    }

    /// The size the shared 3D images need for this frame: the largest of
    /// the dirty scene targets among `shown`, if there is one.
    pub fn scene_size<'a>(&self, shown: impl Iterator<Item = &'a str>) -> Option<(u32, u32)> {
        let mut size = None::<(u32, u32)>;
        for target in shown.filter_map(|name| self.map.get(name)) {
            if target.dirty && matches!(target.fill, TargetFill::Scene(_)) {
                let (w, h) = size.unwrap_or((0, 0));
                size = Some((w.max(target.width), h.max(target.height)));
            }
        }
        size
    }
}

/// For a backend without a command that scales one mip level into the next
/// (Direct3D 12): the frame data to draw a target's mipmaps with the UI
/// pipeline. Level `i + 1` is level `i` drawn at half the size.
///
/// Instance `i` is the quad for level `i + 1`: a `KIND_TARGET` over the
/// whole level. Draw it into that level with a viewport of the level's size
/// (`mip::level_size`), with level `i` alone bound as the color texture.
/// The quad reads the middle of each 2x2 block of level `i`: their mean.
/// Every instance uses the one clip entry, which cuts nothing.
pub fn mipmap_quads(width: u32, height: u32) -> (Vec<Instance>, Clip) {
    let quad = |level: u32| {
        let (w, h) = crate::mip::level_size(width, height, level);
        Instance { rect: [0.0, 0.0, w as f32, h as f32], color0: 0xFFFF_FFFF, kind: super::KIND_TARGET, ..Instance::default() }
    };
    let clip = Clip {
        bounds: EVERYTHING,
        round: EVERYTHING,
        local: EVERYTHING,
        transform: [1.0, 0.0, 0.0, 1.0],
        offset: [0.0; 2],
        radius: 0.0,
        transformed: 0.0,
        round_space: [1.0, 0.0, 0.0, 1.0],
        round_offset: [0.0; 2],
        spare: [0.0; 2],
    };
    ((1..crate::mip::level_count(width, height)).map(quad).collect(), clip)
}

// ---- the built-in 3D pipeline ---------------------------------------------------

/// Bytes of one vertex of the 3D pipeline: position and normal, three floats each.
pub const MESH_VERTEX_SIZE: usize = 24;

/// The vertices of `mesh` as the 3D shaders read them: position then normal.
pub fn mesh_vertices(mesh: &Mesh) -> Vec<f32> {
    let mut vertices = Vec::with_capacity(mesh.positions.len() * 6);
    for (i, p) in mesh.positions.iter().enumerate() {
        vertices.extend_from_slice(p);
        vertices.extend_from_slice(mesh.normals.get(i).unwrap_or(&[0.0; 3]));
    }
    vertices
}

/// What changes per draw call of the 3D pipeline (the push constants of
/// shaders/mesh3d.vert, the uniforms of the other shader languages).
/// 128 bytes: the most push constants every Vulkan GPU has.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MeshPush {
    /// Model to clip space: y up, depth 0..1.
    pub mvp: Mat4,
    /// Straight alpha r g b a.
    pub color: [f32; 4],
    /// Three rows. xyz: a row of the normal matrix (`soft3d::normal_matrix`:
    /// mesh normals to world space). w: one part of the light's unit
    /// direction in world space (x in row 0, y in row 1, z in row 2); all
    /// three are 0 for an unlit draw.
    pub normal: [[f32; 4]; 3],
}

const _: () = assert!(size_of::<MeshPush>() == 128);

impl MeshPush {
    pub fn new(view_projection: &Mat4, draw: &Draw3d, light: [f32; 3]) -> MeshPush {
        let rows = normal_matrix(&draw.model);
        let light = if draw.lit { unit_light(light) } else { [0.0; 3] };
        let row = |i: usize| [rows[i][0], rows[i][1], rows[i][2], light[i]];
        MeshPush { mvp: mat_mul(view_projection, &draw.model), color: straight_rgba(draw.color), normal: [row(0), row(1), row(2)] }
    }
}

/// A mesh on the GPU: `buffer` holds the vertices, then the indices.
pub struct CachedMesh<B> {
    mesh: Arc<Mesh>,
    pub buffer: B,
    /// Where the indices start in the buffer, in bytes.
    pub index_offset: usize,
    /// The frame (of the cache) that drew it last.
    last_used: u64,
}

/// The meshes a backend has uploaded. A mesh is uploaded once and found
/// again by its `Arc` pointer; it is freed some frames after the app
/// dropped it.
pub struct MeshCache<B> {
    meshes: Vec<CachedMesh<B>>,
    /// Counts the frames that draw scenes.
    frame: u64,
}

impl<B> Default for MeshCache<B> {
    fn default() -> Self {
        MeshCache { meshes: Vec::new(), frame: 0 }
    }
}

impl<B> MeshCache<B> {
    /// Call once per frame that draws scenes. Frees (with `free`) every mesh
    /// that only this cache holds and that was not drawn for more than
    /// `in_flight + 1` frames: the GPU is done with it.
    pub fn begin_frame(&mut self, in_flight: usize, mut free: impl FnMut(&mut B)) {
        self.frame += 1;
        let frame = self.frame;
        self.meshes.retain_mut(|m| {
            let keep = Arc::strong_count(&m.mesh) > 1 || frame - m.last_used <= in_flight as u64 + 1;
            if !keep {
                free(&mut m.buffer);
            }
            keep
        });
    }

    /// Index of the GPU copy of `mesh`. A new mesh is uploaded with
    /// `upload(vertices, indices)`, which makes one buffer with both.
    pub fn get<E>(&mut self, mesh: &Arc<Mesh>, upload: impl FnOnce(&[u8], &[u8]) -> Result<B, E>) -> Result<usize, E> {
        if let Some(i) = self.meshes.iter().position(|m| Arc::ptr_eq(&m.mesh, mesh)) {
            self.meshes[i].last_used = self.frame;
            return Ok(i);
        }
        let vertices = mesh_vertices(mesh);
        let (vertices, indices) = (super::as_bytes(&vertices), super::as_bytes(&mesh.indices));
        let buffer = upload(vertices, indices)?;
        self.meshes.push(CachedMesh { mesh: mesh.clone(), buffer, index_offset: vertices.len(), last_used: self.frame });
        Ok(self.meshes.len() - 1)
    }

    pub fn mesh(&self, index: usize) -> &CachedMesh<B> {
        &self.meshes[index]
    }

    /// Take every mesh out, for the backend to free.
    pub fn drain(&mut self) -> impl Iterator<Item = B> + '_ {
        self.meshes.drain(..).map(|m| m.buffer)
    }
}

// ---- GPU zones for the profiler --------------------------------------------------
//
// GPU timing for the profiler (rf-trace), the part every backend shares:
// which zones a frame has, which timestamp query belongs to which zone,
// and how GPU ticks become times on the CPU clock of the trace.
//
// A backend owns the timestamp queries. It asks `GpuZones` where to write
// a timestamp, writes it with its API, reads the results back when the
// frame is done and gives them to `GpuZones::emit`.
//
// - While tracing is on, a frame writes a timestamp before and after each
//   part (uploads, each render target fill, the UI pass). Each frame in
//   flight has its own `GPU_QUERIES` queries: frame `slot` uses the queries
//   from `slot * QUERIES`.
// - GPU ticks are mapped to the CPU clock with a pair of readings of both
//   clocks at the same moment (`GpuZones::set_sync`). The backend reads
//   one for every traced frame: a GPU's tick rate is only known to about
//   0.01 %, which would be 50 us after half a second. Without a pair, each
//   frame's first timestamp is put at the moment the frame was submitted.
// - The zones go to a lane called "GPU" (`rf_trace::LaneKind::Gpu`).
//
// While tracing is off nothing here runs: no queries are written or read.


/// Timestamps per frame: 63 zones and one spare.
pub const GPU_QUERIES: u32 = 128;

/// A zone of one frame: its name, its two queries, how deep it is nested.
struct GpuZone {
    site: &'static Site,
    begin: u32,
    end: Option<u32>,
    depth: u16,
}

#[derive(Default)]
struct FrameZones {
    zones: Vec<GpuZone>,
    /// Indices into `zones` of the open ones.
    open: Vec<usize>,
    used: u32,
    /// Timestamps are written into this frame.
    active: bool,
    /// The frame was submitted and its results were not read yet.
    pending: bool,
    submit_ns: u64,
    /// The same moment on both clocks, read when the frame was recorded:
    /// (GPU ticks, CPU ns).
    sync: Option<(u64, u64)>,
}

/// The GPU zones of the frames in flight.
pub struct GpuZones {
    /// Nanoseconds per GPU tick.
    period: f64,
    /// The bits of a timestamp that count.
    mask: u64,
    lane: Lane,
    frames: Vec<FrameZones>,
}

impl GpuZones {
    /// `frames` slots. `period` is nanoseconds per GPU tick and `valid_bits`
    /// how many bits of a timestamp count (64 for all).
    pub fn new(frames: usize, period: f64, valid_bits: u32) -> GpuZones {
        GpuZones {
            period,
            mask: if valid_bits >= 64 { u64::MAX } else { (1u64 << valid_bits) - 1 },
            lane: Lane::new("GPU", LaneKind::Gpu),
            frames: (0..frames).map(|_| FrameZones::default()).collect(),
        }
    }

    /// The bits of a timestamp that count.
    pub fn mask(&self) -> u64 {
        self.mask
    }

    /// Start the frame in `slot`. True when tracing is on: the backend then
    /// resets the slot's queries, reads the clocks ([`set_sync`](Self::set_sync))
    /// and opens the frame's zone with [`begin`](Self::begin).
    pub fn begin_frame(&mut self, slot: usize) -> bool {
        let frame = &mut self.frames[slot];
        // results that were not read by now are dropped: the queries are used again
        *frame = FrameZones { zones: std::mem::take(&mut frame.zones), open: std::mem::take(&mut frame.open), ..FrameZones::default() };
        frame.zones.clear();
        frame.open.clear();
        frame.active = rf_trace::enabled();
        frame.active
    }

    /// The same moment on both clocks: (GPU ticks, CPU ns of the trace).
    pub fn set_sync(&mut self, slot: usize, sync: Option<(u64, u64)>) {
        self.frames[slot].sync = sync.map(|(gpu, cpu)| (gpu & self.mask, cpu));
    }

    /// Open a zone: the GPU work recorded from here to the matching
    /// [`end`](Self::end). Returns the query (counted from the slot's first
    /// one) to write a timestamp into now, or `None` (tracing is off, or
    /// the frame has no query left).
    pub fn begin(&mut self, slot: usize, site: &'static Site) -> Option<u32> {
        let frame = &mut self.frames[slot];
        // room for this zone's two timestamps and the ends of the open ones
        if !frame.active || frame.used + 2 + frame.open.len() as u32 > GPU_QUERIES {
            return None;
        }
        frame.open.push(frame.zones.len());
        frame.zones.push(GpuZone { site, begin: frame.used, end: None, depth: frame.open.len() as u16 - 1 });
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Close the zone opened last. Returns the query to write a timestamp
    /// into now, or `None` when no zone is open.
    pub fn end(&mut self, slot: usize) -> Option<u32> {
        let frame = &mut self.frames[slot];
        let zone = frame.open.pop()?;
        frame.zones[zone].end = Some(frame.used);
        frame.used += 1;
        Some(frame.used - 1)
    }

    /// Queries the frame in `slot` wrote so far.
    pub fn used(&self, slot: usize) -> u32 {
        self.frames[slot].used
    }

    /// The frame in `slot` was given to the GPU.
    pub fn submitted(&mut self, slot: usize) {
        let frame = &mut self.frames[slot];
        frame.pending = frame.active && frame.used > 0;
        frame.active = false;
        frame.submit_ns = rf_trace::now_ns();
    }

    /// How many results of the frame in `slot` wait to be read (`None`:
    /// nothing to read).
    pub fn pending(&self, slot: usize) -> Option<u32> {
        let frame = &self.frames[slot];
        frame.pending.then_some(frame.used)
    }

    /// Slots, to loop over in a `collect`.
    pub fn slots(&self) -> usize {
        self.frames.len()
    }

    /// The results of the frame in `slot` are lost: do not wait for them.
    pub fn discard(&mut self, slot: usize) {
        self.frames[slot].pending = false;
    }

    /// Add the zones of the frame in `slot` to the GPU lane. `results` are
    /// the timestamps of its queries, in GPU ticks.
    pub fn emit(&mut self, slot: usize, results: &[u64]) {
        let frame = &mut self.frames[slot];
        frame.pending = false;
        let (mask, period) = (self.mask, self.period);
        let ticks = |query: u32| results.get(query as usize).copied().unwrap_or(0) & mask;
        // GPU ticks to CPU ns: from the clock comparison, or with the first
        // timestamp at the submit
        let (gpu0, cpu0) = frame.sync.unwrap_or((ticks(0), frame.submit_ns));
        let to_cpu = |t: u64| {
            let delta = (t.wrapping_sub(gpu0) & mask) as i64;
            // a timestamp before the comparison wraps to a huge value
            let delta = if delta as u64 > mask / 2 { -(((gpu0.wrapping_sub(t)) & mask) as i64) } else { delta };
            (cpu0 as f64 + delta as f64 * period).max(0.0) as u64
        };
        for zone in &frame.zones {
            if let Some(end) = zone.end {
                let (start, end) = (to_cpu(ticks(zone.begin)), to_cpu(ticks(end)));
                self.lane.zone(zone.site, start, end.max(start), zone.depth);
            }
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
    }

    #[test]
    fn only_dirty_targets_with_a_fill_are_filled() {
        use crate::Image;
        use crate::scene3d::Scene3d;
        let mut t = TargetTable::<u32, ()>::default();
        t.set_texture("scene", 1, 30, 20);
        t.set_fill("scene", TargetFill::Scene(Scene3d::default()));
        t.set_texture("plain", 2, 10, 10); // dirty, but nothing fills it
        t.set_texture("self", 3, 10, 10);
        t.set_fill("self", TargetFill::Scene(Scene3d::default()));
        let frame: Vec<Arc<Image>> = ["scene", "plain", "missing", "self"].iter().map(|n| Arc::new(Image::target(n, 8, 8))).collect();
        let mut bindings = Vec::new();
        let mut calls = Vec::new();
        let minified = std::cell::Cell::new([false; 4]);
        let mipmaps = std::cell::RefCell::new(Vec::new());
        let run = |t: &mut TargetTable<u32, ()>, bindings: &mut Vec<u32>, calls: &mut Vec<(u32, bool)>| {
            t.fill_shown(&frame, &minified.get(), bindings, 0, |tex| *tex != 3, |tex| *tex * 10, |job| {
                match job.work {
                    TargetWork::Fill(_) => calls.push((*job.texture, job.ready)),
                    TargetWork::Mipmaps => mipmaps.borrow_mut().push(*job.texture),
                }
                Ok::<(), ()>(())
            })
        };
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        // "plain" has no content yet, "self" is the frame's own texture
        assert_eq!((bindings.clone(), calls.clone()), (vec![10, 0, 0, 0], vec![(1, false)]));
        // not dirty: nothing runs
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(calls.len(), 1);
        t.map.get_mut("plain").unwrap().filled();
        t.mark_dirty("scene");
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        assert_eq!((bindings.clone(), calls.clone()), (vec![10, 20, 0, 0], vec![(1, false), (1, true)]));
        // Mipmaps: only for a target shown smaller, once per new content,
        // and never for one without content.
        assert!(mipmaps.borrow().is_empty(), "no frame showed a target smaller so far");
        minified.set([true, false, true, true]);
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(0));
        assert_eq!(*mipmaps.borrow(), [1]);
        t.mark_dirty("scene");
        assert_eq!(run(&mut t, &mut bindings, &mut calls), Ok(1));
        assert_eq!(*mipmaps.borrow(), [1, 1], "made again after the fill");
        t.mark_dirty("scene");
        let failed = t.fill_shown(&frame, &[false; 4], &mut Vec::new(), 0, |_| true, |tex| *tex, |_| Err("no"));
        assert_eq!(failed, Err("no"));
        assert!(!t.map["scene"].dirty, "a failed fill is not tried again");
        assert!(t.room_for("new").is_ok());
    }

    #[test]
    fn mipmap_quads_cover_each_level() {
        let (quads, clip) = mipmap_quads(40, 12);
        // 40x12, then 20x6, 10x3, 5x1, 2x1, 1x1
        let sizes: Vec<[f32; 2]> = quads.iter().map(|q| [q.rect[2], q.rect[3]]).collect();
        assert_eq!(sizes, [[20.0, 6.0], [10.0, 3.0], [5.0, 1.0], [2.0, 1.0], [1.0, 1.0]]);
        assert!(quads.iter().all(|q| (q.kind, q.clip, q.radius, q.color0) == (crate::gpu::KIND_TARGET, 0, 0.0, 0xFFFF_FFFF)));
        assert_eq!((clip.transformed, clip.bounds), (0.0, EVERYTHING));
        assert!(mipmap_quads(1, 1).0.is_empty());
    }

    #[test]
    fn frames_take_the_slots_in_turn() {
        let mut ring = FrameRing::default();
        let slots: Vec<usize> = (0..FRAMES_IN_FLIGHT * 2).map(|_| ring.advance()).collect();
        assert_eq!(slots[..FRAMES_IN_FLIGHT], slots[FRAMES_IN_FLIGHT..]);
        assert_eq!(slots[0], 0);
        // the next frame takes the slot used longest ago
        let last = ring.advance();
        let order: Vec<usize> = ring.oldest_first().collect();
        assert_eq!((order.len(), *order.last().unwrap()), (FRAMES_IN_FLIGHT, last));
        assert_eq!((ring.oldest(), ring.advance()), (order[0], order[0]));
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
