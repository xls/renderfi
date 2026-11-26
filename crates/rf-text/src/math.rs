//! The OpenType `MATH` table: what a font knows about laying out formulas.
//!
//! - constants ([`MathConstant`]): the axis height, the script scale, the
//!   gaps and shifts of fractions, scripts, limits and radicals;
//! - per glyph: italic correction, where a top accent attaches, extended
//!   shapes and the cut-in kerning of scripts ([`Math::kern`]);
//! - bigger variants of a glyph and how to build it from parts in any size
//!   ([`Math::variants`], [`Math::assembly`]): stretchy brackets, radicals,
//!   arrows and braces.
//!
//! All values are font units, y up. Nothing is copied: [`Math`] reads the
//! table bytes on each call, with bounds checks, so a bad table gives
//! zeros and empty lists, never a panic.

use crate::GlyphId;
use crate::kern::coverage;
use crate::reader::*;

/// The values of the `MathConstants` table, in table order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MathConstant {
    /// Percent: the size of a script.
    ScriptPercentScaleDown,
    /// Percent: the size of a script of a script.
    ScriptScriptPercentScaleDown,
    DelimitedSubFormulaMinHeight,
    DisplayOperatorMinHeight,
    MathLeading,
    AxisHeight,
    AccentBaseHeight,
    FlattenedAccentBaseHeight,
    SubscriptShiftDown,
    SubscriptTopMax,
    SubscriptBaselineDropMin,
    SuperscriptShiftUp,
    SuperscriptShiftUpCramped,
    SuperscriptBottomMin,
    SuperscriptBaselineDropMax,
    SubSuperscriptGapMin,
    SuperscriptBottomMaxWithSubscript,
    SpaceAfterScript,
    UpperLimitGapMin,
    UpperLimitBaselineRiseMin,
    LowerLimitGapMin,
    LowerLimitBaselineDropMin,
    StackTopShiftUp,
    StackTopDisplayStyleShiftUp,
    StackBottomShiftDown,
    StackBottomDisplayStyleShiftDown,
    StackGapMin,
    StackDisplayStyleGapMin,
    StretchStackTopShiftUp,
    StretchStackBottomShiftDown,
    StretchStackGapAboveMin,
    StretchStackGapBelowMin,
    FractionNumeratorShiftUp,
    FractionNumeratorDisplayStyleShiftUp,
    FractionDenominatorShiftDown,
    FractionDenominatorDisplayStyleShiftDown,
    FractionNumeratorGapMin,
    FractionNumDisplayStyleGapMin,
    FractionRuleThickness,
    FractionDenominatorGapMin,
    FractionDenomDisplayStyleGapMin,
    SkewedFractionHorizontalGap,
    SkewedFractionVerticalGap,
    OverbarVerticalGap,
    OverbarRuleThickness,
    OverbarExtraAscender,
    UnderbarVerticalGap,
    UnderbarRuleThickness,
    UnderbarExtraDescender,
    RadicalVerticalGap,
    RadicalDisplayStyleVerticalGap,
    RadicalRuleThickness,
    RadicalExtraAscender,
    RadicalKernBeforeDegree,
    RadicalKernAfterDegree,
    /// Percent of the radical's height.
    RadicalDegreeBottomRaisePercent,
}

/// A corner of a glyph, for [`Math::kern`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathCorner {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

/// One part of a glyph built from pieces ([`Math::assembly`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MathPart {
    pub glyph: GlyphId,
    /// How far the part before may overlap the start of this one.
    pub start_connector: f32,
    /// How far the part after may overlap the end of this one.
    pub end_connector: f32,
    /// The length of the part in the direction of growth.
    pub advance: f32,
    /// The part may be left out or repeated.
    pub extender: bool,
}

/// The `MATH` table of a font ([`crate::Font::math`]).
#[derive(Clone, Copy, Debug)]
pub struct Math<'a> {
    t: &'a [u8],
    constants: usize,
    glyph_info: usize,
    variants: usize,
}

impl<'a> Math<'a> {
    /// `None`: not a `MATH` table of version 1.
    pub(crate) fn new(t: &'a [u8]) -> Option<Math<'a>> {
        if u16_at(t, 0)? != 1 {
            return None;
        }
        let off = |o: usize| u16_at(t, o).map(usize::from);
        Some(Math { t, constants: off(4)?, glyph_info: off(6)?, variants: off(8)? })
    }

    /// A constant in font units (percent for the three percent values).
    pub fn constant(&self, c: MathConstant) -> f32 {
        if self.constants == 0 {
            return 0.0;
        }
        // two int16, two UFWORD, 51 records of (value, device offset), one int16
        let i = c as usize;
        let at = self.constants
            + match i {
                0..4 => 2 * i,
                4..55 => 8 + 4 * (i - 4),
                _ => 212,
            };
        match c {
            MathConstant::DelimitedSubFormulaMinHeight | MathConstant::DisplayOperatorMinHeight => u16_at(self.t, at).unwrap_or(0) as f32,
            _ => i16_at(self.t, at).unwrap_or(0) as f32,
        }
    }

    /// A sub-table of `MathGlyphInfo`.
    fn info(&self, index: usize) -> Option<usize> {
        if self.glyph_info == 0 {
            return None;
        }
        let o = u16_at(self.t, self.glyph_info + 2 * index)? as usize;
        (o != 0).then_some(self.glyph_info + o)
    }

    /// The index of `glyph` in a table that starts with (coverage offset, count).
    fn covered(&self, table: usize, glyph: GlyphId) -> Option<usize> {
        let i = coverage(self.t, table + u16_at(self.t, table)? as usize, glyph.0)?;
        (i < u16_at(self.t, table + 2)? as usize).then_some(i)
    }

    /// The value of `glyph` in a table of (coverage, count, value records).
    fn per_glyph(&self, table: usize, glyph: GlyphId) -> Option<f32> {
        let i = self.covered(table, glyph)?;
        i16_at(self.t, table + 4 + 4 * i).map(f32::from)
    }

    /// How much the top right of `glyph` leans past its advance (0: none).
    pub fn italic_correction(&self, glyph: GlyphId) -> f32 {
        self.info(0).and_then(|t| self.per_glyph(t, glyph)).unwrap_or(0.0)
    }

    /// The x position where an accent above `glyph` attaches.
    pub fn top_accent(&self, glyph: GlyphId) -> Option<f32> {
        self.per_glyph(self.info(1)?, glyph)
    }

    /// `glyph` is a taller variant: scripts on it are placed from its
    /// edges, not from the font's shifts.
    pub fn is_extended_shape(&self, glyph: GlyphId) -> bool {
        self.info(2).is_some_and(|c| coverage(self.t, c, glyph.0).is_some())
    }

    /// The kerning of a script at a corner of `glyph`, at `height` above
    /// the baseline (negative: below). 0 when the font has none.
    pub fn kern(&self, glyph: GlyphId, corner: MathCorner, height: f32) -> f32 {
        self.kern_at(glyph, corner, height).unwrap_or(0.0)
    }

    fn kern_at(&self, glyph: GlyphId, corner: MathCorner, height: f32) -> Option<f32> {
        let (t, info) = (self.t, self.info(3)?);
        let i = self.covered(info, glyph)?;
        let o = u16_at(t, info + 4 + 8 * i + 2 * corner as usize)? as usize;
        if o == 0 {
            return None;
        }
        let k = info + o;
        let n = u16_at(t, k)? as usize;
        // the first step whose height is above `height`
        let mut step = 0;
        while step < n && i16_at(t, k + 2 + 4 * step)? as f32 <= height {
            step += 1;
        }
        i16_at(t, k + 2 + 4 * n + 4 * step).map(f32::from)
    }

    /// The least overlap of two parts of an assembly.
    pub fn min_connector_overlap(&self) -> f32 {
        if self.variants == 0 {
            return 0.0;
        }
        u16_at(self.t, self.variants).unwrap_or(0) as f32
    }

    /// The `MathGlyphConstruction` of `glyph` for growing up (`vertical`)
    /// or sideways.
    fn construction(&self, glyph: GlyphId, vertical: bool) -> Option<usize> {
        let (t, v) = (self.t, self.variants);
        if v == 0 {
            return None;
        }
        let vert_count = u16_at(t, v + 6)? as usize;
        let (cov, count, first) = if vertical { (u16_at(t, v + 2)?, vert_count, 0) } else { (u16_at(t, v + 4)?, u16_at(t, v + 8)? as usize, vert_count) };
        if cov == 0 {
            return None;
        }
        let i = coverage(t, v + cov as usize, glyph.0)?;
        if i >= count {
            return None;
        }
        let o = u16_at(t, v + 10 + 2 * (first + i))? as usize;
        (o != 0).then_some(v + o)
    }

    /// The ready-made bigger forms of `glyph`, smallest first: the glyph
    /// and its size in the direction of growth.
    pub fn variants(&self, glyph: GlyphId, vertical: bool) -> impl Iterator<Item = (GlyphId, f32)> + 'a {
        let t = self.t;
        let c = self.construction(glyph, vertical);
        let n = c.and_then(|c| u16_at(t, c + 2)).unwrap_or(0) as usize;
        (0..n).filter_map(move |i| {
            let r = c? + 4 + 4 * i;
            Some((GlyphId(u16_at(t, r)?), u16_at(t, r + 2)? as f32))
        })
    }

    /// The parts that build `glyph` in any size, in order: bottom to top
    /// (`vertical`) or left to right. Empty: the font has no assembly.
    pub fn assembly(&self, glyph: GlyphId, vertical: bool) -> Vec<MathPart> {
        self.assembly_at(glyph, vertical).unwrap_or_default()
    }

    fn assembly_at(&self, glyph: GlyphId, vertical: bool) -> Option<Vec<MathPart>> {
        let t = self.t;
        let c = self.construction(glyph, vertical)?;
        let o = u16_at(t, c)? as usize;
        if o == 0 {
            return None;
        }
        let a = c + o;
        let n = u16_at(t, a + 4)? as usize;
        (0..n)
            .map(|i| {
                let p = a + 6 + 10 * i;
                Some(MathPart {
                    glyph: GlyphId(u16_at(t, p)?),
                    start_connector: u16_at(t, p + 2)? as f32,
                    end_connector: u16_at(t, p + 4)? as f32,
                    advance: u16_at(t, p + 6)? as f32,
                    extender: u16_at(t, p + 8)? & 1 != 0,
                })
            })
            .collect()
    }
}
