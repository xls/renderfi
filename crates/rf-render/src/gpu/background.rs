//! The background of a frame as its clear color.
//!
//! Nearly every UI starts with an opaque rectangle over all of the window:
//! the background of the root. The target is cleared first, and then that
//! rectangle writes every pixel a second time. A phone's GPU clears a tile
//! for nothing; a quad over the screen is one more read and write of each
//! pixel.
//!
//! So when the first thing a frame draws into its target is such a
//! rectangle, the frame says so ([`Frame::background`](super::Frame)): the
//! renderer clears to the rectangle's color and leaves the rectangle out
//! of its draw call. The instance stays in the frame's list (the kept
//! pieces of the builder do not know of this), it is only not drawn. An
//! opaque color over anything is that color, so the picture is the same
//! to the bit.

use super::{Builder, Clear, KIND_RECT, Step};

/// See the module text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Background {
    /// The index in `Frame::batches` of the batch whose first instance is
    /// the rectangle: that instance is not drawn.
    pub batch: u32,
    /// The rectangle's color (straight alpha 0xAARRGGBB, opaque): what
    /// `Clear::Frame` clears to in this frame.
    pub color: u32,
}

impl Background {
    /// The instances of batch `index` (`first`, `count`) to draw: without
    /// the background's rectangle.
    pub fn without(background: Option<Background>, index: usize, first: u32, count: u32) -> (u32, u32) {
        match background {
            Some(b) if b.batch as usize == index => (first + 1, count.saturating_sub(1)),
            _ => (first, count),
        }
    }
}

impl Builder {
    /// Draw a rectangle that covers the target as the clear color (on by
    /// default), or as a rectangle (`false`). The picture is the same;
    /// this is for comparing the two.
    pub fn set_background_clears(&mut self, on: bool) {
        self.background_clears = on;
    }

    /// Make one pass of passes that can be one (on by default; see
    /// `layers.rs`), or keep them apart (`false`). The picture is the
    /// same; this is for comparing the two.
    pub fn set_merge_passes(&mut self, on: bool) {
        self.merge_passes = on;
    }

    /// Draw small layers that are not kept into sheets (on by default;
    /// see `layers.rs`, "Sheets"), or give each a texture and a pass
    /// (`false`). The picture is the same; this is for comparing the two.
    pub fn set_layer_sheets(&mut self, on: bool) {
        self.layer_sheets = on;
    }

    /// Draw only the part that can show of a large layer inside a
    /// transform (on by default; see `layers.rs`, "Parts of large
    /// layers"), or all of it up to 8192 pixels (`false`). Where both
    /// have the layer's pixels the picture is the same; this is for
    /// comparing the two.
    pub fn set_layer_parts(&mut self, on: bool) {
        self.layer_parts = on;
    }

    /// Cut large pictures into small tiles in small atlas pages (on by
    /// default; see `sprites.rs`, `TILE`), or keep each in one tile as
    /// large as a page (`false`). The picture is the same; this is for
    /// comparing the two. Pictures made before stay as they are.
    pub fn set_picture_tiles(&mut self, on: bool) {
        self.sprites.set_picture_tiles(on);
    }

    /// Keep a picture that is shown at twice its size or more in a large
    /// box at its own size, stretched by the shader (on by default), or
    /// scale it to the box on the CPU (`false`). The two differ by the
    /// rounding of a pixel at most; this is for comparing them.
    pub fn set_stretched_pictures(&mut self, on: bool) {
        self.stretch_pictures = on;
    }

    /// The background of the frame just built, if it has one: the first
    /// instance of the first step that clears to the frame's color is a
    /// plain opaque rectangle of one color, with no transform and no
    /// round clip, that covers the `width x height` target.
    pub(super) fn find_background(&self, width: u32, height: u32) -> Option<Background> {
        let (first, count) = self.fx.steps.iter().find_map(|step| match *step {
            Step::Draw { first, count, clear: Clear::Frame, .. } => Some((first, count)),
            _ => None,
        })?;
        let index = (first..first + count).find(|&b| self.fx.done[b as usize].count > 0)?;
        let batch = &self.fx.done[index as usize];
        let i = self.instances.get(batch.first as usize)?;
        let clip = self.clips.get(i.clip as usize)?;
        let (w, h) = (width as f32, height as f32);
        let plain = i.kind == KIND_RECT && i.radius == 0.0 && i.border_width == 0.0 && i.color0 == i.color1 && i.color0 >> 24 == 0xFF;
        let covers = |r: &[f32; 4]| r[0] <= 0.0 && r[1] <= 0.0 && r[2] >= w && r[3] >= h;
        // (a batch of effect instances is never first with a plain rectangle)
        let open = clip.transformed == 0.0 && clip.radius == 0.0 && covers(&clip.bounds);
        (plain && open && covers(&i.rect) && batch.effect == super::Effect::None).then_some(Background { batch: index, color: i.color0 })
    }
}
