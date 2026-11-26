//! The `MATH` table of Latin Modern Math (the font rf-math bundles).

use rf_text::{Font, FontBytes, GlyphId, MathConstant as C, MathCorner};

static LM: &[u8] = include_bytes!("../../rf-math/fonts/latinmodern-math.otf");

fn font() -> Font {
    Font::from_font_bytes(FontBytes::from_static(LM), 0).expect("Latin Modern Math parses")
}

/// The lowest and highest y of an outline.
struct Bounds(f32, f32);

impl rf_text::OutlineSink for Bounds {
    fn move_to(&mut self, _: f32, y: f32) {
        self.line_to(0.0, y);
    }
    fn line_to(&mut self, _: f32, y: f32) {
        self.0 = self.0.min(y);
        self.1 = self.1.max(y);
    }
    fn quad_to(&mut self, _: f32, cy: f32, _: f32, y: f32) {
        self.line_to(0.0, cy);
        self.line_to(0.0, y);
    }
    fn cubic_to(&mut self, _: f32, y1: f32, _: f32, y2: f32, _: f32, y: f32) {
        self.line_to(0.0, y1);
        self.line_to(0.0, y2);
        self.line_to(0.0, y);
    }
    fn close(&mut self) {}
}

#[test]
fn a_text_font_has_no_math_table() {
    let noto = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    assert!(Font::from_bytes(noto).unwrap().math().is_none());
}

#[test]
fn constants_match_the_font() {
    let f = font();
    let m = f.math().expect("a MATH table");
    assert_eq!(f.metrics().units_per_em, 1000);
    // the values of Latin Modern Math 1.959
    assert_eq!(m.constant(C::ScriptPercentScaleDown), 70.0);
    assert_eq!(m.constant(C::ScriptScriptPercentScaleDown), 50.0);
    assert_eq!(m.constant(C::DelimitedSubFormulaMinHeight), 1300.0);
    assert_eq!(m.constant(C::DisplayOperatorMinHeight), 1300.0);
    assert_eq!(m.constant(C::AxisHeight), 250.0);
    assert_eq!(m.constant(C::FractionRuleThickness), 40.0);
    assert_eq!(m.constant(C::RadicalRuleThickness), 40.0);
    assert_eq!(m.constant(C::SubscriptShiftDown), 247.0);
    assert_eq!(m.constant(C::SuperscriptShiftUp), 363.0);
    assert_eq!(m.constant(C::RadicalDegreeBottomRaisePercent), 60.0);
    assert_eq!(m.constant(C::RadicalKernAfterDegree), -556.0);
}

#[test]
fn glyph_info() {
    let f = font();
    let m = f.math().unwrap();
    let g = |c: char| f.glyph_id(c).unwrap();
    // italic f leans to the right, an upright digit does not
    assert!(m.italic_correction(g('𝑓')) > 30.0);
    assert_eq!(m.italic_correction(g('1')), 0.0);
    // the integral has a big italic correction (where its limits go)
    assert!(m.italic_correction(g('∫')) > 100.0);
    // the accent position of an italic letter is right of its middle
    let a = m.top_accent(g('𝑑')).expect("top accent of italic d");
    assert!(a > f.advance(g('𝑑')) * 0.5, "{a}");
    assert!(m.top_accent(GlyphId(0)).is_none());
    // bigger brackets are extended shapes, a letter is not
    let big = m.variants(g('('), true).last().unwrap().0;
    assert!(m.is_extended_shape(big));
    assert!(!m.is_extended_shape(g('x')));
    // no kerning for a glyph without data
    assert_eq!(m.kern(GlyphId(0), MathCorner::TopRight, 0.0), 0.0);
}

#[test]
fn variants_and_assembly() {
    let f = font();
    let m = f.math().unwrap();
    let paren = f.glyph_id('(').unwrap();
    let sizes: Vec<(GlyphId, f32)> = m.variants(paren, true).collect();
    assert!(sizes.len() >= 5, "{sizes:?}");
    assert!(sizes.windows(2).all(|w| w[0].1 < w[1].1), "variants grow: {sizes:?}");
    // the size of a variant is the height of its outline
    for &(g, size) in &sizes {
        let mut b = Bounds(f32::MAX, f32::MIN);
        assert!(f.outline(g, &mut b));
        assert!(((b.1 - b.0) - size).abs() < 2.0, "glyph {g:?}: outline {} high, table says {size}", b.1 - b.0);
    }
    // a bracket builds from a bottom hook, an extender and a top hook
    let parts = m.assembly(paren, true);
    assert_eq!(parts.len(), 3);
    assert_eq!(parts.iter().map(|p| p.extender).collect::<Vec<_>>(), [false, true, false]);
    assert!(parts.iter().all(|p| p.advance > 0.0));
    assert!(m.min_connector_overlap() > 0.0);
    // a brace has a middle piece
    assert_eq!(m.assembly(f.glyph_id('{').unwrap(), true).len(), 5);
    // the radical grows up, an arrow and an overbrace grow sideways
    assert!(m.variants(f.glyph_id('√').unwrap(), true).count() >= 4);
    assert!(!m.assembly(f.glyph_id('→').unwrap(), false).is_empty());
    assert!(m.variants(f.glyph_id('⏞').unwrap(), false).count() >= 2);
    // nothing for a letter, or the wrong direction
    assert_eq!(m.variants(f.glyph_id('x').unwrap(), true).count(), 0);
    assert!(m.assembly(f.glyph_id('x').unwrap(), true).is_empty());
    assert!(m.assembly(paren, false).is_empty());
    // the hat has wider forms
    assert!(m.variants(f.glyph_id('\u{302}').unwrap(), false).count() >= 3);
}

#[test]
fn a_cut_table_never_panics() {
    let paren = font().glyph_id('(').unwrap();
    // cut the file at many places
    for cut in (0..LM.len()).step_by(LM.len() / 300) {
        let Ok(f) = Font::from_bytes(LM[..cut].to_vec()) else { continue };
        if let Some(m) = f.math() {
            let _ = m.constant(C::AxisHeight);
            let _ = m.italic_correction(paren);
            let _ = m.variants(paren, true).count();
            let _ = m.assembly(paren, true);
            let _ = m.kern(paren, MathCorner::TopLeft, 10.0);
        }
    }
}
