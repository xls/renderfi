//! rf-render: the display list every backend consumes, and the fatmap CPU backend.
//!
//! The display list is plain data in logical pixels. Backends map it to their
//! API: fatmap draws it directly (multithreaded, deterministic); GPU backends
//! (Vulkan / Metal / D3D12, later) will batch rects into instanced quads and
//! glyphs into atlas draws.

mod fatmap;

pub use fatmap::{FatmapRenderer, Surface};

use rf_text::{FontId, GlyphId};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect { x, y, width, height }
    }
    pub fn is_empty(&self) -> bool {
        !(self.width > 0.0 && self.height > 0.0)
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.width).min(o.x + o.width);
        let y1 = (self.y + self.height).min(o.y + o.height);
        Rect { x: x0, y: y0, width: (x1 - x0).max(0.0), height: (y1 - y0).max(0.0) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// Straight alpha 0xAARRGGBB.
    Solid(u32),
    /// Top to bottom.
    VerticalGradient(u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInstance {
    pub font: FontId,
    pub glyph: GlyphId,
    /// Pen position on the baseline, logical pixels.
    pub x: f32,
    pub y: f32,
    /// Pixels per em.
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Rect { rect: Rect, radius: f32, fill: Fill },
    Border { rect: Rect, radius: f32, width: f32, color: u32 },
    Glyphs { color: u32, glyphs: Vec<GlyphInstance> },
    PushClip { rect: Rect, radius: f32 },
    PopClip,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    pub cmds: Vec<Cmd>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.cmds.clear();
    }
    pub fn rect(&mut self, rect: Rect, radius: f32, fill: Fill) {
        let visible = match fill {
            Fill::Solid(c) => c >> 24 != 0,
            Fill::VerticalGradient(a, b) => (a >> 24) | (b >> 24) != 0,
        };
        if visible && !rect.is_empty() {
            self.cmds.push(Cmd::Rect { rect, radius, fill });
        }
    }
    pub fn border(&mut self, rect: Rect, radius: f32, width: f32, color: u32) {
        if width > 0.0 && color >> 24 != 0 && !rect.is_empty() {
            self.cmds.push(Cmd::Border { rect, radius, width, color });
        }
    }
    pub fn glyphs(&mut self, color: u32, glyphs: Vec<GlyphInstance>) {
        if color >> 24 != 0 && !glyphs.is_empty() {
            self.cmds.push(Cmd::Glyphs { color, glyphs });
        }
    }
    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.cmds.push(Cmd::PushClip { rect, radius });
    }
    pub fn pop_clip(&mut self) {
        self.cmds.push(Cmd::PopClip);
    }
    pub fn len(&self) -> usize {
        self.cmds.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }
}

/// Multiply a straight-alpha color's alpha by `opacity`.
pub fn with_opacity(color: u32, opacity: f32) -> u32 {
    if opacity >= 1.0 {
        return color;
    }
    let a = ((color >> 24) as f32 * opacity.max(0.0)).round() as u32;
    (a.min(255) << 24) | (color & 0x00FF_FFFF)
}
