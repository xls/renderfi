//! Colour glyphs: what kind a glyph is, and how a renderer gets at its
//! layers ([`ColorPainter`]), its picture ([`BitmapGlyph`]) or its SVG.

use crate::font::Tab;
use crate::{Font, GlyphId, bitmap, colr};

/// How a glyph is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlyphKind {
    /// A plain outline in the text colour.
    Outline,
    /// Colour layers and paints (`COLR`): [`Font::paint_color_glyph`].
    Layers,
    /// A picture (`CBDT` or `sbix`): [`Font::bitmap_glyph`]; for a
    /// provider face [`crate::TextProvider::pixels`].
    Bitmap,
    /// An SVG document (`SVG ` table): [`Font::svg_glyph`].
    Svg,
}

/// What a gradient does outside its first and last stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Extend {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    /// Straight alpha 0xAARRGGBB.
    pub color: u32,
}

/// What a shape is filled with. Coordinates are font units (y up) in the
/// space of the transforms pushed when [`ColorPainter::fill`] is called.
/// Stops are sorted by offset and never empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Brush<'a> {
    /// Straight alpha 0xAARRGGBB.
    Solid(u32),
    Linear { p0: [f32; 2], p1: [f32; 2], stops: &'a [ColorStop], extend: Extend },
    /// From the circle (c0, r0) to the circle (c1, r1).
    Radial { c0: [f32; 2], r0: f32, c1: [f32; 2], r1: f32, stops: &'a [ColorStop], extend: Extend },
    /// Around `center`, from `start_angle` to `end_angle`: degrees, counter
    /// clockwise from the positive x axis (y up).
    Sweep { center: [f32; 2], start_angle: f32, end_angle: f32, stops: &'a [ColorStop], extend: Extend },
}

/// How a layer is put onto what is below it (the `COLR` composite modes:
/// Porter-Duff operators and blend modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompositeMode {
    Clear,
    Src,
    Dest,
    SrcOver,
    DestOver,
    SrcIn,
    DestIn,
    SrcOut,
    DestOut,
    SrcAtop,
    DestAtop,
    Xor,
    Plus,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Multiply,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// Receives the drawing steps of a layered colour glyph.
///
/// The steps nest like a canvas: transforms and clips are pushed and popped,
/// `fill` paints everything inside the open clips, and a layer collects what
/// is drawn until `pop_layer` puts it onto what was there before.
pub trait ColorPainter {
    /// `t` (a b c d e f: x' = a x + c y + e, y' = b x + d y + f) applies to
    /// everything until the matching pop, inside the transforms already open.
    fn push_transform(&mut self, t: [f32; 6]);
    fn pop_transform(&mut self);
    /// Clip to the outline of `glyph`, placed by the open transforms.
    fn push_clip_glyph(&mut self, glyph: GlyphId);
    /// Clip to the box (x0, y0, x1, y1), placed by the open transforms.
    fn push_clip_box(&mut self, bounds: [f32; 4]);
    fn pop_clip(&mut self);
    /// Fill the open clips with `brush`.
    fn fill(&mut self, brush: &Brush);
    /// Start a layer that `pop_layer` blends onto what is below with `mode`.
    fn push_layer(&mut self, mode: CompositeMode);
    fn pop_layer(&mut self);
}

/// The picture of a bitmap glyph: PNG data from one strike of the font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BitmapGlyph<'a> {
    /// A PNG file.
    pub data: &'a [u8],
    /// The size the picture was made for (pixels per em). Scale by
    /// `wanted size / ppem`.
    pub ppem: u16,
    /// The picture's left edge, in its own pixels right of the pen position.
    pub left: f32,
    /// The picture's top edge, in its own pixels above the baseline.
    pub top: f32,
}

/// The colour tables of a font, found at load time.
#[derive(Debug, Default)]
pub(crate) struct ColorTables {
    pub colr: Option<(Tab, colr::Colr)>,
    pub cpal: Option<Tab>,
    pub cblc: Option<Tab>,
    pub cbdt: Option<Tab>,
    pub sbix: Option<Tab>,
    pub svg: Option<Tab>,
}

impl ColorTables {
    pub fn any(&self) -> bool {
        self.colr.is_some() || (self.cblc.is_some() && self.cbdt.is_some()) || self.sbix.is_some() || self.svg.is_some()
    }
}

impl Font {
    /// True when the font has colour glyphs of any kind. Fast: use it to
    /// skip [`Font::glyph_kind`] for plain fonts.
    #[inline]
    pub fn has_color(&self) -> bool {
        self.info.has_color
    }

    /// True when colour glyphs of this font can use the text colour
    /// (layered and SVG glyphs can; pictures cannot).
    pub fn color_uses_foreground(&self) -> bool {
        self.info.color.colr.is_some() || self.info.color.svg.is_some()
    }

    /// How `glyph` is drawn. When a font has several colour tables the
    /// order is: layers, SVG, picture.
    pub fn glyph_kind(&self, glyph: GlyphId) -> GlyphKind {
        if !self.info.has_color {
            return GlyphKind::Outline;
        }
        if let Some(p) = &self.provider {
            return p.glyph_kind(glyph);
        }
        let c = &self.info.color;
        let d = &self.data[..];
        if let Some((tab, info)) = &c.colr
            && info.has_glyph(tab.get(d), glyph.0)
        {
            return GlyphKind::Layers;
        }
        if c.svg.is_some_and(|t| bitmap::svg_document(t.get(d), glyph.0).is_some()) {
            return GlyphKind::Svg;
        }
        if let (Some(cblc), Some(_)) = (c.cblc, c.cbdt)
            && bitmap::cbdt_has(cblc.get(d), glyph.0)
        {
            return GlyphKind::Bitmap;
        }
        if c.sbix.is_some_and(|t| bitmap::sbix_has(t.get(d), glyph.0, self.info.num_glyphs)) {
            return GlyphKind::Bitmap;
        }
        GlyphKind::Outline
    }

    /// Walk the layers of a [`GlyphKind::Layers`] glyph. `foreground` is the
    /// text colour (straight 0xAARRGGBB) for layers that ask for it. False:
    /// the glyph has no layers.
    pub fn paint_color_glyph(&self, glyph: GlyphId, foreground: u32, painter: &mut dyn ColorPainter) -> bool {
        let Some((tab, info)) = &self.info.color.colr else { return false };
        let cpal = self.info.color.cpal.map_or(&[][..], |t| t.get(&self.data));
        colr::paint(tab.get(&self.data), cpal, info, glyph.0, foreground, painter)
    }

    /// The box a layered glyph says it stays inside (x0, y0, x1, y1 in font
    /// units, y up), when the font gives one.
    pub fn color_clip_box(&self, glyph: GlyphId) -> Option<[f32; 4]> {
        let (tab, info) = self.info.color.colr.as_ref()?;
        info.clip_box(tab.get(&self.data), glyph.0)
    }

    /// The picture of a [`GlyphKind::Bitmap`] glyph, from the strike nearest
    /// to `ppem` (the smallest that is large enough, else the largest).
    pub fn bitmap_glyph(&self, glyph: GlyphId, ppem: f32) -> Option<BitmapGlyph<'_>> {
        let c = &self.info.color;
        let d = &self.data[..];
        if let (Some(cblc), Some(cbdt)) = (c.cblc, c.cbdt)
            && let Some(g) = bitmap::cbdt_glyph(cblc.get(d), cbdt.get(d), glyph.0, ppem)
        {
            return Some(g);
        }
        bitmap::sbix_glyph(c.sbix?.get(d), glyph.0, self.info.num_glyphs, ppem)
    }

    /// The SVG document of a [`GlyphKind::Svg`] glyph. It may be gzip data
    /// (it then starts with 0x1F 0x8B). The glyph is the element with the id
    /// `glyph<number>`; its units are font units, y down, with the origin
    /// at the pen position on the baseline.
    pub fn svg_glyph(&self, glyph: GlyphId) -> Option<&[u8]> {
        bitmap::svg_document(self.info.color.svg?.get(&self.data), glyph.0)
    }
}
