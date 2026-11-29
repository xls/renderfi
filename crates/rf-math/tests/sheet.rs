//! Goldens of the formula sheet (dark and light), and the code of the
//! guide (docs/guide/math.md), which is the example `examples/math.rs`.
//!
//! The pictures go to `out/math/` for a look. `RF_BLESS=1` stores new
//! goldens (`rf_testkit::Golden`).

use rf_testkit::{Golden, TestApp};
use std::path::PathBuf;

#[allow(dead_code)]
#[path = "../examples/math.rs"]
mod example;

fn check(name: &str, theme: &str) {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let golden = Golden::new(here.join("tests/golden"), here.join("../../out/golden"));
    let mut app = TestApp::new(example::sheet_ui(theme), (), example::SHEET_SIZE);
    let out = here.join("../../out/math");
    std::fs::create_dir_all(&out).unwrap();
    app.save_screenshot(&out.join(format!("{name}.png")));
    app.expect_golden(&golden, name);
    app.expect_no_problems();
}

#[test]
fn formula_sheet_dark() {
    check("math-sheet-dark", "dark");
}

#[test]
fn formula_sheet_light() {
    check("math-sheet-light", "light");
}

#[test]
fn the_guide_code_runs() {
    let (spoken, clip, (width, ascent, descent, glyphs)) = example::guide();
    assert_eq!(spoken, "A equals fraction pi d squared over 4 end fraction");
    let clip = clip.expect("the pressed formula");
    assert_eq!(clip.text, r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}");
    assert!(clip.html.unwrap().starts_with("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mi>x</mi><mo>=</mo><mfrac>"));
    assert_eq!(glyphs, 2);
    assert!(width > 10.0 && ascent > 20.0 && descent > 10.0);
    // the app's own font: one with a MATH table is taken, a text font is not
    let lm = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts/latinmodern-math.otf")).unwrap();
    assert!(example::ui_with_font(lm).is_ok());
    let noto = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    assert_eq!(example::ui_with_font(noto).err().as_deref(), Some("the font has no MATH table"));
}

#[test]
fn the_guide_editor_runs() {
    let (mathml, tex) = example::editor();
    assert_eq!(tex, r"E=mc^2+\frac{1}{2}");
    assert!(mathml.starts_with("<math") && mathml.contains("<mfrac><mrow><mn>1</mn></mrow><mrow><mn>2</mn></mrow></mfrac>"), "{mathml}");
}

#[test]
fn a_redraw_paints_no_formula_and_an_edit_paints_one() {
    let t = example::timings();
    assert_eq!(t.painted, (0, 1), "{t:?}");
    // a redraw is far cheaper than the first frame
    assert!(t.redraw < (t.first_update + t.first_list) / 2.0, "{t:?}");
}
