//! The cluster fallback (`FontCollection::set_cluster_fallback`): whole
//! grapheme clusters that no face has go to one provider, as one glyph
//! with the provider's advance. The web build uses it to let the browser
//! draw emoji and scripts the app's fonts lack.

use rf_text::{
    ClusterStyle, Font, FontCollection, FontId, FontMetrics, GlyphId, GlyphKind, GlyphPixels, LayoutOptions, OutlineSink, Span, TextLayout,
    TextProvider, TextStyle, layout,
};
use std::sync::{Arc, Mutex};

/// A provider that keeps every text it is asked for. An emoji is 1.2 em
/// wide, other text 0.8 em per character. It has no glyph for U+E000.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<(String, ClusterStyle)>>,
}

impl Fake {
    fn asked(&self) -> Vec<(String, ClusterStyle)> {
        self.asked.lock().unwrap().clone()
    }
    fn texts(&self) -> Vec<String> {
        self.asked().into_iter().map(|a| a.0).collect()
    }
}

impl TextProvider for Fake {
    fn metrics(&self) -> FontMetrics {
        FontMetrics { units_per_em: 1000, ascender: 800.0, descender: -200.0, ..Default::default() }
    }
    fn glyph_count(&self) -> u16 {
        u16::MAX
    }
    fn glyph(&self, _ch: char) -> Option<GlyphId> {
        None
    }
    fn advance(&self, glyph: GlyphId) -> f32 {
        let asked = self.asked.lock().unwrap();
        let Some((text, style)) = asked.get(glyph.0 as usize - 1) else { return 0.0 };
        if style.emoji { 1200.0 } else { 800.0 * text.chars().count() as f32 }
    }
    fn outline(&self, _glyph: GlyphId, _sink: &mut dyn OutlineSink) -> bool {
        false
    }
    fn cluster(&self, text: &str, style: &ClusterStyle) -> Option<GlyphId> {
        if text.contains('\u{E000}') {
            return None;
        }
        let mut asked = self.asked.lock().unwrap();
        asked.push((text.to_string(), *style));
        Some(GlyphId(asked.len() as u16))
    }
    fn has_color(&self) -> bool {
        true
    }
    fn glyph_kind(&self, _glyph: GlyphId) -> GlyphKind {
        GlyphKind::Bitmap
    }
    fn uses_foreground(&self, glyph: GlyphId) -> bool {
        self.asked.lock().unwrap().get(glyph.0 as usize - 1).is_some_and(|a| !a.1.emoji)
    }
    fn pixels(&self, _glyph: GlyphId, ppem: f32, foreground: u32) -> Option<GlyphPixels> {
        let n = ppem as u32;
        Some(GlyphPixels { width: n, height: n, offset: [0, -(n as i32)], pixels: vec![foreground; (n * n) as usize] })
    }
}

fn sans() -> Font {
    let path = format!("{}/../../assets/fonts/NotoSans-Regular.ttf", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

/// Noto Sans and the fake as the cluster fallback.
fn setup() -> (FontCollection, Arc<Fake>, FontId) {
    let mut fonts = FontCollection::new();
    let sans = fonts.add(sans());
    fonts.set_fallbacks(vec![sans]);
    let fake = Arc::new(Fake::default());
    let id = fonts.set_cluster_fallback(Some(fake.clone())).unwrap();
    assert_eq!(fonts.cluster_fallback(), Some(id));
    (fonts, fake, id)
}

fn lay(fonts: &FontCollection, text: &str) -> TextLayout {
    let style = TextStyle { font: FontId(0), size: 20.0, ..TextStyle::default() };
    layout(fonts, &[Span { text, style }], &LayoutOptions::default())
}

/// The glyphs of the fallback: (cluster, glyph).
fn fallback_glyphs(l: &TextLayout, id: FontId) -> Vec<(usize, GlyphId)> {
    l.glyphs.iter().filter(|g| g.font.face() == id).map(|g| (g.cluster, g.glyph)).collect()
}

/// Every cluster offset a caret can be at.
fn caret_places(l: &TextLayout) -> Vec<usize> {
    let mut v: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    v.dedup();
    v
}

const SEQUENCES: [&str; 8] = [
    "\u{1F469}\u{200D}\u{1F4BB}",                         // woman technologist (ZWJ)
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}", // family (three ZWJ)
    "\u{1F1F3}\u{1F1F4}",                                 // the flag of Norway
    "\u{1F44B}\u{1F3FD}",                                 // waving hand, skin tone
    "1\u{FE0F}\u{20E3}",                                  // keycap one
    "#\u{FE0F}\u{20E3}",                                  // keycap number sign
    "\u{2764}\u{FE0F}",                                   // red heart (VS16)
    "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}", // the flag of Scotland (tags)
];

#[test]
fn an_emoji_sequence_is_one_glyph_of_the_fallback() {
    for seq in SEQUENCES {
        let (fonts, fake, id) = setup();
        let l = lay(&fonts, &format!("a{seq}b"));
        assert_eq!(fake.texts(), vec![seq.to_string()], "{seq:?}");
        assert!(fake.asked()[0].1.emoji, "{seq:?}");
        let g = fallback_glyphs(&l, id);
        assert_eq!(g, vec![(1, GlyphId(1))], "{seq:?}");
        // drawn as a colour glyph, with the fallback's advance (1.2 em)
        assert!(l.glyphs.iter().any(|g| g.font.face() == id && g.font.is_color()));
        let a = l.caret(1).0;
        let b = l.caret(1 + seq.len()).0;
        assert!((b - a - 24.0).abs() < 0.01, "{seq:?}: {}", b - a);
        // one caret place for the sequence: none inside it
        assert_eq!(caret_places(&l), vec![0, 1, 1 + seq.len(), 2 + seq.len()], "{seq:?}");
        // nothing else of the sequence draws (joiners, selectors, tags)
        let drawn = l.glyphs.iter().filter(|g| g.cluster == 1 && g.font.face() != id).filter(|g| fonts.get(g.font).unwrap().glyph_id(' ') != Some(g.glyph));
        assert_eq!(drawn.count(), 0, "{seq:?}");
    }
}

#[test]
fn covered_text_never_asks_the_fallback() {
    let (fonts, fake, id) = setup();
    // Noto Sans has these; U+2764 without VS16 is text (it has no glyph: asked as text)
    let l = lay(&fonts, "Hello, naïve café – Ωμέγα Привет 123 #");
    assert!(fake.texts().is_empty());
    assert!(fallback_glyphs(&l, id).is_empty());
    // a collection without a fallback lays out as before
    let mut plain = FontCollection::new();
    let s = plain.add(sans());
    plain.set_fallbacks(vec![s]);
    let a = lay(&plain, "a\u{1F600}b");
    assert!(a.glyphs.iter().any(|g| g.glyph == GlyphId(0)), "the box of a missing glyph");
}

#[test]
fn mixed_scripts_go_by_cluster_and_by_word() {
    let (fonts, fake, id) = setup();
    // CJK breaks between every character: one glyph each; an Arabic and a
    // Hebrew word: one glyph per word, so the browser can join the letters
    let text = "漢字 עברית العربية ok";
    let l = lay(&fonts, text);
    assert_eq!(fake.texts(), vec!["漢", "字", "עברית", "العربية"]);
    assert!(fake.asked().iter().all(|a| !a.1.emoji));
    assert_eq!(fallback_glyphs(&l, id).len(), 4);
    // carets still stop between the letters of a word
    let start = text.find('ע').unwrap();
    for (i, (offset, _)) in "עברית".char_indices().enumerate() {
        assert!(caret_places(&l).contains(&(start + offset)), "letter {i}");
    }
    // the word's advance (5 letters at 0.8 em) is shared between its letters
    let word = lay(&fonts, "עברית");
    assert!((word.width - 80.0).abs() < 0.01, "{}", word.width);
    let xs: Vec<f32> = "עברית".char_indices().map(|(i, _)| word.caret(i).0).collect();
    // right to left: each caret 16 px left of the one before
    for w in xs.windows(2) {
        assert!((w[0] - w[1] - 16.0).abs() < 0.01, "{xs:?}");
    }
    // a text glyph takes the text colour
    let g = fallback_glyphs(&l, id)[0].1;
    assert!(fonts.get(id).unwrap().glyph_uses_foreground(g));
}

#[test]
fn letter_spacing_and_styles() {
    let (fonts, fake, id) = setup();
    let bold = TextStyle { font: FontId(0).with_synth_weight(300), size: 20.0, letter_spacing: 2.0, ..TextStyle::default() };
    let l = layout(&fonts, &[Span { text: "עב\u{1F600}", style: bold }], &LayoutOptions::default());
    // with letter spacing every cluster goes alone
    assert_eq!(fake.texts(), vec!["ע", "ב", "\u{1F600}"]);
    assert!(fake.asked().iter().all(|a| a.1.weight == 700));
    assert_eq!(fallback_glyphs(&l, id).len(), 3);
    // 0.8 + 0.8 + 1.2 em and three letter spacings
    assert!((l.width - (16.0 + 16.0 + 24.0 + 6.0)).abs() < 0.01, "{}", l.width);
}

#[test]
fn a_cluster_the_fallback_lacks_keeps_its_box() {
    let (fonts, fake, id) = setup();
    let l = lay(&fonts, "a\u{E000}b");
    assert!(fake.texts().is_empty());
    assert!(fallback_glyphs(&l, id).is_empty());
    assert!(l.glyphs.iter().any(|g| g.glyph == GlyphId(0)));
}

#[test]
fn lines_break_around_the_glyph_not_inside() {
    let (fonts, _fake, id) = setup();
    let style = TextStyle { font: FontId(0), size: 20.0, ..TextStyle::default() };
    let text = "\u{1F469}\u{200D}\u{1F4BB} \u{1F1F3}\u{1F1F4} \u{1F44B}\u{1F3FD}";
    let l = layout(&fonts, &[Span { text, style }], &LayoutOptions { max_width: Some(30.0), ..Default::default() });
    assert_eq!(l.lines.len(), 3);
    assert_eq!(fallback_glyphs(&l, id).len(), 3);
    for line in &l.lines {
        assert!(rf_text::grapheme::is_boundary(text, line.start));
    }
}

#[test]
fn turning_the_fallback_off() {
    let (mut fonts, fake, id) = setup();
    assert_eq!(fonts.set_cluster_fallback(None), None);
    assert_eq!(fonts.cluster_fallback(), None);
    let l = lay(&fonts, "\u{1F600}");
    assert!(fake.texts().is_empty());
    assert!(fallback_glyphs(&l, id).is_empty());
}
