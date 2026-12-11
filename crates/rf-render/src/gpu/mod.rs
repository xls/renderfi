//! The part of GPU rendering that is the same for every GPU API.
//!
//! [`Builder::build`] turns a [`DisplayList`] into a [`Frame`]:
//!
//! - **instances**: one [`Instance`] per quad, in painter's order. A quad is a
//!   rectangle (rounded, with a border, solid or with a vertical gradient),
//!   or a sprite from the atlas (a glyph, a path). The fragment shader draws
//!   rounded corners and borders from a distance function, so nothing is
//!   tessellated.
//! - **clips**: a table of [`Clip`]s. Each instance names one by index. An
//!   entry holds the clip and the transform of a group of instances.
//! - **batches**: ranges of instances that use the same atlas pages. One batch
//!   is one draw call. A normal UI frame is a single batch.
//! - **atlas** ([`Builder::atlas`]): CPU pixels of the sprite pages and the
//!   region of each page that changed.
//!
//! # What a backend does (rf-vulkan, rf-d3d12, rf-metal)
//!
//! Per frame:
//! 1. `let frame = builder.build(list, fonts, width, height, scale);`
//! 2. For every page of `builder.atlas().pages()` with `dirty()`: create the
//!    texture if it is new (`R8Unorm` for [`PageFormat::A8`], `Bgra8Unorm` for
//!    [`PageFormat::Bgra8`], `page.size()` square) and upload the dirty rows.
//!    Then call `builder.uploads_done()`.
//! 3. Copy `as_bytes(frame.instances)` into a vertex buffer stepped per
//!    instance and `as_bytes(frame.clips)` into a buffer the vertex shader reads.
//! 4. For each batch: bind its mask page and its color page (or any dummy
//!    texture for [`NO_PAGE`]) and draw 4 vertices (triangle strip) times
//!    `batch.count` instances, starting at instance `batch.first`. A batch
//!    with `transformed` set needs the fragment shader built with
//!    `TRANSFORMS`; every other batch uses the plain, faster one. A batch
//!    with `lcd` set is drawn with the blend per color channel (see below).
//!
//! The shaders in `shaders/ui.vert` and `shaders/ui.frag` define how the fields
//! are used. Blending is premultiplied source-over on a UNORM target (not an
//! sRGB format), so colors blend as encoded values, like fatmap and CSS.
//!
//! LCD text ([`KIND_LCD`]) has one coverage per color channel. A backend
//! that can blend that way (dual-source blending: the shader's second
//! output is what each channel of the target loses) calls
//! [`Builder::set_lcd`] for opaque targets. Without it LCD text is gray.
//! Such batches are marked ([`Batch::lcd`]): the blend can cost more per
//! pixel (on a Radeon 8060S a frame took 60% longer with it everywhere), so
//! a frame without LCD text never uses it and large shapes stay out of it.
//!
//! In a steady frame nothing in the atlas changes and only step 3 uploads data.
//!
//! The steps that touch no GPU API are shared helpers in `backend.rs`
//! (`FrameRing`, `plan_uploads`, `draws`, `TargetTable::fill_shown`,
//! `FrameStats::recorded`): all three backends use them.
//!
//! # Transforms
//!
//! Without a transform an instance is in device pixels and nothing here costs
//! anything: such batches are even drawn with a fragment shader that has no
//! transform code in it. (That code makes every pixel about 10% slower on
//! the GPU, used or not, so only batches with a transform pay for it.) Inside a `PushTransform` the group's [`Clip`] entry carries the
//! transform, and:
//!
//! - rectangles, borders, shadows and images are instances in *local pixels*
//!   (the pixels before the transform) with the [`KIND_LOCAL`] flag. The
//!   vertex shader moves the corners; the fragment shader maps each pixel
//!   back and evaluates the shape there, so edges stay sharp at any angle.
//! - glyphs and paths of a transform that stays are drawn by fatmap for that
//!   exact transform (sharp, cached) and are plain device pixel sprites.
//! - glyphs and paths of an *animating* transform reuse the untransformed
//!   sprites as `KIND_LOCAL` instances, read with bilinear filtering: no
//!   new sprites while something turns or grows.
//!
//! A 3D transform with perspective (`Cmd::PushTransform3d`) is one more
//! kind of group: its entry also carries the perspective part of the
//! matrix, shapes are `KIND_LOCAL` instances, and sprites are read through
//! it like for an animating transform. See `space3d.rs`. A 2D transform
//! pays nothing for this.
//!
//! # Nested lists
//!
//! `Cmd::List` (a cached drawing shared by the frame's list) is walked where
//! it is: the builder calls itself with the list's offset added, and makes
//! the same instances as for the commands copied and moved
//! (`DisplayList::flatten`). Nothing is copied. Inside a transform the
//! offset is a transform of its own (one more clip entry).
//!
//! Render targets (textures the backend fills and an image shows) are the
//! one more thing a backend does: see `target.rs` and [`RenderTargets`].
//!
//! # Effect layers
//!
//! `Cmd::PushLayer` and `Cmd::Backdrop` (group opacity, filters, masks,
//! blend modes, backdrop filters) make a frame a list of steps
//! ([`Frame::steps`]): draw some batches into a pool texture, copy a part
//! of a pool texture, and at the end draw into the frame's target. A
//! backend runs the steps in order. A frame without effects has one step,
//! which is the list of point 4 above. See `layers.rs` for the steps, the
//! effect instances ([`KIND_LAYER`], [`KIND_BLUR`]) and the texture pool.
//!
//! # Styled boxes
//!
//! `Cmd::StyledBox` (a radius per corner, gradients, a border per side) and
//! `Cmd::BoxShadow` (corners per radius, inset) are one instance each
//! ([`KIND_BOX`], [`KIND_BOX_SHADOW`]), drawn by the shader variant of the
//! effect instances, with their numbers in the clip table. They add no
//! step. See `boxes.rs`. A box that needs none of it never gets here:
//! `DisplayList::styled_box` makes the plain `Rect` and `Border`.
//!
//! # Line pieces
//!
//! The stroke of a volatile path in one color (a live chart, a wire being
//! dragged) is not drawn into the atlas: each straight piece is one
//! instance ([`KIND_LINE`]), drawn by the shader variant of the effect
//! instances from the distance to the stroke. See `line.rs` and
//! `crate::lines`.
//!
//! # Limits
//!
//! - Nested clips: the rectangles are intersected exactly. Only the innermost
//!   rounded clip keeps its round corners; outer rounded clips act as plain
//!   rectangles.
//! - Clips and transforms: a clip pushed inside a transform is exact. Clips
//!   from outside a transform stay exact too. The innermost rounded clip
//!   keeps its corners through every transform: its entry says in which
//!   pixels the clip was pushed ([`Clip::round_space`]) and the shader
//!   looks at the rounded rectangle from there. A plain clip that is itself
//!   rotated acts as its bounding box inside a further nested transform.
//! - Only the first 65536 clip entries can have a transform; what is drawn
//!   through a later one does not show.
//! - An image inside a rotation is filtered from its untransformed pixels.
//!   The tiles of an image larger than an atlas page carry one texel of
//!   their neighbors and say which edges they share (`KIND_JOIN_*`), so no
//!   seam shows.
//! - Text: see `crate::glyph`. LCD text needs `Builder::set_lcd`. A
//!   transform that only moves and does not animate is no transform here:
//!   its commands are moved, text stays hinted and LCD. Text inside any
//!   other transform is gray, not hinted and has no contrast correction,
//!   like fatmap's; there glyphs sit at 4 positions per pixel while fatmap
//!   uses the exact position, so edges differ by a fraction of a pixel.

mod atlas;
mod backend;
mod background;
mod boxes;
mod coverage;
mod counter;
mod line;
mod profile;
mod device;
mod glass;
mod keep;
mod layers;
mod renderer;
mod space3d;
mod sprites;
mod target;

pub use atlas::{Atlas, Page, PageFormat, Pool, Region};
pub use sprites::PictureCounts;
pub use backend::RenderStats;
pub use background::Background;
pub use coverage::Coverage;
pub use profile::{DeviceProfile, ProfileSettings};
pub use counter::{FrameCounter, StepCounts, count_steps};
pub use backend::{
    Draw, FRAMES_IN_FLIGHT, FillJob, FrameRing, GPU_QUERIES, GpuZones, MAX_PAGE_TEXTURES, MAX_TARGETS, PageRef, PageUpload, PresentMode, clear_color, draw_count, draws,
    mipmap_quads, pipelines_needed, plan_uploads, read_back,
};
pub use backend::{
    ArcCache, CachedMesh, FrameStats, LayerTextures, MaterialCache, MeshCache, PipelineKind, ReadSource, TargetFill, TargetRead, TargetReads, TargetState, TargetTable, TargetWork, TextureCache,
    SAMPLER_KINDS, premultiplied_rgba, sampler_kind, sampler_of_kind, straight_pixels, straight_rgba, white_texture,
};
pub use boxes::{BOX_BORDER, BOX_FILL_MASK, BOX_PATTERN, BOX_REPEAT, BOX_SIDE_COLORS, KIND_BOX, KIND_BOX_SHADOW, SHADOW_INSIDE, SHADOW_OUTSIDE};
pub use crate::mesh3d::{MESH_VERTEX_SIZE, MaterialUniforms, MeshPush, MeshState};
pub use layers::{
    Clear, FLAG_BACKDROP, FLAG_BLEND_MASK, FLAG_OPERATOR, blend_flags, FLAG_CLAMP, FLAG_DEVICE, FLAG_DOWN, FLAG_MASK, FLAG_MATRIX, FLAG_RADII, FLAG_REPLACE, KEEP_FRAMES, LAYER_PAGE, LayerTexture,
    MAX_LAYER_TEXTURES, Step,
};
pub use target::{KIND_TARGET, RenderTargets, TARGET_PAGE, TargetJob, TargetPixels, TargetRenderer, shown_size};
pub use device::{CopySource, Device, PassTarget, PresentHook};
pub use keep::Changed;
pub use line::KIND_LINE;
pub use glass::{KIND_GLASS, KIND_GLASS_STATS};
pub use renderer::GpuRenderer;

use crate::cpu::clamp_radius;
use crate::{Cmd, DisplayList, Fill, IDENTITY, Paint, Rect, Surface, Transform, invert, is_axis_aligned, map_point, mul};
use rf_text::FontCollection;
use crate::glyph::{GlyphRun, TextRender, coverage_gamma, round_i32, split_subpixel};
use sprites::{PathPart, Sprites, TransformedGlyphKey};

/// A solid or gradient rectangle with optional round corners and border.
pub const KIND_RECT: u32 = 0;
/// A sprite from an A8 page, tinted with `color0`.
pub const KIND_MASK: u32 = 1;
/// A sprite from a color page, drawn as it is.
pub const KIND_COLOR: u32 = 2;
/// A blurred rounded box: `rect` is the box grown by `shadow::reach`,
/// `radius` its corner radius and `border_width` the Gaussian sigma.
pub const KIND_SHADOW: u32 = 3;

/// A glyph from a color page that holds the coverage of each color channel
/// (LCD text), tinted with `color0`. Needs a blend per channel: see
/// [`Builder::set_lcd`]. Never inside a transform.
pub const KIND_LCD: u32 = 5;
/// The picture of a layer (a pool texture, `LAYER_PAGE`), read with
/// bilinear filtering: see `layers.rs` for what its fields mean.
pub const KIND_LAYER: u32 = 6;
/// One pass of a Gaussian blur over a pool texture, two taps in one
/// bilinear read: see `layers.rs`.
pub const KIND_BLUR: u32 = 7;

/// A flag added to a kind: `rect` (and `radius`, `border_width`) are in the
/// local pixels of the group's transform, not in device pixels.
pub const KIND_LOCAL: u32 = 0x100;
pub use layers::KIND_FILTER;

/// Flags added to `KIND_COLOR | KIND_LOCAL` for a tile of a large image: the
/// tile shares this edge with the next tile. The atlas holds one more row
/// or column of texels past such an edge (the neighbor's), so filtering
/// goes on across it, and a pixel on the edge belongs to one tile only.
pub const KIND_JOIN_LEFT: u32 = 0x400;
pub const KIND_JOIN_TOP: u32 = 0x800;
pub const KIND_JOIN_RIGHT: u32 = 0x1000;
pub const KIND_JOIN_BOTTOM: u32 = 0x2000;

/// White: the tint of a sprite or target that is drawn as it is. Its alpha
/// is the opacity of an image.
const UNTINTED: u32 = 0xFFFF_FFFF;

/// "This batch uses no page of this format."
pub const NO_PAGE: u32 = u32::MAX;

/// One quad. The layout is the vertex input of every backend: do not reorder.
///
/// Colors are straight alpha 0xAARRGGBB; as bytes that is B G R A, a
/// normalized BGRA vertex attribute on all three APIs.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Instance {
    /// x0, y0, x1, y1 in device pixels (local pixels with `KIND_LOCAL`).
    pub rect: [f32; 4],
    /// Corner radius in device pixels (rectangles). For glyphs: the exponent
    /// applied to the coverage (`glyph::coverage_gamma`), 0 = none. For a
    /// render target: 1 = read it with its mipmaps, 0 = the full size only.
    pub radius: f32,
    /// Border width in device pixels, 0 = no border (rectangles only).
    pub border_width: f32,
    /// Fill at the top edge, or the tint of a sprite or a render target
    /// (white with the opacity as alpha for color sprites and targets).
    pub color0: u32,
    /// Fill at the bottom edge (the same as `color0` when solid).
    pub color1: u32,
    pub border_color: u32,
    /// Index into [`Frame::clips`].
    pub clip: u32,
    /// One of the `KIND_*` constants, plus `KIND_LOCAL`.
    pub kind: u32,
    /// Top left texel of the sprite in its atlas page. One texel is one pixel.
    pub uv: [u16; 2],
}

/// One entry of the clip table: the clip and the transform of a group of
/// instances (128 bytes, eight `vec4` in a shader).
///
/// "Local pixels" are the pixels before the transform. Without a transform
/// they are the device pixels.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    /// Device pixels: intersection of all clip rectangles on the stack
    /// (of their bounding boxes where they are rotated): x0, y0, x1, y1.
    pub bounds: [f32; 4],
    /// The innermost rounded clip rectangle (the viewport if none), in the
    /// pixels it was pushed in: see `round_space`. For a group without a
    /// transform those are the device pixels.
    pub round: [f32; 4],
    /// Local pixels: intersection of the clips that are exact only there.
    /// Not used without a transform (`bounds` is exact then).
    pub local: [f32; 4],
    /// Local to device pixels: a b c d of a [`Transform`].
    pub transform: [f32; 4],
    /// e f of the transform.
    pub offset: [f32; 2],
    /// Corner radius of `round`. Negative (the radius is its size without
    /// the sign) when the clip was pushed inside a group with perspective:
    /// `round_space` then starts from the group's local pixels.
    pub radius: f32,
    /// 0 without a transform. Else the last number of the transform's
    /// matrix (see `perspective`): 1 for every 2D transform.
    pub transformed: f32,
    /// Device pixels to the pixels of `round`: a b c d of a [`Transform`].
    /// A rounded clip keeps its corners through any transform pushed after
    /// it, because the shader looks at it in its own pixels.
    pub round_space: [f32; 4],
    /// e f of `round_space`.
    pub round_offset: [f32; 2],
    /// Perspective (a 3D transform): g and h of the matrix
    /// `x' = a x + c y + e`, `y' = b x + d y + f`, `w = g x + h y + i`
    /// (i is `transformed`). The point on screen is `(x'/w, y'/w)`.
    /// Both 0 for a 2D transform. See `space3d.rs`.
    pub perspective: [f32; 2],
    /// The first number: the index of the entry with the lines that cut
    /// the group (`Cmd::PushTransform3d::cut`, see `space3d.rs`), 0 for
    /// none. The second is not used. The last two: where the pixel (0, 0)
    /// of the group is in the target of its pass, in whole pixels. They
    /// are 0 but for the content of a layer that is drawn into a part of
    /// a texture (`layers.rs`, "Sheets"); every entry made from an entry
    /// has them from it. The shaders add them to the positions.
    pub cut: [f32; 4],
}

/// A clip rectangle that cuts nothing.
pub const EVERYTHING: [f32; 4] = [-1.0e9, -1.0e9, 1.0e9, 1.0e9];
/// The bounds of a batch without instances: a box that holds nothing.
pub const NOTHING: [f32; 4] = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];

impl Clip {
    /// Local to device pixels.
    fn matrix(&self) -> Transform {
        let (t, o) = (self.transform, self.offset);
        [t[0], t[1], t[2], t[3], o[0], o[1]]
    }
}

/// How the instances of a group are placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Space {
    /// No transform: device pixels. Nearly everything.
    Device,
    /// A transform that stays: sprites are drawn sharp for it.
    Fixed,
    /// A transform that changes each frame: sprites are the untransformed ones, filtered.
    Animating,
    /// A transform with perspective that stays: sprites as for `Animating`
    /// (a sprite cannot be drawn for it), layers as sharp as it shows them.
    Projective,
    /// A transform like `scale(0)`: nothing shows.
    Hidden,
}

impl Space {
    /// Glyphs and paths are the untransformed sprites, read through the
    /// transform by the shader. (Never asked for `Hidden`. One comparison:
    /// this is asked for every run of glyphs.)
    #[inline(always)]
    fn reads_sprites(self) -> bool {
        self as u8 >= Space::Animating as u8
    }
}

/// A range of instances drawn with one pair of atlas pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Batch {
    pub first: u32,
    pub count: u32,
    /// Page index of the A8 texture, or `NO_PAGE`.
    pub mask_page: u32,
    /// Page index of the color texture, or `NO_PAGE`.
    pub color_page: u32,
    /// An instance of the batch is inside a transform: draw the batch with
    /// the fragment shader variant that knows transforms (see `shaders/ui.frag`).
    pub transformed: bool,
    /// The batch holds LCD text (`KIND_LCD`): draw it with the blend per
    /// color channel. That blend is right for every kind but can cost more
    /// per pixel, so only small instances share a batch with LCD text, and
    /// none that is inside a transform (`lcd` and `transformed` are never
    /// both set).
    pub lcd: bool,
    /// The batch is one effect instance (`KIND_LAYER`, `KIND_BLUR`): it
    /// needs the fragment shader built with `EFFECTS`.
    pub effect: Effect,
    /// A box around the device pixels its instances cover, inside their
    /// clips (x0, y0, x1, y1). A shape can touch pixels a little outside
    /// it (soft edges): see [`Batch::touches`]. [`EVERYTHING`] for a
    /// batch that is not measured (effect instances).
    pub bounds: [f32; 4],
}

/// What a batch with an effect instance needs (see `layers.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Effect {
    /// A batch of plain instances.
    #[default]
    None,
    /// Blended like everything else (premultiplied source-over).
    Over,
    /// The blend is off: the instance writes the final pixel.
    Replace,
    /// A step of an SVG filter graph (`KIND_FILTER`, `graph.rs`): the
    /// fragment shader built with `FILTERS`, the blend off.
    Filter,
}

impl Batch {
    /// An empty batch of plain instances that starts at instance `first`.
    fn empty(first: u32, lcd: bool) -> Batch {
        Batch { first, count: 0, mask_page: NO_PAGE, color_page: NO_PAGE, transformed: false, lcd, effect: Effect::None, bounds: NOTHING }
    }

    /// True when an instance of the batch can touch a pixel of the box
    /// `rect` (x0, y0, x1, y1 in device pixels). A renderer that draws
    /// only a part of the target leaves out the other batches.
    pub fn touches(&self, rect: [f32; 4]) -> bool {
        // soft edges, and the room the vertex shader adds inside a transform
        let m = if self.transformed { keep::LOCAL_MARGIN } else { keep::MARGIN };
        let b = &self.bounds;
        b[0] - m < rect[2] && rect[0] < b[2] + m && b[1] - m < rect[3] && rect[1] < b[3] + m
    }
}

/// An instance up to this many pixels may join a batch of LCD text. Larger
/// ones (panel backgrounds) get their own batch with the plain blend.
const LCD_BATCH_AREA: f32 = 64.0 * 64.0;

/// Everything a backend draws for one frame.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub instances: &'a [Instance],
    pub clips: &'a [Clip],
    pub batches: &'a [Batch],
    /// The first batch of the overlay, if one was built
    /// ([`Builder::build_with_overlay`]): its batches come last.
    pub overlay: Option<usize>,
    /// What to draw where, in order. A frame without effects has one step:
    /// all batches into the frame's target. See `layers.rs`.
    pub steps: &'a [Step],
    /// The pool textures the steps use, by slot (see [`LayerTexture`]).
    pub layers: &'a [LayerTexture],
    /// The frame starts with an opaque rectangle over all of its target:
    /// the target is cleared to its color and the rectangle is not drawn
    /// (see [`Background`]). `None`: clear to the frame's clear color.
    pub background: Option<Background>,
    /// The glass this frame measures (`Glass::stats`): the pool slot whose
    /// first row has one texel for each, and the glass's names, in order.
    /// The renderer copies the row back (see `glass.rs`).
    pub glass_stats: Option<(u32, &'a [u64])>,
}

/// View plain `repr(C)` data as bytes for an upload.
pub fn as_bytes<T: Copy>(data: &[T]) -> &[u8] {
    // SAFETY: only used with plain data without padding (`Instance`, `Clip`, `MeshVertex`, indices).
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 128);

#[derive(Clone, Copy, Debug)]
pub struct BuilderOptions {
    /// Width and height of an atlas page in texels.
    pub page_size: u32,
    /// When the atlas pages of glyphs and paths use more CPU bytes than
    /// this at the start of a frame, these sprites are dropped and drawn
    /// again as needed. The pictures stay: they have a budget of their own.
    /// `None` (the default): the profile's ([`ProfileSettings`]; 64 MB
    /// for `Normal`).
    pub atlas_budget: Option<usize>,
    /// The bytes of atlas pages that pictures (`Cmd::Image`) may take.
    /// Past it, a new picture takes the page drawn least recently
    /// (`Sprites::set_image_budget`), so a scroll through many photos
    /// needs few pages. The pictures of one screen may need more: then the
    /// pages grow past the budget (a page that this frame or the frame
    /// before drew from is never taken), and they are given up again when
    /// they were not drawn for a while. A budget that is too small shows
    /// in [`BuildStats::pictures`]. A budget that comes from the profile
    /// is never less than six times the bytes of the frame's target: the
    /// pictures near the view need that much
    /// ([`BuildStats::picture_budget`] says what is in use). `None` (the default): the profile's,
    /// from the memory of the GPU (`Normal`: [`picture_budget_for`], or
    /// [`PICTURE_BUDGET`] when the memory is not known).
    pub picture_budget: Option<usize>,
    /// The time new still pictures may take per frame (scaled and copied
    /// into the atlas for the upload); the ones after it come in later
    /// frames ([`BuildStats::images_waiting`]). With it, a large picture
    /// (more than 1 MB) is made over some frames, a row of tiles after
    /// the other (at most 2 MB a frame, and always one row), with another
    /// copy in its place until it is whole: no frame scales and uploads
    /// all of a photo of 10 MB. `None`: no limit, and every picture is
    /// whole in its first frame (the default, for offscreen renders and
    /// tests). A window host sets it and draws another frame while
    /// pictures wait (rf-app does).
    pub upload_budget: Option<std::time::Duration>,
    /// The bytes of GPU memory that kept layer pictures may take, all
    /// together (`Layer::cache`: the textures a layer keeps from frame to
    /// frame, four bytes a pixel). A new picture that does not fit takes
    /// the place of the ones shown least recently; one that is larger than
    /// the budget is not kept (its layer is drawn again in every frame).
    /// The pictures are the same with any budget. `None` (the default):
    /// the profile's (256 MB for `Normal`).
    pub layer_budget: Option<usize>,
    /// The device profile: the defaults of everything that is `None`
    /// here (see `profile.rs` and docs/device-profiles.md). `None` (the
    /// default): a renderer picks it from the memory of the device
    /// ([`DeviceProfile::detect`]); a builder without a device is
    /// `Normal`. With `None`, `RF_DEVICE_PROFILE` names it.
    pub profile: Option<DeviceProfile>,
    /// See [`ProfileSettings::scene_samples`]. `None`: the profile's.
    pub scene_samples: Option<u8>,
    /// See [`ProfileSettings::picture_density`]. `None`: the profile's.
    pub picture_density: Option<f32>,
    /// See [`ProfileSettings::blur_sigma`]. `None`: the profile's.
    pub blur_sigma: Option<f32>,
    /// See [`ProfileSettings::glass_reduced`]. `None`: the profile's.
    pub glass_reduced: Option<bool>,
}

impl Default for BuilderOptions {
    fn default() -> Self {
        BuilderOptions { page_size: 2048, atlas_budget: None, picture_budget: None, upload_budget: None, layer_budget: None, profile: None, scene_samples: None, picture_density: None, blur_sigma: None, glass_reduced: None }
    }
}

/// The picture budget of a builder that does not know the GPU's memory
/// ([`BuilderOptions::picture_budget`]).
pub const PICTURE_BUDGET: usize = 128 << 20;

/// The picture budget for a GPU that says `memory` bytes are there for the
/// app (the working set Metal recommends, the memory of a video card, the
/// budget of the adapter): a sixteenth of it, from 64 MB to 512 MB. The
/// atlas keeps the pixels a second time on the CPU, so the pictures take
/// up to an eighth of that memory in all.
pub fn picture_budget_for(memory: u64) -> usize {
    (memory / 16).clamp(64 << 20, 512 << 20) as usize
}

/// A picture shown at twice its size or more is kept at its own size and
/// stretched by the shader when the copy scaled to its box would take
/// more bytes than this (`Builder::push_stretched_image`). Smaller ones
/// are scaled once and drawn texel for pixel, which is the cheapest draw.
const STRETCHED_BYTES: u64 = 1 << 20;

/// Glyphs in a list, with the lists nested in it.
fn glyph_count(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .map(|c| match c {
            Cmd::Glyphs { glyphs, .. } => glyphs.len(),
            Cmd::List { list, .. } => glyph_count(&list.cmds),
            _ => 0,
        })
        .sum()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildStats {
    pub instances: usize,
    pub batches: usize,
    /// Steps of the frame: 1 without effect layers (see `layers.rs`).
    pub steps: usize,
    /// Layers drawn without their effect, because the frame needed more
    /// pool textures than there can be (`MAX_LAYER_TEXTURES`).
    pub layer_overflow: usize,
    pub clips: usize,
    /// Sprites drawn by fatmap in this frame (0 in a steady frame).
    pub sprites_drawn: usize,
    /// Glyphs among `sprites_drawn`, and the time to draw them.
    pub glyphs_drawn: usize,
    pub glyph_micros: u128,
    /// Times the glyphs and paths of the atlas were dropped because they
    /// were over budget ([`BuilderOptions::atlas_budget`]), or in two
    /// pages where one is enough for a screen.
    pub atlas_resets: usize,
    /// New pictures left out of the frame: over
    /// [`BuilderOptions::upload_budget`]. Draw another frame for them.
    pub images_waiting: usize,
    /// What the atlas did with pictures, counted from the start: pictures
    /// made and made again, pages cleared. Numbers that grow in every
    /// frame of a scroll say that the picture budget is too small
    /// ([`BuilderOptions::picture_budget`]).
    pub pictures: PictureCounts,
    /// The same for this frame only.
    pub frame_pictures: PictureCounts,
    /// Bytes of the atlas pages of pictures, and the budget they have.
    pub picture_bytes: usize,
    pub picture_budget: usize,
    /// All atlas pages (glyphs, paths, pictures) and their bytes on the
    /// CPU; the GPU holds the same bytes in textures.
    pub atlas_pages: usize,
    pub atlas_size: usize,
    /// Bytes of the layer pictures kept for later frames
    /// ([`BuilderOptions::layer_budget`]), and how many layers keep one.
    pub layer_bytes: usize,
    pub layers_kept: usize,
    /// Layers whose content was drawn into a picture in this frame, and
    /// layers that used a kept picture (moved or with a changed filter).
    pub layers_drawn: usize,
    pub layers_reused: usize,
    /// Of `layers_drawn`: the small layers drawn into a part of a sheet,
    /// with no texture and no pass of their own (`layers.rs`, "Sheets").
    pub layers_in_sheets: usize,
    /// Effect passes (halve, blur, colour matrix, shadow) of this frame,
    /// and the texels they wrote.
    pub effect_passes: usize,
    pub effect_texels: u64,
    /// Of `effect_passes`: the steps of SVG filter graphs
    /// (`FilterOp::Graph`). A graph whose pictures are kept adds none.
    pub filter_passes: usize,
    /// Sheets of glass drawn in this frame (`Cmd::Glass`: one instance
    /// each, however many shapes it has).
    pub glass: usize,
    /// Instances that were not made again: they came from parts of the
    /// display list that the frame before had too (see `keep.rs`).
    pub kept_instances: usize,
    /// Instances copied into the kept pieces in this frame (`keep.rs`): a
    /// piece that is new, with everything nested in it. A steady frame
    /// stores none.
    pub stored_instances: usize,
    pub micros: u128,
}

/// Turns display lists into frames. Keeps the sprite atlas between frames.
pub struct Builder {
    /// What the profile and the options come to (`profile.rs`).
    settings: ProfileSettings,
    sprites: Sprites,
    instances: Vec<Instance>,
    clips: Vec<Clip>,
    batches: Vec<Batch>,
    /// The open clips and transforms: index into `clips`, and how its
    /// instances are placed. The last one is active.
    clip_stack: Vec<(u32, Space)>,
    /// Scratch lines of points for a stroke drawn as pieces (`line.rs`).
    polylines: crate::lines::Polylines,
    /// Scratch list for the sprites of one path.
    path_sprites: Vec<(Region, [i32; 2])>,
    /// Scratch list for the tiles of one image.
    image_tiles: Vec<sprites::Tile>,
    /// Where the open pass's pixels are in the frame (the corner of the
    /// layer it draws, in whole pixels): a picture's place in the frame,
    /// for `Sprites::image`.
    picture_origin: [i32; 2],
    /// `Cmd::Image::key` of the picture being drawn.
    picture_key: u64,
    /// `RF_RENDER_LOG=1`.
    render_log: bool,
    /// The backend can draw `KIND_LCD` into the next target.
    lcd: bool,
    /// Strokes of one color are drawn as line pieces (`line.rs`). On by
    /// default; `RF_GPU_LINES=0` draws them into the atlas as before.
    lines: bool,
    /// A shadow under its box is drawn as strips around a hole (`boxes.rs`,
    /// `push_shadow`). On by default; `RF_GPU_SHADOW_HOLES=0` draws the
    /// whole quad as before (to compare the two).
    shadow_holes: bool,
    /// A rectangle that covers the target is the clear color (see
    /// [`Background`]). On by default; `RF_GPU_BACKGROUND=0` draws it.
    background_clears: bool,
    /// Passes that can be one are one (`layers.rs`: what follows the last
    /// backdrop goes straight into the frame, and backdrops that do not
    /// touch share a cut). On by default; `RF_GPU_MERGE_PASSES=0`: as before.
    merge_passes: bool,
    /// Small layers that are not kept share sheets (`layers.rs`,
    /// "Sheets"). On by default; `RF_GPU_SHEETS=0`: a texture and a pass
    /// for each, as before.
    layer_sheets: bool,
    /// A picture shown at twice its size or more in a large box is kept at
    /// its own size and stretched by the shader (`push_stretched_image`).
    /// On by default; `RF_GPU_STRETCH_PICTURES=0`: scaled to the box on
    /// the CPU and kept that large, as before.
    stretch_pictures: bool,
    /// The picture budget is the profile's: it is at least the room for
    /// the pictures near the view (`Sprites::set_view_bytes`). A budget
    /// that the app or the environment set is taken as it is.
    near_room: bool,
    /// Of a large layer inside a transform only the part that can show is
    /// drawn (`layers.rs`, "Parts of large layers"). On by default;
    /// `RF_GPU_LAYER_PARTS=0`: all of it (up to 8192 pixels), as before.
    layer_parts: bool,
    background: Option<Background>,
    /// The color the next target is cleared to (`Builder::set_clear`).
    clear: u32,
    /// The render targets this frame shows (see `target.rs`).
    targets: Vec<std::sync::Arc<crate::Image>>,
    /// For each of `targets`: the frame shows it smaller than it is.
    targets_minified: Vec<bool>,
    /// How many `PushTransform` that turn, scale or animate are open.
    transform_depth: u32,
    /// The open `PushTransform`s. `Some`: one that only moves, with the
    /// offset to go back to when it closes. `None`: any other.
    open_transforms: Vec<Option<(f32, f32)>>,
    /// Moves the commands outside every transform (logical pixels): the
    /// offsets of nested lists and of transforms that only move.
    offset: (f32, f32),
    /// The open `PushTransform3d`s (see `space3d.rs`). Empty in a frame
    /// without 3D.
    planes: Vec<space3d::Plane>,
    /// See `Frame::overlay`.
    overlay: Option<usize>,
    /// Effect layers: the passes, the steps and the texture pool.
    fx: layers::Effects,
    /// What is kept from frame to frame (see `keep.rs`).
    keep: keep::Keep,
    stats: BuildStats,
    /// This builder's share of the memory counters, made once someone
    /// looks at memory (`rf_util::mem::watched`).
    mem: Option<Box<[rf_util::mem::Gauge; 3]>>,
}

static ATLAS_PAGES: rf_util::mem::Counter = rf_util::mem::Counter::new("images/atlas pages (cpu copy)");
static GLYPH_SPRITES: rf_util::mem::Counter = rf_util::mem::Counter::new("text/glyph sprites (gpu)");
static SPRITE_TABLES: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/sprite tables");

impl Builder {
    /// A builder without a device: its settings are those of `options`,
    /// and of the `Normal` profile for what `options` leaves open (or of
    /// `RF_DEVICE_PROFILE`).
    pub fn new(options: BuilderOptions) -> Builder {
        Builder::with_settings(options, ProfileSettings::resolve(&options, None, None))
    }

    /// A builder with the settings a renderer worked out for its device
    /// ([`ProfileSettings::resolve`]).
    pub fn with_settings(options: BuilderOptions, settings: ProfileSettings) -> Builder {
        // `Instance::uv` is 16 bit, and GPUs limit the texture size
        assert!((16..=16384).contains(&options.page_size), "atlas page size out of range");
        Builder {
            settings,
            sprites: {
                // pictures may use half of the atlas; the least recently
                // drawn page makes room for new ones before a full reset
                let mut s = Sprites::new(options.page_size);
                // (a full page of glyphs or paths grows inside their budget)
                s.atlas_mut().set_kept_limit(settings.atlas_budget);
                s.set_image_budget(settings.picture_budget);
                s.set_upload_budget(options.upload_budget);
                s
            },
            instances: Vec::new(),
            clips: Vec::new(),
            batches: Vec::new(),
            clip_stack: Vec::new(),
            polylines: Default::default(),
            path_sprites: Vec::new(),
            image_tiles: Vec::new(),
            picture_origin: [0, 0],
            picture_key: 0,
            render_log: rf_util::env::on("RF_RENDER_LOG"),
            lcd: false,
            lines: rf_util::env::flag("RF_GPU_LINES") != Some(false),
            shadow_holes: rf_util::env::flag("RF_GPU_SHADOW_HOLES") != Some(false),
            background_clears: rf_util::env::flag("RF_GPU_BACKGROUND") != Some(false),
            merge_passes: rf_util::env::flag("RF_GPU_MERGE_PASSES") != Some(false),
            layer_sheets: rf_util::env::flag("RF_GPU_SHEETS") != Some(false),
            near_room: options.picture_budget.is_none() && rf_util::env::number::<usize>("RF_PICTURE_BUDGET_MB").is_none(),
            layer_parts: rf_util::env::flag("RF_GPU_LAYER_PARTS") != Some(false),
            stretch_pictures: rf_util::env::flag("RF_GPU_STRETCH_PICTURES") != Some(false),
            background: None,
            clear: 0,
            targets: Vec::new(),
            targets_minified: Vec::new(),
            transform_depth: 0,
            open_transforms: Vec::new(),
            offset: (0.0, 0.0),
            planes: Vec::new(),
            overlay: None,
            fx: layers::Effects::default(),
            keep: keep::Keep::new(),
            stats: BuildStats::default(),
            mem: None,
        }
    }

    /// Set this builder's shares of the memory counters.
    fn report_memory(&mut self) {
        use rf_util::mem::Gauge;
        let m = self.mem.get_or_insert_with(|| Box::new([Gauge::new(&ATLAS_PAGES), Gauge::new(&GLYPH_SPRITES), Gauge::new(&SPRITE_TABLES)]));
        let atlas = self.sprites.atlas();
        m[0].set(atlas.bytes(), atlas.pages().len());
        let (glyphs, other) = self.sprites.memory();
        m[1].set(glyphs.0, glyphs.1);
        m[2].set(other.0, other.1);
    }

    pub fn stats(&self) -> BuildStats {
        self.stats
    }

    pub fn atlas(&self) -> &Atlas {
        self.sprites.atlas()
    }

    /// The backend uploaded every dirty atlas region.
    pub fn uploads_done(&mut self) {
        self.sprites.atlas_mut().clear_dirty();
    }

    /// The GPU textures are gone or new: upload all pages again next frame.
    pub fn textures_lost(&mut self) {
        self.keep.forget();
        self.fx.textures_lost();
        self.sprites.atlas_mut().mark_all_dirty();
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.sprites.clear_fonts();
        self.keep.forget();
    }

    /// Allow LCD text (`KIND_LCD`) in the next frames. A backend turns it on
    /// when it blends each color channel with its own coverage (dual-source
    /// blending, see shaders/ui.frag) and the target is opaque. Off (the
    /// default): LCD text is drawn with gray smoothing.
    pub fn set_lcd(&mut self, on: bool) {
        if self.lcd != on {
            self.fx.all_changed();
        }
        self.lcd = on;
    }

    /// Tell the builder the color the next frames are cleared to. Only a
    /// change counts: a kept backdrop (`Cmd::Backdrop::cache`) may show
    /// the clear color through, so it is filtered again.
    pub fn set_clear(&mut self, clear: u32) {
        if self.clear != clear {
            self.fx.all_changed();
        }
        self.clear = clear;
    }

    /// Build the frame for a `width x height` target in device pixels.
    /// `scale` = device pixels per logical pixel.
    pub fn build(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32) -> Frame<'_> {
        self.build_with_overlay(list, None, fonts, width, height, scale)
    }

    /// [`Builder::build`] with a tool's picture on top. The overlay's
    /// batches come last and start a batch of their own (`Frame::overlay`),
    /// so a backend can time them apart; the work for them is recorded on
    /// the overlay's lane.
    pub fn build_with_overlay(&mut self, list: &DisplayList, overlay: Option<&mut crate::Overlay>, fonts: &FontCollection, width: u32, height: u32, scale: f32) -> Frame<'_> {
        let t0 = rf_util::time::Instant::now();
        rf_trace::zone!("gpu.build");
        // (in this order: `spread` also notes what the frame before needed)
        if self.sprites.spread() || self.sprites.sprite_bytes() > self.settings.atlas_budget {
            // Simple eviction: start over. This frame draws the glyphs and
            // paths it needs again. (The pictures stay, see `reset_sprites`.)
            // Also when the glyphs of old screens made a second page: see
            // `Sprites::spread`.
            self.sprites.reset_sprites();
            self.stats.atlas_resets += 1;
        }
        if rf_util::mem::watched() {
            self.report_memory();
        }
        self.sprites.begin_frame();
        // (the pictures near the view must fit the profile's picture budget)
        if self.near_room {
            self.sprites.set_view_bytes(width as usize * height as usize * 4);
        }
        self.keep_begin(width, height, scale);
        self.instances.clear();
        self.batches.clear();
        self.clips.clear();
        self.clip_stack.clear();
        self.targets.clear();
        self.targets_minified.clear();
        let viewport = [0.0, 0.0, width as f32, height as f32];
        self.clips.push(Clip {
            bounds: viewport,
            round: viewport,
            local: EVERYTHING,
            transform: [1.0, 0.0, 0.0, 1.0],
            offset: [0.0; 2],
            radius: 0.0,
            transformed: 0.0,
            round_space: [1.0, 0.0, 0.0, 1.0],
            round_offset: [0.0; 2],
            perspective: [0.0; 2],
            cut: [0.0; 4],
        });
        self.clip_stack.push((0, Space::Device));
        self.batches.push(Batch::empty(0, false));
        self.fx.begin_frame(width, height);

        self.transform_depth = 0;
        self.open_transforms.clear();
        self.planes.clear();
        self.offset = (0.0, 0.0);
        self.overlay = None;
        // these two do something only around a backdrop that is kept
        self.fx.before_walk(list, scale);
        self.walk(&list.cmds, fonts, scale);
        self.fx.after_walk(list, scale);
        rf_trace::counter!("instances", self.instances.len());
        rf_trace::counter!("glyphs", glyph_count(&list.cmds));
        if let Some(overlay) = overlay {
            let _lane = overlay.lane.enter();
            rf_trace::zone!("gpu.build.overlay");
            let first = self.instances.len() as u32;
            self.batches.push(Batch::empty(first, false));
            self.overlay = Some(self.batches.len() - 1);
            self.walk(&overlay.list.cmds, fonts, scale);
        }
        self.finish_passes();
        self.background = if self.background_clears { self.find_background(width, height) } else { None };
        self.keep_end();
        let (glyphs_drawn, glyph_micros) = self.sprites.take_glyphs_drawn();
        let before = self.stats.pictures;
        self.stats = BuildStats {
            glyphs_drawn,
            glyph_micros,
            instances: self.instances.len(),
            batches: self.fx.done.len(),
            steps: self.fx.steps.len(),
            layer_overflow: self.fx.overflow,
            clips: self.clips.len(),
            sprites_drawn: self.sprites.take_drawn(),
            atlas_resets: self.stats.atlas_resets,
            images_waiting: self.sprites.take_waiting(),
            pictures: self.sprites.picture_counts(),
            frame_pictures: self.sprites.picture_counts().since(&before),
            atlas_pages: self.sprites.atlas().pages().iter().filter(|p| !p.pixels().is_empty()).count(),
            atlas_size: self.sprites.atlas().bytes(),
            picture_bytes: self.sprites.atlas().pool_bytes(atlas::Pool::Images),
            picture_budget: self.sprites.image_budget(),
            layer_bytes: self.fx.kept_bytes(),
            layers_kept: self.fx.kept_layers(),
            layers_drawn: self.fx.layers_drawn,
            layers_reused: self.fx.layers_reused,
            layers_in_sheets: self.fx.sheet_layers,
            effect_passes: self.fx.effect_passes,
            filter_passes: self.fx.filter_passes,
            effect_texels: self.fx.effect_texels,
            glass: self.fx.glass,
            kept_instances: self.keep.kept_instances(),
            stored_instances: self.keep.stored_instances(),
            micros: t0.elapsed().as_micros(),
        };
        rf_trace::counter!("sprites drawn", self.stats.sprites_drawn);
        self.count_pictures();
        rf_trace::counter!("layers drawn", self.stats.layers_drawn);
        rf_trace::counter!("layers in sheets", self.stats.layers_in_sheets);
        rf_trace::counter!("effect passes", self.stats.effect_passes);
        if self.stats.filter_passes > 0 {
            rf_trace::counter!("filter passes", self.stats.filter_passes);
        }
        rf_trace::counter!("glass", self.stats.glass);
        self.frame()
    }

    /// What this frame did with pictures, for the profiler (the names
    /// are those of [`RenderStats`]); with `RF_RENDER_LOG=1` a line for
    /// each frame that made a picture again or cleared a page (a picture
    /// budget that is too small).
    fn count_pictures(&self) {
        let (s, f) = (&self.stats, &self.stats.frame_pictures);
        rf_trace::counter!("pictures made", f.made);
        rf_trace::counter!("pictures made again", f.made_again);
        rf_trace::counter!("pictures waiting", f.waited);
        rf_trace::counter!("pictures stood in", f.stood_in);
        rf_trace::counter!("pictures in parts", f.in_parts);
        rf_trace::counter!("picture pages cleared", f.pages_cleared);
        rf_trace::counter!("picture bytes cleared", f.bytes_cleared);
        rf_trace::counter!("picture bytes", s.picture_bytes);
        rf_trace::counter!("atlas pages", s.atlas_pages);
        rf_trace::counter!("atlas size", s.atlas_size);
        if (f.made_again != 0 || f.pages_cleared != 0) && self.render_log {
            eprintln!("[gpu] pictures: {} made again, {} pages cleared ({} pictures dropped), {} of {} MB", f.made_again, f.pages_cleared, f.dropped, s.picture_bytes >> 20, s.picture_budget >> 20);
        }
    }

    /// Add the instances of `cmds`, moved by `self.offset` (logical pixels).
    /// A nested list (`Cmd::List`) is a call of this function with its
    /// offset added: its commands are read where they are, not copied. The
    /// offset moves what is outside every transform; inside one,
    /// coordinates belong to the transform, so an offset there is one more
    /// transform. A transform that only moves is an offset too.
    fn walk(&mut self, cmds: &[Cmd], fonts: &FontCollection, scale: f32) {
        // The instance of the `Cmd::Rect` right before the current command.
        let mut last_rect: Option<usize> = None;
        let mut rest = cmds.iter();
        while let Some(cmd) = rest.next() {
            let before = last_rect.take();
            let (group, space) = self.top();
            let off = if self.transform_depth == 0 { self.offset } else { (0.0, 0.0) };
            // `KIND_LOCAL` for shapes the shader transforms, else nothing
            let local = if space == Space::Device { 0 } else { KIND_LOCAL };
            match cmd {
                Cmd::List { list, offset: o } => self.walk_nested(list, (off.0 + o.0, off.1 + o.1), fonts, scale),
                Cmd::PushClip { rect, radius } => {
                    let parent = self.clips[group];
                    let r = device_rect(rect, off, scale);
                    // A clip has one rounded box. A rounded clip inside another
                    // one (a child with a round clip-path in a parent with
                    // round corners and overflow: hidden) would lose the
                    // parent's corners: unless it is inside them, it is a
                    // layer with its shape as the mask, cut by the parent's clip.
                    if *radius > 0.0 && parent.radius != 0.0 && !in_round(&parent, space, &r, clamp_radius(rect, *radius) * scale) {
                        let inside = rest.as_slice();
                        let end = clip_end(inside);
                        let mut mask = DisplayList::new();
                        mask.rect(*rect, *radius, Fill::Solid(0xFFFF_FFFF));
                        let mut layer = crate::effect::Layer::new(*rect);
                        layer.mask = Some(std::sync::Arc::new(mask));
                        self.layer(&layer, &inside[..end], off, fonts, scale);
                        rest = inside[(end + 1).min(inside.len())..].iter();
                        continue;
                    }
                    let mut clip = Clip { bounds: intersect(&parent.bounds, &device_box(&r, &parent)), ..parent };
                    let mut space = space;
                    if space != Space::Device {
                        clip.local = intersect(&parent.local, &r);
                        if self.clips.len() >= 1 << 16 {
                            space = Space::Hidden; // see `push_transform`
                        }
                    }
                    if *radius > 0.0 {
                        (clip.round, clip.radius) = (r, clamp_radius(rect, *radius) * scale);
                        // the pixels this clip is in: device pixels, or the group's local ones
                        let back = if parent.transformed == 0.0 { IDENTITY } else { self.round_back(&parent, &mut clip.radius) };
                        (clip.round_space, clip.round_offset) = ([back[0], back[1], back[2], back[3]], [back[4], back[5]]);
                    }
                    self.clip_stack.push((self.clips.len() as u32, space));
                    self.clips.push(clip);
                }
                Cmd::PushTransform { transform: t, animating } => self.open_2d(t, *animating, off, scale),
                // A layer: its content (up to the matching pop) is walked by
                // `layer`, into a pass of its own.
                Cmd::PushLayer(layer) => {
                    let inside = rest.as_slice();
                    let end = layers::layer_end(inside);
                    self.layer(layer, &inside[..end], off, fonts, scale);
                    rest = inside[(end + 1).min(inside.len())..].iter();
                }
                Cmd::PopLayer => {}
                Cmd::Backdrop { rect, radii, filter, cache } => self.backdrop(rect, radii, filter, *cache, off, fonts, scale),
                // (without the feature there is no glass: `DisplayList::glass`)
                Cmd::Glass(glass) => {
                    if cfg!(feature = "liquid-glass") {
                        self.glass(glass, off, fonts, scale);
                    }
                }
                Cmd::PushTransform3d { matrix, flatten, backface_hidden, animating, cut } => self.open_3d(matrix, *flatten, *backface_hidden, *animating, cut.as_deref(), off, scale),
                Cmd::PopClip => {
                    if self.clip_stack.len() > 1 {
                        self.clip_stack.pop();
                    }
                }
                Cmd::PopTransform => match self.open_transforms.pop() {
                    Some(Some(offset)) => self.offset = offset,
                    Some(None) => self.pop_transform(),
                    None => {}
                },
                _ if space == Space::Hidden => {}
                Cmd::Rect { rect, radius, fill } => {
                    let (color0, color1) = match *fill {
                        Fill::Solid(c) => (c, c),
                        Fill::VerticalGradient(a, b) => (a, b),
                    };
                    let radius = clamp_radius(rect, *radius) * scale;
                    let kind = KIND_RECT | local;
                    if self.push(Instance { rect: device_rect(rect, off, scale), radius, color0, color1, kind, ..Instance::default() }, None) {
                        last_rect = Some(self.instances.len() - 1);
                    }
                }
                Cmd::Border { rect, radius, width, color } => {
                    let border_width = width.min(rect.width / 2.0).min(rect.height / 2.0) * scale;
                    let border = Instance {
                        rect: device_rect(rect, off, scale),
                        radius: clamp_radius(rect, *radius) * scale,
                        border_width,
                        border_color: *color,
                        kind: KIND_RECT | local,
                        ..Instance::default()
                    };
                    // A border on the rectangle just drawn joins its instance:
                    // the shader puts the border over the fill.
                    match before.map(|i| &mut self.instances[i]) {
                        Some(fill) if fill.rect == border.rect && fill.radius == border.radius => {
                            fill.border_width = border_width;
                            fill.border_color = *color;
                        }
                        _ => {
                            self.push(border, None);
                        }
                    }
                }
                Cmd::Glyphs { color, origin, glyphs, render } if space == Space::Fixed => {
                    let m = self.clips[group].matrix();
                    match crate::glyph::moved(glyphs, *origin, &[m[0] * scale, m[1], m[2], m[3] * scale, m[4], m[5]], scale) {
                        // only moved: still on the pixel grid, so the baseline is
                        // snapped as usual (gray: the shader for transforms has no LCD text)
                        Some(moved) => self.push_glyphs(*color, &moved, &TextRender { snap: true, ..*render }, fonts, scale, false, 0, (0.0, 0.0)),
                        None => self.push_fixed_glyphs(*color, &crate::glyph::placed(glyphs, *origin), fonts, scale),
                    }
                }
                // Inside a transform that changes: the plain outlines, gray (the
                // pixel rows and color stripes of the screen do not turn or grow
                // with the text), and the same sprites every frame.
                Cmd::Glyphs { color, origin, glyphs, .. } if space.reads_sprites() => {
                    let plain = TextRender::MOVING;
                    self.push_glyphs(*color, glyphs, &plain, fonts, scale, false, KIND_LOCAL, *origin)
                }
                // (the offset is added to the origin first: see `Cmd::Glyphs`)
                Cmd::Glyphs { color, origin, glyphs, render } => self.push_glyphs(*color, glyphs, render, fonts, scale, self.lcd, 0, (origin.0 + off.0, origin.1 + off.1)),
                Cmd::Path { path, transform, fill, stroke } => {
                    let clip = &self.clips[group];
                    let t = transform;
                    let mut device = [t[0], t[1], t[2], t[3], t[4] + off.0, t[5] + off.1].map(|v| v * scale);
                    let mut visible = clip.bounds;
                    match space {
                        // sharp sprites, drawn for this transform
                        Space::Fixed => device = mul(&clip.matrix(), &device),
                        // the untransformed sprites: what can show, in their pixels
                        Space::Animating if !clip.is_projective() => visible = invert(&clip.matrix()).map_or(EVERYTHING, |back| bounding_box(&visible, &back)),
                        // with perspective: all of the path
                        Space::Animating | Space::Projective => visible = EVERYTHING,
                        _ => {}
                    }
                    let local = if space.reads_sprites() { KIND_LOCAL } else { 0 };
                    let mut sprites = std::mem::take(&mut self.path_sprites);
                    let solid = |p: &Paint| if let Paint::Solid(c) = p { Some(*c) } else { None };
                    let fill_color = fill.as_ref().map(|(p, _)| solid(p));
                    let stroke_color = stroke.as_ref().map(|(p, _)| solid(p));
                    if fill_color == Some(None) || stroke_color == Some(None) {
                        // a gradient: fatmap draws fill and stroke in color into one sprite
                        self.sprites.path(path, &device, PathPart::Color(fill.clone(), stroke.clone()), &visible, &mut sprites);
                        self.push_sprites(&mut sprites, KIND_COLOR | local, UNTINTED);
                    } else {
                        if let (Some((_, rule)), Some(Some(color))) = (fill, fill_color) {
                            self.sprites.path(path, &device, PathPart::Fill(*rule), &visible, &mut sprites);
                            self.push_sprites(&mut sprites, KIND_MASK | local, color);
                        }
                        if let (Some((_, style)), Some(Some(color))) = (stroke, stroke_color) {
                            // a stroke of one color: pieces the shader draws, when it can (see `lines.rs`)
                            if space != Space::Device || !self.push_lines(path, &device, style, color, &visible) {
                                self.sprites.path(path, &device, PathPart::Stroke(style.clone()), &visible, &mut sprites);
                                self.push_sprites(&mut sprites, KIND_MASK | local, color);
                            }
                        }
                    }
                    self.path_sprites = sprites;
                }
                Cmd::Image { rect, image, opacity, sampling, key } => {
                    // whole pixels: the shader copies texels 1:1. A transform that
                    // only scales and moves, and stays, is applied here: scaled
                    // once, sharp. (One that animates would scale the image
                    // again in every frame.)
                    let clip = &self.clips[group];
                    let mut r = device_rect(rect, off, scale);
                    // A picture out of sight is not made (scaled, copied into
                    // the atlas, uploaded): a list may hold all pictures of a
                    // long page, where a UI does not leave out what its clips
                    // hide (below a transform, in a layer).
                    if image.target_name().is_none() && out_of_sight(&r, clip) {
                        continue;
                    }
                    let mut local = local;
                    if space == Space::Fixed && is_axis_aligned(&clip.matrix()) {
                        (r, local) = (device_box(&r, clip), 0);
                    }
                    let tint = crate::with_opacity(UNTINTED, *opacity);
                    if image.target_name().is_some() {
                        // (as `target::shown_size` says: the app drew it this large)
                        self.push_target(image, r.map(f32::round), local, tint);
                        continue;
                    }
                    let r = r.map(f32::round);
                    let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
                    let nearest = *sampling == crate::Sampling::Nearest;
                    self.picture_key = *key;
                    if local == 0 && self.stretch_pictures && !nearest && w as u64 * h as u64 * 4 > STRETCHED_BYTES && w >= 2 * image.width && h >= 2 * image.height {
                        // a small picture in a large box: kept small, stretched by the shader
                        self.push_stretched_image(image, r, w, h, tint);
                    } else if local == 0 && scale > self.settings.picture_density && !nearest && w as u64 * h as u64 >= 256 * 256 {
                        // a small device keeps a large picture with fewer pixels than the screen has
                        self.push_soft_image(image, r, w, h, scale / self.settings.picture_density, tint);
                    } else if local == 0 {
                        self.push_image(image, [r[0] as i32, r[1] as i32], w, h, 0, tint, nearest, false);
                    } else {
                        self.push_filtered_image(image, r, w, h, tint, nearest);
                    }
                }
                Cmd::StyledBox(b) => self.styled_box(b, off, scale),
                Cmd::BoxShadow(s) => self.box_shadow(s, off, scale),
                Cmd::Shadow { rect, radius, blur, color } => {
                    let sigma = crate::shadow::sigma(*blur * scale);
                    let reach = crate::shadow::reach(sigma);
                    let r = device_rect(rect, off, scale);
                    let quad = [r[0] - reach, r[1] - reach, r[2] + reach, r[3] + reach];
                    let instance = Instance { rect: quad, radius: clamp_radius(rect, *radius) * scale, border_width: sigma, color0: *color, color1: *color, kind: KIND_SHADOW | local, ..Instance::default() };
                    // under an opaque box: only the part around the box is drawn
                    let hole = if local == 0 && self.shadow_holes { boxes::hole_under(rest.as_slice(), off, scale, &quad, &self.clips[group]) } else { None };
                    self.push_shadow(instance, hole);
                }
            }
        }
    }

    /// A nested list. Kept out of `walk`, so that loop stays small.
    #[inline(never)]
    fn walk_nested(&mut self, list: &std::sync::Arc<DisplayList>, offset: (f32, f32), fonts: &FontCollection, scale: f32) {
        if self.transform_depth == 0 {
            let outer = std::mem::replace(&mut self.offset, offset);
            self.walk_kept(list, fonts, scale);
            self.offset = outer;
        } else if offset == (0.0, 0.0) {
            // not moved: the same as its commands written here
            self.walk_kept(list, fonts, scale);
        } else {
            self.push_transform(&[1.0, 0.0, 0.0, 1.0, offset.0, offset.1], false, scale);
            self.walk(&list.cmds, fonts, scale);
            self.pop_transform();
        }
    }

    /// An image read through a transform, with filtering. `r` is its box in
    /// local pixels, `width x height`.
    ///
    /// Its sprite has the size of the box. When the transform shows the
    /// image at half that size or less, the sprite is the box halved as
    /// often as fits (`crate::mip`), and a group of its own maps the
    /// sprite's pixels to the box. Sizes change in steps of two only, so an
    /// image that shrinks or grows draws few new sprites.
    #[inline(never)]
    fn push_filtered_image(&mut self, image: &crate::Image, r: [f32; 4], width: u32, height: u32, tint: u32, nearest: bool) {
        let (sx, sy) = self.clips[self.top().0].scale_at((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
        let level = crate::mip::level_for(width, height, width as f32 * sx, height as f32 * sy);
        // The nearest pixel through a transform that makes it larger: the
        // sprite is scaled up with the nearest pixel first, by a power of
        // two at least as large as the transform's scale, so the shader's
        // filter only makes it smaller and the pixels stay sharp.
        let up = |s: f32| if s > 1.0 { s.log2().ceil().exp2().min(16.0) } else { 1.0 };
        let (ux, uy) = if nearest { (up(sx), up(sy)) } else { (1.0, 1.0) };
        if (ux > 1.0 || uy > 1.0) && (width as f32 * ux).max(height as f32 * uy) <= 4096.0 {
            let (w, h) = ((width as f32 * ux) as u32, (height as f32 * uy) as u32);
            self.push_device_transform(&[1.0 / ux, 0.0, 0.0, 1.0 / uy, r[0], r[1]], false);
            if self.top().1 != Space::Hidden {
                self.push_image(image, [0, 0], w, h, KIND_LOCAL, tint, true, false);
            }
            self.pop_transform();
            return;
        }
        if level == 0 {
            return self.push_image(image, [r[0] as i32, r[1] as i32], width, height, KIND_LOCAL, tint, nearest, false);
        }
        let (w, h) = ((width >> level).max(1), (height >> level).max(1));
        self.push_device_transform(&[width as f32 / w as f32, 0.0, 0.0, height as f32 / h as f32, r[0], r[1]], false);
        if self.top().1 != Space::Hidden {
            self.push_image(image, [0, 0], w, h, KIND_LOCAL, tint, nearest, false);
        }
        self.pop_transform();
    }

    /// A picture on the pixel grid that is shown at twice its size or
    /// more, in a box of more than [`STRETCHED_BYTES`] (`r`, `width x
    /// height` device pixels): its sprite is the image at its own size,
    /// and a group of its own stretches it to the box, with the bilinear
    /// filter that a scale on the CPU has (its edge texels are in the
    /// atlas once more, so the filter finds them past the edge:
    /// `Sprites::image_stretched`). A stand-in of 32 x 57 pixels in the
    /// box of a photo was scaled to the box and kept as 10 MB of atlas; a
    /// row of cards that load was three such copies for each card.
    #[inline(never)]
    fn push_stretched_image(&mut self, image: &crate::Image, r: [f32; 4], width: u32, height: u32, tint: u32) {
        self.push_device_transform(&[width as f32 / image.width as f32, 0.0, 0.0, height as f32 / image.height as f32, r[0], r[1]], false);
        if self.top().1 != Space::Hidden {
            self.push_image(image, [0, 0], image.width, image.height, KIND_LOCAL, tint, false, true);
        }
        self.pop_transform();
    }

    /// A picture on the pixel grid that is kept `shrink` times smaller
    /// than it is on screen (`ProfileSettings::picture_density`): its
    /// sprite has that size and a group of its own stretches it to the
    /// box `r`, `width x height` device pixels, with filtering.
    #[inline(never)]
    fn push_soft_image(&mut self, image: &crate::Image, r: [f32; 4], width: u32, height: u32, shrink: f32, tint: u32) {
        let (w, h) = (((width as f32 / shrink).ceil() as u32).max(1), ((height as f32 / shrink).ceil() as u32).max(1));
        self.push_device_transform(&[width as f32 / w as f32, 0.0, 0.0, height as f32 / h as f32, r[0], r[1]], false);
        if self.top().1 != Space::Hidden {
            self.push_image(image, [0, 0], w, h, KIND_LOCAL, tint, false, false);
        }
        self.pop_transform();
    }

    /// The tiles of an image `width x height` device pixels with its top
    /// left corner at `at`. `stretched`: the image at its own size, for
    /// `push_stretched_image`. Kept out of `walk`, like `walk_nested`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_image(&mut self, image: &crate::Image, at: [i32; 2], width: u32, height: u32, local: u32, tint: u32, nearest: bool, stretched: bool) {
        let mut tiles = std::mem::take(&mut self.image_tiles);
        tiles.clear();
        let place = match self.picture_key {
            0 => sprites::Place::At([at[0] + self.picture_origin[0], at[1] + self.picture_origin[1], width as i32, height as i32]),
            key => sprites::Place::Key(key),
        };
        let stand_in = if stretched { self.sprites.image_stretched(image, place, &mut tiles) } else { self.sprites.image(image, place, width, height, nearest, &mut tiles) };
        if let Some((w, h)) = stand_in {
            // a copy at another size stands in while this one waits: scaled to the box
            self.push_device_transform(&[width as f32 / w as f32, 0.0, 0.0, height as f32 / h as f32, at[0] as f32, at[1] as f32], false);
            if self.top().1 != Space::Hidden {
                for tile in &tiles {
                    self.push_sprite(tile.region, tile.at, KIND_COLOR | KIND_LOCAL | tile.joined, tint, 0.0);
                }
            }
            self.pop_transform();
            self.image_tiles = tiles;
            return;
        }
        for tile in &tiles {
            // Texel for pixel, each pixel is in one tile: nothing to join.
            // Filtered through a transform, the shader needs the shared edges.
            let joined = if local == 0 { 0 } else { tile.joined };
            self.push_sprite(tile.region, [at[0] + tile.at[0], at[1] + tile.at[1]], KIND_COLOR | local | joined, tint, 0.0);
        }
        self.image_tiles = tiles;
    }

    /// The frame made by the last `build`.
    pub fn frame(&self) -> Frame<'_> {
        let glass_stats = self.fx.stats_slot.map(|slot| (slot, &self.fx.stats_keys[..]));
        Frame { instances: &self.instances, clips: &self.clips, batches: &self.fx.done, overlay: self.overlay, steps: &self.fx.steps, layers: self.fx.pool.textures(), background: self.background, glass_stats }
    }

    /// Index of the active clip, and how its instances are placed.
    fn top(&self) -> (usize, Space) {
        let (clip, space) = *self.clip_stack.last().expect("the viewport clip is always there");
        (clip as usize, space)
    }

    /// `Cmd::PushTransform` (and a `PushTransform3d` that is plain 2D).
    #[inline(always)]
    fn open_2d(&mut self, t: &Transform, animating: bool, off: (f32, f32), scale: f32) {
        if !animating && self.transform_depth == 0 && crate::only_moves(t) {
            // Only moved, for good, with no other transform around: the
            // commands inside are moved, like a nested list. They stay on
            // the pixel grid and need nothing from the shaders.
            self.open_transforms.push(Some(self.offset));
            self.offset = (off.0 + t[4], off.1 + t[5]);
        } else {
            self.open_transforms.push(None);
            self.push_transform(&[t[0], t[1], t[2], t[3], t[4] + off.0, t[5] + off.1], animating, scale)
        }
    }

    /// Open a transform group: a new clip entry that carries the matrix.
    /// Kept out of `build`, like everything only transforms need, so that
    /// loop stays small and fast.
    fn push_transform(&mut self, t: &Transform, animating: bool, scale: f32) {
        self.push_device_transform(&[t[0], t[1], t[2], t[3], t[4] * scale, t[5] * scale], animating)
    }

    /// `push_transform` for a transform that moves by device pixels.
    #[inline(never)]
    fn push_device_transform(&mut self, t: &Transform, animating: bool) {
        let (group, space) = self.top();
        let parent = self.clips[group];
        let t = *t;
        if parent.is_projective() {
            return self.push_inside_perspective(&t, animating);
        }
        self.transform_depth += 1;
        let matrix = mul(&parent.matrix(), &t);
        let space = match space {
            Space::Hidden => Space::Hidden,
            _ if invert(&matrix).is_none() || !matrix.iter().all(|v| v.is_finite()) => Space::Hidden,
            // the shaders pack the index of an entry with a transform into 16 bits
            _ if self.clips.len() >= 1 << 16 => Space::Hidden,
            Space::Device if t == IDENTITY && !animating => Space::Device,
            Space::Animating => Space::Animating,
            _ if animating => Space::Animating,
            _ => Space::Fixed,
        };
        if matches!(space, Space::Device | Space::Hidden) {
            // nothing new to tell the shaders
            self.clip_stack.push((group as u32, space));
            return;
        }
        // The plain clips so far are rectangles in the parent's pixels. A
        // transform that only scales and moves keeps them rectangles. (The
        // rounded clip stays in the pixels it was pushed in.)
        let mut inner = EVERYTHING;
        if parent.transformed != 0.0
            && let Some(back) = invert(&t).filter(|_| is_axis_aligned(&t))
        {
            inner = bounding_box(&parent.local, &back);
        }
        self.clip_stack.push((self.clips.len() as u32, space));
        self.clips.push(Clip { local: inner, transform: [matrix[0], matrix[1], matrix[2], matrix[3]], offset: [matrix[4], matrix[5]], transformed: 1.0, ..parent });
    }

    fn pop_transform(&mut self) {
        if !self.planes.is_empty() {
            self.pop_plane();
        }
        self.transform_depth = self.transform_depth.saturating_sub(1);
        if self.clip_stack.len() > 1 {
            self.clip_stack.pop();
        }
    }

    /// Glyphs on the pixel grid (or, with `local` = `KIND_LOCAL`, the same
    /// sprites read through an animating transform). `lcd`: LCD text can
    /// be drawn as such here. `offset` moves the run (logical pixels).
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn push_glyphs(&mut self, color: u32, glyphs: &[crate::GlyphInstance], render: &TextRender, fonts: &FontCollection, scale: f32, lcd: bool, local: u32, offset: (f32, f32)) {
        let gamma = coverage_gamma(color, render.contrast);
        // the shader skips the exponent when it is 0
        let gamma = if gamma == 1.0 { 0.0 } else { gamma };
        let mut run = GlyphRun::new(render, scale, lcd).with_offset(offset);
        let kind = if run.is_lcd() { KIND_LCD } else { KIND_MASK | local };
        for g in glyphs {
            if g.font.is_color() {
                // (a colour glyph is placed by itself: the run's offset is added here)
                self.push_color_glyph(&crate::GlyphInstance { x: g.x + offset.0, y: g.y + offset.1, ..*g }, color, fonts, scale, local);
                continue;
            }
            let (key, [x, y]) = run.place(g);
            let s = self.sprites.glyph(key, fonts);
            self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], kind, color, gamma);
        }
    }

    /// A colour glyph (an emoji): a sprite of the colour pages, on whole
    /// pixels, never hinted or LCD-filtered. Inside a transform (`local` =
    /// `KIND_LOCAL`) the upright sprite is read through it.
    #[inline(never)]
    fn push_color_glyph(&mut self, g: &crate::GlyphInstance, color: u32, fonts: &FontCollection, scale: f32, local: u32) {
        let (key, [x, y]) = crate::color_glyph::place(fonts, g, scale, color);
        let s = self.sprites.color_glyph(key, fonts);
        self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], KIND_COLOR | local, UNTINTED, 0.0);
    }

    /// Glyphs inside a transform that stays: sharp sprites drawn for it.
    #[inline(never)]
    fn push_fixed_glyphs(&mut self, color: u32, glyphs: &[crate::GlyphInstance], fonts: &FontCollection, scale: f32) {
        let m = self.clips[self.top().0].matrix();
        let aligned = is_axis_aligned(&m);
        for g in glyphs {
            if g.font.is_color() {
                self.push_color_glyph(g, color, fonts, scale, KIND_LOCAL);
                continue;
            }
            let size = g.size * scale;
            let (ox, oy) = map_point(&m, g.x * scale, g.y * scale);
            let (x, sub_x) = split_subpixel(ox);
            // an upright baseline is snapped to the pixel grid, like fatmap does
            let (y, sub_y) = if aligned { (round_i32(oy), 0) } else { split_subpixel(oy) };
            let linear = [m[0] * size, m[1] * size, m[2] * size, m[3] * size].map(f32::to_bits);
            let key = TransformedGlyphKey { font: g.font, glyph: g.glyph, linear, sub: [sub_x, sub_y] };
            let s = self.sprites.transformed_glyph(key, fonts);
            self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], KIND_MASK, color, 0.0);
        }
    }

    /// Add an instance to the current batch unless the clip hides it. `page`
    /// is the atlas page it samples. Returns false when it was culled.
    /// (Always inlined, with `push_sprite`: a call per glyph costs a quarter
    /// of the whole build.)
    #[inline(always)]
    fn push(&mut self, mut instance: Instance, page: Option<(PageFormat, u32)>) -> bool {
        let (clip, _) = self.top();
        let transformed = self.clips[clip].transformed != 0.0;
        let b = &self.clips[clip].bounds;
        let moved;
        let r = if instance.kind & KIND_LOCAL == 0 {
            &instance.rect
        } else {
            moved = device_box(&instance.rect, &self.clips[clip]);
            &moved
        };
        // the part the clip leaves
        let seen = [r[0].max(b[0]), r[1].max(b[1]), r[2].min(b[2]), r[3].min(b[3])];
        if !(seen[0] < seen[2] && seen[1] < seen[3]) {
            return false;
        }
        instance.clip = clip as u32;
        let first = self.instances.len() as u32;
        let mut batch = self.batches.last_mut().expect("there is always a batch");
        // LCD text needs its blend; large shapes should not pay for it, and
        // the shader for transforms is never used with it
        let lcd = if instance.kind == KIND_LCD { true } else { batch.lcd && !transformed && (r[2] - r[0]) * (r[3] - r[1]) <= LCD_BATCH_AREA };
        let new_batch = Batch::empty(first, lcd);
        if batch.count == 0 {
            batch.lcd = lcd;
        } else if batch.lcd != lcd || (lcd && batch.transformed) {
            self.batches.push(new_batch);
            batch = self.batches.last_mut().expect("just pushed");
        }
        if let Some((format, page)) = page {
            let used = |b: &mut Batch| match format {
                PageFormat::A8 => b.mask_page,
                PageFormat::Bgra8 => b.color_page,
            };
            if used(batch) != NO_PAGE && used(batch) != page {
                // the batch already uses another page of this format: start a new batch
                self.batches.push(new_batch);
                batch = self.batches.last_mut().expect("just pushed");
            }
            match format {
                PageFormat::A8 => batch.mask_page = page,
                PageFormat::Bgra8 => batch.color_page = page,
            }
        }
        batch.count += 1;
        batch.transformed |= transformed;
        batch.bounds = grown(&batch.bounds, &seen);
        self.instances.push(instance);
        true
    }

    /// `gamma`: the coverage exponent of a glyph, 0 for none.
    #[inline(always)]
    fn push_sprite(&mut self, region: Region, at: [i32; 2], kind: u32, color: u32, gamma: f32) {
        if region.width == 0 {
            return;
        }
        let (x, y) = (at[0] as f32, at[1] as f32);
        let format = if kind & 0xFF == KIND_MASK { PageFormat::A8 } else { PageFormat::Bgra8 };
        let instance = Instance {
            rect: [x, y, x + region.width as f32, y + region.height as f32],
            radius: gamma,
            color0: color,
            kind,
            uv: [region.x as u16, region.y as u16],
            ..Instance::default()
        };
        self.push(instance, Some((format, region.page)));
    }

    fn push_sprites(&mut self, sprites: &mut Vec<(Region, [i32; 2])>, kind: u32, color: u32) {
        for (region, at) in sprites.drain(..) {
            self.push_sprite(region, at, kind, color, 0.0);
        }
    }
}

/// `r` moved by `off`, in device pixels.
#[inline(always)]
fn device_rect(r: &Rect, off: (f32, f32), scale: f32) -> [f32; 4] {
    let (x, y) = (r.x + off.0, r.y + off.1);
    [x * scale, y * scale, (x + r.width) * scale, (y + r.height) * scale]
}

/// The part two rectangles share (empty at the first one's corner if none).
fn intersect(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    [x0, y0, a[2].min(b[2]).max(x0), a[3].min(b[3]).max(y0)]
}

/// The box around `a` and `b` (`a` may be [`NOTHING`]).
#[inline(always)]
fn grown(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The smallest upright rectangle around `r` after `t`.
fn bounding_box(r: &[f32; 4], t: &Transform) -> [f32; 4] {
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
        let (x, y) = map_point(t, x, y);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

/// True when no pixel of `r` (local pixels of `clip`) can show: it is
/// outside the clip, with room for a soft edge.
fn out_of_sight(r: &[f32; 4], clip: &Clip) -> bool {
    let room = if clip.transformed == 0.0 { keep::MARGIN } else { keep::LOCAL_MARGIN };
    let (d, b) = (device_box(r, clip), &clip.bounds);
    // (an empty clip shows nothing; a box that is not a number is drawn)
    b[0] >= b[2] || b[1] >= b[3] || d[0] - room >= b[2] || d[2] + room <= b[0] || d[1] - room >= b[3] || d[3] + room <= b[1]
}

/// A rectangle in the local pixels of `clip`, in device pixels (its bounding box).
fn device_box(r: &[f32; 4], clip: &Clip) -> [f32; 4] {
    if clip.transformed == 0.0 {
        *r
    } else if clip.perspective == [0.0; 2] {
        bounding_box(r, &clip.matrix())
    } else {
        space3d::projected_box(r, &clip.homography())
    }
}

/// The API shape every GPU backend offers, so tests and hosts can be written
/// once. Sizes are device pixels; `scale` = device pixels per logical pixel;
/// `clear` is straight alpha 0xAARRGGBB.
pub trait Renderer {
    type Error: std::fmt::Debug;
    /// A window (or layer, or view) the backend presents to.
    type Target;

    /// Render offscreen and read the pixels back. For tests and golden images.
    fn render_to_surface(
        &mut self,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<Surface, Self::Error>;

    /// Render into the target and show it. Handles resize.
    #[allow(clippy::too_many_arguments)]
    fn present(
        &mut self,
        target: &mut Self::Target,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Self::Error>;

    /// CPU-side numbers of the last frame.
    fn build_stats(&self) -> BuildStats;
}

#[cfg(test)]
mod box_tests;
#[cfg(test)]
mod feed_tests;
#[cfg(test)]
mod keep_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod renderer_tests;
#[cfg(test)]
mod space3d_tests;
#[cfg(test)]
pub(crate) mod tests;

/// The place of the `Cmd::PopClip` that closes the clip pushed right
/// before `cmds` (`cmds.len()` when there is none).
fn clip_end(cmds: &[Cmd]) -> usize {
    let mut depth = 1usize;
    for (i, c) in cmds.iter().enumerate() {
        match c {
            Cmd::PushClip { .. } => depth += 1,
            Cmd::PopClip => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    cmds.len()
}

/// The rounded clip box `r` with corners `radius` (in the pixels of a
/// group in `space` whose clip is `parent`) is inside the rounded box of
/// `parent`: then that one cuts nothing of it. Under a 2D transform its
/// corners are taken to the pixels of the parent's rounded box (sharp
/// when the transform turns or skews). False under a perspective.
fn in_round(parent: &Clip, space: Space, r: &[f32; 4], radius: f32) -> bool {
    if parent.radius < 0.0 || parent.perspective != [0.0, 0.0] || space == Space::Projective {
        return false;
    }
    let local_to_device = if space == Space::Device { IDENTITY } else { parent.matrix() };
    let (s, o) = (parent.round_space, parent.round_offset);
    let to_round = mul(&[s[0], s[1], s[2], s[3], o[0], o[1]], &local_to_device);
    let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|(x, y)| map_point(&to_round, x, y));
    let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    // (an upright transform keeps the corners round, scaled; others: sharp)
    let upright = to_round[1].abs() < 1e-6 && to_round[2].abs() < 1e-6;
    let radius = if upright { radius * to_round[0].abs().min(to_round[3].abs()) } else { 0.0 };
    round_inside(&[x0, y0, x1, y1], radius, &parent.round, parent.radius)
}

/// The rounded box `r` with corners `radius` is inside the rounded box
/// `outer` with corners `outer_radius` (device pixels, x0 y0 x1 y1): then
/// the outer one cuts nothing of it.
fn round_inside(r: &[f32; 4], radius: f32, outer: &[f32; 4], outer_radius: f32) -> bool {
    if r[0] < outer[0] || r[1] < outer[1] || r[2] > outer[2] || r[3] > outer[3] {
        return false;
    }
    let corners = [(r[0], r[1], 1.0f32, 1.0f32), (r[2], r[1], -1.0, 1.0), (r[2], r[3], -1.0, -1.0), (r[0], r[3], 1.0, -1.0)];
    let outer_centers = [(outer[0] + outer_radius, outer[1] + outer_radius), (outer[2] - outer_radius, outer[1] + outer_radius), (outer[2] - outer_radius, outer[3] - outer_radius), (outer[0] + outer_radius, outer[3] - outer_radius)];
    corners.iter().zip(outer_centers).all(|(&(x, y, sx, sy), (ox, oy))| {
        // the center of this corner's arc, and how far it is past the
        // outer arc's center towards the corner
        let (cx, cy) = (x + sx * radius, y + sy * radius);
        let (dx, dy) = (((ox - cx) * sx).max(0.0), ((oy - cy) * sy).max(0.0));
        (dx * dx + dy * dy).sqrt() + radius <= outer_radius + 0.01
    })
}
