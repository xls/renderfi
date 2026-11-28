//! Colour glyphs, emoji sequences and font fallback, with the small emoji
//! fonts under `tests/fonts` (see `scripts/make_test_emoji_fonts.py`).

use rf_text::system::FontIndex;
use rf_text::{
    Brush, ColorPainter, CompositeMode, Font, FontCollection, FontId, GlyphId, GlyphKind, LayoutOptions, Span, TextLayout, TextStyle, layout,
};

const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
const THUMB_TONE: &str = "\u{1F44D}\u{1F3FD}";
const FLAGS: &str = "\u{1F1E9}\u{1F1EA}\u{1F1EF}\u{1F1F5}";
const KEYCAP: &str = "1\u{FE0F}\u{20E3}";

fn asset(name: &str) -> Font {
    let path = format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

fn emoji_font(name: &str) -> Font {
    let path = format!("{}/tests/fonts/{name}-subset.ttf", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

/// Noto Sans as the text font, with one emoji font in the fallback chain.
fn coll(emoji: &str) -> (FontCollection, FontId, FontId) {
    let mut fc = FontCollection::new();
    let sans = fc.add(asset("NotoSans-Regular.ttf"));
    let color = fc.add(emoji_font(emoji));
    fc.set_fallbacks(vec![sans, color]);
    (fc, sans, color)
}

fn lay(fc: &FontCollection, text: &str, width: Option<f32>) -> TextLayout {
    let style = TextStyle { font: FontId(0), size: 20.0, ..TextStyle::default() };
    layout(fc, &[Span { text, style }], &LayoutOptions { max_width: width, ..Default::default() })
}

/// The glyphs that draw something in colour: (cluster, glyph).
fn color_glyphs(l: &TextLayout) -> Vec<(usize, GlyphId)> {
    l.glyphs.iter().filter(|g| g.font.is_color()).map(|g| (g.cluster, g.glyph)).collect()
}

/// Every cluster offset a caret can be at.
fn caret_places(l: &TextLayout) -> Vec<usize> {
    let mut v: Vec<usize> = l.glyphs.iter().map(|g| g.cluster).collect();
    v.dedup();
    v
}

const LAYERED: [&str; 2] = ["NotoColrV1", "TwemojiColrV0"];

#[test]
fn glyph_kinds() {
    let face = |f: &Font| f.glyph_kind(f.glyph_id('\u{1F600}').unwrap());
    assert_eq!(face(&emoji_font("NotoColrV1")), GlyphKind::Layers);
    assert_eq!(face(&emoji_font("TwemojiColrV0")), GlyphKind::Layers);
    assert_eq!(face(&emoji_font("NotoCbdt")), GlyphKind::Bitmap);
    assert_eq!(face(&emoji_font("NotoSbix")), GlyphKind::Bitmap);
    assert_eq!(face(&emoji_font("TwemojiSvg")), GlyphKind::Svg);
    let sans = asset("NotoSans-Regular.ttf");
    assert!(!sans.has_color());
    assert_eq!(sans.glyph_kind(sans.glyph_id('a').unwrap()), GlyphKind::Outline);
    // a colour font can have plain glyphs too: the space
    let f = emoji_font("NotoColrV1");
    assert!(f.has_color() && f.color_uses_foreground());
    assert_eq!(f.glyph_kind(f.glyph_id(' ').unwrap()), GlyphKind::Outline);
    assert!(!emoji_font("NotoCbdt").color_uses_foreground());
}

#[test]
fn bitmap_strikes() {
    for name in ["NotoCbdt", "NotoSbix"] {
        let f = emoji_font(name);
        let g = f.glyph_id('\u{1F600}').unwrap();
        // one strike of 109 pixels per em: every size gets it
        for ppem in [8.0, 109.0, 500.0] {
            let b = f.bitmap_glyph(g, ppem).unwrap();
            assert_eq!(b.ppem, 109, "{name}");
            assert_eq!(&b.data[..8], b"\x89PNG\r\n\x1a\n", "{name}");
            assert_eq!((b.left, b.top), (0.0, 101.0), "{name}");
        }
        assert!(f.bitmap_glyph(f.glyph_id(' ').unwrap(), 20.0).is_none());
        assert!(f.bitmap_glyph(GlyphId(60000), 20.0).is_none());
    }
    let f = emoji_font("TwemojiSvg");
    let doc = f.svg_glyph(f.glyph_id('\u{2764}').unwrap()).unwrap();
    assert!(doc.starts_with(b"<svg"));
}

/// Counts what a layered glyph asks a painter to do.
#[derive(Default)]
struct Count {
    glyphs: usize,
    solid: usize,
    gradients: usize,
    transforms: usize,
    layers: usize,
    depth: i32,
    foreground: usize,
}

impl ColorPainter for Count {
    fn push_transform(&mut self, _: [f32; 6]) {
        self.transforms += 1;
        self.depth += 1;
    }
    fn pop_transform(&mut self) {
        self.depth -= 1;
    }
    fn push_clip_glyph(&mut self, _: GlyphId) {
        self.glyphs += 1;
        self.depth += 1;
    }
    fn push_clip_box(&mut self, _: [f32; 4]) {
        self.depth += 1;
    }
    fn pop_clip(&mut self) {
        self.depth -= 1;
    }
    fn fill(&mut self, brush: &Brush) {
        match brush {
            Brush::Solid(c) => {
                self.solid += 1;
                self.foreground += (*c == 0x1234_5678) as usize;
            }
            Brush::Linear { stops, .. } | Brush::Radial { stops, .. } | Brush::Sweep { stops, .. } => {
                assert!(!stops.is_empty() && stops.windows(2).all(|w| w[0].offset <= w[1].offset));
                self.gradients += 1;
            }
        }
    }
    fn push_layer(&mut self, _: CompositeMode) {
        self.layers += 1;
        self.depth += 1;
    }
    fn pop_layer(&mut self) {
        self.depth -= 1;
    }
}

#[test]
fn colr_paint_graphs() {
    // version 0: a stack of solid layers
    let f = emoji_font("TwemojiColrV0");
    let mut c = Count::default();
    assert!(f.paint_color_glyph(f.glyph_id('\u{1F600}').unwrap(), 0xFF00_0000, &mut c));
    assert!(c.glyphs >= 3 && c.solid == c.glyphs && c.gradients == 0 && c.depth == 0, "{} layers", c.glyphs);
    // version 1: gradients, and a clip box
    let f = emoji_font("NotoColrV1");
    let g = f.glyph_id('\u{1F600}').unwrap();
    let mut c = Count::default();
    assert!(f.paint_color_glyph(g, 0xFF00_0000, &mut c));
    assert!(c.glyphs >= 3 && c.gradients >= 1 && c.depth == 0, "{} glyphs, {} gradients", c.glyphs, c.gradients);
    assert!(f.color_clip_box(g).is_some());
    // not a colour glyph: nothing is painted
    let mut c = Count::default();
    assert!(!f.paint_color_glyph(f.glyph_id(' ').unwrap(), 0, &mut c));
    assert_eq!(c.glyphs + c.solid, 0);
    // every colour glyph of both fonts walks without a panic and closes what it opens
    for name in LAYERED {
        let f = emoji_font(name);
        let mut painted = 0;
        for g in 0..f.glyph_count() {
            let mut c = Count::default();
            if f.paint_color_glyph(GlyphId(g), 0x1234_5678, &mut c) {
                painted += 1;
                assert_eq!(c.depth, 0, "{name} glyph {g}");
            }
        }
        assert!(painted > 20, "{name}: {painted}");
    }
}

#[test]
fn broken_colour_tables_never_panic() {
    for name in ["NotoColrV1", "TwemojiColrV0", "NotoCbdt", "NotoSbix", "TwemojiSvg"] {
        let path = format!("{}/tests/fonts/{name}-subset.ttf", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(path).unwrap();
        let mut seed = 0x9E37_79B9u32;
        for round in 0..300 {
            let mut d = data.clone();
            // flip a few bytes anywhere, or cut the file short
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = seed as usize % d.len();
                d[at] = (seed >> 24) as u8;
            }
            if round % 5 == 0 {
                d.truncate(seed as usize % d.len());
            }
            let Ok(f) = Font::from_bytes(d) else { continue };
            for g in (0..f.glyph_count().min(700)).step_by(7) {
                let g = GlyphId(g);
                let _ = f.glyph_kind(g);
                let _ = f.paint_color_glyph(g, 0, &mut Count::default());
                let _ = f.bitmap_glyph(g, 20.0);
                let _ = f.svg_glyph(g);
                let _ = f.color_clip_box(g);
            }
        }
    }
}

#[test]
fn an_emoji_comes_from_the_colour_font() {
    for name in ["NotoColrV1", "TwemojiColrV0", "NotoCbdt"] {
        let (fc, sans, color) = coll(name);
        let l = lay(&fc, "a\u{1F600}b", None);
        assert_eq!(l.glyphs[0].font, sans);
        assert_eq!(l.glyphs[1].font, FontId(color.0 | FontId::COLOR), "{name}");
        assert_eq!(l.glyphs[2].font, sans);
        assert_eq!(caret_places(&l), [0, 1, 5, 6]);
        // the emoji is about as wide as it is tall
        let w = l.glyphs[2].x - l.glyphs[1].x;
        assert!((18.0..=28.0).contains(&w), "{name}: {w}");
        // a fallback font does not change the line height
        assert_eq!(l.height, lay(&fc, "ab", None).height, "{name}");
    }
}

#[test]
fn sequences_join_into_one_glyph() {
    for name in ["NotoColrV1", "TwemojiColrV0"] {
        let (fc, _, color) = coll(name);
        let single = lay(&fc, "\u{1F468}", None).width;
        for (seq, what) in [(FAMILY, "family"), (THUMB_TONE, "skin tone"), (KEYCAP, "keycap"), ("\u{1F1E9}\u{1F1EA}", "flag")] {
            let l = lay(&fc, seq, None);
            let drawn = color_glyphs(&l);
            assert_eq!(drawn.len(), 1, "{name} {what}: {drawn:?}");
            assert_eq!(drawn[0].0, 0);
            // one caret place before it and one after
            assert_eq!(caret_places(&l), [0, seq.len()], "{name} {what}");
            assert!(l.width < single * 1.3, "{name} {what}: {} wide, one emoji is {single}", l.width);
            // it is not the glyph of the first character alone
            let first = seq.chars().next().unwrap();
            assert_ne!(Some(drawn[0].1), fc.get(color).unwrap().glyph_id(first), "{name} {what}");
        }
    }
    // the bitmap font has fewer glyphs: skin tone, keycap and flag
    let (fc, _, _) = coll("NotoCbdt");
    for seq in [THUMB_TONE, KEYCAP, "\u{1F1E9}\u{1F1EA}"] {
        let l = lay(&fc, seq, None);
        assert_eq!(color_glyphs(&l).len(), 1, "{seq:?}");
        assert_eq!(caret_places(&l), [0, seq.len()]);
    }
}

#[test]
fn flags_pair_up_and_text_stays_text() {
    let (fc, sans, _) = coll("NotoColrV1");
    let l = lay(&fc, FLAGS, None);
    assert_eq!(color_glyphs(&l).iter().map(|g| g.0).collect::<Vec<_>>(), [0, 8]);
    assert_eq!(caret_places(&l), [0, 8, 16]);
    // a digit is text; with the emoji selector and the keycap mark it is a keycap
    let l = lay(&fc, "1 1\u{FE0F}\u{20E3}", None);
    assert_eq!(l.glyphs[0].font, sans);
    assert!(l.glyphs[2].font.is_color());
    assert_eq!(caret_places(&l), [0, 1, 2, 9]);
    // a keycap without the selector works too
    assert_eq!(color_glyphs(&lay(&fc, "1\u{20E3}", None)).len(), 1);
    // selectors and joiners draw nothing and take no room
    let plain = lay(&fc, "\u{1F600}", None);
    let with = lay(&fc, "\u{1F600}\u{FE0F}", None);
    assert_eq!(plain.width, with.width);
    assert_eq!(color_glyphs(&with).len(), 1);
    assert_eq!(caret_places(&with), [0, 7]);
    // marks still join their base, in the text font
    let l = lay(&fc, "e\u{301}x", None);
    assert_eq!(caret_places(&l), [0, 3, 4]);
    assert!(l.glyphs.iter().all(|g| !g.font.is_color()));
}

#[test]
fn a_line_never_breaks_inside_a_cluster() {
    let (fc, _, _) = coll("NotoColrV1");
    let text = format!("{FAMILY}{FAMILY} {FLAGS}{THUMB_TONE}{KEYCAP}e\u{301}\u{302}");
    let ends: Vec<usize> = rf_text::grapheme::graphemes(&text).scan(0, |at, g| {
        *at += g.len();
        Some(*at)
    }).collect();
    for width in [1.0, 10.0, 25.0, 40.0, 70.0, 200.0] {
        let l = lay(&fc, &text, Some(width));
        for line in &l.lines {
            assert!(line.start == 0 || ends.contains(&line.start), "width {width}: a line starts inside a cluster at {}", line.start);
        }
        if width < 25.0 {
            assert!(l.lines.len() >= 7, "width {width}: {} lines", l.lines.len());
        }
    }
    // hit testing and carets only know cluster edges
    let l = lay(&fc, &text, None);
    for x in 0..(l.width as usize + 10) {
        let at = l.hit_test(x as f32, 5.0);
        assert!(at == 0 || ends.contains(&at), "hit at {at}");
    }
    for at in 0..text.len() {
        let snapped = rf_text::grapheme::floor_boundary(&text, at);
        assert_eq!(l.caret(at).0, l.caret(snapped).0, "offset {at}");
    }
}

#[test]
fn system_fonts_fill_in_missing_characters() {
    // the test fonts as "the system": no emoji font is added by hand
    let dir = std::path::PathBuf::from(format!("{}/tests/fonts", env!("CARGO_MANIFEST_DIR")));
    let mut fc = FontCollection::new();
    let sans = fc.add(asset("NotoSans-Regular.ttf"));
    fc.set_fallbacks(vec![sans]);
    let before = lay(&fc, "a\u{1F600}", None);
    assert_eq!(before.glyphs[1].glyph, GlyphId(0), "no font has it: the notdef glyph");
    fc.set_system_fonts(FontIndex::scan(&[dir], None));
    let l = lay(&fc, &format!("a\u{1F600}{FAMILY}b"), None);
    let emoji = l.glyphs[1].font;
    assert!(emoji.is_color() && emoji.0 & FontId::SYSTEM != 0, "{emoji:?}");
    assert!(fc.get(emoji).unwrap().has_color());
    assert_eq!(color_glyphs(&l).len(), 2, "the family joins in the system font too");
    assert_eq!(l.glyphs[0].font, sans);
    assert_eq!(l.glyphs.iter().rev().nth(1).unwrap().font, sans, "text after the emoji is back in the text font");
    // families by name: an added font first, then the system
    assert_eq!(fc.match_family("noto sans", 400, false), Some(sans));
    assert_eq!(fc.match_family("Noto Sans", 700, true), Some(FontId(sans.0 | FontId::BOLD | FontId::OBLIQUE)));
    let named = fc.match_family("Twemoji Mozilla", 400, false).unwrap();
    assert!(named.0 & FontId::SYSTEM != 0);
    assert!(fc.match_family("No Such Family", 400, false).is_none());
    // a bold face made by drawing: wider ink, and a little wider advance
    // (as a real bold face has)
    let regular = lay(&fc, "l", None);
    let style = TextStyle { font: FontId(sans.0 | FontId::BOLD), size: 20.0, ..TextStyle::default() };
    let bold = layout(&fc, &[Span { text: "l", style }], &LayoutOptions::default());
    let grows = fc.get(sans).unwrap().synth_advance(300) * 20.0;
    assert!(grows > 0.0 && (bold.width - regular.width - grows).abs() < 1e-3, "{} {} {grows}", bold.width, regular.width);
    assert_eq!(bold.glyphs[0].font, FontId(sans.0 | FontId::BOLD));
}
