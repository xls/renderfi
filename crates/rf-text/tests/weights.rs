//! CSS `font-weight` from 100 to 900: the face of a family that is nearest
//! by the CSS rule, and a bold made by drawing when the family has none.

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
    for (weight, face) in [(100, regular), (300, regular), (400, regular), (500, regular), (600, bold), (700, bold), (900, bold)] {
        assert_eq!(fc.styled_weight(regular, weight, false), face, "weight {weight}");
        assert_eq!(fc.styled_weight(bold, weight, false), face, "weight {weight} from the bold face");
    }
    // no italic face: the nearest weight, slanted by drawing
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(bold.0 | FontId::OBLIQUE));
    // asked again: the remembered answer
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(bold.0 | FontId::OBLIQUE));
    // a family list with a weight
    assert_eq!(fc.match_css_weight("\"No Such\", 'Noto Sans', serif", 800, false, regular, regular), bold);
    assert_eq!(fc.match_css_weight("sans-serif", 300, false, regular, regular), regular);
    assert_eq!(fc.match_css_weight("nothing here", 650, false, regular, regular), bold);
    // the old calls say the same as weight 700
    assert_eq!(fc.styled(regular, true, false), fc.styled_weight(regular, 700, false));
}

#[test]
fn a_missing_bold_is_made_by_drawing_and_a_missing_light_is_not() {
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    assert_eq!(fc.styled_weight(regular, 500, false), regular);
    assert_eq!(fc.styled_weight(regular, 200, false), regular);
    for weight in [600, 700, 900] {
        assert_eq!(fc.styled_weight(regular, weight, false), FontId(regular.0 | FontId::BOLD), "weight {weight}");
    }
    assert_eq!(fc.styled_weight(regular, 700, true), FontId(regular.0 | FontId::BOLD | FontId::OBLIQUE));
    // a face that is bold already is not made bolder, and not made lighter
    let mut fc = FontCollection::new();
    let bold = fc.add(asset("NotoSans-Bold.ttf"));
    assert_eq!(fc.styled_weight(bold, 900, false), bold);
    assert_eq!(fc.styled_weight(bold, 300, false), bold);
    // the flags of the base do not stick: weight 400 of a face made bold is the face
    let mut fc = FontCollection::new();
    let regular = fc.add(asset("NotoSans-Regular.ttf"));
    assert_eq!(fc.styled_weight(FontId(regular.0 | FontId::BOLD), 400, false), regular);
}
