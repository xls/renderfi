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
//! # What a backend does (Vulkan now, Metal and D3D12 later)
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
//!    `TRANSFORMS`; every other batch uses the plain, faster one.
//!
//! The shaders in `shaders/ui.vert` and `shaders/ui.frag` define how the fields
//! are used. Blending is premultiplied source-over on a UNORM target (not an
//! sRGB format), so colors blend as encoded values, like fatmap and CSS.
//!
//! In a steady frame nothing in the atlas changes and only step 3 uploads data.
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
//! Render targets (textures the backend fills and an image shows) are the
//! one more thing a backend does: see `target.rs` and [`RenderTargets`].
//!
//! # Limits
//!
//! - Nested clips: the rectangles are intersected exactly. Only the innermost
//!   rounded clip keeps its round corners; outer rounded clips act as plain
//!   rectangles.
//! - Clips and transforms: a clip pushed inside a transform is exact. Clips
//!   from outside a transform stay exact too, except that a rounded clip
//!   keeps its corners only through transforms that scale and move, and a
//!   clip that is itself rotated acts as its bounding box inside a further
//!   nested transform.
//! - Only the first 65536 clip entries can have a transform; what is drawn
//!   through a later one does not show.
//! - An image inside a rotation is filtered from its untransformed pixels, and
//!   the tiles of an image larger than an atlas page show a seam there.
//! - Glyphs sit at 4 positions per pixel along x, so text edges can differ
//!   from fatmap by a fraction of a pixel. Overlapping glyphs of one run blend
//!   twice where fatmap fills them once.

mod atlas;
mod sprites;
mod target;

pub use atlas::{Atlas, Page, PageFormat, Region};
pub use target::{KIND_TARGET, RenderTargets, TARGET_PAGE, TargetJob, TargetRenderer};

use crate::fatmap::clamp_radius;
use crate::{Cmd, DisplayList, Fill, IDENTITY, Paint, Rect, Surface, Transform, invert, is_axis_aligned, map_point, mul};
use rf_text::FontCollection;
use sprites::{GlyphKey, PathPart, Sprites, TransformedGlyphKey, split_subpixel};

/// A solid or gradient rectangle with optional round corners and border.
pub const KIND_RECT: u32 = 0;
/// A sprite from an A8 page, tinted with `color0`.
pub const KIND_MASK: u32 = 1;
/// A sprite from a color page, drawn as it is.
pub const KIND_COLOR: u32 = 2;
/// A blurred rounded box: `rect` is the box grown by `shadow::reach`,
/// `radius` its corner radius and `border_width` the Gaussian sigma.
pub const KIND_SHADOW: u32 = 3;

/// A flag added to a kind: `rect` (and `radius`, `border_width`) are in the
/// local pixels of the group's transform, not in device pixels.
pub const KIND_LOCAL: u32 = 0x100;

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
    /// Corner radius in device pixels (rectangles only).
    pub radius: f32,
    /// Border width in device pixels, 0 = no border (rectangles only).
    pub border_width: f32,
    /// Fill at the top edge, or the tint of a mask sprite.
    pub color0: u32,
    /// Fill at the bottom edge (the same as `color0` when solid).
    pub color1: u32,
    pub border_color: u32,
    /// Index into [`Frame::clips`].
    pub clip: u32,
    /// `KIND_RECT`, `KIND_MASK`, `KIND_COLOR` or `KIND_SHADOW`, plus `KIND_LOCAL`.
    pub kind: u32,
    /// Top left texel of the sprite in its atlas page. One texel is one pixel.
    pub uv: [u16; 2],
}

/// One entry of the clip table: the clip and the transform of a group of
/// instances (80 bytes, five `vec4` in a shader).
///
/// "Local pixels" are the pixels before the transform. Without a transform
/// they are the device pixels.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    /// Device pixels: intersection of all clip rectangles on the stack
    /// (of their bounding boxes where they are rotated): x0, y0, x1, y1.
    pub bounds: [f32; 4],
    /// Local pixels: the innermost rounded clip rectangle (the viewport or
    /// [`EVERYTHING`] if none).
    pub round: [f32; 4],
    /// Local pixels: intersection of the clips that are exact only there.
    /// Not used without a transform (`bounds` is exact then).
    pub local: [f32; 4],
    /// Local to device pixels: a b c d of a [`Transform`].
    pub transform: [f32; 4],
    /// e f of the transform.
    pub offset: [f32; 2],
    /// Corner radius of `round`.
    pub radius: f32,
    /// 1 when there is a transform, else 0.
    pub transformed: f32,
}

/// A clip rectangle that cuts nothing.
pub const EVERYTHING: [f32; 4] = [-1.0e9, -1.0e9, 1.0e9, 1.0e9];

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
    /// A transform like `scale(0)`: nothing shows.
    Hidden,
}

/// A range of instances drawn with one pair of atlas pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

/// Everything a backend draws for one frame.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub instances: &'a [Instance],
    pub clips: &'a [Clip],
    pub batches: &'a [Batch],
}

/// View plain `repr(C)` data as bytes for an upload.
pub fn as_bytes<T: Copy>(data: &[T]) -> &[u8] {
    // SAFETY: only used with `Instance` and `Clip`, which have no padding.
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 80);

#[derive(Clone, Copy, Debug)]
pub struct BuilderOptions {
    /// Width and height of an atlas page in texels.
    pub page_size: u32,
    /// When the atlas pages use more CPU bytes than this at the start of a
    /// frame, all sprites are dropped and drawn again as needed.
    pub atlas_budget: usize,
}

impl Default for BuilderOptions {
    fn default() -> Self {
        BuilderOptions { page_size: 2048, atlas_budget: 64 << 20 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildStats {
    pub instances: usize,
    pub batches: usize,
    pub clips: usize,
    /// Sprites drawn by fatmap in this frame (0 in a steady frame).
    pub sprites_drawn: usize,
    /// Times the atlas was dropped because it was over budget.
    pub atlas_resets: usize,
    pub micros: u128,
}

/// Turns display lists into frames. Keeps the sprite atlas between frames.
pub struct Builder {
    options: BuilderOptions,
    sprites: Sprites,
    instances: Vec<Instance>,
    clips: Vec<Clip>,
    batches: Vec<Batch>,
    /// The open clips and transforms: index into `clips`, and how its
    /// instances are placed. The last one is active.
    clip_stack: Vec<(u32, Space)>,
    /// Scratch list for the sprites of one path.
    path_sprites: Vec<(Region, [i32; 2])>,
    /// The render targets this frame shows (see `target.rs`).
    targets: Vec<std::sync::Arc<crate::Image>>,
    stats: BuildStats,
}

impl Builder {
    pub fn new(options: BuilderOptions) -> Builder {
        // `Instance::uv` is 16 bit, and GPUs limit the texture size
        assert!((16..=16384).contains(&options.page_size), "atlas page size out of range");
        Builder {
            options,
            sprites: Sprites::new(options.page_size),
            instances: Vec::new(),
            clips: Vec::new(),
            batches: Vec::new(),
            clip_stack: Vec::new(),
            path_sprites: Vec::new(),
            targets: Vec::new(),
            stats: BuildStats::default(),
        }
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
        self.sprites.atlas_mut().mark_all_dirty();
    }

    /// Drop sprites made from fonts (call after fonts were unloaded).
    pub fn clear_fonts(&mut self) {
        self.sprites.clear_fonts();
    }

    /// Build the frame for a `width x height` target in device pixels.
    /// `scale` = device pixels per logical pixel.
    pub fn build(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32) -> Frame<'_> {
        let t0 = std::time::Instant::now();
        rf_trace::zone!("gpu.build");
        if self.sprites.atlas().bytes() > self.options.atlas_budget {
            // Simple eviction: start over. This frame draws what it needs again.
            self.sprites.reset();
            self.stats.atlas_resets += 1;
        }
        self.sprites.begin_frame();
        self.instances.clear();
        self.batches.clear();
        self.clips.clear();
        self.clip_stack.clear();
        self.targets.clear();
        let viewport = [0.0, 0.0, width as f32, height as f32];
        self.clips.push(Clip {
            bounds: viewport,
            round: viewport,
            local: EVERYTHING,
            transform: [1.0, 0.0, 0.0, 1.0],
            offset: [0.0; 2],
            radius: 0.0,
            transformed: 0.0,
        });
        self.clip_stack.push((0, Space::Device));
        self.batches.push(Batch { first: 0, count: 0, mask_page: NO_PAGE, color_page: NO_PAGE, transformed: false });

        // The instance of the `Cmd::Rect` right before the current command.
        let mut last_rect: Option<usize> = None;
        for cmd in &list.cmds {
            let before = last_rect.take();
            let (group, space) = self.top();
            // `KIND_LOCAL` for shapes the shader transforms, else nothing
            let local = if space == Space::Device { 0 } else { KIND_LOCAL };
            match cmd {
                Cmd::PushClip { rect, radius } => {
                    let parent = self.clips[group];
                    let r = device_rect(rect, scale);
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
                    }
                    self.clip_stack.push((self.clips.len() as u32, space));
                    self.clips.push(clip);
                }
                Cmd::PushTransform { transform, animating } => self.push_transform(transform, *animating, scale),
                Cmd::PopClip | Cmd::PopTransform => {
                    if self.clip_stack.len() > 1 {
                        self.clip_stack.pop();
                    }
                }
                _ if space == Space::Hidden => {}
                Cmd::Rect { rect, radius, fill } => {
                    let (color0, color1) = match *fill {
                        Fill::Solid(c) => (c, c),
                        Fill::VerticalGradient(a, b) => (a, b),
                    };
                    let radius = clamp_radius(rect, *radius) * scale;
                    let kind = KIND_RECT | local;
                    if self.push(Instance { rect: device_rect(rect, scale), radius, color0, color1, kind, ..Instance::default() }, None) {
                        last_rect = Some(self.instances.len() - 1);
                    }
                }
                Cmd::Border { rect, radius, width, color } => {
                    let border_width = width.min(rect.width / 2.0).min(rect.height / 2.0) * scale;
                    let border = Instance {
                        rect: device_rect(rect, scale),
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
                Cmd::Glyphs { color, glyphs } if space == Space::Fixed => self.push_fixed_glyphs(*color, glyphs, fonts, scale),
                Cmd::Glyphs { color, glyphs } => {
                    for g in glyphs {
                        let (x, sub_x) = split_subpixel(g.x * scale);
                        // the baseline is snapped to the pixel grid, like fatmap does
                        let y = (g.y * scale).round() as i32;
                        let key = GlyphKey { font: g.font, glyph: g.glyph, size: (g.size * scale).to_bits(), sub_x };
                        let s = self.sprites.glyph(key, fonts);
                        self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], KIND_MASK | local, *color);
                    }
                }
                Cmd::Path { path, transform, fill, stroke } => {
                    let clip = &self.clips[group];
                    let mut device = transform.map(|v| v * scale);
                    let mut visible = clip.bounds;
                    match space {
                        // sharp sprites, drawn for this transform
                        Space::Fixed => device = mul(&clip.matrix(), &device),
                        // the untransformed sprites: what can show, in their pixels
                        Space::Animating => visible = invert(&clip.matrix()).map_or(EVERYTHING, |back| bounding_box(&visible, &back)),
                        _ => {}
                    }
                    let local = if space == Space::Animating { KIND_LOCAL } else { 0 };
                    let mut sprites = std::mem::take(&mut self.path_sprites);
                    let solid = |p: &Paint| if let Paint::Solid(c) = p { Some(*c) } else { None };
                    let fill_color = fill.as_ref().map(|(p, _)| solid(p));
                    let stroke_color = stroke.as_ref().map(|(p, _)| solid(p));
                    if fill_color == Some(None) || stroke_color == Some(None) {
                        // a gradient: fatmap draws fill and stroke in color into one sprite
                        self.sprites.path(path, &device, PathPart::Color(fill.clone(), stroke.clone()), &visible, &mut sprites);
                        self.push_sprites(&mut sprites, KIND_COLOR | local, 0);
                    } else {
                        if let (Some((_, rule)), Some(Some(color))) = (fill, fill_color) {
                            self.sprites.path(path, &device, PathPart::Fill(*rule), &visible, &mut sprites);
                            self.push_sprites(&mut sprites, KIND_MASK | local, color);
                        }
                        if let (Some((_, style)), Some(Some(color))) = (stroke, stroke_color) {
                            self.sprites.path(path, &device, PathPart::Stroke(style.clone()), &visible, &mut sprites);
                            self.push_sprites(&mut sprites, KIND_MASK | local, color);
                        }
                    }
                    self.path_sprites = sprites;
                }
                Cmd::Image { rect, image } => {
                    // whole pixels: the shader copies texels 1:1. A transform that
                    // only scales and moves is applied here: scaled once, sharp.
                    let clip = &self.clips[group];
                    let mut r = device_rect(rect, scale);
                    let mut local = local;
                    if local != 0 && is_axis_aligned(&clip.matrix()) {
                        (r, local) = (device_box(&r, clip), 0);
                    }
                    let r = r.map(f32::round);
                    if image.target_name().is_some() {
                        self.push_target(image, r, local);
                        continue;
                    }
                    let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
                    let mut tiles = std::mem::take(&mut self.path_sprites);
                    self.sprites.image(image, w, h, &mut tiles);
                    for (_, at) in tiles.iter_mut() {
                        *at = [r[0] as i32 + at[0], r[1] as i32 + at[1]];
                    }
                    self.push_sprites(&mut tiles, KIND_COLOR | local, 0);
                    self.path_sprites = tiles;
                }
                Cmd::Shadow { rect, radius, blur, color } => {
                    let sigma = crate::shadow::sigma(*blur * scale);
                    let reach = crate::shadow::reach(sigma);
                    let r = device_rect(rect, scale);
                    self.push(
                        Instance {
                            rect: [r[0] - reach, r[1] - reach, r[2] + reach, r[3] + reach],
                            radius: clamp_radius(rect, *radius) * scale,
                            border_width: sigma,
                            color0: *color,
                            color1: *color,
                            kind: KIND_SHADOW | local,
                            ..Instance::default()
                        },
                        None,
                    );
                }
            }
        }
        rf_trace::counter!("instances", self.instances.len());
        rf_trace::counter!("glyphs", list.cmds.iter().map(|c| if let Cmd::Glyphs { glyphs, .. } = c { glyphs.len() } else { 0 }).sum::<usize>());
        self.stats = BuildStats {
            instances: self.instances.len(),
            batches: self.batches.len(),
            clips: self.clips.len(),
            sprites_drawn: self.sprites.take_drawn(),
            atlas_resets: self.stats.atlas_resets,
            micros: t0.elapsed().as_micros(),
        };
        rf_trace::counter!("sprites drawn", self.stats.sprites_drawn);
        self.frame()
    }

    /// The frame made by the last `build`.
    pub fn frame(&self) -> Frame<'_> {
        Frame { instances: &self.instances, clips: &self.clips, batches: &self.batches }
    }

    /// Index of the active clip, and how its instances are placed.
    fn top(&self) -> (usize, Space) {
        let (clip, space) = *self.clip_stack.last().expect("the viewport clip is always there");
        (clip as usize, space)
    }

    /// Open a transform group: a new clip entry that carries the matrix.
    /// Kept out of `build`, like everything only transforms need, so that
    /// loop stays small and fast.
    #[inline(never)]
    fn push_transform(&mut self, t: &Transform, animating: bool, scale: f32) {
        let (group, space) = self.top();
        let parent = self.clips[group];
        let t = [t[0], t[1], t[2], t[3], t[4] * scale, t[5] * scale];
        let matrix = mul(&parent.matrix(), &t);
        let space = match space {
            Space::Hidden => Space::Hidden,
            _ if invert(&matrix).is_none() || !matrix.iter().all(|v| v.is_finite()) => Space::Hidden,
            // the shaders pack the index of an entry with a transform into 16 bits
            _ if self.clips.len() >= 1 << 16 => Space::Hidden,
            Space::Device if t == IDENTITY => Space::Device,
            Space::Animating => Space::Animating,
            _ if animating => Space::Animating,
            _ => Space::Fixed,
        };
        if matches!(space, Space::Device | Space::Hidden) {
            // nothing new to tell the shaders
            self.clip_stack.push((group as u32, space));
            return;
        }
        // The clips so far are rectangles in the parent's pixels. A
        // transform that only scales and moves keeps them rectangles.
        let (mut round, mut inner, mut radius) = (EVERYTHING, EVERYTHING, 0.0);
        if let Some(back) = invert(&t).filter(|_| is_axis_aligned(&t)) {
            let into = |r: &[f32; 4]| bounding_box(r, &back);
            round = into(&parent.round);
            radius = parent.radius * (back[0] * back[3]).abs().sqrt();
            if parent.transformed != 0.0 {
                inner = into(&parent.local);
            }
        }
        self.clip_stack.push((self.clips.len() as u32, space));
        self.clips.push(Clip {
            bounds: parent.bounds,
            round,
            local: inner,
            transform: [matrix[0], matrix[1], matrix[2], matrix[3]],
            offset: [matrix[4], matrix[5]],
            radius,
            transformed: 1.0,
        });
    }

    /// Glyphs inside a transform that stays: sharp sprites drawn for it.
    #[inline(never)]
    fn push_fixed_glyphs(&mut self, color: u32, glyphs: &[crate::GlyphInstance], fonts: &FontCollection, scale: f32) {
        let m = self.clips[self.top().0].matrix();
        let aligned = is_axis_aligned(&m);
        for g in glyphs {
            let size = g.size * scale;
            let (ox, oy) = map_point(&m, g.x * scale, g.y * scale);
            let (x, sub_x) = split_subpixel(ox);
            // an upright baseline is snapped to the pixel grid, like fatmap does
            let (y, sub_y) = if aligned { (oy.round() as i32, 0) } else { split_subpixel(oy) };
            let linear = [m[0] * size, m[1] * size, m[2] * size, m[3] * size].map(f32::to_bits);
            let key = TransformedGlyphKey { font: g.font, glyph: g.glyph, linear, sub: [sub_x, sub_y] };
            let s = self.sprites.transformed_glyph(key, fonts);
            self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], KIND_MASK, color);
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
        if !(r[0].max(b[0]) < r[2].min(b[2]) && r[1].max(b[1]) < r[3].min(b[3])) {
            return false;
        }
        instance.clip = clip as u32;
        let first = self.instances.len() as u32;
        let mut batch = self.batches.last_mut().expect("there is always a batch");
        if let Some((format, page)) = page {
            let used = |b: &mut Batch| match format {
                PageFormat::A8 => b.mask_page,
                PageFormat::Bgra8 => b.color_page,
            };
            if used(batch) != NO_PAGE && used(batch) != page {
                // the batch already uses another page of this format: start a new batch
                self.batches.push(Batch { first, count: 0, mask_page: NO_PAGE, color_page: NO_PAGE, transformed: false });
                batch = self.batches.last_mut().expect("just pushed");
            }
            match format {
                PageFormat::A8 => batch.mask_page = page,
                PageFormat::Bgra8 => batch.color_page = page,
            }
        }
        batch.count += 1;
        batch.transformed |= transformed;
        self.instances.push(instance);
        true
    }

    #[inline(always)]
    fn push_sprite(&mut self, region: Region, at: [i32; 2], kind: u32, color: u32) {
        if region.width == 0 {
            return;
        }
        let (x, y) = (at[0] as f32, at[1] as f32);
        let format = if kind & !KIND_LOCAL == KIND_COLOR { PageFormat::Bgra8 } else { PageFormat::A8 };
        let instance = Instance {
            rect: [x, y, x + region.width as f32, y + region.height as f32],
            color0: color,
            kind,
            uv: [region.x as u16, region.y as u16],
            ..Instance::default()
        };
        self.push(instance, Some((format, region.page)));
    }

    fn push_sprites(&mut self, sprites: &mut Vec<(Region, [i32; 2])>, kind: u32, color: u32) {
        for (region, at) in sprites.drain(..) {
            self.push_sprite(region, at, kind, color);
        }
    }
}

fn device_rect(r: &Rect, scale: f32) -> [f32; 4] {
    [r.x * scale, r.y * scale, (r.x + r.width) * scale, (r.y + r.height) * scale]
}

/// The part two rectangles share (empty at the first one's corner if none).
fn intersect(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    [x0, y0, a[2].min(b[2]).max(x0), a[3].min(b[3]).max(y0)]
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

/// A rectangle in the local pixels of `clip`, in device pixels (its bounding box).
fn device_box(r: &[f32; 4], clip: &Clip) -> [f32; 4] {
    if clip.transformed == 0.0 { *r } else { bounding_box(r, &clip.matrix()) }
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
mod tests;
