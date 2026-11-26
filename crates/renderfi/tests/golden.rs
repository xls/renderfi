//! Golden tests: render known scenes and compare with stored results.
//!
//! - `<name>.txt`: the tree dump (layout as text). Readable diffs.
//! - `<name>.hash`: a hash of the pixels (fatmap output is the same on every
//!   machine, thread count and SIMD level).
//!
//! On a mismatch the actual files go to `out/golden/` for a look.
//! Run with `RF_BLESS=1` to accept the new output.

mod common;

use common::modeler;
use renderfi::Ui;
use std::path::PathBuf;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/golden")
}

fn check(name: &str, ui: &mut Ui, width: u32, height: u32) {
    let surface = ui.render(width, height, 1.0);
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{name}: style warnings: {warnings:#?}");
    let dump = ui.dump_tree();
    let hash = format!("{:016x}\n", surface.hash());
    let (txt, hsh) = (golden_dir().join(format!("{name}.txt")), golden_dir().join(format!("{name}.hash")));

    if std::env::var("RF_BLESS").is_ok() {
        std::fs::write(&txt, &dump).unwrap();
        std::fs::write(&hsh, &hash).unwrap();
        return;
    }
    let want_dump = std::fs::read_to_string(&txt).unwrap_or_default();
    let want_hash = std::fs::read_to_string(&hsh).unwrap_or_default();
    if dump != want_dump || hash != want_hash {
        std::fs::create_dir_all(out_dir()).unwrap();
        surface.write_png(&out_dir().join(format!("{name}.png"))).unwrap();
        std::fs::write(out_dir().join(format!("{name}.txt")), &dump).unwrap();
        let first_diff = dump.lines().zip(want_dump.lines()).position(|(a, b)| a != b);
        panic!(
            "{name}: output changed (layout same: {}, pixels same: {}). First differing dump line: {:?}.\n\
             Actual output is in out/golden/. If the change is intended, run with RF_BLESS=1.",
            dump == want_dump,
            hash == want_hash,
            first_diff.map(|i| i + 1)
        );
    }
}

#[test]
fn modeler_dark_english() {
    let mut ui = Ui::with_threads(0);
    modeler::load_sized(&mut ui, "dark", "en", 1600.0, 1000.0);
    check("modeler-dark-en", &mut ui, 1600, 1000);
}

#[test]
fn modeler_light_german() {
    let mut ui = Ui::with_threads(0);
    modeler::load_sized(&mut ui, "light", "de", 1600.0, 1000.0);
    check("modeler-light-de", &mut ui, 1600, 1000);
}

#[test]
fn modeler_narrow_window_uses_media_query() {
    let mut ui = Ui::with_threads(0);
    modeler::load_sized(&mut ui, "dark", "en", 860.0, 640.0);
    check("modeler-narrow", &mut ui, 860, 640);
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
