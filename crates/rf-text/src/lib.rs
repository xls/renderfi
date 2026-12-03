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
//! - [`TextBuffer`]: the text of a field by paragraph, with styled runs
//!   ([`Attrs`]) for rich text; an edit costs about the size of the change.
//!
//! Rasterization is NOT done here: the renderer turns outlines from
//! [`Font::outline`] into paths (fatmap on the CPU, atlases for GPUs).
//!
//! Units: font methods return font units (y up). Layout output is in pixels,
//! y down, origin at the top-left of the layout box.

use std::sync::Arc;

pub use block::{BlockLine, Paragraph, TextBlock};
pub use buffer::{Attrs, Change, RichText, TextBuffer};

pub mod bidi;
mod bitmap;
mod block;
mod buffer;
mod bytes;
mod cff;
mod collection;
mod color;
mod colr;
mod font;
mod glyf;
pub mod grapheme;
mod gsub;
mod hint;
mod hyphen;
mod kern;
mod layout;
mod mark;
mod math;
mod provider;
mod reader;
mod seq;
mod var;
mod visual;
pub mod system;
pub mod words;

pub use color::{BitmapGlyph, Brush, ColorPainter, ColorStop, CompositeMode, Extend, GlyphKind};
pub use bytes::FontBytes;
pub use bidi::Direction;
pub use collection::{FaceDesc, FontCollection, quantize_weight, width_distance};

/// The CSS `font-stretch` percentage of an OS/2 width class (1 to 9; 5
/// is normal: 100).
pub fn width_percent(class: u8) -> f32 {
    [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0][class.clamp(1, 9) as usize - 1]
}
pub use hint::{Fit, Zone, Zones};
pub use math::{Math, MathConstant, MathCorner, MathPart};
pub use provider::{ClusterStyle, GlyphPixels, TextProvider};
pub use var::Axis;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct GlyphId(pub u16);

/// A font of a [`FontCollection`], plus how to draw its glyphs.
///
/// The low bits number the font. The top bits are flags that travel with
/// every glyph, so renderers need no extra data:
/// - [`FontId::SYSTEM`]: a system font (loaded on first use);
/// - [`FontId::BOLD`], [`FontId::OBLIQUE`]: make the face bolder or slanted
///   when drawing (the font has no such face);
/// - [`FontId::WEIGHT`]: draw the face at another weight (heavier or
///   lighter), in steps of [`WEIGHT_STEP`] (see [`FontId::synth_weight`]);
/// - [`FontId::COLOR`]: this glyph is a colour glyph (drawn from the font's
///   colour tables, not as an outline in the text colour).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FontId(pub u32);

impl FontId {
    pub const SYSTEM: u32 = 1 << 31;
    pub const BOLD: u32 = 1 << 30;
    pub const OBLIQUE: u32 = 1 << 29;
    pub const COLOR: u32 = 1 << 28;
    /// An instance of a variable font ([`FontCollection::instance`]).
    pub const INSTANCE: u32 = 1 << 27;
    /// Bits 20 to 26: how many [`WEIGHT_STEP`]s heavier (lighter, when
    /// negative) the face is drawn. 0: the weight of [`FontId::BOLD`].
    pub const WEIGHT: u32 = 0x7F << 20;
    pub(crate) const STYLE: u32 = Self::BOLD | Self::OBLIQUE | Self::COLOR | Self::WEIGHT;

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
        // (without colour glyphs no id is a colour one: the code that draws
        // them is left out; the web build always has it, for the glyphs the
        // browser draws: `FontCollection::set_cluster_fallback`)
        cfg!(any(feature = "color-emoji", target_arch = "wasm32")) && self.0 & Self::COLOR != 0
    }
    /// Drawn heavier than the face is ([`FontId::synth_weight`] above 0).
    #[inline]
    pub fn synth_bold(self) -> bool {
        self.0 & Self::BOLD != 0
    }
    /// How much heavier the face is drawn, in `font-weight` units (below 0:
    /// lighter). The steps of [`FontId::WEIGHT`]; without them 300 for
    /// [`FontId::BOLD`] (regular made bold) and 0 for none.
    #[inline]
    pub fn synth_weight(self) -> i32 {
        // (bits 20..26 as a signed number)
        let steps = ((self.0 << 5) as i32) >> 25;
        if steps != 0 {
            steps * WEIGHT_STEP
        } else if self.synth_bold() {
            300
        } else {
            0
        }
    }
    /// The face drawn `delta` `font-weight` units heavier (lighter below
    /// 0), rounded to [`WEIGHT_STEP`]s. Replaces the weight the id had.
    pub fn with_synth_weight(self, delta: i32) -> FontId {
        let steps = ((delta as f32 / WEIGHT_STEP as f32).round() as i32).clamp(-63, 63);
        let face = self.0 & !(Self::BOLD | Self::WEIGHT);
        FontId(match steps {
            0 => face,
            _ if steps * WEIGHT_STEP == 300 => face | Self::BOLD,
            _ => face | (((steps as u32) << 20) & Self::WEIGHT) | if steps > 0 { Self::BOLD } else { 0 },
        })
    }
    #[inline]
    pub fn synth_oblique(self) -> bool {
        self.0 & Self::OBLIQUE != 0
    }
}

/// How much bolder a synthetic bold face is, in em (the stroke grows by
/// this much in total): a face drawn 300 `font-weight` units heavier
/// (regular 400 made bold 700). Other weights grow in proportion. Tuned on
/// Noto Sans so that its regular face drawn as 700 has about as much ink
/// as its real bold face at 13 to 40 pixels (within 5%; a little more at
/// small sizes, a little less at big ones). Its stems grow more, from
/// 0.088 em to 0.151 em, but other strokes grow less than that.
pub const SYNTH_BOLD_EM: f32 = 1.0 / 20.0;
/// How much thinner a face drawn 300 `font-weight` units lighter is, in em
/// (regular 400 made thin 100, or bold 700 drawn lighter). Tuned the same
/// way, and so that the weights on both sides of a change of face (500
/// drawn from regular, 525 drawn from bold) keep getting darker.
/// Thinning slows down near [`SYNTH_THIN_MAX`].
pub const SYNTH_LIGHT_EM: f32 = 1.0 / 20.0;
/// Thinning takes away less than this part of the font's horizontal stems
/// (sideways; up and down it is [`SYNTH_Y_RATIO`] of that), so glyphs
/// never break apart.
pub const SYNTH_THIN_MAX: f32 = 0.8;
/// Horizontal strokes grow by this part of what vertical stems grow (real
/// bold faces make bars thicker by less than stems: Noto Sans 0.074 em to
/// 0.115 em, against 0.088 em to 0.151 em).
pub const SYNTH_Y_RATIO: f32 = 0.65;
/// The part of the stroke growth that the advance grows by, when the
/// family has no real face to take advances from (see
/// [`FontCollection::weight_partner`]). Noto Sans glyphs are 0.031 em
/// wider at 700 than at 400, and 0.039 em narrower at 100.
pub const SYNTH_ADVANCE_RATIO: f32 = 0.65;
/// Weights made by drawing are rounded to this many `font-weight` units.
/// Glyph caches keep one entry per step, so an animated weight makes a
/// few dozen entries per glyph, not one per frame.
pub const WEIGHT_STEP: i32 = 25;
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
    /// Where the font wants its underline: the top of the line, font units
    /// above the baseline (so mostly negative), and how thick it is.
    /// Thickness 0: the font does not say.
    pub underline_position: f32,
    pub underline_thickness: f32,
    /// The same for a line through the text (the top of the line).
    pub strikeout_position: f32,
    pub strikeout_thickness: f32,
    /// The height of the capital letters and of the small letters (font
    /// units, from OS/2). 0: the font does not say.
    pub cap_height: f32,
    pub x_height: f32,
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
    data: Arc<FontBytes>,
    info: Arc<font::FontInfo>,
    /// An instance of a variable font ([`Font::with_variations`]); `None`
    /// for the default instance.
    var: Option<Arc<Instance>>,
    /// A face made with [`Font::from_provider`]: the provider gives the
    /// glyphs, advances, shaping and outlines. Only read where a font file
    /// has no data of its own (no `cmap`, no `hmtx`).
    provider: Option<Arc<dyn TextProvider>>,
    /// `size-adjust` and the metric overrides of `@font-face`
    /// ([`Font::adjusted`]).
    adjust: FaceAdjust,
}

/// The `@font-face` descriptors that change the size and the metrics of a
/// face (CSS Fonts 5): `size-adjust` and `ascent-override`,
/// `descent-override`, `line-gap-override`.
///
/// `size` scales the glyph outlines, the advances and every metric of the
/// face: the face is drawn at the font size times `size`. An override is a
/// part of the used font size (0.9 for `90%`) and is scaled by `size` as
/// well. A line height that the author gives in px or as a number is not
/// scaled: it does not come from the font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceAdjust {
    /// `size-adjust` as a factor (1: the size of the font).
    pub size: f32,
    /// `ascent-override`, `descent-override`, `line-gap-override` as parts
    /// of the font size; `None`: the font's own (`normal`).
    pub ascent: Option<f32>,
    pub descent: Option<f32>,
    pub line_gap: Option<f32>,
}

impl FaceAdjust {
    /// No change: the font as it is.
    pub const NONE: FaceAdjust = FaceAdjust { size: 1.0, ascent: None, descent: None, line_gap: None };
}

impl Default for FaceAdjust {
    fn default() -> Self {
        FaceAdjust::NONE
    }
}

/// A place in the design space of a variable font.
struct Instance {
    /// Normalized coordinates, one per axis of `fvar`.
    coords: Vec<f32>,
    /// The axis values asked for (for [`Font::variations`]).
    settings: Vec<([u8; 4], f32)>,
    /// Hinting zones of this instance, measured on first use.
    zones: std::sync::OnceLock<Zones>,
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
        Self::from_font_bytes(data.into(), index)
    }
    /// Parse face `index` of bytes that may be a memory map
    /// ([`FontBytes::open`]): only the pages that are read get loaded.
    pub fn from_font_bytes(data: FontBytes, index: u32) -> Result<Font, FontError> {
        let info = font::parse(&data, index)?;
        Ok(Font { data: Arc::new(data), info: Arc::new(info), var: None, provider: None, adjust: FaceAdjust::NONE })
    }
    /// A face with no font data whose tables come from `provider`.
    pub(crate) fn with_provider(info: font::FontInfo, provider: Arc<dyn TextProvider>) -> Font {
        Font { data: Arc::new(FontBytes::from(Vec::new())), info: Arc::new(info), var: None, provider: Some(provider), adjust: FaceAdjust::NONE }
    }
    /// What kind of face this is: its weight, and whether it is italic or
    /// monospace (from the font's own tables).
    pub fn traits(&self) -> system::Want {
        let s = &self.info.style;
        system::Want { weight: s.weight, italic: s.italic, monospace: s.monospace, serif: false, emoji: false }
    }
    /// The width of the face as a CSS `font-stretch` percentage (50 to
    /// 200; 100 is normal), from its OS/2 width class.
    pub fn width(&self) -> f32 {
        width_percent(self.info.style.width as u8)
    }
    /// The metrics of the face, in font units. With a [`FaceAdjust`]
    /// ([`Font::adjusted`]) they are scaled by its size and the overrides
    /// take the place of the font's own.
    pub fn metrics(&self) -> FontMetrics {
        let m = self.info.metrics;
        if self.adjust == FaceAdjust::NONE {
            return m;
        }
        let a = self.adjust;
        let (s, em) = (a.size, m.units_per_em as f32);
        FontMetrics {
            units_per_em: m.units_per_em,
            ascender: a.ascent.map_or(m.ascender, |v| v * em) * s,
            descender: a.descent.map_or(m.descender, |v| -v * em) * s,
            line_gap: a.line_gap.map_or(m.line_gap, |v| v * em) * s,
            underline_position: m.underline_position * s,
            underline_thickness: m.underline_thickness * s,
            strikeout_position: m.strikeout_position * s,
            strikeout_thickness: m.strikeout_thickness * s,
            cap_height: m.cap_height * s,
            x_height: m.x_height * s,
        }
    }
    /// This face with the `@font-face` `size-adjust` and metric overrides
    /// of `adjust`. The outlines and the advances that the font gives stay
    /// as they are: text layout scales them by [`Font::size_adjust`] (the
    /// glyphs are placed and drawn at the font size times that).
    pub fn adjusted(&self, adjust: FaceAdjust) -> Font {
        let size = if adjust.size.is_finite() && adjust.size > 0.0 { adjust.size } else { 1.0 };
        Font { adjust: FaceAdjust { size, ..adjust }, ..self.clone() }
    }
    /// The `size-adjust` of the face (1: none).
    #[inline]
    pub fn size_adjust(&self) -> f32 {
        self.adjust.size
    }
    pub fn family_name(&self) -> Option<String> {
        font::family_name(self.info.name?.get(&self.data))
    }
    pub fn glyph_count(&self) -> u16 {
        self.info.num_glyphs
    }
    /// For memory reports: the font's bytes on the heap and mapped from its
    /// file (see [`FontBytes::memory`]).
    pub fn memory(&self) -> (usize, usize) {
        self.data.memory()
    }
    /// True for CFF-flavoured OpenType ('OTTO'). Outlines come from the `CFF `
    /// table as cubic curves. CFF2 (variable) outlines are not supported.
    pub fn is_cff(&self) -> bool {
        self.info.cff
    }
    /// `None` when the font has no glyph for `ch`.
    pub fn glyph_id(&self, ch: char) -> Option<GlyphId> {
        let Some(cmap) = self.info.cmap.as_ref() else { return self.provider.as_ref()?.glyph(ch) };
        let g = font::cmap_lookup(&self.data, cmap, ch)?;
        if g < self.info.num_glyphs { Some(GlyphId(g)) } else { None }
    }
    /// Horizontal advance in font units.
    pub fn advance(&self, glyph: GlyphId) -> f32 {
        let info = &*self.info;
        if glyph.0 >= info.num_glyphs || info.num_hmetrics == 0 {
            return self.provider.as_ref().map_or(0.0, |p| p.advance(glyph));
        }
        let i = glyph.0.min(info.num_hmetrics - 1) as usize;
        let base = reader::u16_at(info.hmtx.get(&self.data), 4 * i).unwrap_or(0) as f32;
        match &self.var {
            None => base,
            Some(v) => {
                // (damaged variation data: the default advance, not garbage;
                // no real font goes below 0 or past 4 em or 4 times the
                // default)
                let moved = base + self.advance_delta(glyph, &v.coords);
                let most = 4.0 * base.max(info.metrics.units_per_em as f32);
                if moved.is_finite() && (0.0..=most).contains(&moved) { moved } else { base }
            }
        }
    }

    /// How much the advance of `glyph` changes in a variable instance:
    /// from `HVAR`, else from the phantom points of `gvar`.
    fn advance_delta(&self, glyph: GlyphId, coords: &[f32]) -> f32 {
        let info = &*self.info;
        if let Some(hvar) = info.var.hvar
            && let Some(d) = var::advance_delta(hvar.get(&self.data), glyph.0, coords)
        {
            return d;
        }
        glyf::phantom_advance_delta(&self.data, info, glyph.0, coords).unwrap_or(0.0)
    }

    /// The axes of a variable font (`wght`, `wdth`, `slnt`, `ital`, `opsz`,
    /// ...); empty for other fonts. CFF2 (variable CFF) fonts have none here.
    pub fn axes(&self) -> &[Axis] {
        &self.info.var.axes
    }

    /// Does the font have the axis `tag` (like `*b"wght"`)?
    pub fn has_axis(&self, tag: [u8; 4]) -> bool {
        self.info.var.axes.iter().any(|a| a.tag == tag)
    }

    /// This font at a place of its design space: `settings` are axis values
    /// in the axis' own units (`wght` 100 to 900, `wdth` in percent, `slnt`
    /// in degrees, `opsz` in points), as CSS `font-variation-settings`
    /// writes them. Values are clamped to each axis' range; axes not named
    /// keep their default. Outlines and advances follow; the other tables
    /// (kerning, metrics) stay those of the default instance. For a font
    /// without axes the result is the same font.
    pub fn with_variations(&self, settings: &[([u8; 4], f32)]) -> Font {
        let t = &self.info.var;
        if t.axes.is_empty() {
            return self.clone();
        }
        let coords = var::normalize(&self.data, t, settings);
        if coords.iter().all(|&c| c == 0.0) {
            return Font { var: None, ..self.clone() };
        }
        let settings = settings.iter().filter(|s| t.axes.iter().any(|a| a.tag == s.0)).copied().collect();
        Font { var: Some(Arc::new(Instance { coords, settings, zones: Default::default() })), ..self.clone() }
    }

    /// The axis values of this instance ([`Font::with_variations`]).
    pub fn variations(&self) -> &[([u8; 4], f32)] {
        self.var.as_ref().map_or(&[], |v| &v.settings)
    }

    /// The normalized coordinates of this instance (`None`: the default one).
    pub(crate) fn coords(&self) -> Option<&[f32]> {
        self.var.as_ref().map(|v| v.coords.as_slice())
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
        self.provider.as_ref().map_or(0.0, |p| p.kerning(left, right))
    }
    /// Whether the font has any pair kerning data.
    pub fn has_kerning(&self) -> bool {
        !self.info.gpos_lookups.is_empty() || self.info.kern_pairs.is_some_and(|(_, n)| n > 0) || self.provider.as_ref().is_some_and(|p| p.has_kerning())
    }
    /// Emit the outline. Returns false for empty glyphs (space) or unsupported outlines.
    ///
    /// TrueType outlines use `line_to`/`quad_to`; CFF outlines use
    /// `line_to`/`cubic_to`. Every contour ends with `close`.
    pub fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool {
        if let Some(p) = &self.provider {
            return p.outline(glyph, sink);
        }
        if self.info.cff {
            return match &self.info.cff_outlines {
                Some((tab, cff)) => cff::outline(tab.get(&self.data), cff, glyph.0, sink),
                None => false,
            };
        }
        glyf::outline(&self.data, &self.info, glyph.0, self.coords(), sink)
    }
    /// Like [`Font::outline`], fitted to the pixel grid of one size: light
    /// hinting (only `y` moves) and wider stems. See [`Fit`]. The result
    /// is still in font units.
    pub fn outline_fitted(&self, glyph: GlyphId, fit: &Fit, sink: &mut dyn OutlineSink) -> bool {
        hint::outline_fitted(self, glyph, fit, sink)
    }
    /// Like [`Font::outline_fitted`], with the faces a font lacks made from
    /// this one: `weight` (in `font-weight` units, see
    /// [`FontId::synth_weight`]) makes every stroke wider or thinner (see
    /// [`Font::synth_stroke`]), `oblique` leans the glyph by
    /// [`SYNTH_OBLIQUE_SKEW`]. When the advance grows
    /// ([`Font::synth_advance`]) the glyph moves right by half of that, so
    /// it stays in the middle of its advance.
    pub fn outline_styled(&self, glyph: GlyphId, fit: &Fit, weight: i32, oblique: bool, sink: &mut dyn OutlineSink) -> bool {
        let stroke = self.synth_stroke(weight);
        let shift = self.synth_advance(weight) * 0.5;
        if oblique {
            hint::outline_styled(self, glyph, fit, stroke, shift, &mut Lean(sink))
        } else {
            hint::outline_styled(self, glyph, fit, stroke, shift, sink)
        }
    }
    /// The outline of `glyph` at a weight between this face and `other`,
    /// a face of the same family: `t` of the way (0 to 1) to the glyph
    /// `theirs` of `other`. Both faces are fitted to the pixel grid as
    /// `fit` says, then every point moves on a straight line from one to
    /// the other, so the shape changes evenly from face to face and is
    /// each face at its own weight. `oblique` leans the result. The
    /// result is in this font's units.
    ///
    /// Two faces that do not draw the glyph with the same contours and
    /// points cannot blend point by point. Then the glyph is made from
    /// this face, with as much ink and the width it has between the two
    /// faces. False, with nothing sent to `sink`, when a glyph has no
    /// outline (then [`Font::outline_styled`] makes the weight from one
    /// face).
    #[allow(clippy::too_many_arguments)]
    pub fn outline_between(&self, glyph: GlyphId, other: &Font, theirs: GlyphId, t: f32, fit: &Fit, oblique: bool, sink: &mut dyn OutlineSink) -> bool {
        if oblique { hint::outline_between(self, glyph, other, theirs, t, fit, &mut Lean(sink)) } else { hint::outline_between(self, glyph, other, theirs, t, fit, sink) }
    }
    /// How much wider every stroke gets, in em, when the face is drawn
    /// `weight` `font-weight` units heavier (below 0: lighter, and the
    /// result is below 0). Linear in `weight`: [`SYNTH_BOLD_EM`] per 300
    /// heavier and [`SYNTH_LIGHT_EM`] per 300 lighter, so the size of the
    /// text scales it. Thinning slows down as it nears [`SYNTH_THIN_MAX`]
    /// of the font's stems and never gets there, so glyphs never break
    /// apart and every lighter step is still a little thinner.
    pub fn synth_stroke(&self, weight: i32) -> f32 {
        if weight >= 0 {
            return weight as f32 * (SYNTH_BOLD_EM / 300.0);
        }
        let upem = self.metrics().units_per_em.max(1) as f32;
        // (stems that are not known: a usual regular stem)
        let stem = match self.zones().stem {
            s if s > 0.0 => s / upem,
            _ => 0.07,
        };
        // (tanh: the same as the straight line for small amounts, and
        // never past the limit)
        let limit = SYNTH_THIN_MAX * stem;
        limit * (weight as f32 * (SYNTH_LIGHT_EM / 300.0) / limit).tanh()
    }
    /// How much the advance of every glyph grows, in em, when the face is
    /// drawn `weight` units heavier (see [`Font::synth_stroke`]): by
    /// [`SYNTH_ADVANCE_RATIO`] of its strokes, as in real bold faces. 0
    /// for a monospace font (its columns stay).
    pub fn synth_advance(&self, weight: i32) -> f32 {
        if weight == 0 || self.info.style.monospace {
            return 0.0;
        }
        self.synth_stroke(weight) * SYNTH_ADVANCE_RATIO
    }
    /// The heights that hinting aligns to. Measured from the outlines on
    /// first use, then kept.
    pub fn zones(&self) -> &Zones {
        if let Some(v) = &self.var {
            return v.zones.get_or_init(|| hint::find_zones(self));
        }
        self.info.zones.get_or_init(|| hint::find_zones(self))
    }
    /// The font's `MATH` table: `None` for a font that is not a math font.
    pub fn math(&self) -> Option<Math<'_>> {
        Math::new(self.info.math?.get(&self.data))
    }
    /// Feature bits (`gsub::FEAT_*`) this font has substitution lookups for.
    /// A provider that shapes runs counts as every feature.
    pub(crate) fn gsub_features(&self) -> u8 {
        match &self.info.gsub {
            Some((_, g)) => g.features(),
            None if self.provider.as_ref().is_some_and(|p| p.shapes()) => u8::MAX,
            None => 0,
        }
    }
    /// Fast pre-check: can a substitution start at this glyph?
    #[inline]
    pub(crate) fn gsub_may_cover(&self, glyph: u16) -> bool {
        match &self.info.gsub {
            Some((_, g)) => g.may_cover(glyph),
            None => self.provider.as_ref().is_some_and(|p| p.shapes()),
        }
    }
    /// Apply the GSUB lookups of the features in `mask` to `buf` (glyph,
    /// char count); a provider shapes the run its own way.
    pub(crate) fn gsub_apply(&self, mask: u8, buf: &mut Vec<(u16, u16)>) {
        if let Some((tab, g)) = &self.info.gsub {
            let gdef = self.info.gdef.map_or(&[][..], |t| t.get(&self.data));
            g.apply(tab.get(&self.data), gdef, mask, buf);
        } else if let Some(p) = self.provider.as_ref().filter(|p| p.shapes()) {
            let chars: usize = buf.iter().map(|g| (g.1 & !gsub::IGNORABLE) as usize).sum();
            p.shape(buf);
            // a provider that loses characters would shift every caret after the run
            if buf.iter().map(|g| (g.1 & !gsub::IGNORABLE) as usize).sum::<usize>() != chars {
                buf.clear();
            }
        }
    }
    /// Whether the font has GSUB lookups for one of the other features of
    /// `extra` (see [`Features::extra`]).
    pub(crate) fn gsub_has_extra(&self, extra: &[([u8; 4], u16)]) -> bool {
        self.info.gsub.as_ref().is_some_and(|(_, g)| g.has_extra(extra))
    }
    /// [`Font::gsub_apply`] with the other features `extra` too.
    pub(crate) fn gsub_apply_extra(&self, mask: u8, extra: &[([u8; 4], u16)], buf: &mut Vec<(u16, u16)>) {
        match &self.info.gsub {
            Some((tab, g)) => g.apply_extra(tab.get(&self.data), self.info.gdef.map_or(&[][..], |t| t.get(&self.data)), mask, extra, buf),
            None => self.gsub_apply(mask, buf),
        }
    }
    /// The glyph of `glyph` in an Arabic joining form (`gsub::FEAT_ISOL`,
    /// `FEAT_INIT`, `FEAT_MEDI` or `FEAT_FINA`).
    pub(crate) fn gsub_form(&self, feature: u8, glyph: u16) -> u16 {
        match &self.info.gsub {
            Some((tab, g)) => g.form(tab.get(&self.data), self.info.gdef.map_or(&[][..], |t| t.get(&self.data)), feature, glyph),
            None => glyph,
        }
    }
    /// The form of `glyph` that the single substitutions of a feature of
    /// [`gsub::SINGLE_FEATURES`] give (tabular digits, a capital form);
    /// `None` when the font has none for it.
    pub(crate) fn gsub_single(&self, feature: usize, glyph: u16) -> Option<u16> {
        let (tab, g) = self.info.gsub.as_ref()?;
        g.single(tab.get(&self.data), feature, glyph)
    }
    /// Whether the font has the feature `feature` of [`gsub::SINGLE_FEATURES`].
    pub(crate) fn has_gsub_single(&self, feature: usize) -> bool {
        self.info.gsub.as_ref().is_some_and(|(_, g)| g.has_single(feature))
    }
    /// Whether the font has the OpenType feature `tag` among the ones that
    /// change single glyphs (`tnum`, `smcp`, `c2sc`, `pcap`, `c2pc`,
    /// `unic`, `titl`).
    pub fn has_feature(&self, tag: [u8; 4]) -> bool {
        gsub::SINGLE_FEATURES.iter().position(|t| *t == tag).is_some_and(|k| self.has_gsub_single(k))
    }
    /// Whether the font places marks on other glyphs (GPOS `mark`, `mkmk`).
    pub(crate) fn has_marks(&self) -> bool {
        !self.info.marks.is_empty()
    }
    /// How far to move `mark` from the origin of `under`, in font units, y
    /// up, so that it sits where the font wants it (see [`mark::On`]).
    pub(crate) fn mark_attach(&self, under: GlyphId, mark: GlyphId, on: mark::On) -> Option<(i32, i32)> {
        self.info.marks.attach(self.info.gpos?.get(&self.data), under.0, mark.0, on)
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font: FontId,
    /// Pixels per em.
    pub size: f32,
    /// Multiplier of the font size (CSS unitless line-height). Default 1.2.
    /// 0 or less: `line-height: normal`, the height the font asks for: its
    /// ascent, descent and line gap, each rounded to whole pixels (as in
    /// browsers).
    pub line_height: f32,
    /// Extra pixels after every character.
    pub letter_spacing: f32,
    /// Passed through to glyphs untouched (straight 0xAARRGGBB).
    pub color: u32,
    /// Pixels the text is raised above the baseline of its line (negative:
    /// lowered): CSS `vertical-align: super`, `sub` or a length on a span.
    pub rise: f32,
    /// Digits of one width, so numbers line up in columns (CSS
    /// `font-variant-numeric: tabular-nums`): the font's tabular digits
    /// (`tnum`). A font without them keeps its digits, as in browsers.
    pub tabular: bool,
    /// Extra pixels after every space (CSS `word-spacing`).
    pub word_spacing: f32,
    /// Capital forms (CSS `font-variant-caps`).
    pub caps: Caps,
    /// Pair kerning between the glyphs (CSS `font-kerning`; `none` is
    /// false). Default true.
    pub kerning: bool,
    /// Small capitals the font lacks are not made from the capitals (CSS
    /// `font-synthesis-small-caps: none`): the letters stay as they are.
    pub no_caps_synthesis: bool,
    /// CSS `vertical-align: top` on a span: the top of its line (its
    /// line height, around its letters) is at the top of the line it is
    /// on, not on the baseline. It makes that line as high as its line
    /// at least, and does not move the baseline.
    pub line_top: bool,
    /// The CSS `font-family` list `font` was found in
    /// ([`FontCollection::family`]): a character that `font` lacks is
    /// looked for in the families after it, in order, before the
    /// collection's fallback fonts. Default: none.
    pub family: FamilyList,
}

/// A CSS `font-family` list and the weight and slant it was matched for
/// ([`FontCollection::family`]): the key the caller gave the list. Key 0:
/// no list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FamilyList {
    pub key: u32,
    pub weight: u16,
    pub italic: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { font: FontId(0), size: 14.0, line_height: 1.2, letter_spacing: 0.0, color: 0xFF00_0000, rise: 0.0, tabular: false, word_spacing: 0.0, caps: Caps::Normal, kerning: true, no_caps_synthesis: false, line_top: false, family: FamilyList { key: 0, weight: 0, italic: false } }
    }
}

/// CSS `font-variant-caps`: which capital forms the letters take. The
/// font's OpenType forms are used when it has them. A font without small
/// capitals gets them made, as browsers do: the capital letter at
/// [`SMALL_CAPS_SCALE`] of the size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Caps {
    #[default]
    Normal,
    /// Small letters as small capitals (`smcp`).
    SmallCaps,
    /// All letters as small capitals (`c2sc` and `smcp`).
    AllSmallCaps,
    /// Small letters as petite capitals (`pcap`); without them small
    /// capitals.
    PetiteCaps,
    /// All letters as petite capitals (`c2pc` and `pcap`); without them
    /// small capitals.
    AllPetiteCaps,
    /// Capital and small letters of one height (`unic`); without it the
    /// capital letters are made small.
    Unicase,
    /// Capitals for titles (`titl`); without them the usual capitals.
    TitlingCaps,
}

/// The size of a capital letter made small (a font without small capitals),
/// as a share of the font size.
pub const SMALL_CAPS_SCALE: f32 = 0.7;

/// CSS `tab-size`: how far apart the tab stops are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabSize {
    /// That many spaces (the advance of the space, with letter and word
    /// spacing). CSS's default is 8.
    Spaces(f32),
    /// That many pixels.
    Px(f32),
}

impl Default for TabSize {
    fn default() -> Self {
        TabSize::Spaces(8.0)
    }
}

/// CSS `line-break`: the rules for line breaks in Chinese and Japanese text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineBreak {
    /// The usual rules (`auto`, `normal`).
    #[default]
    Normal,
    /// A line may also start with an iteration mark (々 ゝ ゞ ヽ ヾ 〻)
    /// or a CJK hyphen (‐ – 〜 ゠).
    Loose,
    /// No line starts with a small kana (ぁ ァ っ ...), the prolonged
    /// sound mark ー or an iteration mark.
    Strict,
    /// A line may break between any two characters, also before
    /// punctuation (the space stays at the end of the line).
    Anywhere,
}

/// CSS `text-box-trim` and `text-box-edge`: the space cut above the first
/// line and below the last line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TextBoxTrim {
    /// Cut above the first line, down to `over`.
    pub start: bool,
    /// Cut below the last line, up to the descent of the font, or to the
    /// baseline with `alphabetic`.
    pub end: bool,
    pub over: TrimOver,
    pub alphabetic: bool,
}

/// The edge above the first line that [`TextBoxTrim`] cuts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TrimOver {
    /// The ascent of the font.
    #[default]
    Text,
    /// The height of the capital letters.
    Cap,
    /// The height of the small letters (x-height).
    Ex,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span<'a> {
    pub text: &'a str,
    pub style: TextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// The side a paragraph starts at: left, or right for a right-to-left
    /// paragraph.
    #[default]
    Start,
    Center,
    /// The side a paragraph ends at.
    End,
    Left,
    Right,
    /// Lines that wrapped fill the width: the room left is shared by the
    /// spaces. The last line of a paragraph starts at the start side.
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LayoutOptions {
    /// Wrap width in pixels; `None` = a single line per paragraph.
    pub max_width: Option<f32>,
    pub align: TextAlign,
    /// The width lines are aligned in: one-line text in a wider box, or
    /// lines wrapped narrower than their box (`text-wrap: balance`).
    /// `None`: `max_width`, else the widest line.
    pub align_width: Option<f32>,
    /// The direction of the paragraphs (CSS `direction`).
    /// [`Direction::Auto`] takes it from the first strong character of each
    /// paragraph (CSS `unicode-bidi: plaintext`).
    pub direction: Direction,
    /// Every character runs in the paragraph direction, whatever it is
    /// (CSS `unicode-bidi: bidi-override`).
    pub bidi_override: bool,
    /// Pixels the first line starts further in (CSS `text-indent`). Text
    /// with right-to-left parts ignores it.
    pub indent: f32,
    /// Where lines may break besides the usual places.
    pub word_break: WordBreak,
    /// A word that is wider than the line is never cut: it sticks out
    /// (CSS `overflow-wrap: normal`). Default: it is cut where the line ends.
    pub keep_words: bool,
    /// Spaces at the end of a line take room and go to the next line
    /// instead of hanging out (CSS `white-space: break-spaces`).
    pub break_spaces: bool,
    /// Spaces at the end of a line take room instead of hanging out of it
    /// (CSS `white-space: pre`: the marker `1. ` of a list item keeps the
    /// room of its space).
    pub keep_end_spaces: bool,
    /// A soft hyphen (U+00AD) is no place to break (CSS `hyphens: none`).
    /// By default a line may break there, and then shows a hyphen.
    pub no_hyphens: bool,
    /// A line may also break inside a word where the English hyphenation
    /// patterns allow it, and then shows a hyphen (CSS `hyphens: auto`).
    /// Needs the Cargo feature `hyphenation`; text with right-to-left
    /// parts is not hyphenated.
    pub hyphenate: bool,
    /// The characters a line that breaks inside a word ends with (CSS
    /// `hyphenate-character`); `'\0'` ends the list. All `'\0'`: a hyphen.
    pub hyphen: [char; 4],
    /// The line breaking rules for Chinese and Japanese (CSS `line-break`).
    pub line_break: LineBreak,
    /// How the last line of a paragraph is aligned (CSS `text-align-last`).
    /// `None`: like `align`, but `Start` for `Justify`.
    pub align_last: Option<TextAlign>,
    /// The last line of a paragraph is not one word alone when the line
    /// before can give it a word (CSS `text-wrap-style: pretty`).
    pub pretty: bool,
    /// Space cut above the first and below the last line (CSS `text-box`).
    pub trim: TextBoxTrim,
    /// How far apart the tab stops are (CSS `tab-size`). A tab goes on to
    /// the next stop, counted from the start of the line box. In lines
    /// with right-to-left parts a tab is one tab size wide.
    pub tab_size: TabSize,
    /// The paragraph's own font and line height (CSS's strut): each line
    /// with text on its baseline is at least as high as a line of text in
    /// this style, on the same baseline, though all its text is in spans
    /// with a smaller font or line height. A line of boxes only takes the
    /// height of the text around each box (see [`InlineAlign::Baseline`]).
    /// `None`: the line is as high as what is on it.
    pub strut: Option<TextStyle>,
}

impl LayoutOptions {
    /// How the last line of a paragraph is aligned: `align_last`, else
    /// `align` (`Start` for `Justify`).
    pub fn last_align(&self) -> TextAlign {
        self.align_last.unwrap_or(if self.align == TextAlign::Justify { TextAlign::Start } else { self.align })
    }
}

/// CSS `word-break`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WordBreak {
    #[default]
    Normal,
    /// A line may break between any two characters.
    BreakAll,
    /// No breaks between Chinese, Japanese and Korean characters.
    KeepAll,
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
    /// Other OpenType features of the font's GSUB (`onum`, `frac`, `ss01`,
    /// `swsh`, `dlig`, `calt`, ...) with their values: 0 off, 1 on, a
    /// higher number picks an alternate.
    pub extra: FeatureList,
}

/// OpenType features by tag, with a value each (see [`Features::extra`]).
/// Holds up to [`FeatureList::MAX`]; more are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FeatureList {
    list: [([u8; 4], u16); FeatureList::MAX],
    len: u8,
}

impl FeatureList {
    /// The most features a list holds.
    pub const MAX: usize = 16;
    pub const EMPTY: FeatureList = FeatureList { list: [([0; 4], 0); FeatureList::MAX], len: 0 };

    /// Set feature `tag` to `value` (a later value for a tag wins).
    pub fn set(&mut self, tag: [u8; 4], value: u16) {
        if let Some(e) = self.list[..self.len as usize].iter_mut().find(|e| e.0 == tag) {
            e.1 = value;
        } else if (self.len as usize) < Self::MAX {
            self.list[self.len as usize] = (tag, value);
            self.len += 1;
        }
    }

    /// The features, in the order they were set.
    pub fn as_slice(&self) -> &[([u8; 4], u16)] {
        &self.list[..self.len as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Features {
    /// Every feature on (the default).
    pub const ALL: Features = Features { liga: true, clig: true, rlig: true, extra: FeatureList::EMPTY };
    /// Every feature off: one glyph per character.
    pub const NONE: Features = Features { liga: false, clig: false, rlig: false, extra: FeatureList::EMPTY };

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
    /// The middle of the box is at the middle of the line (an item of a
    /// flex row with `align-items: center`).
    Middle,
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
    /// How lines break around the box.
    pub kind: InlineKind,
}

/// How a line may break around an [`InlineBox`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineKind {
    /// Room with no place to break of its own, that goes with the text
    /// after it: the margin, border and padding at the start of an inline
    /// span, a box out of the flow.
    #[default]
    Lead,
    /// Room with no place to break of its own, that goes with the text
    /// before it: the margin, border and padding at the end of an inline
    /// span.
    Trail,
    /// An atomic inline (an `inline-block`, an `inline-flex` box, an
    /// image): a line may break before it and after it, also with no space
    /// there, as at U+FFFC in UAX #14 (CSS Text 3, 5.1). Not next to
    /// characters that never start or end a line: a line does not break
    /// before a `,` `.` `)` `-` `"` or a no-break space after the box, or
    /// after a `(` `"` or a no-break space before it. Text that does not
    /// wrap (no width to break at) stays one line.
    Atomic,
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
    /// Left edge of the text of the line, without trailing whitespace
    /// (0 unless the line is centered or aligned to the right).
    pub x: f32,
    /// The line belongs to a right-to-left paragraph: it starts at its
    /// right edge.
    pub rtl: bool,
}

impl LineInfo {
    /// The x where the line's text starts: its left edge, or its right
    /// edge in a right-to-left paragraph.
    #[inline]
    pub fn start_x(&self) -> f32 {
        if self.rtl { self.x + self.width } else { self.x }
    }
    /// The x where the line's text ends (trailing whitespace hangs past it).
    #[inline]
    pub fn end_x(&self) -> f32 {
        if self.rtl { self.x } else { self.x + self.width }
    }
}

/// A piece of a line with one direction: its glyphs are next to each other
/// on screen. Layouts of mixed-direction text list the runs of every line
/// from left to right (see [`TextLayout::runs`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BidiRun {
    /// Index into [`TextLayout::lines`].
    pub line: usize,
    /// Glyph index range [glyph_start, glyph_end), from left to right. In a
    /// right-to-left run the clusters go down.
    pub glyph_start: usize,
    pub glyph_end: usize,
    /// Byte range [start, end) in the concatenated text. The run with the
    /// end of the paragraph has `usize::MAX` as its end.
    pub start: usize,
    pub end: usize,
    /// The embedding level (UAX #9): odd is right to left.
    pub level: u8,
    /// Left edge and width (pixels).
    pub x: f32,
    pub width: f32,
}

impl BidiRun {
    #[inline]
    pub fn is_rtl(&self) -> bool {
        self.level & 1 == 1
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextLayout {
    pub glyphs: Vec<PositionedGlyph>,
    pub lines: Vec<LineInfo>,
    /// The runs of every line, from left to right, line after line. Empty
    /// for text that is all left to right: then the glyphs of a line are
    /// in text order, and nothing here is paid for.
    pub runs: Vec<BidiRun>,
    /// One entry per [`InlineBox`], in the same order.
    pub inlines: Vec<InlinePos>,
    /// Widest line (pixels).
    pub width: f32,
    /// Sum of line heights (pixels).
    pub height: f32,
    /// Byte length of the concatenated text.
    pub text_len: usize,
    /// The pieces of a text broken across columns, after the first (see
    /// [`TextLayout::fragmented`]). Empty for most text.
    pub pieces: Vec<TextPiece>,
    /// The layout before a line clamp cut it ([`TextLayout::clamped`]): the
    /// lines past the clamp are in it at their places, so the boxes of the
    /// pieces on them have their real size. `None` for most text.
    pub unclamped: Option<std::sync::Arc<TextLayout>>,
}

/// The lines from `line` on (up to the next piece) of a text broken
/// across columns, moved by (`dx`, `dy`) from where they were laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextPiece {
    pub line: usize,
    pub dx: f32,
    pub dy: f32,
}

impl TextLayout {
    /// The bytes the layout holds outside itself: glyphs, lines, runs.
    pub fn heap_bytes(&self) -> usize {
        fn bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * size_of::<T>()
        }
        bytes(&self.glyphs) + bytes(&self.lines) + bytes(&self.runs) + bytes(&self.inlines) + bytes(&self.pieces) + self.unclamped.as_ref().map_or(0, |u| size_of::<TextLayout>() + u.heap_bytes())
    }

    /// This layout with its lines from each piece's `line` on moved by the
    /// piece's offset (`pieces` sorted by `line`): the lines of one text in
    /// several columns. Glyphs, runs, boxes, carets and selections follow;
    /// hit tests pick the piece by `x` first ([`TextLayout::line_at`]).
    pub fn fragmented(&self, pieces: &[TextPiece]) -> TextLayout {
        let mut out = self.clone();
        for (i, p) in pieces.iter().enumerate() {
            let end = pieces.get(i + 1).map_or(out.lines.len(), |n| n.line).min(out.lines.len());
            // (a piece past the last line moves nothing)
            let lines = p.line.min(end)..end;
            for ln in &mut out.lines[lines.clone()] {
                (ln.top, ln.baseline, ln.x) = (ln.top + p.dy, ln.baseline + p.dy, ln.x + p.dx);
                for g in out.glyphs.get_mut(ln.glyph_start..ln.glyph_end).unwrap_or(&mut []) {
                    (g.x, g.y) = (g.x + p.dx, g.y + p.dy);
                }
            }
            out.runs.iter_mut().filter(|r| lines.contains(&r.line)).for_each(|r| r.x += p.dx);
            for b in out.inlines.iter_mut().filter(|b| lines.contains(&b.line)) {
                (b.x, b.y) = (b.x + p.dx, b.y + p.dy);
            }
        }
        out.pieces = pieces.to_vec();
        out
    }

    /// The line nearest to (x, y) (`lines` must not be empty). For a text
    /// in pieces ([`TextLayout::fragmented`]) the piece nearest to `x` is
    /// taken first, then its line at `y`.
    pub fn line_at(&self, x: f32, y: f32) -> usize {
        let at_y = |lines: &[LineInfo]| lines.partition_point(|ln| ln.top + ln.height <= y).min(lines.len() - 1);
        if self.pieces.is_empty() {
            return at_y(&self.lines);
        }
        let starts = std::iter::once(0).chain(self.pieces.iter().map(|p| p.line.min(self.lines.len())));
        let ends = self.pieces.iter().map(|p| p.line.min(self.lines.len())).chain(std::iter::once(self.lines.len()));
        // how far x (then y) is from the lines of a piece
        let off = |v: f32, lo: f32, hi: f32| if v < lo { lo - v } else if v > hi { v - hi } else { 0.0 };
        let far = |lines: &[LineInfo]| {
            let (l, r) = lines.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(l, r), ln| (l.min(ln.x), r.max(ln.x + ln.width)));
            let (t, b) = (lines[0].top, lines[lines.len() - 1].top + lines[lines.len() - 1].height);
            (off(x, l, r), off(y, t, b))
        };
        let best = starts.zip(ends).filter(|(s, e)| s < e).min_by(|a, b| far(&self.lines[a.0..a.1]).partial_cmp(&far(&self.lines[b.0..b.1])).unwrap_or(std::cmp::Ordering::Equal));
        best.map_or(0, |(s, e)| s + at_y(&self.lines[s..e]))
    }

    /// This layout of one line that is not wrapped, aligned in `width`
    /// pixels. `self` must be the layout made with no `max_width` and no
    /// `align_width` (its line then sits where it starts); the result is
    /// the layout the same text gets with `align_width: Some(width)`, with
    /// no shaping. `None` when it has more than one line, or a line that
    /// starts left of 0 (a negative indent): lay it out.
    pub fn aligned(&self, align: TextAlign, width: f32) -> Option<TextLayout> {
        layout::aligned(self, align, width)
    }

    /// True when [`TextLayout::ellipsize`] would cut this layout at `width`.
    pub fn overflows(&self, width: f32) -> bool {
        self.lines.len() == 1 && self.runs.is_empty() && self.inlines.is_empty() && self.lines[0].width > width + 0.01
    }

    /// This one-line layout cut to `width` with "…" at the end (CSS
    /// `text-overflow: ellipsis`). `None` when it fits, or when it has more
    /// than one line, right-to-left parts or boxes: then nothing is cut.
    /// The glyphs that stay keep their clusters; the "…" has the cluster of
    /// the first character it hides.
    pub fn ellipsize(&self, fonts: &FontCollection, width: f32) -> Option<TextLayout> {
        if !self.overflows(width) {
            return None;
        }
        self.ellipsize_line(fonts, width)
    }

    /// [`TextLayout::ellipsize`] for a line that is cut by a line clamp: it
    /// gets its "…" also when it fits (the text goes on), after its last
    /// glyph when the "…" fits too, else in place of the glyphs that
    /// do not leave room for it.
    fn ellipsize_line(&self, fonts: &FontCollection, width: f32) -> Option<TextLayout> {
        if self.lines.len() != 1 || !self.runs.is_empty() || !self.inlines.is_empty() {
            return None;
        }
        let line = self.lines[0];
        let glyphs = &self.glyphs[line.glyph_start..line.glyph_end];
        let (term, shown) = glyphs.split_last()?;
        let first = shown.first()?;
        // the "…" in the font of the text (of the first glyph that goes)
        let dots_for = |g: &PositionedGlyph| {
            let (font, glyph) = fonts.glyph_for('\u{2026}', g.font.face());
            let f = fonts.get(font)?;
            Some((font, glyph, f.advance(glyph) / f.metrics().units_per_em.max(1) as f32 * g.size))
        };
        // keep the glyphs that end before the room for the "…" ends
        let mut keep = 0;
        while keep < shown.len() {
            let g = &shown[keep];
            // (the spaces at the end of the line hang: the "…" comes before them)
            if keep > 0 && g.x + 1.2 >= line.x + line.width {
                break;
            }
            let end = shown.get(keep + 1).map_or(line.x + line.width, |n| n.x);
            let (_, _, w) = dots_for(g)?;
            if end + w > line.x + width + 0.01 {
                break;
            }
            keep += 1;
        }
        // (all of them stay: the "…" follows the last one)
        let end_x = line.x + line.width;
        let cut = match shown.get(keep) {
            Some(g) => PositionedGlyph { ..*g },
            None => PositionedGlyph { x: end_x, cluster: term.cluster, ..*shown.last().unwrap_or(first) },
        };
        let (font, glyph, w) = dots_for(&cut)?;
        let mut out = TextLayout { glyphs: Vec::with_capacity(keep + 2), lines: vec![line], ..TextLayout::default() };
        out.glyphs.extend_from_slice(&shown[..keep]);
        out.glyphs.push(PositionedGlyph { font, glyph, ..cut });
        out.glyphs.push(PositionedGlyph { x: cut.x + w, ..*term });
        out.lines[0].glyph_start = 0;
        out.lines[0].glyph_end = out.glyphs.len();
        out.lines[0].width = cut.x + w - line.x;
        out.width = out.lines[0].width;
        out.height = self.height;
        out.text_len = self.text_len;
        Some(out)
    }

    /// This layout cut to its first `lines` lines, the last of them ending
    /// with "…" (CSS `line-clamp`). `None` when it has no more lines, or
    /// right-to-left parts or boxes: then nothing is cut. `width`: the
    /// width the "…" must fit in.
    pub fn clamped(&self, fonts: &FontCollection, lines: usize, width: f32) -> Option<TextLayout> {
        if lines == 0 || self.lines.len() <= lines {
            return None;
        }
        let last = self.lines[lines - 1];
        // (boxes in the text and runs right to left: the lines past the clamp
        // go, the last line keeps its end, as the ellipsis would need the
        // boxes and the runs moved. The boxes of the lines past it stay where
        // they are, below the box, which clips them.)
        if !self.runs.is_empty() || self.inlines.iter().any(|b| b.line == lines - 1) {
            let mut out = TextLayout { glyphs: self.glyphs[..last.glyph_end].to_vec(), lines: self.lines[..lines].to_vec(), inlines: self.inlines.clone(), text_len: self.text_len, ..TextLayout::default() };
            out.runs = self.runs.iter().filter(|r| r.line < lines).copied().collect();
            out.width = out.lines.iter().fold(0.0f32, |w, l| w.max(l.width));
            out.height = last.top + last.height - self.lines[0].top;
            out.unclamped = Some(std::sync::Arc::new(self.clone()));
            return Some(out);
        }
        // the last line alone, with a terminator, then cut with "…"
        let mut one = TextLayout { glyphs: self.glyphs[last.glyph_start..last.glyph_end].to_vec(), lines: vec![last], height: last.height, text_len: self.text_len, ..TextLayout::default() };
        let prev = *self.glyphs.get(last.glyph_end.checked_sub(1)?)?;
        let (font, space) = fonts.glyph_for(' ', prev.font.face());
        one.glyphs.push(PositionedGlyph { font, glyph: space, x: last.x + last.width, ..prev });
        one.lines[0].glyph_start = 0;
        one.lines[0].glyph_end = one.glyphs.len();
        // (a line that fits still gets its "…": the text goes on)
        let cut = one.ellipsize_line(fonts, (width - 0.01).max(0.0))?;
        let mut out = TextLayout { glyphs: self.glyphs[..last.glyph_start].to_vec(), lines: self.lines[..lines].to_vec(), inlines: self.inlines.clone(), text_len: self.text_len, ..TextLayout::default() };
        let start = out.glyphs.len();
        out.glyphs.extend_from_slice(&cut.glyphs);
        let l = &mut out.lines[lines - 1];
        l.glyph_start = start;
        l.glyph_end = out.glyphs.len();
        l.width = cut.lines[0].width;
        out.width = out.lines.iter().fold(0.0f32, |w, l| w.max(l.width));
        out.height = last.top + last.height - self.lines[0].top;
        out.unclamped = Some(std::sync::Arc::new(self.clone()));
        Some(out)
    }

    /// Byte offset of the caret position closest to (x, y).
    ///
    /// The line is chosen by `y` (clamped to the first/last line), then the caret
    /// boundary (glyph pen position) nearest to `x`, which is equivalent to
    /// splitting each glyph at the midpoint of its advance. Hard-broken and final
    /// lines can return their `end` (the offset of the line break, never past it);
    /// soft-wrapped lines return at most the start of their last unit, because
    /// their `end` offset belongs to the next line.
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        if self.runs.is_empty() { layout::hit_test(self, x, y) } else { visual::hit_test(self, x, y) }
    }
    /// Like [`TextLayout::hit_test`], and whether the point is past the end
    /// of a wrapped line. Then the offset is the line's `end`: the same
    /// offset as the start of the next line, to be drawn at the end of this
    /// one (see [`TextBlock::caret_at`]).
    pub fn hit(&self, x: f32, y: f32) -> (usize, bool) {
        visual::hit(self, x, y)
    }
    /// The pieces of line `line` that hold the bytes `from..to`, as
    /// (left, right) edges: what a selection covers. Text of one direction
    /// gives one piece; mixed text gives one per run of the line.
    pub fn line_range(&self, line: usize, from: usize, to: usize, emit: &mut dyn FnMut(f32, f32)) {
        visual::line_range(self, line, from, to, emit)
    }
    /// The runs of line `line`, from left to right (empty for text that is
    /// all left to right).
    pub fn line_runs(&self, line: usize) -> &[BidiRun] {
        visual::line_runs(self, line)
    }
    /// Caret for byte offset `offset`: (x, line top, line height).
    ///
    /// Offsets inside a character or a base + combining-mark unit snap to the
    /// unit start; offsets past the text clamp to `text_len`. An offset equal to
    /// a soft-wrap boundary is placed at the start of the next line.
    ///
    /// In mixed-direction text the caret is at the leading edge of the
    /// character at `offset` (its right edge for right-to-left text). Where
    /// the direction changes there are two such places; the one next to
    /// the character with the lower embedding level is taken, which is
    /// where text of the paragraph's direction would go.
    pub fn caret(&self, offset: usize) -> (f32, f32, f32) {
        if self.runs.is_empty() { layout::caret(self, offset) } else { visual::caret(self, offset) }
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

/// [`layout_inline`] with a choice of OpenType features.
pub fn layout_inline_features(fonts: &FontCollection, spans: &[Span], inlines: &[InlineBox], options: &LayoutOptions, features: &Features) -> TextLayout {
    layout::layout(fonts, spans, inlines, options, features)
}

/// Shape a text without breaking it into lines: the glyphs are chosen,
/// joined (ligatures, marks, right-to-left runs) and kerned. This is the
/// costly part of a layout, and no width is in it. [`ShapedText::layout`]
/// then gives the lines for a wrap width and an alignment, as often as
/// wanted: text whose box changes its width is shaped once.
///
/// `options` gives the direction, the breaking rules and `no_hyphens`
/// (its widths, alignment and indent are not read here).
pub fn shape(fonts: &FontCollection, spans: &[Span], inlines: &[InlineBox], options: &LayoutOptions, features: &Features) -> ShapedText {
    layout::shape_text(fonts, spans, inlines, options, features)
}

pub use layout::ShapedText;

/// The places inside the words of `text` where the English hyphenation
/// patterns allow a line break (CSS `hyphens: auto`), as byte offsets in
/// order (a break goes before that byte). A word is a run of ASCII
/// letters; words glued to other characters, shorter than five letters or
/// all capitals are not hyphenated. Empty without the Cargo feature
/// `hyphenation`.
pub fn hyphenation_breaks(text: &str) -> Vec<usize> {
    hyphen::breaks(text)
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
