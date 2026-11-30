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

/// The ink of a glyph outline: its area and its box, in font units.
struct Ink {
    area: f64,
    start: (f32, f32),
    at: (f32, f32),
    min_x: f32,
    max_x: f32,
}

impl Ink {
    fn to(&mut self, x: f32, y: f32) {
        self.area += (self.at.0 as f64 * y as f64 - x as f64 * self.at.1 as f64) / 2.0;
        self.at = (x, y);
        self.min_x = self.min_x.min(x);
        self.max_x = self.max_x.max(x);
    }
}

impl rf_text::OutlineSink for Ink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = (x, y);
        self.at = (x, y);
        self.min_x = self.min_x.min(x);
        self.max_x = self.max_x.max(x);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (ax, ay) = self.at;
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            self.to(u * u * ax + 2.0 * u * t * cx + t * t * x, u * u * ay + 2.0 * u * t * cy + t * t * y);
        }
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let (ax, ay) = self.at;
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            self.to(u * u * u * ax + 3.0 * u * u * t * c1x + 3.0 * u * t * t * c2x + t * t * t * x, u * u * u * ay + 3.0 * u * u * t * c1y + 3.0 * u * t * t * c2y + t * t * t * y);
        }
    }
    fn close(&mut self) {
        let (x, y) = self.start;
        self.to(x, y);
    }
}

/// (the ink's area in em^2, the width of the ink in em) of `ch` in the
/// face `id`, fitted to the pixels as `fit` says.
fn ink(fc: &FontCollection, id: FontId, ch: char, fit: &rf_text::Fit) -> (f64, f32) {
    let font = fc.get(id).unwrap();
    let upem = font.metrics().units_per_em as f32;
    let mut ink = Ink { area: 0.0, start: (0.0, 0.0), at: (0.0, 0.0), min_x: f32::INFINITY, max_x: f32::NEG_INFINITY };
    assert!(fc.outline(id, font.glyph_id(ch).unwrap(), fit, &mut ink));
    (ink.area.abs() / (upem * upem) as f64, (ink.max_x - ink.min_x) / upem)
}

/// The ink of `ch` at every weight from 100 to 900 in steps of 25, in the
/// faces the collection gives the family of `base`: (area, width) per weight.
fn inks(fc: &FontCollection, base: FontId, ch: char, fit: &rf_text::Fit) -> Vec<(f64, f32)> {
    (100..=900).step_by(25).map(|w| ink(fc, fc.styled_weight(base, w, false), ch, fit)).collect()
}

/// Every step of `values` goes up, and no step is much bigger than the
/// usual one: no jump.
fn assert_even(values: &[f64], what: &str) {
    let steps: Vec<f64> = values.windows(2).map(|w| w[1] - w[0]).collect();
    let mut sorted = steps.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    assert!(median > 0.0, "{what}: {values:?}");
    for (i, s) in steps.iter().enumerate() {
        let at = 100 + 25 * i;
        assert!(*s > 0.0, "{what}: from {at} to {}: it does not grow ({s}): {values:?}", at + 25);
        assert!(*s < median * 2.0, "{what}: from {at} to {}: a jump of {s} (the usual step is {median}): {values:?}", at + 25);
    }
}

#[test]
fn glyphs_change_shape_evenly_from_weight_to_weight() {
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    let bold = fc.add(asset("NotoSans-Bold.ttf"));
    // the face changes between 500 (regular, drawn heavier) and 525 (bold, drawn lighter)
    assert_eq!((fc.styled_weight(regular, 500, false).face(), fc.styled_weight(regular, 525, false).face()), (regular, bold));
    for fit in [rf_text::Fit::default(), rf_text::Fit { ppem: 30.0, hint: true, embolden: 0.0 }] {
        for ch in "aonelVgS8".chars() {
            let all = inks(&fc, regular, ch, &fit);
            let areas: Vec<f64> = all.iter().map(|i| i.0).collect();
            let widths: Vec<f64> = all.iter().map(|i| i.1 as f64).collect();
            // more ink and a wider shape at every step, also where the face
            // changes: the step there is like its neighbours
            assert_even(&areas, &format!("the ink of '{ch}' ({fit:?})"));
            assert_even(&widths, &format!("the width of '{ch}' ({fit:?})"));
            // at the weight of a real face the glyph is that face's
            assert_eq!(all[12], ink(&fc, regular, ch, &fit), "400 is the regular face");
            assert_eq!(all[24], ink(&fc, bold, ch, &fit), "700 is the bold face");
            // half way between the faces: half way between their shapes,
            // from whichever face the weight is drawn
            let half = ink(&fc, fc.styled_weight(regular, 550, false), ch, &fit);
            let mean = (all[12].1 + all[24].1) / 2.0;
            assert!((half.1 - mean).abs() < 0.002, "'{ch}' at 550 is as wide as the mean of both faces: {} and {mean}", half.1);
        }
    }
    // the same shape from both sides: the regular face drawn 150 heavier
    // and the bold face drawn 150 lighter are the same blend ("a" and "o"
    // have the same points in both faces)
    let fit = rf_text::Fit::default();
    for ch in "ao".chars() {
        let (a, b) = (ink(&fc, regular.with_synth_weight(150), ch, &fit), ink(&fc, bold.with_synth_weight(-150), ch, &fit));
        assert!((a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-4, "'{ch}': {a:?} and {b:?}");
    }
}

/// A family with one added face and other weights installed on the
/// system: the weights between them blend the same way.
#[test]
fn installed_faces_blend_with_added_ones() {
    use rf_text::system::FontIndex;
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    fc.set_system_fonts(FontIndex::scan(&[std::path::PathBuf::from(format!("{}/../../assets/fonts", env!("CARGO_MANIFEST_DIR")))], None));
    if fc.system_index().is_none() {
        return; // (a build without system fonts)
    }
    // 700: the installed bold face; 600: that face drawn lighter, on its way to the added regular one
    let bold = fc.styled_weight(regular, 700, false);
    assert!(bold.0 & FontId::SYSTEM != 0 && bold.synth_weight() == 0, "{bold:?}");
    let semi = fc.styled_weight(regular, 600, false);
    assert_eq!((semi.face(), semi.synth_weight()), (bold, -100));
    let (partner, t) = fc.weight_partner(semi).expect("the added regular face");
    assert_eq!(partner, regular);
    assert!((t - 1.0 / 3.0).abs() < 1e-6, "{t}");
    // and from the added face: the installed bold one
    let (partner, t) = fc.weight_partner(regular.with_synth_weight(100)).expect("the installed bold face");
    assert_eq!((partner, t), (bold, 1.0 / 3.0));
    let fit = rf_text::Fit::default();
    for ch in "aonelV".chars() {
        let areas: Vec<f64> = inks(&fc, regular, ch, &fit).iter().map(|i| i.0).collect();
        assert_even(&areas, &format!("the ink of '{ch}'"));
    }
}

/// A family with many weights (Thin, Light, Regular, Medium, Bold and
/// Black, as Noto Sans is installed on Linux): every weight from 100 to 900
/// is drawn from the face that is nearest by the CSS rule, whatever face
/// it starts from. That face is one of the two around the weight, and the
/// blend goes towards the other one without passing it. Before, a weight
/// could start from a face farther away: 250 was the regular face drawn
/// 150 lighter, its blend towards Light stopped at Light, and the text
/// jumped to Light and back while the weight moved.
#[test]
fn every_weight_starts_from_the_nearest_face() {
    let mut fc = FontCollection::new();
    let regular = fc.add_face(asset("NotoSans-Regular.ttf"), "Steps", rf_text::FaceDesc::default());
    let bold = fc.add_face(asset("NotoSans-Bold.ttf"), "Steps", rf_text::FaceDesc { weight: (700, 700), ..rf_text::FaceDesc::default() });
    let mut faces = vec![(regular, 400), (bold, 700)];
    for w in [100, 300, 500, 900] {
        let file = if w < 600 { "NotoSans-Regular.ttf" } else { "NotoSans-Bold.ttf" };
        faces.push((fc.add_face(asset(file), "Steps", rf_text::FaceDesc { weight: (w, w), ..rf_text::FaceDesc::default() }), w));
    }
    let weight_of = |id: FontId| faces.iter().find(|f| f.0 == id.face()).unwrap().1 as i32;
    for want in (100..=900).step_by(25) {
        let ids: Vec<FontId> = faces.iter().map(|f| fc.styled_weight(f.0, want, false)).collect();
        assert!(ids.iter().all(|&i| i == ids[0]), "weight {want}: other faces from other starts: {ids:?}");
        let id = ids[0];
        let (face, made) = (weight_of(id), id.synth_weight());
        assert_eq!(face + made, want as i32, "weight {want}");
        let nearest = faces.iter().map(|f| f.1).min_by_key(|&w| weight_distance(w, want)).unwrap() as i32;
        assert_eq!(face, nearest, "weight {want}");
        // one of the two faces around the weight
        assert!(!faces.iter().any(|f| (f.1 as i32 - face) * made.signum() > 0 && (f.1 as i32 - want as i32) * made.signum() < 0), "weight {want}: a face lies between {face} and the weight");
        if made != 0 && let Some((partner, t)) = fc.weight_partner(id) {
            let other = weight_of(partner);
            assert!((other - face).signum() == made.signum() && made.abs() <= (other - face).abs(), "weight {want}: {face} drawn {made} blends past {other}");
            assert!((t - made as f32 / (other - face) as f32).abs() < 1e-6, "weight {want}: t {t}");
        }
    }
}
