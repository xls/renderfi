//! The part of GPU rendering that is the same for every GPU API.
//!
//! [`Builder::build`] turns a [`DisplayList`] into a [`Frame`]:
//!
//! - **instances**: one [`Instance`] per quad, in painter's order. A quad is a
//!   rectangle (rounded, with a border, solid or with a vertical gradient),
//!   or a sprite from the atlas (a glyph, a path). The fragment shader draws
//!   rounded corners and borders from a distance function, so nothing is
//!   tessellated.
//! - **clips**: a table of [`Clip`]s. Each instance names one by index.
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
//! Render targets (textures the backend fills and an image shows) are the
//! one more thing a backend does: see `target.rs` and [`RenderTargets`].
//!
//! # Limits
//!
//! - Nested clips: the rectangles are intersected exactly. Only the innermost
//!   rounded clip keeps its round corners; outer rounded clips act as plain
//!   rectangles.
//! - Text: see `crate::glyph`. LCD text needs `Builder::set_lcd`.

mod atlas;
mod sprites;
mod target;

pub use atlas::{Atlas, Page, PageFormat, Region};
pub use target::{KIND_TARGET, RenderTargets, TARGET_PAGE, TargetJob, TargetRenderer};

use crate::fatmap::clamp_radius;
use crate::{Cmd, DisplayList, Fill, Paint, Rect, Surface};
use rf_text::FontCollection;
use crate::glyph::{GlyphRun, coverage_gamma};
use sprites::{PathPart, Sprites};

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
/// [`Builder::set_lcd`].
pub const KIND_LCD: u32 = 5;

/// "This batch uses no page of this format."
pub const NO_PAGE: u32 = u32::MAX;

/// One quad. The layout is the vertex input of every backend: do not reorder.
///
/// Colors are straight alpha 0xAARRGGBB; as bytes that is B G R A, a
/// normalized BGRA vertex attribute on all three APIs.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Instance {
    /// x0, y0, x1, y1 in device pixels.
    pub rect: [f32; 4],
    /// Corner radius in device pixels (rectangles). For glyphs: the exponent
    /// applied to the coverage (`glyph::coverage_gamma`), 0 = none.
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
    /// One of the `KIND_*` constants.
    pub kind: u32,
    /// Top left texel of the sprite in its atlas page. One texel is one pixel.
    pub uv: [u16; 2],
}

/// One entry of the clip table (48 bytes, three `vec4` in a shader).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Clip {
    /// Intersection of all clip rectangles on the stack: x0, y0, x1, y1.
    pub bounds: [f32; 4],
    /// The innermost rounded clip rectangle (the viewport if none).
    pub round: [f32; 4],
    /// Corner radius of `round`.
    pub radius: f32,
    pub _pad: [f32; 3],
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
    /// The batch holds LCD text (`KIND_LCD`): draw it with the blend per
    /// color channel. That blend is right for every kind but can cost more
    /// per pixel, so only small instances share a batch with LCD text.
    pub lcd: bool,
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
}

/// View plain `repr(C)` data as bytes for an upload.
pub fn as_bytes<T: Copy>(data: &[T]) -> &[u8] {
    // SAFETY: only used with `Instance` and `Clip`, which have no padding.
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

const _: () = assert!(size_of::<Instance>() == 48 && size_of::<Clip>() == 48);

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
    /// Glyphs among `sprites_drawn`, and the time to draw them.
    pub glyphs_drawn: usize,
    pub glyph_micros: u128,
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
    /// Indices into `clips` of the open clips. The last one is active.
    clip_stack: Vec<u32>,
    /// Scratch list for the sprites of one path.
    path_sprites: Vec<(Region, [i32; 2])>,
    /// The backend can draw `KIND_LCD` into the next target.
    lcd: bool,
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
            lcd: false,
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

    /// Allow LCD text (`KIND_LCD`) in the next frames. A backend turns it on
    /// when it blends each color channel with its own coverage (dual-source
    /// blending, see shaders/ui.frag) and the target is opaque. Off (the
    /// default): LCD text is drawn with gray smoothing.
    pub fn set_lcd(&mut self, on: bool) {
        self.lcd = on;
    }

    /// Build the frame for a `width x height` target in device pixels.
    /// `scale` = device pixels per logical pixel.
    pub fn build(&mut self, list: &DisplayList, fonts: &FontCollection, width: u32, height: u32, scale: f32) -> Frame<'_> {
        let t0 = std::time::Instant::now();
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
        self.clips.push(Clip { bounds: viewport, round: viewport, radius: 0.0, _pad: [0.0; 3] });
        self.clip_stack.push(0);
        self.batches.push(Batch { first: 0, count: 0, mask_page: NO_PAGE, color_page: NO_PAGE, lcd: false });

        // The instance of the `Cmd::Rect` right before the current command.
        let mut last_rect: Option<usize> = None;
        for cmd in &list.cmds {
            let before = last_rect.take();
            match cmd {
                Cmd::Rect { rect, radius, fill } => {
                    let (color0, color1) = match *fill {
                        Fill::Solid(c) => (c, c),
                        Fill::VerticalGradient(a, b) => (a, b),
                    };
                    let radius = clamp_radius(rect, *radius) * scale;
                    if self.push(Instance { rect: device_rect(rect, scale), radius, color0, color1, ..Instance::default() }, None) {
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
                Cmd::Glyphs { color, glyphs, render } => {
                    let gamma = coverage_gamma(*color, render.contrast);
                    // the shader skips the exponent when it is 0
                    let gamma = if gamma == 1.0 { 0.0 } else { gamma };
                    let mut run = GlyphRun::new(render, scale, self.lcd);
                    let kind = if run.is_lcd() { KIND_LCD } else { KIND_MASK };
                    for g in glyphs {
                        let (key, [x, y]) = run.place(g);
                        let s = self.sprites.glyph(key, fonts);
                        self.push_sprite(s.region, [x + s.offset[0], y + s.offset[1]], kind, *color, gamma);
                    }
                }
                Cmd::Path { path, transform, fill, stroke } => {
                    let device = transform.map(|v| v * scale);
                    let visible = self.clips[self.clip()].bounds;
                    let mut sprites = std::mem::take(&mut self.path_sprites);
                    let solid = |p: &Paint| if let Paint::Solid(c) = p { Some(*c) } else { None };
                    let fill_color = fill.as_ref().map(|(p, _)| solid(p));
                    let stroke_color = stroke.as_ref().map(|(p, _)| solid(p));
                    if fill_color == Some(None) || stroke_color == Some(None) {
                        // a gradient: fatmap draws fill and stroke in color into one sprite
                        self.sprites.path(path, &device, PathPart::Color(fill.clone(), stroke.clone()), &visible, &mut sprites);
                        self.push_sprites(&mut sprites, KIND_COLOR, 0);
                    } else {
                        if let (Some((_, rule)), Some(Some(color))) = (fill, fill_color) {
                            self.sprites.path(path, &device, PathPart::Fill(*rule), &visible, &mut sprites);
                            self.push_sprites(&mut sprites, KIND_MASK, color);
                        }
                        if let (Some((_, style)), Some(Some(color))) = (stroke, stroke_color) {
                            self.sprites.path(path, &device, PathPart::Stroke(style.clone()), &visible, &mut sprites);
                            self.push_sprites(&mut sprites, KIND_MASK, color);
                        }
                    }
                    self.path_sprites = sprites;
                }
                Cmd::PushClip { rect, radius } => {
                    let parent = self.clips[self.clip()];
                    let r = device_rect(rect, scale);
                    let b = parent.bounds;
                    let (x0, y0) = (b[0].max(r[0]), b[1].max(r[1]));
                    let bounds = [x0, y0, b[2].min(r[2]).max(x0), b[3].min(r[3]).max(y0)];
                    let clip = if *radius > 0.0 {
                        Clip { bounds, round: r, radius: clamp_radius(rect, *radius) * scale, _pad: [0.0; 3] }
                    } else {
                        Clip { bounds, ..parent }
                    };
                    self.clip_stack.push(self.clips.len() as u32);
                    self.clips.push(clip);
                }
                Cmd::PopClip => {
                    if self.clip_stack.len() > 1 {
                        self.clip_stack.pop();
                    }
                }
                Cmd::Image { rect, image } => {
                    // whole device pixels: the shader copies texels 1:1
                    let r = device_rect(rect, scale).map(f32::round);
                    if image.target_name().is_some() {
                        self.push_target(image, r);
                        continue;
                    }
                    let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
                    let mut tiles = std::mem::take(&mut self.path_sprites);
                    self.sprites.image(image, w, h, &mut tiles);
                    for (_, at) in tiles.iter_mut() {
                        *at = [r[0] as i32 + at[0], r[1] as i32 + at[1]];
                    }
                    self.push_sprites(&mut tiles, KIND_COLOR, 0);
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
                            kind: KIND_SHADOW,
                            ..Instance::default()
                        },
                        None,
                    );
                }
            }
        }
        let (glyphs_drawn, glyph_micros) = self.sprites.take_glyphs_drawn();
        self.stats = BuildStats {
            glyphs_drawn,
            glyph_micros,
            instances: self.instances.len(),
            batches: self.batches.len(),
            clips: self.clips.len(),
            sprites_drawn: self.sprites.take_drawn(),
            atlas_resets: self.stats.atlas_resets,
            micros: t0.elapsed().as_micros(),
        };
        self.frame()
    }

    /// The frame made by the last `build`.
    pub fn frame(&self) -> Frame<'_> {
        Frame { instances: &self.instances, clips: &self.clips, batches: &self.batches }
    }

    /// Index of the active clip.
    fn clip(&self) -> usize {
        *self.clip_stack.last().expect("the viewport clip is always there") as usize
    }

    /// Add an instance to the current batch unless the clip hides it. `page`
    /// is the atlas page it samples. Returns false when it was culled.
    fn push(&mut self, mut instance: Instance, page: Option<(PageFormat, u32)>) -> bool {
        let clip = self.clip();
        let (r, b) = (&instance.rect, &self.clips[clip].bounds);
        if !(r[0].max(b[0]) < r[2].min(b[2]) && r[1].max(b[1]) < r[3].min(b[3])) {
            return false;
        }
        instance.clip = clip as u32;
        let first = self.instances.len() as u32;
        let mut batch = self.batches.last_mut().expect("there is always a batch");
        // LCD text needs its blend; large shapes should not pay for it
        let lcd = if instance.kind == KIND_LCD { true } else { batch.lcd && (r[2] - r[0]) * (r[3] - r[1]) <= LCD_BATCH_AREA };
        let new_batch = Batch { first, count: 0, mask_page: NO_PAGE, color_page: NO_PAGE, lcd };
        if batch.count == 0 {
            batch.lcd = lcd;
        } else if batch.lcd != lcd {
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
        self.instances.push(instance);
        true
    }

    /// `gamma`: the coverage exponent of a glyph, 0 for none.
    fn push_sprite(&mut self, region: Region, at: [i32; 2], kind: u32, color: u32, gamma: f32) {
        if region.width == 0 {
            return;
        }
        let (x, y) = (at[0] as f32, at[1] as f32);
        let format = if kind == KIND_MASK { PageFormat::A8 } else { PageFormat::Bgra8 };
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

fn device_rect(r: &Rect, scale: f32) -> [f32; 4] {
    [r.x * scale, r.y * scale, (r.x + r.width) * scale, (r.y + r.height) * scale]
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
