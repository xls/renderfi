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
//!
//! # The cluster fallback
//!
//! One provider can be the last fallback of a collection
//! ([`FontCollection::set_cluster_fallback`]). Layout gives it each
//! grapheme cluster that no face of the collection can draw (and each
//! emoji that no colour face has) as text: [`TextProvider::cluster`]
//! gives one glyph for the whole cluster, and the renderers ask for its
//! pixels with [`TextProvider::pixels`]. The web build uses it to let the
//! browser draw emoji and scripts that the app's fonts do not have.

use crate::{Font, FontCollection, FaceDesc, FontId, FontMetrics, GlyphId, GlyphKind, OutlineSink};
use std::sync::Arc;

/// What text a cluster of [`TextProvider::cluster`] is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ClusterStyle {
    /// The CSS `font-weight` (1 to 1000).
    pub weight: u16,
    pub italic: bool,
    /// The text is monospace.
    pub monospace: bool,
    /// The cluster shows as colour emoji ([`crate::grapheme::is_emoji_cluster`]).
    pub emoji: bool,
}

/// The pixels of a glyph from [`TextProvider::pixels`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GlyphPixels {
    pub width: u32,
    pub height: u32,
    /// Where the top-left pixel is, in device pixels from the pen position
    /// on the baseline (y down: a glyph above the baseline has a negative y).
    pub offset: [i32; 2],
    /// Premultiplied 0xAARRGGBB, row by row.
    pub pixels: Vec<u32>,
}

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

    /// The glyph for a whole grapheme cluster (or a word of clusters that
    /// join, such as an Arabic word) that no face of the collection has.
    /// Only the cluster fallback of a collection is asked (see the module
    /// docs). `None`: the provider has none either (the text shows the
    /// missing glyph box).
    fn cluster(&self, _text: &str, _style: &ClusterStyle) -> Option<GlyphId> {
        None
    }

    /// True when some glyphs are not outlines ([`TextProvider::glyph_kind`]).
    fn has_color(&self) -> bool {
        false
    }

    /// How `glyph` is drawn. [`GlyphKind::Bitmap`]: from
    /// [`TextProvider::pixels`], not from an outline.
    fn glyph_kind(&self, _glyph: GlyphId) -> GlyphKind {
        GlyphKind::Outline
    }

    /// True when the pixels of `glyph` take the text colour (a script
    /// drawn as a picture), false when they keep their own (emoji).
    fn uses_foreground(&self, _glyph: GlyphId) -> bool {
        false
    }

    /// The pixels of a [`GlyphKind::Bitmap`] glyph at `ppem` device pixels
    /// per em, drawn in `foreground` (opaque 0xFFRRGGBB) when
    /// [`TextProvider::uses_foreground`] says so. Renderers keep them in
    /// their glyph atlas, so this is called once per glyph, size and colour.
    fn pixels(&self, _glyph: GlyphId, _ppem: f32, _foreground: u32) -> Option<GlyphPixels> {
        None
    }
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
        let info = crate::font::FontInfo { metrics: provider.metrics(), num_glyphs: provider.glyph_count(), has_color: provider.has_color(), ..Default::default() };
        Font::with_provider(info, provider)
    }

    /// The provider of a face made with [`Font::from_provider`].
    pub fn provider(&self) -> Option<&Arc<dyn TextProvider>> {
        self.provider.as_ref()
    }

    /// True when the colour glyph `glyph` takes the text colour: for a
    /// font file [`Font::color_uses_foreground`], for a provider its
    /// [`TextProvider::uses_foreground`].
    pub fn glyph_uses_foreground(&self, glyph: GlyphId) -> bool {
        match &self.provider {
            Some(p) => p.uses_foreground(glyph),
            None => self.color_uses_foreground(),
        }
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

    /// Make `provider` the last fallback: layout gives it the grapheme
    /// clusters that no face of the collection has, and the emoji that no
    /// colour face has (see the module docs of `provider`). It becomes a
    /// face with no family name; its id comes back. `None` turns the
    /// fallback off again.
    pub fn set_cluster_fallback(&mut self, provider: Option<Arc<dyn TextProvider>>) -> Option<FontId> {
        if let Some(old) = self.cluster_fallback.take() {
            self.remove_provider(old);
        }
        let id = provider.map(|p| self.add(Font::from_provider(p)));
        self.cluster_fallback = id;
        id
    }

    /// The face of [`FontCollection::set_cluster_fallback`].
    #[inline]
    pub fn cluster_fallback(&self) -> Option<FontId> {
        self.cluster_fallback
    }

    /// The cluster fallback's glyph for `text` in text of font `preferred`
    /// (its weight and slant). `emoji`: the text shows as colour emoji. The
    /// id says how to draw it ([`FontId::COLOR`] for pixels).
    pub fn cluster_glyph(&self, text: &str, preferred: FontId, emoji: bool) -> Option<(FontId, GlyphId)> {
        let id = self.cluster_fallback?;
        let p = self.get(id)?.provider()?;
        let want = self.traits(preferred);
        let style = ClusterStyle { weight: want.weight, italic: want.italic, monospace: want.monospace, emoji };
        let g = p.cluster(text, &style)?;
        let id = if p.glyph_kind(g) != GlyphKind::Outline { FontId(id.0 | FontId::COLOR) } else { id };
        Some((id, g))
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

    /// Digits of other widths (a "1" of 350 units up to a "9" of 750) and
    /// a "/" of 400, with no `tnum`.
    struct Digits;

    impl TextProvider for Digits {
        fn metrics(&self) -> FontMetrics {
            FontMetrics { units_per_em: 1000, ascender: 800.0, descender: -200.0, ..Default::default() }
        }
        fn glyph_count(&self) -> u16 {
            12
        }
        fn glyph(&self, ch: char) -> Option<GlyphId> {
            match ch {
                '0'..='9' => Some(GlyphId(ch as u16 - '0' as u16 + 1)),
                '/' => Some(GlyphId(11)),
                _ => None,
            }
        }
        fn advance(&self, glyph: GlyphId) -> f32 {
            match glyph.0 {
                1..=10 => 300.0 + (glyph.0 - 1) as f32 * 50.0,
                _ => 400.0,
            }
        }
        fn outline(&self, _: GlyphId, _: &mut dyn OutlineSink) -> bool {
            false
        }
    }

    /// `tabular-nums` in a font without `tnum` changes nothing, as in
    /// browsers (the port: "1/5" and "12480" in Modern Gothic are as wide
    /// with it as without).
    #[test]
    fn tabular_digits_without_tnum_keep_their_widths() {
        let mut fonts = FontCollection::new();
        let id = fonts.add_provider(Arc::new(Digits), "Digits", FaceDesc::default());
        let w = |text: &str, tabular: bool| {
            let style = TextStyle { font: id, size: 12.0, tabular, ..TextStyle::default() };
            crate::layout(&fonts, &[Span { text, style }], &LayoutOptions::default()).width
        };
        // 12 px: (350 + 400 + 550) / 1000 x 12 = 15.6
        assert!((w("1/5", false) - 15.6).abs() < 1e-4, "{}", w("1/5", false));
        assert_eq!(w("1/5", true), w("1/5", false));
        // (350 + 400 + 500 + 700 + 300) / 1000 x 12 = 27
        assert!((w("12480", false) - 27.0).abs() < 1e-4);
        assert_eq!(w("12480", true), w("12480", false));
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
