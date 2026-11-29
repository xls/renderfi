//! Text providers: code of your own that shapes text and gives glyph
//! outlines for a font or a family, in place of the font tables.
//!
//! A provider is a face of a [`FontCollection`]: add it with
//! [`FontCollection::add_provider`] under a family name, and `font-family`
//! picks it like any other face. Layout asks it for the glyph of each
//! character, the advances and the kerning, and gives it each run of
//! glyphs to shape (ligatures, other forms). The renderers ask it for the
//! outlines and fill them as they fill the outlines of a font file.
//!
//! rf-text itself is the default provider: [`Font`] implements
//! [`TextProvider`]. So a provider that only shapes in another way can
//! keep a [`Font`] and pass the other calls on to it.
//!
//! A collection without providers runs no code of this module: a provider
//! face is a [`Font`] without a `cmap` and without metrics of its own, and
//! the font code only looks for a provider on those paths.

use crate::{Font, FontCollection, FaceDesc, FontId, FontMetrics, GlyphId, OutlineSink};
use std::sync::Arc;

/// Shapes text and gives glyph outlines in place of a font file. All
/// values are in font units (`metrics().units_per_em` per em), y up.
///
/// Layout and the renderers call it from any thread, so it must be
/// `Send + Sync` and must not block for long.
pub trait TextProvider: Send + Sync {
    /// The size of the em, ascender, descender and line gap.
    fn metrics(&self) -> FontMetrics;

    /// How many glyphs there are (glyph ids are below this).
    fn glyph_count(&self) -> u16;

    /// The glyph of a character, or `None` when the provider has none
    /// (the fallback fonts are asked then).
    fn glyph(&self, ch: char) -> Option<GlyphId>;

    /// How far the pen moves after `glyph`.
    fn advance(&self, glyph: GlyphId) -> f32;

    /// The kerning between two glyphs (added to the advance of `left`).
    fn kerning(&self, _left: GlyphId, _right: GlyphId) -> f32 {
        0.0
    }

    /// True when [`TextProvider::kerning`] can give something other than 0.
    fn has_kerning(&self) -> bool {
        false
    }

    /// True when [`TextProvider::shape`] changes runs. Layout skips the
    /// call when it is false.
    fn shapes(&self) -> bool {
        false
    }

    /// Shape one run: characters of one font and one style, with no line
    /// break, space or control character inside. `glyphs` holds one
    /// `(glyph, 1)` for each character, with the glyphs that
    /// [`TextProvider::glyph`] gave. Replace items to change glyphs, and
    /// join items to make a ligature: `(glyph, n)` stands for `n`
    /// characters. The counts must add up to the number of characters.
    fn shape(&self, _glyphs: &mut Vec<(u16, u16)>) {}

    /// Send the outline of `glyph` to `sink`. False for a glyph with no
    /// outline (a space).
    fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool;
}

/// rf-text is the default provider: a font file read by this crate.
impl TextProvider for Font {
    fn metrics(&self) -> FontMetrics {
        Font::metrics(self)
    }
    fn glyph_count(&self) -> u16 {
        Font::glyph_count(self)
    }
    fn glyph(&self, ch: char) -> Option<GlyphId> {
        self.glyph_id(ch)
    }
    fn advance(&self, glyph: GlyphId) -> f32 {
        Font::advance(self, glyph)
    }
    fn kerning(&self, left: GlyphId, right: GlyphId) -> f32 {
        Font::kerning(self, left, right)
    }
    fn has_kerning(&self) -> bool {
        Font::has_kerning(self)
    }
    fn shapes(&self) -> bool {
        self.gsub_features() != 0
    }
    fn shape(&self, glyphs: &mut Vec<(u16, u16)>) {
        self.gsub_apply(crate::Features::default().gsub_mask(), glyphs);
    }
    fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool {
        Font::outline(self, glyph, sink)
    }
}

impl Font {
    /// A face whose glyphs, advances, shaping and outlines come from a
    /// provider (see [`FontCollection::add_provider`]).
    pub fn from_provider(provider: Arc<dyn TextProvider>) -> Font {
        let info = crate::font::FontInfo { metrics: provider.metrics(), num_glyphs: provider.glyph_count(), ..Default::default() };
        Font::with_provider(info, provider)
    }

    /// The provider of a face made with [`Font::from_provider`].
    pub fn provider(&self) -> Option<&Arc<dyn TextProvider>> {
        self.provider.as_ref()
    }
}

/// A provider with no glyphs: what a removed provider face becomes, so
/// that ids that point at it stay valid and draw nothing.
struct Removed(FontMetrics);

impl TextProvider for Removed {
    fn metrics(&self) -> FontMetrics {
        self.0
    }
    fn glyph_count(&self) -> u16 {
        0
    }
    fn glyph(&self, _ch: char) -> Option<GlyphId> {
        None
    }
    fn advance(&self, _glyph: GlyphId) -> f32 {
        0.0
    }
    fn outline(&self, _glyph: GlyphId, _sink: &mut dyn OutlineSink) -> bool {
        false
    }
}

impl FontCollection {
    /// Add a provider as a face of `family`, with the weights, slant and
    /// characters `desc` says. `font-family: <family>` then picks it; for
    /// a family that has faces already, it wins over a face with the same
    /// weight and slant. Returns the id of the new face.
    pub fn add_provider(&mut self, provider: Arc<dyn TextProvider>, family: &str, desc: FaceDesc) -> FontId {
        self.add_face(Font::from_provider(provider), family, desc)
    }

    /// Take a provider face out: it gets no family name and no glyphs, so
    /// text falls back to the other faces. Its id stays valid and draws
    /// nothing (caches keyed by font id never show its old glyphs). False
    /// when `id` is not a provider face.
    pub fn remove_provider(&mut self, id: FontId) -> bool {
        let Some(metrics) = self.get(id).filter(|f| f.provider().is_some()).map(Font::metrics) else { return false };
        self.replace_face(id, Font::from_provider(Arc::new(Removed(metrics))));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayoutOptions, Span, TextStyle};

    /// A provider whose glyph of a letter is its place in the alphabet;
    /// every glyph is a square 600 units wide, and "fi" joins into glyph 30.
    struct Squares;

    impl TextProvider for Squares {
        fn metrics(&self) -> FontMetrics {
            FontMetrics { units_per_em: 1000, ascender: 800.0, descender: -200.0, ..Default::default() }
        }
        fn glyph_count(&self) -> u16 {
            31
        }
        fn glyph(&self, ch: char) -> Option<GlyphId> {
            ch.is_ascii_lowercase().then(|| GlyphId(ch as u16 - 'a' as u16 + 1))
        }
        fn advance(&self, glyph: GlyphId) -> f32 {
            if glyph.0 == 30 { 900.0 } else { 600.0 }
        }
        fn shapes(&self) -> bool {
            true
        }
        fn shape(&self, glyphs: &mut Vec<(u16, u16)>) {
            let (f, i) = (6, 9);
            let mut out = Vec::with_capacity(glyphs.len());
            let mut k = 0;
            while k < glyphs.len() {
                if glyphs[k].0 == f && glyphs.get(k + 1).is_some_and(|g| g.0 == i) {
                    out.push((30, 2));
                    k += 2;
                } else {
                    out.push(glyphs[k]);
                    k += 1;
                }
            }
            *glyphs = out;
        }
        fn outline(&self, glyph: GlyphId, sink: &mut dyn OutlineSink) -> bool {
            if glyph.0 == 0 {
                return false;
            }
            sink.move_to(50.0, 0.0);
            sink.line_to(550.0, 0.0);
            sink.line_to(550.0, 500.0);
            sink.line_to(50.0, 500.0);
            sink.close();
            true
        }
    }

    struct Count(usize);

    impl OutlineSink for Count {
        fn move_to(&mut self, _: f32, _: f32) {
            self.0 += 1;
        }
        fn line_to(&mut self, _: f32, _: f32) {
            self.0 += 1;
        }
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }

    fn lay(fonts: &FontCollection, font: FontId, text: &str) -> crate::TextLayout {
        let style = TextStyle { font, size: 10.0, ..TextStyle::default() };
        crate::layout(fonts, &[Span { text, style }], &LayoutOptions::default())
    }

    #[test]
    fn a_provider_family_lays_out_shapes_and_draws() {
        let mut fonts = FontCollection::new();
        let id = fonts.add_provider(Arc::new(Squares), "Squares", FaceDesc::default());
        assert_eq!(fonts.match_family("squares", 400, false), Some(id));
        // "ab": two glyphs of 6 px (600 units at 10 px per 1000 units)
        let l = lay(&fonts, id, "ab");
        assert!((l.width - 12.0).abs() < 0.01, "{}", l.width);
        // "fi" is one glyph of 9 px, the second character a continuation
        let l = lay(&fonts, id, "fi");
        assert!((l.width - 9.0).abs() < 0.01, "{}", l.width);
        assert_eq!(l.glyphs[0].glyph, GlyphId(30));
        let mut sink = Count(0);
        assert!(fonts.outline(id, GlyphId(1), &crate::Fit { ppem: 10.0, hint: false, embolden: 0.0 }, &mut sink));
        assert!(sink.0 >= 4, "{}", sink.0);
    }

    #[test]
    fn a_removed_provider_falls_back_and_draws_nothing() {
        let mut fonts = FontCollection::new();
        let id = fonts.add_provider(Arc::new(Squares), "Squares", FaceDesc::default());
        assert!(fonts.remove_provider(id));
        assert_eq!(fonts.match_family("squares", 400, false), None);
        let mut sink = Count(0);
        assert!(!fonts.outline(id, GlyphId(1), &crate::Fit { ppem: 10.0, hint: false, embolden: 0.0 }, &mut sink));
        assert!(!fonts.remove_provider(FontId(99)));
    }

    #[test]
    fn the_built_in_font_is_a_provider() {
        let path = format!("{}/../../assets/fonts/NotoSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"));
        let font = Font::from_bytes(std::fs::read(path).unwrap()).unwrap();
        let p: &dyn TextProvider = &font;
        let g = p.glyph('A').unwrap();
        assert_eq!(p.advance(g), font.advance(g));
        // a provider that wraps the font gives the same layout
        let mut fonts = FontCollection::new();
        let plain = fonts.add(font.clone());
        let wrapped = fonts.add_provider(Arc::new(font), "Wrapped", FaceDesc::default());
        assert!((lay(&fonts, plain, "Hello").width - lay(&fonts, wrapped, "Hello").width).abs() < 0.01);
    }
}
