//! rf-text: fonts and text layout with zero dependencies.
//!
//! - [`Font`]: OpenType/TrueType parsing (cmap, hmtx, glyf outlines, kerning).
//! - [`FontCollection`]: loaded fonts plus a fallback chain.
//! - [`layout`]: rich text (styled spans) -> lines of positioned glyphs, with
//!   line breaking, alignment, hit testing and caret positions.
//! - [`layout_inline`]: the same, with boxes ([`InlineBox`]) that flow in the
//!   text like words (HTML `inline-block`: buttons, key caps, icons).
//! - [`TextBlock`]: one layout per paragraph, stacked (text fields: an edit
//!   lays out one paragraph again, and painting skips what is out of view).
//!
//! Rasterization is NOT done here: the renderer turns outlines from
//! [`Font::outline`] into paths (fatmap on the CPU, atlases for GPUs).
//!
//! Units: font methods return font units (y up). Layout output is in pixels,
//! y down, origin at the top-left of the layout box.

use std::sync::Arc;

pub use block::{BlockLine, Paragraph, TextBlock};

mod bitmap;
mod block;
mod bytes;
mod cff;
mod color;
mod colr;
mod font;
mod glyf;
pub mod grapheme;
mod gsub;
mod hint;
mod kern;
mod layout;
mod reader;
pub mod system;

pub use color::{BitmapGlyph, Brush, ColorPainter, ColorStop, CompositeMode, Extend, GlyphKind};
pub use bytes::FontBytes;
pub use hint::{Fit, Zone, Zones};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct GlyphId(pub u16);

/// A font of a [`FontCollection`], plus how to draw its glyphs.
///
/// The low bits number the font. The top bits are flags that travel with
/// every glyph, so renderers need no extra data:
/// - [`FontId::SYSTEM`]: a system font (loaded on first use);
/// - [`FontId::BOLD`], [`FontId::OBLIQUE`]: make the face bolder or slanted
///   when drawing (the font has no such face);
/// - [`FontId::COLOR`]: this glyph is a colour glyph (drawn from the font's
///   colour tables, not as an outline in the text colour).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FontId(pub u32);

impl FontId {
    pub const SYSTEM: u32 = 1 << 31;
    pub const BOLD: u32 = 1 << 30;
    pub const OBLIQUE: u32 = 1 << 29;
    pub const COLOR: u32 = 1 << 28;
    const STYLE: u32 = Self::BOLD | Self::OBLIQUE | Self::COLOR;

    /// The font without the drawing flags.
    #[inline]
    pub fn face(self) -> FontId {
        FontId(self.0 & !Self::STYLE)
    }
    #[inline]
    pub fn with(self, flags: u32) -> FontId {
        FontId(self.0 | flags)
    }
    #[inline]
    pub fn is_color(self) -> bool {
        self.0 & Self::COLOR != 0
    }
    #[inline]
    pub fn synth_bold(self) -> bool {
        self.0 & Self::BOLD != 0
    }
    #[inline]
    pub fn synth_oblique(self) -> bool {
        self.0 & Self::OBLIQUE != 0
    }
}

/// How much bolder a synthetic bold face is, in em (the stroke grows by
/// this much in total).
pub const SYNTH_BOLD_EM: f32 = 1.0 / 28.0;
/// How far a synthetic oblique face leans: x moves by this times y.
pub const SYNTH_OBLIQUE_SKEW: f32 = 0.2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// Not a font file, or a required table is missing or truncated.
    Malformed(&'static str),
    /// Valid font, but a feature this crate does not handle yet (e.g. CFF outlines).
    Unsupported(&'static str),
    /// Collection index out of range.
    BadIndex,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FontMetrics {
    pub units_per_em: u16,
    /// Font units, positive up.
    pub ascender: f32,
    /// Font units, negative below the baseline.
    pub descender: f32,
    pub line_gap: f32,
}

/// Receives glyph outlines in font units, y up. Contours are closed with `close`.
pub trait OutlineSink {
    fn move_to(&mut self, x: f32, y: f32);
    fn line_to(&mut self, x: f32, y: f32);
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32);
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32);
    fn close(&mut self);
}

/// A parsed font face. Cheap to clone (shares the data).
///
/// All tables are located and validated once in [`Font::from_collection`]; the
/// GPOS kerning lookups are resolved at load time as well. Every later read is
/// bounds-checked, so malformed fonts yield empty results instead of panics.
///
/// Known limitations: CFF outlines are supported, but CFF2 (variable) fonts
/// and the old `endchar` accent composition ("seac") are not: [`Font::outline`]
/// returns `false` for them. Composite TrueType glyphs placed by point matching
/// (rather than x/y offsets) are drawn without their offset.
#[derive(Clone)]
pub struct Font {
    data: Arc<Vec<u8>>,
    info: Arc<font::FontInfo>,
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Font")
            .field("bytes", &self.data.len())
            .field("glyphs", &self.info.num_glyphs)
            .field("metrics", &self.info.metrics)
            .finish()
    }
}

impl Font {
    /// Parse a .ttf/.otf, or face 0 of a .ttc.
    pub fn from_bytes(data: Vec<u8>) -> Result<Font, FontError> {
        Self::from_collection(data, 0)
    }
    /// Parse face `index` of a .ttc (index 0 for plain fonts).
    pub fn from_collection(data: Vec<u8>, index: u32) -> Result<Font, FontError> {
        let info = font::parse(&data, index)?;
        Ok(Font { data: Arc::new(data), info: Arc::new(info) })
    }
    pub fn metrics(&self) -> FontMetrics {
        self.info.metrics
    }
    pub fn family_name(&self) -> Option<String> {
        font::family_name(self.info.name?.get(&self.data))
    }
    pub fn glyph_count(&self) -> u16 {
        self.info.num_glyphs
    }
    /// True for CFF-flavoured OpenType ('OTTO'). Outlines come from the `CFF `
    /// table as cubic curves. CFF2 (variable) outlines are not supported.
    pub fn is_cff(&self) -> bool {
        self.info.cff
    }
    /// `None` when the font has no glyph for `ch`.
    pub fn glyph_id(&self, ch: char) -> Option<GlyphId> {
        let cmap = self.info.cmap.as_ref()?;
        let g = font::cmap_lookup(&self.data, cmap, ch)?;
        if g < self.info.num_glyphs { Some(GlyphId(g)) } else { None }
    }
    /// Horizontal advance in font units.
    pub fn advance(&self, glyph: GlyphId) -> f32 {
        let info = &*self.info;
        if glyph.0 >= info.num_glyphs || info.num_hmetrics == 0 {
            return 0.0;
        }
        let i = glyph.0.min(info.num_hmetrics - 1) as usize;
        reader::u16_at(info.hmtx.get(&self.data), 4 * i).unwrap_or(0) as f32
    }
    /// Pair kerning adjustment in font units (0 when none).
    ///
    /// Uses GPOS PairPos lookups of the 'kern' feature when present, else the
    /// 'kern' table (format 0).
    pub fn kerning(&self, left: GlyphId, right: GlyphId) -> f32 {
        let info = &*self.info;
        if let Some(gpos) = info.gpos
            && !info.gpos_lookups.is_empty() {
                return kern::pair_adjust(gpos.get(&self.data), &info.gpos_lookups, left.0, right.0) as f32;
            }
        if let Some((pairs, n)) = info.kern_pairs {
            return font::kern_lookup(&self.data, pairs, n, left.0, right.0).unwrap_or(0) as f32;
        }
        0.0
    }
    /// Whether the font has any pair kerning data.
    pub fn has_kerning(&self) -> bool {
        !self.info.gpos_lookups.is_empty() || self.info.kern_pairs.is_some_and(|(_, n)| n > 0)
    }
    /// Emit the outline. Returns false for empty glyphs (space) or unsupported outlines.
    ///
    /// TrueType outlines use `line_to`/`quad_to`; CFF outlines use
    /// `line_to`/`cubic_to`. Every contour ends with `close`.
    pub fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool {
        if self.info.cff {
            return match &self.info.cff_outlines {
                Some((tab, cff)) => cff::outline(tab.get(&self.data), cff, glyph.0, sink),
                None => false,
            };
        }
        glyf::outline(&self.data, &self.info, glyph.0, sink)
    }
    /// Like [`Font::outline`], fitted to the pixel grid of one size: light
    /// hinting (only `y` moves) and wider stems. See [`Fit`]. The result
    /// is still in font units.
    pub fn outline_fitted(&self, glyph: GlyphId, fit: &Fit, sink: &mut dyn OutlineSink) -> bool {
        hint::outline_fitted(self, glyph, fit, sink)
    }
    /// Like [`Font::outline_fitted`], with the faces a font lacks made from
    /// this one: `bold` widens every stroke by [`SYNTH_BOLD_EM`], `oblique`
    /// leans the glyph by [`SYNTH_OBLIQUE_SKEW`]. Advances do not change.
    pub fn outline_styled(&self, glyph: GlyphId, fit: &Fit, bold: bool, oblique: bool, sink: &mut dyn OutlineSink) -> bool {
        let bold = if bold { SYNTH_BOLD_EM } else { 0.0 };
        if oblique {
            hint::outline_styled(self, glyph, fit, bold, &mut Lean(sink))
        } else {
            hint::outline_styled(self, glyph, fit, bold, sink)
        }
    }
    /// The heights that hinting aligns to. Measured from the outlines on
    /// first use, then kept.
    pub fn zones(&self) -> &Zones {
        self.info.zones.get_or_init(|| hint::find_zones(self))
    }
    /// Feature bits (`gsub::FEAT_*`) this font has substitution lookups for.
    pub(crate) fn gsub_features(&self) -> u8 {
        self.info.gsub.as_ref().map_or(0, |(_, g)| g.features())
    }
    /// Fast pre-check: can a substitution start at this glyph?
    #[inline]
    pub(crate) fn gsub_may_cover(&self, glyph: u16) -> bool {
        self.info.gsub.as_ref().is_some_and(|(_, g)| g.may_cover(glyph))
    }
    /// Apply the GSUB lookups of the features in `mask` to `buf` (glyph, char count).
    pub(crate) fn gsub_apply(&self, mask: u8, buf: &mut Vec<(u16, u16)>) {
        if let Some((tab, g)) = &self.info.gsub {
            let gdef = self.info.gdef.map_or(&[][..], |t| t.get(&self.data));
            g.apply(tab.get(&self.data), gdef, mask, buf);
        }
    }
    /// Number of components of a composite TrueType glyph (0 for simple or empty glyphs).
    pub fn component_count(&self, glyph: GlyphId) -> usize {
        if self.info.cff {
            return 0;
        }
        glyf::component_count(&self.data, &self.info, glyph.0)
    }
}

/// Leans an outline to the right (a synthetic oblique face).
struct Lean<'a>(&'a mut dyn OutlineSink);

impl OutlineSink for Lean<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x + SYNTH_OBLIQUE_SKEW * y, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x + SYNTH_OBLIQUE_SKEW * y, y)
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx + SYNTH_OBLIQUE_SKEW * cy, cy, x + SYNTH_OBLIQUE_SKEW * y, y)
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let k = SYNTH_OBLIQUE_SKEW;
        self.0.cubic_to(c1x + k * c1y, c1y, c2x + k * c2y, c2y, x + k * y, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

/// Fonts by id plus the fallback chain used for characters the primary font lacks.
#[derive(Clone, Default)]
pub struct FontCollection {
    fonts: Vec<Font>,
    fallbacks: Vec<FontId>,
}

impl FontCollection {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, font: Font) -> FontId {
        self.fonts.push(font);
        FontId(self.fonts.len() as u32 - 1)
    }
    /// The font of `id` (its drawing flags are ignored).
    #[inline]
    pub fn get(&self, id: FontId) -> Option<&Font> {
        self.fonts.get(id.face().0 as usize)
    }
    /// The outline of a glyph as `id` asks for it: fitted to the pixel grid
    /// (see [`Fit`]; `Fit::default()` for the plain outline), and bolder or
    /// slanted when `id` has [`FontId::BOLD`] or [`FontId::OBLIQUE`].
    pub fn outline(&self, id: FontId, glyph: GlyphId, fit: &Fit, sink: &mut dyn OutlineSink) -> bool {
        let Some(font) = self.get(id) else { return false };
        if id.0 & (FontId::BOLD | FontId::OBLIQUE) == 0 {
            return font.outline_fitted(glyph, fit, sink);
        }
        font.outline_styled(glyph, fit, id.synth_bold(), id.synth_oblique(), sink)
    }
    pub fn len(&self) -> usize {
        self.fonts.len()
    }
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }
    /// Fonts tried, in order, when a span's font has no glyph for a character.
    pub fn set_fallbacks(&mut self, chain: Vec<FontId>) {
        self.fallbacks = chain;
    }
    pub fn fallbacks(&self) -> &[FontId] {
        &self.fallbacks
    }
    /// Glyph for `ch`: `preferred` first, then the fallback chain, else the
    /// notdef glyph (0) of `preferred`.
    pub fn glyph_for(&self, ch: char, preferred: FontId) -> (FontId, GlyphId) {
        if let Some(g) = self.get(preferred).and_then(|f| f.glyph_id(ch)) {
            return (preferred, g);
        }
        for &id in &self.fallbacks {
            if id == preferred {
                continue;
            }
            if let Some(g) = self.get(id).and_then(|f| f.glyph_id(ch)) {
                return (id, g);
            }
        }
        (preferred, GlyphId(0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font: FontId,
    /// Pixels per em.
    pub size: f32,
    /// Multiplier of the font size (CSS unitless line-height). Default 1.2.
    pub line_height: f32,
    /// Extra pixels after every character.
    pub letter_spacing: f32,
    /// Passed through to glyphs untouched (straight 0xAARRGGBB).
    pub color: u32,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { font: FontId(0), size: 14.0, line_height: 1.2, letter_spacing: 0.0, color: 0xFF00_0000 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span<'a> {
    pub text: &'a str,
    pub style: TextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LayoutOptions {
    /// Wrap width in pixels; `None` = a single line per paragraph.
    pub max_width: Option<f32>,
    pub align: TextAlign,
    /// The width lines are aligned in when `max_width` is `None` (one-line
    /// text in a wider box). `None`: the widest line.
    pub align_width: Option<f32>,
}

/// OpenType features applied by [`layout_with_features`].
///
/// Build it from [`Features::default`] (all on) or [`Features::NONE`] and set
/// fields; new fields may be added later, so struct literals are not allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Features {
    /// Standard ligatures (`liga`), e.g. "fi".
    pub liga: bool,
    /// Contextual ligatures (`clig`).
    pub clig: bool,
    /// Required ligatures (`rlig`).
    pub rlig: bool,
}

impl Features {
    /// Every feature on (the default).
    pub const ALL: Features = Features { liga: true, clig: true, rlig: true };
    /// Every feature off: one glyph per character.
    pub const NONE: Features = Features { liga: false, clig: false, rlig: false };

    pub(crate) fn gsub_mask(&self) -> u8 {
        (if self.liga { gsub::FEAT_LIGA } else { 0 })
            | (if self.clig { gsub::FEAT_CLIG } else { 0 })
            | (if self.rlig { gsub::FEAT_RLIG } else { 0 })
    }
}

impl Default for Features {
    fn default() -> Self {
        Features::ALL
    }
}

/// Where an [`InlineBox`] sits on its line, up and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InlineAlign {
    /// The text baseline is this many pixels below the top of the box.
    /// The box's height puts its bottom edge on the baseline.
    Baseline(f32),
    /// The top of the box is at the top of the line.
    Top,
    /// The bottom of the box is at the bottom of the line.
    Bottom,
}

/// A box that flows in the text like a word (HTML `inline-block`). The
/// caller draws it; the layout only makes room and says where it goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlineBox {
    /// Byte offset in the concatenated span text: the box sits before the
    /// character there (`text_len` or more: after all text). It takes no bytes.
    pub offset: usize,
    pub width: f32,
    pub height: f32,
    pub align: InlineAlign,
}

/// Where an [`InlineBox`] ended up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlinePos {
    /// Top-left corner (pixels), like glyph positions.
    pub x: f32,
    pub y: f32,
    /// Index into [`TextLayout::lines`].
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    /// Font actually used (may be a fallback).
    pub font: FontId,
    pub glyph: GlyphId,
    /// Pen position in pixels; `y` is the baseline (y down).
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: u32,
    /// Byte offset of the source character in the concatenated span text.
    pub cluster: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineInfo {
    pub top: f32,
    pub baseline: f32,
    pub height: f32,
    /// Width without trailing whitespace.
    pub width: f32,
    /// Byte range [start, end) in the concatenated text.
    pub start: usize,
    pub end: usize,
    /// Glyph index range [glyph_start, glyph_end).
    pub glyph_start: usize,
    pub glyph_end: usize,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextLayout {
    pub glyphs: Vec<PositionedGlyph>,
    pub lines: Vec<LineInfo>,
    /// One entry per [`InlineBox`], in the same order.
    pub inlines: Vec<InlinePos>,
    /// Widest line (pixels).
    pub width: f32,
    /// Sum of line heights (pixels).
    pub height: f32,
    /// Byte length of the concatenated text.
    pub text_len: usize,
}

impl TextLayout {
    /// Byte offset of the caret position closest to (x, y).
    ///
    /// The line is chosen by `y` (clamped to the first/last line), then the caret
    /// boundary (glyph pen position) nearest to `x`, which is equivalent to
    /// splitting each glyph at the midpoint of its advance. Hard-broken and final
    /// lines can return their `end` (the offset of the line break, never past it);
    /// soft-wrapped lines return at most the start of their last unit, because
    /// their `end` offset belongs to the next line.
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        layout::hit_test(self, x, y)
    }
    /// Caret for byte offset `offset`: (x, line top, line height).
    ///
    /// Offsets inside a character or a base + combining-mark unit snap to the
    /// unit start; offsets past the text clamp to `text_len`. An offset equal to
    /// a soft-wrap boundary is placed at the start of the next line.
    pub fn caret(&self, offset: usize) -> (f32, f32, f32) {
        layout::caret(self, offset)
    }
}

/// Lay out styled spans. Spans are concatenated; `\n` forces a line break.
///
/// Each paragraph ends with one invisible zero-advance terminator glyph (the
/// space glyph) whose cluster is the line-break offset, or `text_len` for the
/// last paragraph; it marks the end-of-line caret position. Combining marks
/// share their base character's cluster. See the `layout` module docs.
///
/// Ligatures (`liga`, `clig`, `rlig`) are on; use [`layout_with_features`]
/// to turn them off.
pub fn layout(fonts: &FontCollection, spans: &[Span], options: &LayoutOptions) -> TextLayout {
    layout::layout(fonts, spans, &[], options, &Features::default())
}

/// Like [`layout`], with boxes in the text. `inlines` must be sorted by
/// `offset`. A box is as wide as a word of its width: lines wrap around it,
/// and a line grows to fit a tall box. Their places come back in
/// [`TextLayout::inlines`]. Carets and hit testing do not see the boxes.
pub fn layout_inline(fonts: &FontCollection, spans: &[Span], inlines: &[InlineBox], options: &LayoutOptions) -> TextLayout {
    layout::layout(fonts, spans, inlines, options, &Features::default())
}

/// Like [`layout`], with a choice of OpenType features.
///
/// A ligature glyph (say "ffi") has the cluster of its first character. Each
/// later character of the ligature gets an invisible zero-size glyph (the
/// space glyph) with its own cluster, placed at an even share of the
/// ligature's advance. So every character offset still has a caret position,
/// and `caret()` / `hit_test()` work inside ligatures. Ligatures never cross a
/// span, a line break opportunity, a space or a combining mark, and are not
/// formed when letter spacing is non-zero.
pub fn layout_with_features(
    fonts: &FontCollection,
    spans: &[Span],
    options: &LayoutOptions,
    features: &Features,
) -> TextLayout {
    layout::layout(fonts, spans, &[], options, features)
}
