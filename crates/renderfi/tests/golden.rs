//! Golden tests: render known scenes and compare with stored results.
//!
//! - `<name>.txt`: the tree dump (layout as text). Readable diffs.
//! - `<name>.hash`: a hash of the pixels (fatmap output is the same on every
//!   machine, thread count and SIMD level).
//!
//! On a mismatch the actual files go to `out/golden/` for a look.
//! Run with `RF_BLESS=1` to accept the new output (see `rf_testkit::Golden`).

mod common;

use common::{modeler, modeler_app};
use renderfi::Ui;
use rf_testkit::Golden;
use std::path::PathBuf;

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

/// The modeler at a size, after its first frames, must look as stored.
fn check(name: &str, theme: &str, lang: &str, size: (f32, f32)) {
    let mut app = modeler_app::open(theme, lang, size);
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

#[test]
fn theme_swap_at_runtime_matches_fresh_load() {
    let mut a = Ui::with_threads(1);
    modeler::load(&mut a, "dark", "en");
    a.render(800, 600, 1.0);
    modeler::set_theme(&mut a, "light");
    let swapped = a.render(800, 600, 1.0).hash();
    let mut b = Ui::with_threads(1);
    modeler::load(&mut b, "light", "en");
    assert_eq!(swapped, b.render(800, 600, 1.0).hash());
}
