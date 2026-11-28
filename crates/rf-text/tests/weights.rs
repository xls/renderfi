//! CSS `font-weight` from 100 to 900: the face of a family that is nearest
//! by the CSS rule, drawn heavier or lighter when the family has no face of
//! that weight.

use rf_text::system::weight_distance;
use rf_text::{Font, FontCollection, FontId};

fn asset(name: &str) -> Font {
    let path = format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    Font::from_bytes(std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_css_rule_for_the_nearest_weight() {
    let nearest = |want: u16, have: &[u16]| *have.iter().min_by_key(|w| weight_distance(**w, want)).unwrap();
    // 400 and 500 look at each other first, then lighter, then heavier
    assert_eq!(nearest(400, &[300, 500, 700]), 500);
    assert_eq!(nearest(500, &[400, 600]), 400);
    assert_eq!(nearest(450, &[100, 600]), 100);
    // lighter than 400: lighter faces first, the nearest of them
    assert_eq!(nearest(300, &[100, 200, 400]), 200);
    assert_eq!(nearest(300, &[400, 700]), 400);
    // heavier than 500: heavier faces first
    assert_eq!(nearest(600, &[400, 700, 900]), 700);
    assert_eq!(nearest(800, &[400, 700]), 700);
    assert_eq!(weight_distance(700, 700), 0);
}

#[test]
fn a_family_with_two_faces_gives_the_nearest_one() {
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    let bold = fc.add(asset("NotoSans-Bold.ttf"));
    // the nearest face, drawn at the weight that is wanted
    for (weight, face, made) in [(100, regular, -300), (300, regular, -100), (400, regular, 0), (500, regular, 100), (600, bold, -100), (700, bold, 0), (900, bold, 200)] {
        let id = fc.styled_weight(regular, weight, false);
        assert_eq!((id.face(), id.synth_weight()), (face, made), "weight {weight}");
        assert_eq!(fc.styled_weight(bold, weight, false), id, "weight {weight} from the bold face");
    }
    // no italic face: the nearest weight, slanted by drawing
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(bold.0 | FontId::OBLIQUE));
    // asked again: the remembered answer
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(bold.0 | FontId::OBLIQUE));
    // a family list with a weight
    assert_eq!(fc.match_css_weight("\"No Such\", 'Noto Sans', serif", 800, false, regular, regular), bold.with_synth_weight(100));
    assert_eq!(fc.match_css_weight("sans-serif", 300, false, regular, regular), regular.with_synth_weight(-100));
    assert_eq!(fc.match_css_weight("nothing here", 650, false, regular, regular), bold.with_synth_weight(-50));
    // the old calls say the same as weight 700
    assert_eq!(fc.styled(regular, true, false), fc.styled_weight(regular, 700, false));
}

#[test]
fn missing_weights_are_made_by_drawing() {
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    for weight in [100, 200, 500, 600, 700, 900] {
        let id = fc.styled_weight(regular, weight, false);
        assert_eq!((id.face(), id.synth_weight(), id.synth_bold()), (regular, weight as i32 - 400, weight > 400), "weight {weight}");
        assert_eq!(fc.traits(id).weight, weight);
    }
    // 700 from 400 is the bold of before
    assert_eq!(fc.styled_weight(regular, 700, false), FontId(regular.0 | FontId::BOLD));
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(regular.0 | FontId::BOLD | FontId::OBLIQUE));
    // weights come in steps: an animated weight finds few faces
    assert_eq!(fc.styled_weight(regular, 437, false), fc.styled_weight(regular, 425, false));
    assert_eq!(fc.styled_weight(regular, 411, false), regular);
    // a bold face is made bolder, and lighter
    let mut fc = FontCollection::new();
    let bold = fc.add(asset("NotoSans-Bold.ttf"));
    assert_eq!(fc.styled_weight(bold, 900, false).synth_weight(), 200);
    assert_eq!(fc.styled_weight(bold, 300, false).synth_weight(), -400);
    // the flags of the base do not stick: weight 400 of a face made bold is the face
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    assert_eq!(fc.styled_weight(FontId(regular.0 | FontId::BOLD), 400, false), regular);
}

#[test]
fn the_width_of_a_line_follows_the_weight_with_no_jump() {
    use rf_text::{LayoutOptions, Span, TextStyle, layout};
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    fc.add(asset("NotoSans-Bold.ttf"));
    let width = |weight: u16| {
        let style = TextStyle { font: fc.styled_weight(regular, weight, false), size: 30.0, ..TextStyle::default() };
        layout(&fc, &[Span { text: "Variable weight, the quick brown fox", style }], &LayoutOptions::default()).width
    };
    let widths: Vec<f32> = (100..=900).step_by(25).map(width).collect();
    let steps: Vec<f32> = widths.windows(2).map(|w| w[1] - w[0]).collect();
    let mut sorted = steps.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    assert!(median > 0.0, "{widths:?}");
    // wider at every step, and where the face changes (500 to 525) the
    // step is like the others
    for (i, s) in steps.iter().enumerate() {
        let at = 100 + 25 * i;
        assert!(*s > 0.0 && *s < median * 2.5, "from {at} to {}: {s} (median step {median}): {widths:?}", at + 25);
    }
    // a weight between two steps is the nearest step
    assert_eq!(width(437), width(425));
}

#[test]
fn a_monospace_font_keeps_its_columns() {
    use rf_text::{LayoutOptions, Span, TextStyle, layout};
    let mut fc = FontCollection::new();
    let mono = fc.add(asset("NotoSansMono-Regular.ttf"));
    let width = |weight: u16| {
        let style = TextStyle { font: fc.styled_weight(mono, weight, false), size: 20.0, ..TextStyle::default() };
        layout(&fc, &[Span { text: "fn main() {}", style }], &LayoutOptions::default()).width
    };
    for weight in [100, 300, 600, 700, 900] {
        assert_eq!(width(weight), width(400), "weight {weight}");
    }
}
