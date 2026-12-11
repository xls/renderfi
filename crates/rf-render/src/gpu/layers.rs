//! Effect layers in the GPU builder: `Cmd::PushLayer` and `Cmd::Backdrop`.
//!
//! A frame without these commands is not touched by anything here: it has
//! one [`Step`], "draw all batches into the frame's target".
//!
//! # Steps
//!
//! A frame with effects is a list of [`Step`]s that a backend runs in
//! order. `Step::Draw` draws a range of the frame's batches into a pool
//! texture or into the frame's target. `Step::Copy` copies a region of one
//! pool texture into another. The pictures a step reads are always drawn by
//! earlier steps.
//!
//! - A layer's content is a pass of its own: while it is walked, the
//!   builder's batch list is the layer's. The step is added when the layer
//!   closes, so the steps of layers inside it come first.
//! - A filter is a row of small passes, each one effect instance drawn into
//!   a new pool texture (halve, blur across, blur down, colour matrix).
//!   An SVG filter graph (`FilterOp::Graph`) is a pass for each of its
//!   steps: see `layers/graph.rs`.
//! - The result is put into the pass around the layer by one instance.
//! - `Cmd::Backdrop` and a blend mode need the pixels drawn so far. The
//!   open pass is cut there: a step for what it has so far, a copy of the
//!   region into a pool texture, then the pass goes on (`Clear::Load`). The
//!   frame's own target is never read. The first such command at the top
//!   level sends the whole top-level pass into a pool texture, and one last
//!   step copies that to the frame's target.
//! - A cut is a pass over all of a pool texture, so there are as few as
//!   can be. What the top level draws after its last cut goes into the
//!   last step, over the copy, straight into the frame's target. And a
//!   copy shares the cut before it when nothing drawn since can touch its
//!   region (two bars of glass at the two ends of a page: one cut).
//!
//! The steps do what `crate::effect_cpu` does, pass for pass, so the GPU
//! picture can be compared with the CPU one.
//!
//! # Effect instances
//!
//! An effect instance is an [`Instance`] in a batch of its own
//! ([`Batch::effect`]), drawn with the fragment shader built with `EFFECTS`.
//! Its batch names pool textures where pages go ([`LAYER_PAGE`]).
//!
//! `KIND_LAYER` reads the color texture at
//! `position * scale + offset` (texels) with bilinear filtering, and writes
//! it into `rect` (rounded with `radius`), times the tint `color0`.
//! - `uv[0]`: index of its parameters in the clip table (below).
//! - `uv[1]`: flags, `FLAG_*`.
//! - `position` is the pixel center in device pixels. With `KIND_LOCAL` it
//!   is the pixel in local pixels, unless `FLAG_DEVICE` is set.
//!
//! The parameters are one clip table entry read as seven `vec4`:
//! 0. color texture: scale x y, offset x y
//! 1. color texture: the texels that count, x0 y0 x1 y1
//! 2. second texture (the mask slot): scale x y, offset x y
//! 3. second texture: the texels that count
//!
//! With `FLAG_MATRIX` the next entry holds a colour matrix: four rows of
//! r g b a factors, then the four constants.
//!
//! `KIND_BLUR` is one pass of a Gaussian: `radius` is the standard
//! deviation in texels, `rect` the texels that count, `uv[0]` the index of
//! its parameters (only one over the texture's size, in z w of the seventh
//! `vec4`), `uv[1]` the flags `FLAG_DOWN` and `FLAG_CLAMP`. Source and
//! target have the same size. Where all its taps count, two neighbour taps
//! are one read with the sampler's bilinear filtering: the same sum, with
//! the precision of the filtering (8 bits for the place between the two
//! texels).
//!
//! # The pool
//!
//! Pool textures are named by slot. [`Frame::layers`](super::Frame) says how
//! large each slot's texture must be; a backend keeps them with
//! `LayerTextures`. Sizes are multiples of 64, so textures are found again
//! from frame to frame and nothing is made in a steady frame. A slot is free
//! again as soon as the step that reads it is in the list. A texture not
//! used for [`KEEP_FRAMES`] frames is given up (size 0).
//!
//! # Sheets
//!
//! A small layer that is not kept (the eyes of a face in an SVG: a mask in
//! a mask in a clip path, each some 20 pixels wide) does not get a texture
//! and a pass of its own. Its content and its mask are drawn into parts of
//! a **sheet**: a pool texture that the small layers of one depth share,
//! packed in rows. All of them are one pass. A page with a hundred such
//! layers has a pass for each depth of nesting, not two for each layer.
//!
//! - The instances of a layer in a sheet are the ones it would have in a
//!   texture of its own. The first clip entry of its content says where
//!   its part is (`Clip::cut`, the last two numbers), every entry made
//!   from it has the same, and the shaders move the instances there: the
//!   vertex shader adds it to the position, the fragment shader takes it
//!   off the pixel it works with. The part's place is whole pixels, so the
//!   numbers the shaders work with are the same to the bit.
//! - The instance that reads a part says where it is in whole texels (the
//!   `cut` of its parameters), added when a texel is read.
//! - A layer's content reads the layers inside it, and a pass cannot read
//!   the texture it draws into. So there is a sheet per depth: the layers
//!   whose parent pass is at depth n are in the sheets of depth n, and
//!   they read the sheets of depth n + 1 (and textures of layers that
//!   have their own).
//! - The batches of a sheet wait until a step needs them: a pass at depth
//!   n is cut after the sheets of depth n and deeper went into the list
//!   of steps, the deepest first.
//! - Which layers: not kept, no blend mode, no filter but one colour
//!   matrix, at most [`SHEET_LAYER`] pixels wide and high.
//!
//! `Builder::set_layer_sheets(false)` (or `RF_GPU_SHEETS=0`) gives every
//! layer its own texture again: the same pixels, to compare the two.
//!
//! # Parts of large layers
//!
//! Inside a transform a layer's picture is not cut to the clip: it is in
//! the pixels before the transform. A layer much larger than the target
//! (a burst of light of 2900 x 4200 logical pixels that turns behind a
//! page, at three pixels per pixel) was a picture of 8192 x 8192 pixels,
//! 256 MB, drawn again in every frame, and what was past 8192 pixels did
//! not show. Of such a layer only the part that can show is drawn: the
//! target's box seen through the transform, grown to steps of
//! [`PART`] pixels from the layer's corner (so the part stays the same
//! while the transform moves a little).
//!
//! - Only a layer whose whole picture has more than twice the pixels of
//!   the frame, with no filter but one colour matrix, inside a transform
//!   without perspective.
//! - The content's instances are the ones of the whole picture, moved by
//!   whole pixels like a part of a sheet, and the instance that reads the
//!   picture takes the part's place off the texel: the pixels that show
//!   are the same to the bit as with the whole picture.
//!
//! `Builder::set_layer_parts(false)` (or `RF_GPU_LAYER_PARTS=0`) draws
//! the whole picture again.
//!
//! # Layers that change in every frame
//!
//! A layer with a cache key whose version or size was another one in
//! each of the last [`VOLATILE`] frames is not kept: its picture would
//! take room in the budget (and push out pictures that are used again),
//! and no frame would use it. It is drawn like a layer without a key, in
//! a sheet when it is small. The first frame that brings it unchanged
//! keeps it again.
//!
//! # The cache
//!
//! A layer with `Layer::cache` keeps its textures (the content, the mask
//! and the filtered result). While the pair `(key, version)`, the size, the
//! scale and the place on the pixel grid stay the same, the content is not
//! walked again and no pass is drawn for it: only the one instance that puts
//! the result into the frame. When only the filter changes, the filter
//! passes run again on the kept content. Inside a transform that animates
//! or has a perspective, the picture's grid starts at the layer's corner,
//! so a move by any part of a pixel (a scroll above the transform) keeps
//! it too. Limits: a cached layer does not
//! see a render target inside it change, and its version must change when
//! its mask changes.
//!
//! A backdrop with `Cmd::Backdrop::cache` keeps its two textures: the copy
//! of what is behind it and the filtered picture. The next frame uses them
//! again, with no cut of the pass, no copy and no filter pass, when
//! - the filter, the pixels of its box and the scale are the same, and
//! - nothing that is drawn before it and can touch its box changed.
//!
//! The second point comes from a [`DamageTracker`] over the frame's
//! display list (`crate::damage`). Only a frame after one with such a
//! backdrop is walked by it: other frames pay nothing. So a backdrop is
//! filtered in the first frame that shows it, and again when something
//! behind it changes. What is drawn over it may change freely. A render
//! target behind it counts as changed in every frame. A backdrop inside a
//! layer or a 3D transform is not kept.

mod graph;

pub use graph::KIND_FILTER;

use super::boxes::with_rest;
use super::{Batch, Builder, Clip, EVERYTHING, Effect, Instance, KIND_BLUR, KIND_LAYER, KIND_LOCAL, NO_PAGE, Space, UNTINTED, device_box, device_rect};
use crate::damage::{DamageTracker, LooseText, View};
use crate::effect::{BlendMode, ColorMatrix, Filter, FilterOp, Layer};
use crate::effect_cpu::{MAX_PICTURE, MIN_BLUR, backdrop_rect, blur_levels, filter_input_reach, filter_levels, filter_reach, layer_rect_around, shadow_matrix, shadow_offset};
use crate::cpu::clamp_radius;
use crate::styled::Radii;
use crate::{Cmd, DisplayList, Rect};
use rf_text::FontCollection;

/// Set in `Batch::color_page` or `Batch::mask_page` when the batch reads a
/// pool texture. The other bits are the slot. (`NO_PAGE` has all bits set:
/// test for it first, then for `TARGET_PAGE`.)
pub const LAYER_PAGE: u32 = 1 << 30;

/// Most pool textures at one time. A layer that finds no free slot is not drawn.
pub const MAX_LAYER_TEXTURES: u32 = 256;

/// A sheet (see the module text) is this many pixels wide.
const SHEET_WIDTH: u32 = 1024;
/// A sheet is at most this many pixels high: more layers go to the next one.
const SHEET_HEIGHT: u32 = 2048;
/// A layer wider or higher than this gets a texture of its own.
pub(super) const SHEET_LAYER: u32 = 512;
/// Most sheets for the layers of one depth. Past it a layer gets a texture of its own.
const SHEETS: usize = 8;
/// A sheet that needed less height for this many frames gets a smaller texture.
pub(super) const SHEET_FRAMES: u32 = 120;

/// The part of a large layer that is drawn grows in steps of this many pixels.
const PART: i32 = 256;
/// The room around what can show of a large layer: soft edges, and the
/// pixels a filtered read takes from next to it.
const PART_ROOM: f32 = 16.0;
/// A layer with a key that changed in this many frames in a row is not kept.
const VOLATILE: u8 = 3;

/// A free pool texture is given up after this many frames without use.
pub const KEEP_FRAMES: u64 = 60;
/// The room around a cached layer's bounds grows in steps of this many pixels.
const CACHE_ROOM: u32 = 64;
/// A cached layer is forgotten after this many frames without use.
const CACHE_FRAMES: u64 = 30;

/// The blend mode sits in the low four bits of the flags (`FLAG_BACKDROP`).
pub const FLAG_BLEND_MASK: u16 = 0xF;
/// `KIND_LAYER`: the entry after the parameters is a colour matrix.
pub const FLAG_MATRIX: u16 = 0x10;
/// `KIND_LAYER`: the alpha of the second texture multiplies the result.
pub const FLAG_MASK: u16 = 0x20;
/// `KIND_LAYER`: the second texture is a copy of what is below. The result
/// is blended onto it with the blend mode and written as the final pixel.
pub const FLAG_BACKDROP: u16 = 0x40;
/// `KIND_LAYER`: the second texture is a copy of what is below. The final
/// pixel is the copy, replaced by the result where the shape covers it.
pub const FLAG_REPLACE: u16 = 0x80;
/// A texel outside "the texels that count" is the nearest one inside (else
/// it is transparent).
pub const FLAG_CLAMP: u16 = 0x100;
/// `KIND_LAYER` with `KIND_LOCAL`: read the color texture by device pixel.
pub const FLAG_DEVICE: u16 = 0x200;
/// `KIND_LAYER`: the shape has a radius per corner. The parameters hold
/// the radii across (`rest`) and down (`round_space`).
pub const FLAG_RADII: u16 = 0x400;
/// `KIND_LAYER` with `FLAG_BACKDROP`: the low four bits are a Porter-Duff
/// operator, not a blend mode (see [`blend_flags`]).
pub const FLAG_OPERATOR: u16 = 0x800;
/// `KIND_BLUR`: blur down (else across).
pub const FLAG_DOWN: u16 = 1;

/// The flags of a blend mode: the modes up to `luminosity` are their
/// number (0 to 15), the operators are `FLAG_OPERATOR` and 0 for
/// `plus-lighter`, 1 `source-in`, 2 `source-out`, 3 `xor`.
pub fn blend_flags(mode: BlendMode) -> u16 {
    let n = mode as u16;
    if mode.is_operator() { FLAG_OPERATOR | (n - BlendMode::PlusLighter as u16) } else { n }
}

/// What a `Step::Draw` does with the target before it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clear {
    /// Clear to the frame's clear color.
    Frame,
    /// Clear to transparent.
    Transparent,
    /// Keep what is there.
    Load,
}

/// One thing a backend does for a frame. Steps run in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Draw the batches `first..first + count` of `Frame::batches`.
    Draw {
        /// The pool slot to draw into. `None`: the frame's target.
        target: Option<u32>,
        first: u32,
        count: u32,
        clear: Clear,
        /// Size of the target's texture in pixels: the viewport.
        size: [u32; 2],
    },
    /// Copy the texels `rect` (x0, y0, x1, y1) of the pool slot `from` to
    /// the pool slot `to`, with the top left corner at `at`.
    Copy { from: u32, to: u32, rect: [u32; 4], at: [u32; 2] },
}

/// The texture a pool slot needs. `0 x 0`: none (free it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerTexture {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Free,
    /// A step of this frame reads or writes it.
    Used,
    /// A cached layer keeps it.
    Cached,
    /// A sheet of this frame: in use until the frame ends.
    Sheet,
}

/// The pool textures: which slot has which size and who uses it.
#[derive(Default)]
pub(super) struct Pool {
    textures: Vec<LayerTexture>,
    /// For each slot: its state and the frame that used it last.
    slots: Vec<(SlotState, u64)>,
    frame: u64,
}

impl Pool {
    pub(super) fn textures(&self) -> &[LayerTexture] {
        &self.textures
    }

    fn begin_frame(&mut self) {
        self.frame += 1;
        for (slot, texture) in self.slots.iter_mut().zip(&mut self.textures) {
            if matches!(slot.0, SlotState::Used | SlotState::Sheet) {
                slot.0 = SlotState::Free;
            }
            if slot.0 == SlotState::Free && self.frame - slot.1 > KEEP_FRAMES {
                *texture = LayerTexture::default();
            }
        }
    }

    /// A slot with a texture of at least `width x height`.
    fn acquire(&mut self, width: u32, height: u32) -> Option<u32> {
        let want = LayerTexture { width: width.max(1).next_multiple_of(64), height: height.max(1).next_multiple_of(64) };
        let frame = self.frame;
        let free = |pool: &Pool, i: usize| pool.slots[i].0 == SlotState::Free;
        let found = (0..self.slots.len())
            .find(|&i| free(self, i) && self.textures[i] == want)
            .or_else(|| (0..self.slots.len()).find(|&i| free(self, i) && self.textures[i].width == 0))
            .or_else(|| {
                ((self.slots.len() as u32) < MAX_LAYER_TEXTURES).then(|| {
                    self.slots.push((SlotState::Free, frame));
                    self.textures.push(LayerTexture::default());
                    self.slots.len() - 1
                })
            })
            // a texture of another size that no step of this frame used
            .or_else(|| (0..self.slots.len()).find(|&i| free(self, i) && self.slots[i].1 < frame))?;
        self.textures[found] = want;
        self.slots[found] = (SlotState::Used, frame);
        Some(found as u32)
    }

    /// The step that reads the slot is in the list: later steps may use it.
    fn release(&mut self, slot: u32) {
        if let Some(s) = self.slots.get_mut(slot as usize).filter(|s| s.0 == SlotState::Used) {
            s.0 = SlotState::Free;
        }
    }

    fn keep(&mut self, slot: u32) {
        self.slots[slot as usize] = (SlotState::Cached, self.frame);
    }

    /// The slot is a sheet: it stays in use until the frame ends.
    fn sheet(&mut self, slot: u32) {
        self.slots[slot as usize] = (SlotState::Sheet, self.frame);
    }

    /// Give the texture of a slot another height (a sheet, before the
    /// first step that draws into it).
    fn set_height(&mut self, slot: u32, height: u32) {
        self.textures[slot as usize].height = height.max(1).next_multiple_of(64);
    }

    fn forget(&mut self, slot: u32) {
        self.slots[slot as usize].0 = SlotState::Free;
    }

    fn size(&self, slot: u32) -> [u32; 2] {
        let t = self.textures[slot as usize];
        [t.width, t.height]
    }
}

/// A pass that is open: where its batches go.
#[derive(Debug)]
struct Pass {
    target: Option<u32>,
    size: [u32; 2],
    clear: Clear,
    /// Pool slots its batches read: free again when its step is in the list.
    holds: Vec<u32>,
    /// A box around the effect instances drawn since the last cut (their
    /// batches are not measured: `Batch::bounds`).
    effects: [f32; 4],
    /// The pass draws a part of a sheet: the depth and the number of the
    /// sheet. Its batches wait in the sheet's list.
    sheet: Option<(usize, usize)>,
    /// Where the pass's pixel (0, 0) is in its target (a part of a sheet;
    /// else 0, 0).
    at: [i32; 2],
}

impl Default for Pass {
    fn default() -> Self {
        Pass { target: None, size: [0; 2], clear: Clear::Frame, holds: Vec::new(), effects: super::NOTHING, sheet: None, at: [0; 2] }
    }
}

/// A pool texture that small layers share: see "Sheets" in the module text.
#[derive(Default)]
struct Sheet {
    /// Its pool slot in this frame (`None`: not used yet).
    slot: Option<u32>,
    /// The row that is being filled: where the next part goes, and the
    /// row's height.
    x: u32,
    y: u32,
    row: u32,
    /// A step draws into it already: its texture has its height.
    fixed: bool,
    height: u32,
    /// The batches of its parts that are in no step yet.
    pending: Vec<Batch>,
    /// Pool slots those batches read.
    holds: Vec<u32>,
    /// The height of its texture in the frames before, and for how many
    /// frames less was needed (a texture is not made new for every change).
    tall: u32,
    low: u32,
}

impl Sheet {
    /// A part of `width x height` pixels in a sheet that may be `limit` high.
    fn place(&mut self, width: u32, height: u32, limit: u32) -> Option<[i32; 2]> {
        // in the open row (which grows when the part is higher)
        if self.x + width <= SHEET_WIDTH && self.y + self.row.max(height) <= limit {
            let at = [self.x as i32, self.y as i32];
            self.x += width;
            self.row = self.row.max(height);
            return Some(at);
        }
        let y = self.y + self.row;
        if width > SHEET_WIDTH || y + height > limit {
            return None;
        }
        (self.x, self.y, self.row) = (width, y, height);
        Some([0, y as i32])
    }
}

/// A picture in a pool texture, with its top left corner at texel (0, 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pic {
    pub(super) slot: u32,
    width: u32,
    height: u32,
    /// The picture was halved this often: one texel is `2^levels` pixels.
    levels: u32,
    /// The size before it was halved.
    full: [u32; 2],
    /// Where its texel (0, 0) is in the texture: a part of a sheet, less
    /// `part`. Else 0, 0.
    pub(super) at: [i32; 2],
    /// The picture is a part of a large layer: its first texel is this
    /// texel of the whole picture, and readers name texels of the whole
    /// picture. Else 0, 0.
    part: [i32; 2],
}

impl Pic {
    /// Texels per pixel of the full size picture.
    pub(super) fn factor(&self) -> f32 {
        1.0 / (1u32 << self.levels) as f32
    }

    pub(super) fn texels(&self) -> [f32; 4] {
        let [x, y] = self.part.map(|v| v as f32);
        [x, y, x + self.width as f32, y + self.height as f32]
    }
}

/// What must stay the same for a cached layer's textures to be used again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    size: [u32; 2],
    /// Where the bounds start inside the first pixel.
    phase: [f32; 2],
    scale: f32,
}

struct Cached {
    key: u64,
    version: u64,
    geometry: Geometry,
    content: u32,
    mask: Option<u32>,
    filter: Option<Filter>,
    result: Pic,
    matrix: Option<ColorMatrix>,
    used: u64,
    /// The atlas pages of the pictures in the content. While the layer is
    /// shown from its texture they count as drawn, so they are not cleared
    /// for other pictures: the frame that draws the content again finds
    /// its pictures, and none has to wait for an upload.
    pages: Vec<u32>,
}

impl Cached {
    fn slots(&self) -> impl Iterator<Item = u32> {
        [Some(self.content), self.mask, (self.result.slot != self.content).then_some(self.result.slot)].into_iter().flatten()
    }
}

/// The textures a backdrop keeps (`Cmd::Backdrop::cache`).
struct KeptBackdrop {
    key: u64,
    /// The pixels it read.
    region: [i32; 4],
    /// Pixels per logical pixel for the filter.
    scale: f32,
    filter: Filter,
    /// The copy of what is behind it.
    behind: Pic,
    result: Pic,
    matrix: Option<ColorMatrix>,
    used: u64,
}

impl KeptBackdrop {
    fn slots(&self) -> impl Iterator<Item = u32> {
        [Some(self.behind.slot), (self.result.slot != self.behind.slot).then_some(self.result.slot)].into_iter().flatten()
    }
}

/// The builder's state for effects.
#[derive(Default)]
pub(super) struct Effects {
    /// The batches of the passes that are closed, in the order of the steps.
    pub(super) done: Vec<Batch>,
    pub(super) steps: Vec<Step>,
    pub(super) pool: Pool,
    /// The pass whose batches `Builder::batches` holds now.
    pass: Pass,
    /// The passes around it, each with its batch list.
    outer: Vec<(Pass, Vec<Batch>)>,
    /// Passes and lists to use again, so a frame allocates nothing.
    spare: Vec<(Pass, Vec<Batch>)>,
    /// The clip table entry that cuts nothing, once a pass needs it.
    clip: Option<u32>,
    frame_size: [u32; 2],
    cache: Vec<Cached>,
    backdrops: Vec<KeptBackdrop>,
    /// What changed since the last frame, for the kept backdrops.
    tracker: DamageTracker,
    /// `tracker` holds the records of the last frame.
    tracking: bool,
    /// `tracker` has compared this frame with the last one.
    tracked: bool,
    /// This frame has a backdrop with a cache key.
    keyed: bool,
    /// Layers of this frame that got no texture (see `Builder::layer`).
    pub(super) overflow: usize,
    /// Layers of this frame whose content was drawn into a pool texture,
    /// and layers that used a kept picture (see `BuildStats`).
    pub(super) layers_drawn: usize,
    pub(super) layers_reused: usize,
    /// Effect passes of this frame (halve, blur, colour matrix, shadow,
    /// the steps of filter graphs), and the texels they wrote.
    pub(super) effect_passes: usize,
    pub(super) effect_texels: u64,
    /// Of `effect_passes`: the steps of SVG filter graphs.
    pub(super) filter_passes: usize,
    /// The plans and the kept pictures of SVG filter graphs.
    graphs: graph::Graphs,
    /// Sheets of glass of this frame (`glass.rs`).
    pub(super) glass: usize,
    /// The glass this frame measures (`Glass::stats`, see `glass.rs`):
    /// the instance and the color page of each, and their names.
    pub(super) stats: Vec<(Instance, u32)>,
    pub(super) stats_keys: Vec<u64>,
    /// The pool slot the frame writes their numbers into.
    pub(super) stats_slot: Option<u32>,
    /// For each cut of the top-level pass in this frame: the index in
    /// `done` where its batches went (see `Builder::keep_store`).
    pub(super) top_cuts: Vec<u32>,
    /// The sheets of small layers, by the depth of the pass their layers
    /// are in (see the module text). Kept from frame to frame for their
    /// lists and the heights of their textures.
    sheets: Vec<Vec<Sheet>>,
    /// Layers of this frame drawn into a part of a sheet.
    pub(super) sheet_layers: usize,
    /// What each layer with a cache key was in the last frame that had
    /// it: see "Layers that change in every frame" in the module text.
    seen: rf_util::FastMap<u64, Seen>,
}

/// A layer with a cache key, as the last frame that had it saw it.
#[derive(Clone, Copy)]
struct Seen {
    version: u64,
    geometry: Geometry,
    frame: u64,
    /// In how many frames in a row it came changed.
    changes: u8,
}

impl Effects {
    /// The bytes of the textures a kept layer holds.
    fn bytes_of(&self, c: &Cached) -> usize {
        c.slots().map(|s| self.pool.size(s)).map(|[w, h]| w as usize * h as usize * 4).sum()
    }

    /// The bytes of all kept layer pictures.
    pub(super) fn kept_bytes(&self) -> usize {
        self.cache.iter().map(|c| self.bytes_of(c)).sum()
    }

    pub(super) fn kept_layers(&self) -> usize {
        self.cache.len()
    }

    /// Make room for a new kept picture of `bytes` under `budget`: the
    /// pictures shown least recently go first, never one that this frame
    /// has used. False: it does not fit.
    fn make_room(&mut self, bytes: usize, budget: usize) -> bool {
        if bytes > budget {
            return false;
        }
        let frame = self.pool.frame;
        while self.kept_bytes() + bytes > budget {
            let Some(i) = (0..self.cache.len()).filter(|&i| self.cache[i].used < frame).min_by_key(|&i| self.cache[i].used) else { return false };
            let old = self.cache.swap_remove(i);
            old.slots().for_each(|s| self.pool.forget(s));
        }
        true
    }

    /// No pass of a layer is open: the batches are the top-level pass's.
    pub(super) fn top_level(&self) -> bool {
        self.outer.is_empty()
    }

    pub(super) fn begin_frame(&mut self, width: u32, height: u32) {
        self.done.clear();
        self.steps.clear();
        self.pool.begin_frame();
        self.pass.holds.clear();
        self.pass = Pass { target: None, size: [width, height], clear: Clear::Frame, holds: std::mem::take(&mut self.pass.holds), effects: super::NOTHING, sheet: None, at: [0; 2] };
        for sheet in self.sheets.iter_mut().flatten() {
            // the height its texture gets in the next frames
            let needed = if sheet.slot.is_some() { (sheet.y + sheet.row).next_multiple_of(64) } else { 0 };
            if needed >= sheet.tall {
                (sheet.tall, sheet.low) = (needed, 0);
            } else {
                sheet.low += 1;
                if sheet.low > SHEET_FRAMES {
                    (sheet.tall, sheet.low) = (needed, 0);
                }
            }
            (sheet.slot, sheet.x, sheet.y, sheet.row, sheet.fixed) = (None, 0, 0, 0, false);
            sheet.pending.clear();
            sheet.holds.clear();
        }
        self.spare.append(&mut self.outer);
        self.clip = None;
        self.frame_size = [width, height];
        self.overflow = 0;
        (self.layers_drawn, self.layers_reused, self.effect_passes, self.effect_texels, self.sheet_layers, self.glass) = (0, 0, 0, 0, 0, 0);
        self.filter_passes = 0;
        self.stats.clear();
        self.stats_keys.clear();
        self.stats_slot = None;
        self.graphs.begin_frame(self.pool.frame, &mut self.pool);
        self.top_cuts.clear();
        let frame = self.pool.frame;
        let pool = &mut self.pool;
        self.cache.retain(|c| {
            let keep = frame - c.used <= CACHE_FRAMES;
            if !keep {
                c.slots().for_each(|s| pool.forget(s));
            }
            keep
        });
        // a kept backdrop is only good for the frame right after
        self.backdrops.retain(|b| {
            let keep = b.used + 1 >= frame;
            if !keep {
                b.slots().for_each(|s| pool.forget(s));
            }
            keep
        });
        (self.tracked, self.keyed) = (false, false);
        if self.seen.len() > 1024 {
            self.seen.retain(|_, s| frame - s.frame <= CACHE_FRAMES);
        }
    }

    /// Note a layer with a cache key in this frame. True: it came changed
    /// (another version or size) in each of the last frames, and is not
    /// worth keeping.
    fn volatile(&mut self, key: u64, version: u64, geometry: Geometry) -> bool {
        let frame = self.pool.frame;
        let seen = self.seen.entry(key).or_insert(Seen { version, geometry, frame: 0, changes: 0 });
        if seen.frame != frame {
            let changed = seen.version != version || seen.geometry != geometry;
            seen.changes = if changed && seen.frame + 1 == frame { seen.changes.saturating_add(1) } else { 0 };
            (seen.version, seen.geometry, seen.frame) = (version, geometry, frame);
        }
        seen.changes >= VOLATILE
    }

    /// The GPU textures are gone: nothing is cached any more.
    pub(super) fn textures_lost(&mut self) {
        for c in self.cache.drain(..) {
            c.slots().for_each(|s| self.pool.forget(s));
        }
        for b in self.backdrops.drain(..) {
            b.slots().for_each(|s| self.pool.forget(s));
        }
        self.graphs.textures_lost(&mut self.pool);
    }

    /// Something that no display list shows changed what the frame looks
    /// like (the clear color, LCD text): the kept backdrops are run again.
    pub(super) fn all_changed(&mut self) {
        self.tracker.reset();
    }

    fn compare(&mut self, list: &DisplayList, scale: f32) {
        let view = View { size: (self.frame_size[0], self.frame_size[1]), scale, clear: 0 };
        self.tracker.set_targets_change(true);
        self.tracker.update(list, view, &mut LooseText(scale));
    }

    /// Before `list` is walked: when the last frame had a backdrop with a
    /// cache key, find what changed since.
    pub(super) fn before_walk(&mut self, list: &DisplayList, scale: f32) {
        if self.tracking {
            self.compare(list, scale);
            self.tracked = true;
        }
    }

    /// After `list` was walked: the first frame with a backdrop with a
    /// cache key is remembered, for the next frame to compare with.
    pub(super) fn after_walk(&mut self, list: &DisplayList, scale: f32) {
        if self.keyed && !self.tracked {
            self.compare(list, scale);
        }
        (self.tracking, self.tracked) = (self.keyed, false);
    }
}

/// The index of the `PopLayer` that closes a layer whose content starts at
/// `cmds[0]` (`cmds.len()` when nothing closes it).
pub(super) fn layer_end(cmds: &[Cmd]) -> usize {
    let mut depth = 1usize;
    for (i, c) in cmds.iter().enumerate() {
        match c {
            Cmd::PushLayer(_) => depth += 1,
            Cmd::PopLayer => {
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

/// How much longer the longer axis gets through the matrix `m`.
fn axis_scale(m: &crate::Transform) -> f32 {
    m[0].hypot(m[1]).max(m[2].hypot(m[3]))
}

/// A page reference for a pool slot.
pub(super) fn page(slot: u32) -> u32 {
    LAYER_PAGE | slot
}

impl Builder {
    /// Start a new batch for the open pass at the next instance. Needed
    /// after anything else added instances: a batch is a range of them.
    fn fresh_batch(&mut self) {
        let empty = Batch::empty(self.instances.len() as u32, false);
        match self.batches.last_mut() {
            Some(b) if b.count == 0 => *b = empty,
            _ => self.batches.push(empty),
        }
    }

    /// Cut the open pass: a step for its batches so far. It goes on with
    /// an empty batch list and keeps what it drew.
    fn cut(&mut self) {
        if let Some((depth, index)) = self.fx.pass.sheet {
            // a part of a sheet: its batches wait in the sheet's list
            let sheet = &mut self.fx.sheets[depth][index];
            sheet.pending.extend(self.batches.iter().filter(|b| b.count > 0));
            sheet.holds.append(&mut self.fx.pass.holds);
            self.fx.pass.effects = super::NOTHING;
            self.batches.clear();
            self.batches.push(Batch::empty(self.instances.len() as u32, false));
            return;
        }
        // the batches of this pass read the sheets of its depth
        self.flush_sheets(self.fx.outer.len());
        let fx = &mut self.fx;
        let first = fx.done.len() as u32;
        if fx.outer.is_empty() {
            fx.top_cuts.push(first);
            // (the batches whose bounds a piece walk holds are in `done` now)
            self.keep.reset.clear();
        }
        fx.done.extend_from_slice(&self.batches);
        fx.steps.push(Step::Draw { target: fx.pass.target, first, count: self.batches.len() as u32, clear: fx.pass.clear, size: fx.pass.size });
        fx.pass.clear = Clear::Load;
        fx.pass.effects = super::NOTHING;
        for slot in fx.pass.holds.drain(..) {
            fx.pool.release(slot);
        }
        self.batches.clear();
        self.batches.push(Batch::empty(self.instances.len() as u32, false));
    }

    /// Put the batches that wait in the sheets of depth `from` and deeper
    /// into the list of steps: the deepest first, as a sheet's batches
    /// read the sheets one deeper.
    fn flush_sheets(&mut self, from: usize) {
        let fx = &mut self.fx;
        for depth in (from..fx.sheets.len()).rev() {
            for sheet in &mut fx.sheets[depth] {
                let Some(slot) = sheet.slot.filter(|_| !sheet.pending.is_empty()) else { continue };
                let clear = if sheet.fixed { Clear::Load } else { Clear::Transparent };
                if !sheet.fixed {
                    // (as high as in the frames before, so a texture is found again)
                    sheet.height = (sheet.y + sheet.row).next_multiple_of(64).max(sheet.tall).min(SHEET_HEIGHT);
                    fx.pool.set_height(slot, sheet.height);
                    sheet.fixed = true;
                }
                let first = fx.done.len() as u32;
                fx.done.append(&mut sheet.pending);
                fx.steps.push(Step::Draw { target: Some(slot), first, count: fx.done.len() as u32 - first, clear, size: fx.pool.size(slot) });
                for held in sheet.holds.drain(..) {
                    fx.pool.release(held);
                }
            }
        }
    }

    /// A part of `width x height` pixels in a sheet of depth `depth`: the
    /// number of the sheet, its pool slot and where the part is. `None`:
    /// no sheet has room.
    fn sheet_part(&mut self, depth: usize, width: u32, height: u32) -> Option<(usize, u32, [i32; 2])> {
        let fx = &mut self.fx;
        if fx.sheets.len() <= depth {
            fx.sheets.resize_with(depth + 1, Vec::new);
        }
        for index in 0..SHEETS {
            if fx.sheets[depth].len() <= index {
                fx.sheets[depth].push(Sheet::default());
            }
            let sheet = &mut fx.sheets[depth][index];
            let slot = match sheet.slot {
                Some(slot) => slot,
                None => {
                    let slot = fx.pool.acquire(SHEET_WIDTH, sheet.tall.max(64))?;
                    fx.pool.sheet(slot);
                    sheet.slot = Some(slot);
                    slot
                }
            };
            let limit = if sheet.fixed { sheet.height } else { SHEET_HEIGHT };
            if let Some(at) = sheet.place(width, height, limit) {
                return Some((index, slot, at));
            }
        }
        None
    }

    /// The end of `build`: the step of the top-level pass.
    pub(super) fn finish_passes(&mut self) {
        self.flush_sheets(0);
        self.measure_glass();
        if self.fx.steps.is_empty() {
            // No effects: the builder's batch list is the frame's.
            std::mem::swap(&mut self.fx.done, &mut self.batches);
            let count = self.fx.done.len() as u32;
            self.fx.steps.push(Step::Draw { target: None, first: 0, count, clear: Clear::Frame, size: self.fx.frame_size });
            return;
        }
        let base = self.fx.done.len();
        let Some(slot) = self.fx.pass.target else {
            self.overlay = self.overlay.map(|first| first + base);
            self.cut();
            return;
        };
        // The top-level pass went into a pool texture: copy it to the frame's target.
        let [w, h] = self.fx.frame_size;
        let all = [0.0, 0.0, w as f32, h as f32];
        let copy = self.params([1.0, 1.0, 0.0, 0.0], all, [0.0; 4], [0.0; 4], None).map(|param| {
            let instance = Instance { rect: all, color0: UNTINTED, kind: KIND_LAYER, uv: [param, 0], clip: self.effect_clip(), ..Instance::default() };
            let batch = Batch { first: self.instances.len() as u32, count: 1, mask_page: NO_PAGE, color_page: page(slot), transformed: false, lcd: false, effect: Effect::Replace, bounds: EVERYTHING };
            self.instances.push(instance);
            batch
        });
        // What was drawn since the last cut (after the last backdrop) goes
        // straight into the frame's target, over the copy: the same
        // pixels, and one pass over the whole pool texture less. (Not
        // when the copy cannot be made: then the old order holds.)
        if let Some(copy) = copy.filter(|_| self.merge_passes) {
            let first = self.fx.done.len() as u32;
            self.fx.done.push(copy);
            self.overlay = self.overlay.map(|at| at + base + 1);
            self.fx.done.extend_from_slice(&self.batches);
            let count = self.fx.done.len() as u32 - first;
            self.fx.steps.push(Step::Draw { target: None, first, count, clear: Clear::Frame, size: [w, h] });
            for slot in self.fx.pass.holds.drain(..) {
                self.fx.pool.release(slot);
            }
            return;
        }
        self.overlay = self.overlay.map(|first| first + base);
        self.cut();
        let first = self.fx.done.len() as u32;
        self.fx.done.extend(copy);
        let count = self.fx.done.len() as u32 - first;
        self.fx.steps.push(Step::Draw { target: None, first, count, clear: Clear::Frame, size: [w, h] });
    }

    /// One pass for the numbers of all glass the frame measures: a texel
    /// each in the first row of a small pool texture, which the renderer
    /// copies back (see `glass.rs`). Each reads a kept backdrop, so the
    /// pass can run after all others. No pass when no glass asks.
    fn measure_glass(&mut self) {
        if !cfg!(feature = "liquid-glass") || self.fx.stats.is_empty() {
            return;
        }
        let Some(slot) = self.fx.pool.acquire(self.fx.stats.len() as u32, 1) else { return };
        let parts: Vec<(Instance, u32, u32)> =
            std::mem::take(&mut self.fx.stats).into_iter().enumerate().map(|(i, (instance, page))| (Instance { rect: [i as f32, 0.0, i as f32 + 1.0, 1.0], ..instance }, page, NO_PAGE)).collect();
        self.effect_step(slot, &parts);
        // (in use until the frame ends: the renderer copies it then)
        self.fx.pool.sheet(slot);
        self.fx.stats_slot = Some(slot);
    }

    /// Open a pass into the pool texture `slot`: the batches from here on are its.
    fn open_pass(&mut self, slot: u32) {
        let (mut pass, mut list) = self.fx.spare.pop().unwrap_or_default();
        pass.holds.clear();
        (pass.target, pass.size, pass.clear) = (Some(slot), self.fx.pool.size(slot), Clear::Transparent);
        (pass.effects, pass.sheet, pass.at) = (super::NOTHING, None, [0; 2]);
        list.clear();
        list.push(Batch::empty(self.instances.len() as u32, false));
        let outer = (std::mem::replace(&mut self.fx.pass, pass), std::mem::replace(&mut self.batches, list));
        self.fx.outer.push(outer);
    }

    /// Close the pass opened last: its step is added and the pass around it goes on.
    fn close_pass(&mut self) {
        self.cut();
        let Some((pass, list)) = self.fx.outer.pop() else { return };
        let closed = (std::mem::replace(&mut self.fx.pass, pass), std::mem::replace(&mut self.batches, list));
        self.fx.spare.push(closed);
        self.fresh_batch();
    }

    /// The clip table entry that cuts nothing (for the passes of a filter).
    fn effect_clip(&mut self) -> u32 {
        if let Some(clip) = self.fx.clip {
            return clip;
        }
        self.clips.push(plain_clip(EVERYTHING));
        self.fx.clip = Some(self.clips.len() as u32 - 1);
        self.clips.len() as u32 - 1
    }

    /// Add the parameters of a `KIND_LAYER` instance to the clip table (see
    /// the module text). `None` when the table is full.
    pub(super) fn params(&mut self, color: [f32; 4], color_texels: [f32; 4], second: [f32; 4], second_texels: [f32; 4], matrix: Option<&ColorMatrix>) -> Option<u16> {
        let index = self.clips.len();
        if index + 2 > u16::MAX as usize {
            return None;
        }
        let zero = Clip { bounds: [0.0; 4], round: [0.0; 4], local: [0.0; 4], transform: [0.0; 4], offset: [0.0; 2], radius: 0.0, transformed: 0.0, round_space: [0.0; 4], round_offset: [0.0; 2], perspective: [0.0; 2], cut: [0.0; 4] };
        self.clips.push(Clip { bounds: color, round: color_texels, local: second, transform: second_texels, ..zero });
        if let Some(ColorMatrix(m)) = matrix {
            let row = |r: usize| [m[r * 5], m[r * 5 + 1], m[r * 5 + 2], m[r * 5 + 3]];
            self.clips.push(Clip { bounds: row(0), round: row(1), local: row(2), transform: row(3), offset: [m[4], m[9]], radius: m[14], transformed: m[19], ..zero });
        }
        Some(index as u16)
    }

    /// Say in the parameters `param` where the two pictures are in their
    /// textures (parts of sheets; 0, 0 for a picture with its own texture).
    pub(super) fn placed(&mut self, param: u16, color: [i32; 2], second: [i32; 2]) {
        self.clips[param as usize].cut = [color[0] as f32, color[1] as f32, second[0] as f32, second[1] as f32];
    }

    /// Put one over the size of the pool texture `slot` into the parameters
    /// `param` (a blur pass reads it with the linear sampler too).
    fn sized(&mut self, param: u16, slot: u32) -> u16 {
        let [w, h] = self.fx.pool.size(slot);
        self.clips[param as usize].perspective = [1.0 / w as f32, 1.0 / h as f32];
        param
    }

    /// One pass of a filter: `parts` (instance, color page, mask page)
    /// drawn into the cleared pool texture `target`.
    fn effect_step(&mut self, target: u32, parts: &[(Instance, u32, u32)]) {
        let clip = self.effect_clip();
        let first = self.fx.done.len() as u32;
        for (instance, color_page, mask_page) in parts {
            self.fx.done.push(Batch { first: self.instances.len() as u32, count: 1, mask_page: *mask_page, color_page: *color_page, transformed: false, lcd: false, effect: Effect::Over, bounds: EVERYTHING });
            self.instances.push(Instance { clip, ..*instance });
        }
        let size = self.fx.pool.size(target);
        self.fx.effect_passes += 1;
        self.fx.effect_texels += size[0] as u64 * size[1] as u64;
        self.fx.steps.push(Step::Draw { target: Some(target), first, count: parts.len() as u32, clear: Clear::Transparent, size });
    }

    /// An effect instance in the open pass, cut by the active clip.
    pub(super) fn push_effect(&mut self, instance: Instance, color_page: u32, mask_page: u32, effect: Effect) {
        let (clip, _) = self.top();
        let transformed = self.clips[clip].transformed != 0.0;
        let batch = Batch { first: self.instances.len() as u32, count: 1, mask_page, color_page, transformed, lcd: false, effect, bounds: EVERYTHING };
        // (where it can draw, for `untouched_since_cut`)
        let entry = &self.clips[clip];
        let seen = if instance.kind & KIND_LOCAL == 0 { instance.rect } else { device_box(&instance.rect, entry) };
        self.fx.pass.effects = super::grown(&self.fx.pass.effects, &super::intersect(&seen, &entry.bounds));
        match self.batches.last_mut() {
            Some(b) if b.count == 0 => *b = batch,
            _ => self.batches.push(batch),
        }
        self.instances.push(Instance { clip: clip as u32, ..instance });
        self.fresh_batch();
    }

    /// A slot is not needed any more unless it is `keep`.
    fn done_with(&mut self, slot: u32, keep: Option<u32>) {
        if Some(slot) != keep {
            self.fx.pool.release(slot);
        }
    }

    /// Read `pic` into a new full size texture, through `matrix` if given.
    /// With `mask`, the alpha of that texture (same size) multiplies it.
    fn copy_pass(&mut self, pic: Pic, matrix: Option<&ColorMatrix>, mask: Option<u32>, clamp: bool, keep: Option<u32>) -> Option<Pic> {
        let [w, h] = pic.full;
        let out = self.fx.pool.acquire(w, h)?;
        let all = [0.0, 0.0, w as f32, h as f32];
        let f = pic.factor();
        // (a part of a large layer: the first pixel reads the part's first texel)
        let [px, py] = pic.part.map(|v| v as f32 * f);
        let param = self.params([f, f, px, py], pic.texels(), [1.0, 1.0, 0.0, 0.0], all, matrix)?;
        self.placed(param, pic.at, [0; 2]);
        let flags = if clamp { FLAG_CLAMP } else { 0 } | if matrix.is_some() { FLAG_MATRIX } else { 0 } | if mask.is_some() { FLAG_MASK } else { 0 };
        let instance = Instance { rect: all, color0: UNTINTED, kind: KIND_LAYER, uv: [param, flags], ..Instance::default() };
        self.effect_step(out, &[(instance, page(pic.slot), mask.map_or(NO_PAGE, page))]);
        self.done_with(pic.slot, keep);
        Some(Pic { slot: out, width: w, height: h, levels: 0, full: pic.full, at: [0; 2], part: [0; 2] })
    }

    /// `pic` at its full size, in a texture of its own (a blur pass reads
    /// the texel of the pixel it writes).
    fn full_size(&mut self, pic: Pic, clamp: bool, keep: Option<u32>) -> Option<Pic> {
        if pic.levels == 0 && pic.at == [0; 2] && pic.part == [0; 2] { Some(pic) } else { self.copy_pass(pic, None, None, clamp, keep) }
    }

    /// A Gaussian blur of the full size `pic` with `sigma` in pixels: halve
    /// it, blur across, blur down. The result stays small.
    fn blur(&mut self, mut pic: Pic, sigma: f32, clamp: bool, keep: Option<u32>) -> Option<Pic> {
        if sigma < MIN_BLUR {
            return Some(pic);
        }
        let edge = if clamp { FLAG_CLAMP } else { 0 };
        // (a profile for small devices blurs a smaller picture: `ProfileSettings::blur_sigma`)
        let mut levels = blur_levels(sigma);
        while self.settings.blur_sigma < 4.0 && sigma / (1u32 << levels) as f32 > self.settings.blur_sigma && levels < 12 {
            levels += 1;
        }
        for _ in 0..levels {
            let (w, h) = (pic.width.div_ceil(2), pic.height.div_ceil(2));
            let out = self.fx.pool.acquire(w, h)?;
            let param = self.params([2.0, 2.0, 0.0, 0.0], pic.texels(), [0.0; 4], [0.0; 4], None)?;
            self.placed(param, pic.at, [0; 2]);
            let instance = Instance { rect: [0.0, 0.0, w as f32, h as f32], color0: UNTINTED, kind: KIND_LAYER, uv: [param, edge], ..Instance::default() };
            self.effect_step(out, &[(instance, page(pic.slot), NO_PAGE)]);
            self.done_with(pic.slot, keep);
            pic = Pic { slot: out, width: w, height: h, levels: pic.levels + 1, full: pic.full, at: [0; 2], part: [0; 2] };
        }
        for down in [0, FLAG_DOWN] {
            let out = self.fx.pool.acquire(pic.width, pic.height)?;
            let param = self.params([0.0; 4], pic.texels(), [0.0; 4], [0.0; 4], None)?;
            let param = self.sized(param, pic.slot);
            let instance = Instance { rect: pic.texels(), radius: sigma * pic.factor(), color0: UNTINTED, kind: KIND_BLUR, uv: [param, edge | down], ..Instance::default() };
            self.effect_step(out, &[(instance, page(pic.slot), NO_PAGE)]);
            self.done_with(pic.slot, keep);
            pic.slot = out;
        }
        Some(pic)
    }

    /// The passes of a filter on `pic`, as `effect_cpu::apply_filter` does
    /// them. `s`: pixels of the picture per logical pixel. Returns the
    /// result and a colour matrix that whoever reads the result applies
    /// (a matrix at the end of the filter needs no pass of its own).
    /// `keep` is a slot that must stay as it is (a cached content).
    /// `origin`: the pixel of the picture where the coordinates of a
    /// filter graph start (the corner of the layer's bounds or of the
    /// backdrop's box).
    #[allow(clippy::too_many_arguments)]
    fn filter(&mut self, mut pic: Pic, ops: &[FilterOp], s: f32, clamp: bool, keep: Option<u32>, origin: [f32; 2], fonts: &FontCollection) -> Option<(Pic, Option<ColorMatrix>)> {
        for (i, op) in ops.iter().enumerate() {
            match *op {
                FilterOp::Graph(ref g) => {
                    if crate::SVG_FILTERS {
                        pic = self.graph(pic, g, s, origin, clamp, keep, fonts)?;
                    }
                }
                FilterOp::Blur(sigma) => {
                    pic = self.full_size(pic, clamp, keep)?;
                    pic = self.blur(pic, sigma * s, clamp, keep)?;
                }
                FilterOp::Color(m) if i + 1 == ops.len() => return Some((pic, Some(m))),
                FilterOp::Color(m) => pic = self.copy_pass(pic, Some(&m), None, clamp, keep)?,
                FilterOp::DropShadow { dx, dy, blur, color } => {
                    pic = self.full_size(pic, clamp, keep)?;
                    // the shadow: the picture's alpha in the shadow's colour, blurred
                    let shadow = self.copy_pass(pic, Some(&shadow_matrix(color)), None, clamp, Some(pic.slot))?;
                    let shadow = self.blur(shadow, blur * s, clamp, None)?;
                    let [w, h] = pic.full;
                    let out = self.fx.pool.acquire(w, h)?;
                    let all = [0.0, 0.0, w as f32, h as f32];
                    let [ox, oy] = shadow_offset(dx, dy, s).map(|v| v as f32);
                    let f = shadow.factor();
                    let moved = [ox.max(0.0), oy.max(0.0), (w as f32 + ox).min(w as f32), (h as f32 + oy).min(h as f32)];
                    let under = self.params([f, f, -ox * f, -oy * f], shadow.texels(), [0.0; 4], [0.0; 4], None)?;
                    let over = self.params([1.0, 1.0, 0.0, 0.0], all, [0.0; 4], [0.0; 4], None)?;
                    let edge = if clamp { FLAG_CLAMP } else { 0 };
                    let read = |rect: [f32; 4], param: u16, flags: u16| Instance { rect, color0: UNTINTED, kind: KIND_LAYER, uv: [param, flags], ..Instance::default() };
                    let parts = [(read(moved, under, edge), page(shadow.slot), NO_PAGE), (read(all, over, 0), page(pic.slot), NO_PAGE)];
                    // a shadow moved all the way out leaves the picture alone
                    let from = if moved[0] < moved[2] && moved[1] < moved[3] { 0 } else { 1 };
                    self.effect_step(out, &parts[from..]);
                    self.done_with(shadow.slot, None);
                    self.done_with(pic.slot, keep);
                    pic = Pic { slot: out, width: w, height: h, levels: 0, full: pic.full, at: [0; 2], part: [0; 2] };
                }
            }
        }
        Some((pic, None))
    }

    /// Walk `cmds` into the open pass, a new picture `size` pixels large:
    /// no clip and no transform from outside apply. `offset` moves the
    /// commands (logical pixels), `s` is pixels per logical pixel.
    /// `origin`: where the picture's corner is in the pass around it.
    #[allow(clippy::too_many_arguments)]
    fn walk_inside(&mut self, cmds: &[Cmd], offset: (f32, f32), origin: (f32, f32), part: [i32; 2], size: [u32; 2], fonts: &FontCollection, s: f32) {
        let saved = (self.clip_stack.len(), self.open_transforms.len(), self.transform_depth, self.offset, self.lcd);
        let outer = self.picture_origin;
        self.picture_origin = [outer[0] + origin.0.round() as i32, outer[1] + origin.1.round() as i32];
        self.clip_stack.push((self.clips.len() as u32, Space::Device));
        // (the shaders move the picture to its part of a sheet: see
        // `Clip::cut`. `part`: the picture is a part of a large layer, and
        // these are the pixels of the whole layer that it holds.)
        let at = self.fx.pass.at;
        let [x, y] = part.map(|v| v as f32);
        self.clips.push(Clip { cut: [0.0, 0.0, at[0] as f32, at[1] as f32], ..plain_clip([x, y, x + size[0] as f32, y + size[1] as f32]) });
        // text in a picture that is not opaque is gray
        (self.transform_depth, self.offset, self.lcd) = (0, offset, false);
        self.walk(cmds, fonts, s);
        self.clip_stack.truncate(saved.0);
        self.open_transforms.truncate(saved.1);
        (self.transform_depth, self.offset, self.lcd) = (saved.2, saved.3, saved.4);
        self.picture_origin = outer;
    }

    /// Make sure the open pass draws into a pool texture, so what it drew
    /// can be copied. The top-level pass moves into one (see the module text).
    fn pass_in_pool(&mut self) -> Option<u32> {
        if self.fx.pass.target.is_none() {
            let [w, h] = self.fx.frame_size;
            let slot = self.fx.pool.acquire(w, h)?;
            (self.fx.pass.target, self.fx.pass.size) = (Some(slot), self.fx.pool.size(slot));
        }
        self.fx.pass.target
    }

    /// True when nothing that the open pass got since its last cut can
    /// touch a pixel of `region`: its batches (with the room of a soft
    /// edge) and its effect instances.
    fn untouched_since_cut(&self, region: [i32; 4]) -> bool {
        let r = region.map(|v| v as f32);
        let e = &self.fx.pass.effects;
        let room = super::keep::LOCAL_MARGIN;
        let effects_touch = e[0] - room < r[2] && r[0] < e[2] + room && e[1] - room < r[3] && r[1] < e[3] + room;
        // (a batch of effect instances is not measured: `effects` has them)
        if effects_touch {
            return false;
        }
        // While a piece is walked (`keep.rs`), the bounds of its outer
        // batches hold only its own part: the rest is in `keep.reset`.
        let top = self.fx.top_level();
        self.batches.iter().enumerate().all(|(i, b)| {
            let mut whole = *b;
            for (_, bounds) in self.keep.reset.iter().filter(|(at, _)| top && *at as usize == i) {
                whole.bounds = super::grown(&whole.bounds, bounds);
            }
            b.count == 0 || b.bounds == EVERYTHING || !whole.touches(r)
        })
    }

    /// Copy `region` (pixels of the open pass) into a new pool texture,
    /// after a cut of the pass (or with the last cut: see below).
    fn copy_behind(&mut self, region: [i32; 4]) -> Option<Pic> {
        let from = self.pass_in_pool()?;
        let (w, h) = ((region[2] - region[0]) as u32, (region[3] - region[1]) as u32);
        let to = self.fx.pool.acquire(w, h)?;
        // A cut is a pass over all of the pool texture. When nothing drawn
        // since the last cut can touch the region, the texture still holds
        // these pixels as they will be: this copy shares that cut. (Two
        // bars of glass, at the top and at the bottom of a page.)
        let at = self.fx.pass.at;
        if let Some((depth, index)) = self.fx.pass.sheet {
            // the open pass is a part of a sheet: what it drew so far goes
            // into the sheet now, with everything else that waits there
            self.cut();
            // The first step into a sheet clears it. When the part drew
            // nothing yet (an `isolation: isolate` group whose first child
            // blends), nothing waits and there is no step: the copy would
            // read what the texture held in the frame before. An empty
            // batch gives the sheet its step, so the copy reads transparent.
            let sheet = &mut self.fx.sheets[depth][index];
            if !sheet.fixed && sheet.pending.is_empty() {
                sheet.pending.push(Batch::empty(self.instances.len() as u32, false));
            }
            self.flush_sheets(depth);
        } else if !(self.merge_passes && self.fx.pass.clear == Clear::Load && self.untouched_since_cut(region)) {
            self.cut();
        }
        let rect = [region[0] + at[0], region[1] + at[1], region[2] + at[0], region[3] + at[1]];
        self.fx.steps.push(Step::Copy { from, to, rect: rect.map(|v| v.max(0) as u32), at: [0, 0] });
        Some(Pic { slot: to, width: w, height: h, levels: 0, full: [w, h], at: [0; 2], part: [0; 2] })
    }

    /// `Cmd::PushLayer`: `content` are the commands up to its `PopLayer`.
    ///
    /// When the frame has no pool texture left for the layer (or the clip
    /// table is full), its content is drawn in place without the effect:
    /// no filter, mask or blend mode, and its opacity on each color. That
    /// is not the same picture, but nothing vanishes.
    #[inline(never)]
    pub(super) fn layer(&mut self, layer: &Layer, content: &[Cmd], off: (f32, f32), fonts: &FontCollection, scale: f32) {
        self.keep.passing();
        if self.layer_in_pool(layer, content, off, fonts, scale) {
            return;
        }
        self.fx.overflow += 1;
        self.fresh_batch();
        if layer.opacity < 1.0 {
            let faded = crate::faded(content, layer.opacity);
            self.walk(&faded, fonts, scale);
        } else {
            self.walk(content, fonts, scale);
        }
    }

    /// [`Builder::layer`] with pool textures. False: there was no texture
    /// (or no room in the clip table) and nothing was drawn for the layer.
    fn layer_in_pool(&mut self, layer: &Layer, content: &[Cmd], off: (f32, f32), fonts: &FontCollection, scale: f32) -> bool {
        let (group, space) = self.top();
        if layer.opacity <= 0.0 || space == Space::Hidden {
            return true;
        }
        let clip = self.clips[group];
        let flat = space == Space::Device;
        let matrix = clip.matrix();
        // Without a transform the picture is in device pixels. Inside one
        // it is in local pixels, as large as the transform shows them (an
        // animating one: as large as without it, so it can be kept).
        let b = &layer.bounds;
        let s = match space {
            Space::Fixed => scale * axis_scale(&matrix),
            // with perspective: as it shows the middle of the layer, in
            // steps of two (a picture too small is soft, one too large flickers)
            Space::Projective => {
                let (sx, sy) = clip.scale_at((b.x + off.0 + b.width * 0.5) * scale, (b.y + off.1 + b.height * 0.5) * scale);
                scale * 2f32.powf(sx.max(sy).clamp(1.0 / 16.0, 4.0).log2().ceil())
            }
            _ => scale,
        };
        let ops: &[FilterOp] = layer.filter.as_deref().unwrap_or(&[]);
        let bounds = [(b.x + off.0) * s, (b.y + off.1) * s, (b.x + off.0 + b.width) * s, (b.y + off.1 + b.height) * s];
        let cut = flat.then_some(clip.bounds);
        // Inside a transform the picture is not cut to the clip. A layer
        // that is all out of sight (a card far down a page that is scaled)
        // is not drawn at all.
        if !flat {
            let reach = filter_reach(ops, s) as f32;
            let k = scale / s;
            let seen = [(bounds[0] - reach) * k, (bounds[1] - reach) * k, (bounds[2] + reach) * k, (bounds[3] + reach) * k];
            if super::out_of_sight(&seen, &clip) {
                return true;
            }
        }
        // Through a transform that animates or has a perspective, the
        // picture is read with filtering and lands on no pixel grid: its
        // grid starts at the layer's corner. So a layer that moves (a
        // scroll above the transform, by any part of a pixel) has the
        // same picture, and a kept one is only put at the new place.
        let corner = if matches!(space, Space::Animating | Space::Projective) { (bounds[0], bounds[1]) } else { (0.0, 0.0) };
        let grid = [bounds[0] - corner.0, bounds[1] - corner.1, bounds[2] - corner.0, bounds[3] - corner.1];
        // A kept picture gets its room around the bounds in steps of
        // `CACHE_ROOM`, so it has the same rectangle while a blur's radius
        // changes a little (see `layer_rect_with`: the picture is the same).
        let reach = match layer.cache {
            Some(_) => filter_reach(ops, s).next_multiple_of(CACHE_ROOM),
            None => filter_reach(ops, s),
        };
        // (a filter graph reads around a pixel: the cut keeps that much more)
        let around = reach.saturating_add(filter_input_reach(ops, s) - filter_reach(ops, s)).min(1 << 24);
        let Some(whole) = layer_rect_around(grid, reach as i32, around as i32, 1 << filter_levels(ops, s), cut) else { return true };
        let limited = |r: [i32; 4]| [r[0], r[1], r[2].min(r[0] + MAX_PICTURE), r[3].min(r[1] + MAX_PICTURE)];
        let pixels = |r: [i32; 4]| (r[2] - r[0]) as u64 * (r[3] - r[1]) as u64;
        let mut r = limited(whole);
        // Of a large layer inside a transform, only the part that can show
        // (see the module text). `part`: where it starts in the whole picture.
        let [fw, fh] = self.fx.frame_size;
        if self.layer_parts && !flat && !clip.is_projective() && matches!(ops, [] | [FilterOp::Color(_)]) && pixels(r) > 2 * fw as u64 * fh as u64 {
            match shown_part(whole, &clip, corner, s / scale) {
                Some(shown) if pixels(limited(shown)) < pixels(r) => r = limited(shown),
                Some(_) => {}
                None => return true,
            }
        }
        let part = [r[0] - whole[0], r[1] - whole[1]];
        let size = [(r[2] - r[0]) as u32, (r[3] - r[1]) as u32];
        // (of the whole picture: the content is placed as for all of it)
        let origin = (whole[0] as f32 + corner.0, whole[1] as f32 + corner.1);
        let geometry = Geometry { size, phase: [grid[0] - r[0] as f32, grid[1] - r[1] as f32], scale: s };

        // what the cache has for this layer
        let frame = self.fx.pool.frame;
        let mut cache = layer.cache;
        // (a layer that changes in every frame is drawn like one without a key)
        if let Some((key, version)) = cache
            && self.fx.volatile(key, version, geometry)
        {
            cache = None;
            if let Some(i) = self.fx.cache.iter().position(|c| c.key == key && c.used != frame) {
                let old = self.fx.cache.swap_remove(i);
                old.slots().for_each(|s| self.fx.pool.forget(s));
            }
        }
        let mut kept: Option<usize> = None;
        if let Some((key, version)) = cache
            && let Some(i) = self.fx.cache.iter().position(|c| c.key == key)
        {
            let c = &self.fx.cache[i];
            if c.used == frame {
                cache = None; // the same key twice in a frame: draw this one plainly
            } else if c.version == version && c.geometry == geometry {
                kept = Some(i);
            } else {
                let old = self.fx.cache.swap_remove(i);
                old.slots().for_each(|s| self.fx.pool.forget(s));
            }
        }

        // A new picture to keep: is there room in the budget? (The content,
        // the mask and the filtered result, each as large as the pool
        // makes its textures.)
        if cache.is_some() && kept.is_none() {
            let texture = size[0].max(1).next_multiple_of(64) as usize * size[1].max(1).next_multiple_of(64) as usize * 4;
            let textures = 1 + layer.mask.is_some() as usize + !ops.is_empty() as usize;
            if !self.fx.make_room(texture * textures, self.settings.layer_budget) {
                cache = None;
            }
        }

        // A small layer that is not kept is drawn into a part of a sheet
        // (see the module text). `content_at`, `mask_at`: where the texel
        // (0, 0) of the whole picture is in the texture of the content and
        // of the mask (a texture of its own holds the picture from `part` on).
        let sheeted = self.layer_sheets && cache.is_none() && kept.is_none() && layer.blend == BlendMode::Normal && size[0].max(size[1]) <= SHEET_LAYER && matches!(ops, [] | [FilterOp::Color(_)]);
        let depth = self.fx.outer.len();
        let (mut content_at, mut mask_at, mut in_sheet) = ([-part[0], -part[1]], [-part[0], -part[1]], false);
        let (pic, pending, mask);
        if let Some(i) = kept.filter(|&i| self.fx.cache[i].filter.as_deref().unwrap_or(&[]) == ops) {
            // nothing changed: the textures are used as they are
            let c = &mut self.fx.cache[i];
            c.used = frame;
            (pic, pending, mask) = (c.result, c.matrix, c.mask);
            self.fx.layers_reused += 1;
            self.sprites.touch_pages(&c.pages);
        } else {
            let content_slot;
            let mut pages = Vec::new();
            if let Some(i) = kept {
                // the filter changed: run it again on the kept content
                let c = &mut self.fx.cache[i];
                c.used = frame;
                (content_slot, mask) = (c.content, c.mask);
                self.fx.layers_reused += 1;
                pages = std::mem::take(&mut c.pages);
                self.sprites.touch_pages(&pages);
                if c.result.slot != c.content {
                    let old = c.result.slot;
                    self.fx.pool.forget(old);
                }
            } else {
                // parts of sheets for the content and the mask, when both
                // have room; else a texture for each
                let parts = if sheeted {
                    self.sheet_part(depth, size[0], size[1]).and_then(|content| match &layer.mask {
                        None => Some((content, None)),
                        Some(_) => self.sheet_part(depth, size[0], size[1]).map(|mask| (content, Some(mask))),
                    })
                } else {
                    None
                };
                let (slot, sheet) = match parts {
                    Some(((index, slot, at), _)) => {
                        (content_at, in_sheet) = ([at[0] - part[0], at[1] - part[1]], true);
                        self.fx.sheet_layers += 1;
                        (slot, Some((depth, index)))
                    }
                    None => match self.fx.pool.acquire(size[0], size[1]) {
                        Some(slot) => (slot, None),
                        None => return false,
                    },
                };
                self.fx.layers_drawn += 1;
                let passing = self.sprites.passing();
                let offset = (off.0 - origin.0 / s, off.1 - origin.1 / s);
                let noted = cache.map(|_| self.sprites.atlas_mut().note_pages());
                self.open_pass(slot);
                (self.fx.pass.sheet, self.fx.pass.at) = (sheet, content_at);
                self.walk_inside(content, offset, origin, part, size, fonts, s);
                self.close_pass();
                content_slot = slot;
                mask = match &layer.mask {
                    None => None,
                    Some(list) => match match parts {
                        Some((_, Some((index, slot, at)))) => Some((slot, Some((depth, index)), at)),
                        _ => self.fx.pool.acquire(size[0], size[1]).map(|slot| (slot, None, [0; 2])),
                    } {
                        Some((slot, sheet, at)) => {
                            mask_at = [at[0] - part[0], at[1] - part[1]];
                            self.open_pass(slot);
                            (self.fx.pass.sheet, self.fx.pass.at) = (sheet, mask_at);
                            self.walk_inside(&list.cmds, offset, origin, part, size, fonts, s);
                            self.close_pass();
                            Some(slot)
                        }
                        None => {
                            if let Some(mark) = noted {
                                self.sprites.atlas_mut().noted_pages(mark);
                            }
                            return false;
                        }
                    },
                };
                if let Some(mark) = noted {
                    pages = self.sprites.atlas_mut().noted_pages(mark);
                }
                // a picture inside waited for its upload (or is drawn for
                // this frame only): the content is not kept, so a later
                // frame draws it again with the picture
                if self.sprites.passing() != passing {
                    cache = None;
                }
            }
            let start = Pic { slot: content_slot, width: size[0], height: size[1], levels: 0, full: size, at: content_at, part };
            // (where the corner of the bounds is in the picture: a filter graph starts there)
            let corner_at = [bounds[0] - origin.0, bounds[1] - origin.1];
            self.fx.graphs.incomplete = false;
            let Some(filtered) = self.filter(start, ops, s, false, cache.map(|_| content_slot), corner_at, fonts) else {
                self.fresh_batch();
                return false;
            };
            (pic, pending) = filtered;
            if let Some((key, version)) = cache {
                // A picture of a filter graph waited for its upload: only
                // the content is kept (as with no filter), so the next
                // frame runs the filter again.
                let (filter, result, matrix) = if self.fx.graphs.incomplete { (None, start, None) } else { (layer.filter.clone(), pic, pending) };
                let entry = Cached { key, version, geometry, content: content_slot, mask, filter, result, matrix, used: frame, pages };
                entry.slots().for_each(|s| self.fx.pool.keep(s));
                match kept {
                    Some(i) => self.fx.cache[i] = entry,
                    None => self.fx.cache.push(entry),
                }
            }
        }

        // Put the result into the pass around the layer.
        // (the pixels of the whole picture that the picture holds)
        let full = [part[0] as f32, part[1] as f32, (part[0] + size[0] as i32) as f32, (part[1] + size[1] as i32) as f32];
        let placed = [origin.0 + full[0], origin.1 + full[1], origin.0 + full[2], origin.1 + full[3]];
        let (k, rect, local) = if flat { (1.0, placed, 0) } else { (s / scale, placed.map(|v| v * scale / s), KIND_LOCAL) };
        let on_mask = [k, k, -origin.0, -origin.1];
        let tint = crate::with_opacity(UNTINTED, layer.opacity.min(1.0));
        let (mut pic, mut pending, mut mask) = (pic, pending, mask);
        if layer.blend != BlendMode::Normal && mask.is_some() {
            // the instance that blends has no room for a third texture: put the mask on first
            let Some(masked) = self.copy_pass(pic, pending.as_ref(), mask, false, Some(pic.slot)) else {
                self.fresh_batch();
                return false;
            };
            self.fx.pass.holds.push(pic.slot);
            self.fx.pass.holds.extend(mask);
            (pic, pending, mask) = (masked, None, None);
        }
        let f = pic.factor();
        // (a picture that went through a pass is no part any more: its
        // first texel is the part's first pixel)
        let read = if pic.part == part { origin } else { (origin.0 + part[0] as f32, origin.1 + part[1] as f32) };
        let on_color = [k * f, k * f, -read.0 * f, -read.1 * f];
        let matrix_flag = if pending.is_some() { FLAG_MATRIX } else { 0 };
        if layer.blend == BlendMode::Normal {
            let Some(param) = self.params(on_color, pic.texels(), on_mask, full, pending.as_ref()) else { return false };
            self.placed(param, pic.at, mask_at);
            let flags = matrix_flag | if mask.is_some() { FLAG_MASK } else { 0 };
            let instance = Instance { rect, color0: tint, kind: KIND_LAYER | local, uv: [param, flags], ..Instance::default() };
            self.push_effect(instance, page(pic.slot), mask.map_or(NO_PAGE, page), Effect::Over);
            // (a sheet is in use until the frame ends: nothing holds it)
            if !in_sheet {
                self.fx.pass.holds.extend(mask);
            }
        } else {
            let device = device_box(&rect, &clip);
            let behind = backdrop_rect(device, clip.bounds).and_then(|region| Some((region, self.copy_behind(region)?)));
            let Some((region, behind)) = behind else {
                self.fresh_batch();
                return false;
            };
            let on_behind = [1.0, 1.0, -(region[0] as f32), -(region[1] as f32)];
            let Some(param) = self.params(on_color, pic.texels(), on_behind, behind.texels(), pending.as_ref()) else { return false };
            self.placed(param, pic.at, [0; 2]);
            let flags = matrix_flag | FLAG_BACKDROP | blend_flags(layer.blend);
            let instance = Instance { rect, color0: tint, kind: KIND_LAYER | local, uv: [param, flags], ..Instance::default() };
            self.push_effect(instance, page(pic.slot), page(behind.slot), Effect::Replace);
            self.fx.pass.holds.push(behind.slot);
        }
        if !in_sheet {
            self.fx.pass.holds.push(pic.slot);
        }
        true
    }

    /// What a backdrop reads: the copy of the pixels of `region` that the
    /// open pass drew so far, that copy after `filter` (`s`: pixels per
    /// logical pixel), and a colour matrix that whoever reads the result
    /// applies. With `cache`, the textures of the last frame are used
    /// again when nothing behind the region changed (see the module text).
    /// For `Cmd::Backdrop` and `Cmd::Glass`. `corner_at`: where the corner
    /// of the box is in the copy (a filter graph starts there).
    #[allow(clippy::too_many_arguments)]
    /// The last bool: the backdrop was filtered in this frame and is kept
    /// for the next (a glass can be measured: its picture lives until the
    /// frame ends).
    pub(super) fn backdrop_source(&mut self, region: [i32; 4], s: f32, filter: &Filter, cache: Option<u64>, corner_at: [f32; 2], fonts: &FontCollection) -> Option<(Pic, Pic, Option<ColorMatrix>, bool)> {
        // The tracker knows the backdrops of the frame's own list that are
        // in no layer. One it does not know is not kept.
        let frame = self.fx.pool.frame;
        let mut key = cache.filter(|_| self.overlay.is_none() && self.fx.outer.is_empty());
        let mut kept = None;
        if let Some(k) = key {
            self.fx.keyed = true;
            let changed = if self.fx.tracked { self.fx.tracker.backdrop_changed(k) } else { Some(true) };
            match self.fx.backdrops.iter().position(|b| b.key == k) {
                // the same key twice in a frame: this one is not kept
                Some(i) if self.fx.backdrops[i].used == frame => key = None,
                Some(i) => {
                    let b = &self.fx.backdrops[i];
                    if changed == Some(false) && b.region == region && b.scale == s && *b.filter == **filter {
                        kept = Some(i);
                    } else {
                        let old = self.fx.backdrops.swap_remove(i);
                        old.slots().for_each(|slot| self.fx.pool.forget(slot));
                    }
                }
                None => {}
            }
            if changed.is_none() {
                key = None;
            }
        }
        let (behind, pic, pending);
        let mut fresh = false;
        if let Some(i) = kept {
            let b = &mut self.fx.backdrops[i];
            b.used = frame;
            (behind, pic, pending) = (b.behind, b.result, b.matrix);
        } else {
            let copy = self.copy_behind(region)?;
            self.fx.graphs.incomplete = false;
            let Some(filtered) = self.filter(copy, filter, s, true, Some(copy.slot), corner_at, fonts) else {
                self.fresh_batch();
                return None;
            };
            (behind, (pic, pending)) = (copy, filtered);
            // (a picture of a filter graph waited for its upload: not kept)
            match key.filter(|_| !self.fx.graphs.incomplete) {
                Some(key) => {
                    let entry = KeptBackdrop { key, region, scale: s, filter: filter.clone(), behind, result: pic, matrix: pending, used: frame };
                    entry.slots().for_each(|slot| self.fx.pool.keep(slot));
                    self.fx.backdrops.push(entry);
                    fresh = true;
                }
                None => self.fx.pass.holds.extend([pic.slot, behind.slot]),
            }
        }
        Some((behind, pic, pending, fresh))
    }

    /// `Cmd::Backdrop`: filter what the open pass drew so far under the
    /// rounded box and write it back. With `cache`, the textures of the
    /// last frame are used again when nothing behind the box changed (see
    /// the module text): then only the one instance is added.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn backdrop(&mut self, rect: &Rect, radii: &Radii, filter: &Filter, cache: Option<u64>, off: (f32, f32), fonts: &FontCollection, scale: f32) {
        self.keep.passing();
        let (group, space) = self.top();
        if space == Space::Hidden || filter.is_empty() {
            return;
        }
        let clip = self.clips[group];
        let flat = space == Space::Device;
        let r = device_rect(rect, off, scale);
        // how long a logical pixel is on screen
        let s = if flat {
            scale
        } else {
            let (sx, sy) = clip.scale_at((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
            scale * sx.max(sy)
        };
        let corner = device_box(&r, &clip);
        let Some(region) = backdrop_rect(corner, clip.bounds) else { return };
        let corner_at = [corner[0] - region[0] as f32, corner[1] - region[1] as f32];
        let Some((behind, pic, pending, _)) = self.backdrop_source(region, s, filter, cache, corner_at, fonts) else { return };
        let (x0, y0) = (region[0] as f32, region[1] as f32);
        let f = pic.factor();
        let Some(param) = self.params([f, f, -x0 * f, -y0 * f], pic.texels(), [1.0, 1.0, -x0, -y0], behind.texels(), pending.as_ref()) else { return };
        let mut flags = FLAG_REPLACE | FLAG_DEVICE | FLAG_CLAMP | if pending.is_some() { FLAG_MATRIX } else { 0 };
        let radius = match radii.as_uniform() {
            Some(radius) => clamp_radius(rect, radius) * scale,
            // a radius per corner: the numbers of a styled box's shape
            None => {
                let (rx, ry) = radii.scaled(scale).clamped(r[2] - r[0], r[3] - r[1]).split();
                let entry = &mut self.clips[param as usize];
                *entry = with_rest(Clip { round_space: ry, ..*entry }, rx);
                flags |= FLAG_RADII;
                0.0
            }
        };
        let local = if flat { 0 } else { KIND_LOCAL };
        let instance = Instance { rect: r, radius, color0: UNTINTED, kind: KIND_LAYER | local, uv: [param, flags], ..Instance::default() };
        self.push_effect(instance, page(pic.slot), page(behind.slot), Effect::Replace);
    }
}

/// The part of a large layer that can show: `whole` are the pixels of its
/// picture, `clip` the group it is in (a transform without perspective),
/// `corner` where the picture's grid starts in the group's local pixels
/// and `k` the picture's pixels per local pixel. The target's box seen
/// through the transform, with some room, grown to steps of [`PART`]
/// pixels from the picture's corner and cut to the picture. `None`:
/// nothing of the layer can show.
fn shown_part(whole: [i32; 4], clip: &Clip, corner: (f32, f32), k: f32) -> Option<[i32; 4]> {
    let Some(back) = crate::invert(&clip.matrix()) else { return Some(whole) };
    let seen = super::intersect(&super::bounding_box(&clip.bounds, &back), &clip.local);
    let v = [seen[0] * k - corner.0 - PART_ROOM, seen[1] * k - corner.1 - PART_ROOM, seen[2] * k - corner.0 + PART_ROOM, seen[3] * k - corner.1 + PART_ROOM];
    if !v.iter().all(|n| n.is_finite()) {
        return Some(whole);
    }
    // whole steps from the picture's corner, inside the picture
    let step = |at: f32, from: i32, up: bool| {
        let steps = (at as f64 - from as f64) / PART as f64;
        let steps = if up { steps.ceil() } else { steps.floor() };
        from as i64 + steps.clamp(-1.0e9, 1.0e9) as i64 * PART as i64
    };
    let inside = |v: i64, a: usize, b: usize| v.clamp(whole[a] as i64, whole[b] as i64) as i32;
    let r = [inside(step(v[0], whole[0], false), 0, 2), inside(step(v[1], whole[1], false), 1, 3), inside(step(v[2], whole[0], true), 0, 2), inside(step(v[3], whole[1], true), 1, 3)];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

/// A clip table entry without a transform that cuts to `bounds`.
fn plain_clip(bounds: [f32; 4]) -> Clip {
    Clip {
        bounds,
        round: bounds,
        local: EVERYTHING,
        transform: [1.0, 0.0, 0.0, 1.0],
        offset: [0.0; 2],
        radius: 0.0,
        transformed: 0.0,
        round_space: [1.0, 0.0, 0.0, 1.0],
        round_offset: [0.0; 2],
        perspective: [0.0; 2],
        cut: [0.0; 4],
    }
}
