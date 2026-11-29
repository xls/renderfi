//! Golden tests of the modeler's UI with its timeline panel: the tree
//! dump and a hash of the pixels must stay as stored (see
//! `rf_testkit::Golden`). On a mismatch the actual files go to
//! `out/golden/`.

#[path = "../src/modeler.rs"]
mod modeler;
mod app;

use renderfi::Ui;
use rf_testkit::Golden;
use std::path::PathBuf;

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

/// The modeler at a size, after its first frames, must look as stored.
fn check(name: &str, theme: &str, lang: &str, size: (f32, f32)) {
    let mut app = app::open(theme, lang, size);
    app.expect_golden(&golden(), name);
    app.expect_no_problems();
}

#[test]
fn modeler_dark_english() {
    check("modeler-dark-en", "dark", "en", (1600.0, 1000.0));
}

#[test]
fn modeler_light_german() {
    check("modeler-light-de", "light", "de", (1600.0, 1000.0));
}

#[test]
fn modeler_narrow_window_uses_media_query() {
    check("modeler-narrow", "dark", "en", (860.0, 640.0));
}

/// Add the small Arabic and Hebrew fonts of rf-text's tests behind the
/// default fonts (scripts/make_test_bidi_fonts.py).
fn add_rtl_fonts(ui: &mut Ui) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../crates/rf-text/tests/fonts");
    let fonts = ui.fonts_mut();
    let mut chain = fonts.fallbacks().to_vec();
    for name in ["NotoSansArabicUI-subset.ttf", "NotoSansHebrew-subset.ttf"] {
        let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        chain.push(fonts.add(renderfi::Font::from_bytes(bytes).unwrap()));
    }
    fonts.set_fallbacks(chain);
}

/// The modeler in Arabic with `dir="rtl"` on its root: every panel, menu,
/// tree, slider and text field is mirrored.
#[test]
fn modeler_right_to_left() {
    let mut app = app::open("dark", "ar", (1600.0, 1000.0));
    add_rtl_fonts(&mut app.ui);
    let root = app.ui.context().root().unwrap();
    app.ui.set(root, "dir", "rtl").unwrap();
    app.settle();
    app.expect_golden(&golden(), "modeler-rtl-ar");
    app.expect_no_problems();
}
