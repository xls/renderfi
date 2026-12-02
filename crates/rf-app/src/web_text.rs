//! The system draws the glyphs that no font of the app has: the browser
//! on the web, Core Text on iOS (`core_text.rs`).
//!
//! A page cannot read the fonts of the machine, so the web build has only
//! the fonts the app brings. Emoji and scripts that those fonts do not
//! have (Chinese, Arabic, ...) would show as boxes. On iOS the system's
//! emoji font keeps its pictures in a format of Apple's own (`emjc`) that
//! rf-text does not read. [`ClusterText`] is the
//! cluster fallback of the UI's fonts (`FontCollection::set_cluster_fallback`):
//! layout gives it each grapheme cluster that no font has, the browser
//! measures it once (one call per new cluster and style), and draws it
//! when a renderer needs its pixels. The pixels go into the colour glyph
//! atlas like an emoji picture, so an idle page makes no call.
//!
//! Emoji keep their own colours. Other text is drawn in the text colour
//! (the colour is part of the atlas key for those glyphs).
//!
//! The page is behind [`Page`], so the tests run the provider natively.

use renderfi::rf_text::{ClusterStyle, FontMetrics, GlyphId, GlyphKind, GlyphPixels, OutlineSink, TextProvider};
use std::collections::HashMap;
use std::sync::Mutex;

/// Units per em of the advances.
const UPEM: u16 = 1000;
/// The size the page measures at, in pixels.
pub(crate) const MEASURE_PX: f32 = 100.0;
/// Drawn pixels kept for sizes and colours the atlas asks again (after it
/// dropped a page); then the store starts over.
const MAX_PIXELS: usize = 256;

/// Turn the browser's glyphs on for `ui`, once per font collection.
/// rf-app calls it at the start of each frame; it is cheap after the first.
#[cfg(target_arch = "wasm32")]
pub(crate) fn install(ui: &mut renderfi::Ui) {
    if ui.fonts().cluster_fallback().is_none() && rf_platform::web::can_draw_text() {
        let provider = std::sync::Arc::new(ClusterText::new(Browser));
        ui.fonts_mut().set_cluster_fallback(Some(provider));
    }
}

/// What the provider asks of the page.
pub(crate) trait Page: Send + Sync {
    /// The advance of `text` at [`MEASURE_PX`] pixels.
    fn measure(&self, text: &str, style: &ClusterStyle) -> Option<f32>;
    /// `text` drawn at `size` pixels in `color` (0xRRGGBB): straight RGBA,
    /// width, height and the place of the top-left pixel.
    fn draw(&self, text: &str, style: &ClusterStyle, size: f32, color: u32) -> Option<(Vec<u8>, u32, u32, [i32; 2])>;
}

/// The page of the web build (web/renderfi.js, `textImports`).
#[cfg(target_arch = "wasm32")]
struct Browser;

#[cfg(target_arch = "wasm32")]
impl Page for Browser {
    fn measure(&self, text: &str, style: &ClusterStyle) -> Option<f32> {
        rf_platform::web::measure_text(text, flags(style))
    }
    fn draw(&self, text: &str, style: &ClusterStyle, size: f32, color: u32) -> Option<(Vec<u8>, u32, u32, [i32; 2])> {
        let p = rf_platform::web::draw_text(text, flags(style), size, color)?;
        Some((p.rgba, p.width, p.height, p.offset))
    }
}

#[cfg(target_arch = "wasm32")]
fn flags(s: &ClusterStyle) -> rf_platform::web::TextFlags {
    rf_platform::web::TextFlags { weight: s.weight, italic: s.italic, monospace: s.monospace, emoji: s.emoji }
}

/// One glyph: a cluster (or a word) in one style.
struct Cluster {
    text: String,
    style: ClusterStyle,
    /// Font units.
    advance: f32,
}

#[derive(Default)]
struct State {
    /// The glyph of each cluster and style asked for; `None`: the page
    /// could not measure it (asked once all the same).
    ids: HashMap<ClusterStyle, HashMap<String, Option<GlyphId>>>,
    /// Glyph `n` is `glyphs[n - 1]`.
    glyphs: Vec<Cluster>,
    /// (glyph, size bucket bits, colour) -> pixels.
    pixels: HashMap<(u16, u32, u32), Option<GlyphPixels>>,
}

/// The cluster fallback that the page (the system) draws.
pub(crate) struct ClusterText<P> {
    page: P,
    state: Mutex<State>,
}

impl<P: Page> ClusterText<P> {
    pub(crate) fn new(page: P) -> ClusterText<P> {
        ClusterText { page, state: Mutex::new(State::default()) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The size a glyph is drawn at: whole pixels up to 48, then steps of 4,
/// so an animated size draws a few times, not on every frame.
fn size_bucket(ppem: f32) -> f32 {
    if ppem <= 48.0 { ppem.round().max(1.0) } else { (ppem / 4.0).round() * 4.0 }
}

/// Straight RGBA bytes to premultiplied 0xAARRGGBB.
fn premultiply(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as u32;
            let m = |c: u8| (c as u32 * a + 127) / 255;
            a << 24 | m(p[0]) << 16 | m(p[1]) << 8 | m(p[2])
        })
        .collect()
}

impl<P: Page> TextProvider for ClusterText<P> {
    fn metrics(&self) -> FontMetrics {
        FontMetrics { units_per_em: UPEM, ascender: 800.0, descender: -200.0, ..Default::default() }
    }
    fn glyph_count(&self) -> u16 {
        u16::MAX
    }
    fn glyph(&self, _ch: char) -> Option<GlyphId> {
        // only whole clusters come here (`cluster`)
        None
    }
    fn advance(&self, glyph: GlyphId) -> f32 {
        self.with(|s| s.glyphs.get((glyph.0 as usize).wrapping_sub(1)).map_or(0.0, |c| c.advance))
    }
    fn outline(&self, _glyph: GlyphId, _sink: &mut dyn OutlineSink) -> bool {
        false
    }
    fn cluster(&self, text: &str, style: &ClusterStyle) -> Option<GlyphId> {
        // (weights in steps of 100: what most installed fonts have)
        let style = ClusterStyle { weight: (style.weight.clamp(100, 900) + 50) / 100 * 100, ..*style };
        self.with(|s| {
            if let Some(&id) = s.ids.get(&style).and_then(|m| m.get(text)) {
                return id;
            }
            let id = match self.page.measure(text, &style) {
                Some(px) if px.is_finite() && px > 0.0 && s.glyphs.len() + 1 < u16::MAX as usize => {
                    s.glyphs.push(Cluster { text: text.to_string(), style, advance: px * UPEM as f32 / MEASURE_PX });
                    Some(GlyphId(s.glyphs.len() as u16))
                }
                _ => None,
            };
            s.ids.entry(style).or_default().insert(text.to_string(), id);
            id
        })
    }
    fn has_color(&self) -> bool {
        true
    }
    fn glyph_kind(&self, glyph: GlyphId) -> GlyphKind {
        if glyph.0 == 0 { GlyphKind::Outline } else { GlyphKind::Bitmap }
    }
    fn uses_foreground(&self, glyph: GlyphId) -> bool {
        self.with(|s| s.glyphs.get((glyph.0 as usize).wrapping_sub(1)).is_some_and(|c| !c.style.emoji))
    }
    fn pixels(&self, glyph: GlyphId, ppem: f32, foreground: u32) -> Option<GlyphPixels> {
        if !(ppem > 0.0 && ppem < 4096.0) {
            return None;
        }
        let size = size_bucket(ppem);
        self.with(|s| {
            let c = s.glyphs.get((glyph.0 as usize).wrapping_sub(1))?;
            let color = if c.style.emoji { 0 } else { foreground & 0xFF_FFFF };
            let key = (glyph.0, size.to_bits(), color);
            if let Some(p) = s.pixels.get(&key) {
                return p.clone();
            }
            let drawn = self.page.draw(&c.text, &c.style, size, color).and_then(|(rgba, width, height, offset)| {
                (rgba.len() == width as usize * height as usize * 4).then(|| GlyphPixels { width, height, offset, pixels: premultiply(&rgba) })
            });
            if s.pixels.len() >= MAX_PIXELS {
                s.pixels.clear();
            }
            s.pixels.insert(key, drawn.clone());
            drawn
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renderfi::rf_text::{FontCollection, FontId, LayoutOptions, Span, TextStyle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A page that measures 12 px per character at 100 px and draws a
    /// square of the size, in the colour (emoji: red).
    #[derive(Default)]
    struct Fake {
        measures: AtomicUsize,
        draws: AtomicUsize,
    }

    impl Page for Arc<Fake> {
        fn measure(&self, text: &str, _style: &ClusterStyle) -> Option<f32> {
            self.measures.fetch_add(1, Ordering::Relaxed);
            (!text.contains('\u{E000}')).then_some(120.0)
        }
        fn draw(&self, _text: &str, style: &ClusterStyle, size: f32, color: u32) -> Option<(Vec<u8>, u32, u32, [i32; 2])> {
            self.draws.fetch_add(1, Ordering::Relaxed);
            let n = size as u32;
            let rgb = if style.emoji { 0xFF0000 } else { color };
            let px = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255];
            Some((px.repeat((n * n) as usize), n, n, [0, -(n as i32)]))
        }
    }

    fn setup() -> (FontCollection, FontId, Arc<Fake>, FontId) {
        let mut fonts = FontCollection::new();
        let path = format!("{}/../../assets/fonts/NotoSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"));
        let sans = fonts.add(renderfi::Font::from_bytes(std::fs::read(path).unwrap()).unwrap());
        let fake = Arc::new(Fake::default());
        let id = fonts.set_cluster_fallback(Some(Arc::new(ClusterText::new(fake.clone())))).unwrap();
        (fonts, sans, fake, id)
    }

    #[test]
    fn a_cluster_is_measured_once_and_drawn_once_per_size_and_colour() {
        let (fonts, sans, fake, id) = setup();
        let style = TextStyle { font: sans, size: 20.0, ..TextStyle::default() };
        let lay = |t: &str| renderfi::rf_text::layout(&fonts, &[Span { text: t, style }], &LayoutOptions::default());
        let l = lay("a 👋🏽 b 👋🏽");
        assert_eq!(fake.measures.load(Ordering::Relaxed), 1);
        // the advance is the page's: 120 px at 100 px is 1.2 em
        let g = l.glyphs.iter().find(|g| g.font.face() == id).unwrap();
        assert!(g.font.is_color());
        let one = lay("👋🏽");
        assert!((one.width - 24.0).abs() < 0.01, "{}", one.width);
        assert_eq!(fake.measures.load(Ordering::Relaxed), 1, "the second layout asks no more");
        let p = fonts.get(id).unwrap().provider().unwrap().clone();
        // emoji keep their colours, in buckets of whole pixels
        assert!(!p.uses_foreground(g.glyph));
        let a = p.pixels(g.glyph, 20.2, 0xFF00_FF00).unwrap();
        let b = p.pixels(g.glyph, 19.8, 0xFF00_00FF).unwrap();
        assert_eq!(fake.draws.load(Ordering::Relaxed), 1);
        assert_eq!((a.width, a.pixels[0]), (20, 0xFFFF_0000));
        assert_eq!(a, b);
        // a size past 48 px goes in steps of 4
        p.pixels(g.glyph, 61.0, 0).unwrap();
        p.pixels(g.glyph, 59.0, 0).unwrap();
        assert_eq!(fake.draws.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn text_takes_the_text_colour_and_a_failed_measure_is_asked_once() {
        let (fonts, sans, fake, id) = setup();
        let style = TextStyle { font: sans, size: 16.0, ..TextStyle::default() };
        let l = renderfi::rf_text::layout(&fonts, &[Span { text: "漢", style }], &LayoutOptions::default());
        let g = l.glyphs.iter().find(|g| g.font.face() == id).unwrap();
        let p = fonts.get(id).unwrap().provider().unwrap().clone();
        assert!(p.uses_foreground(g.glyph));
        assert_eq!(p.pixels(g.glyph, 16.0, 0xFF12_3456).unwrap().pixels[0], 0xFF12_3456);
        assert_eq!(p.pixels(g.glyph, 16.0, 0xFF65_4321).unwrap().pixels[0], 0xFF65_4321);
        assert_eq!(fake.draws.load(Ordering::Relaxed), 2);
        // the page cannot measure this one: a box, and no second try
        for _ in 0..2 {
            renderfi::rf_text::layout(&fonts, &[Span { text: "\u{E000}", style }], &LayoutOptions::default());
        }
        assert_eq!(fake.measures.load(Ordering::Relaxed), 2);
        assert_eq!(size_bucket(0.2), 1.0);
        assert_eq!(premultiply(&[255, 0, 0, 128]), vec![0x8080_0000]);
    }
}
