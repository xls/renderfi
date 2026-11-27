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

/// Add the small Arabic and Hebrew fonts of rf-text's tests behind the
/// default fonts (scripts/make_test_bidi_fonts.py).
fn add_rtl_fonts(ui: &mut Ui) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../rf-text/tests/fonts");
    let fonts = ui.fonts_mut();
    let mut chain = fonts.fallbacks().to_vec();
    for name in ["NotoSansArabicUI-subset.ttf", "NotoSansHebrew-subset.ttf"] {
        let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        chain.push(fonts.add(rf_text::Font::from_bytes(bytes).unwrap()));
    }
    fonts.set_fallbacks(chain);
}

/// The modeler in Arabic with `dir="rtl"` on its root: every panel, menu,
/// tree, slider and text field is mirrored.
#[test]
fn modeler_right_to_left() {
    let mut app = modeler_app::open("dark", "ar", (1600.0, 1000.0));
    add_rtl_fonts(&mut app.ui);
    let root = app.ui.context().root().unwrap();
    app.ui.set(root, "dir", "rtl").unwrap();
    app.settle();
    app.expect_golden(&golden(), "modeler-rtl-ar");
    app.expect_no_problems();
}

/// Paragraphs that mix Arabic, Hebrew and English: joined Arabic letters,
/// lam-alef, marks, brackets and numbers, in both paragraph directions,
/// wrapped, and in a text field with a selection across directions.
#[test]
fn mixed_direction_paragraphs() {
    const MARKUP: &str = r#"<box style="flex-direction: column; padding: 18; gap: 12; background-color: #1d1f23; color: #d8dbe0; font-size: 18; line-height: 1.6">
      <style>
        text, textarea { padding: 6 10; border-radius: 4; background-color: #15171a }
        .rtl { direction: rtl }
        .auto { unicode-bidi: plaintext }
      </style>
      <text>English with العربية (Arabic) and עברית (Hebrew) in one line, 123 and ١٢٣.</text>
      <text class="rtl">السَّلامُ عَلَيْكُم: هذا نص عربي فيه كلمة English وأرقام 2026 (بين قوسين) ثم لا إله إلا الله.</text>
      <text class="rtl">שָׁלוֹם עוֹלָם! זהו טקסט בעברית עם המילה renderfi, המספר 42 וסוגריים [כאלה].</text>
      <text class="auto">abc: the first strong letter is Latin, so this starts at the left אבג.</text>
      <text class="auto">אבג: האות הראשונה עברית, so this starts at the right.</text>
      <text class="rtl" style="text-align: left">text-align: left في فقرة عربية</text>
      <text style="unicode-bidi: bidi-override; direction: rtl">override: abc אבג</text>
      <textarea id="field" class="rtl" style="height: 96">مرحبا world، هذا حقل نص.
second line שלום ولا بأس.</textarea>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    add_rtl_fonts(&mut ui);
    let root = ui.load_markup(MARKUP).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    let mut app = rf_testkit::TestApp::new(ui, (), (640.0, 640.0));
    // select from inside the Arabic word to inside "world": two pieces
    app.click(rf_testkit::id("field"));
    app.press("Ctrl+Home");
    for _ in 0..3 {
        app.press("Right");
    }
    for _ in 0..6 {
        app.press("Shift+Right");
    }
    app.settle();
    app.expect_golden(&golden(), "bidi-paragraphs");
    app.expect_no_problems();
}

/// Every `text-decoration-style`, thin and thick: dots, dashes and waves
/// grow with the thickness, keep their phase across spans of one line and
/// are cut at the ends of the decorated text.
#[test]
fn text_decoration_styles() {
    const MARKUP: &str = r#"<box style="flex-direction: column; padding: 18; gap: 10; background-color: #1d1f23; color: #d8dbe0; font-size: 18">
      <text style="text-decoration: underline">solid underline</text>
      <text style="text-decoration: underline double">double underline</text>
      <text style="text-decoration: underline dotted">dotted underline</text>
      <text style="text-decoration: underline dashed">dashed underline</text>
      <text style="text-decoration: underline wavy #ff6060">wavy underline, misspeled</text>
      <text style="text-decoration: underline overline line-through wavy 3px #4a8cff; font-size: 26">thick waves</text>
      <text style="text-decoration: underline dotted 4px; font-size: 26">thick dots</text>
      <text style="text-decoration: line-through dashed 3px; font-size: 26">thick dashes</text>
      <text style="text-decoration: underline wavy 2px">one wave <span style="color: #ffc040">across a span</span> and on</text>
      <text style="text-decoration: underline wavy; width: 160">a wavy line on text that wraps to more lines</text>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    let mut app = rf_testkit::TestApp::new(ui, (), (420.0, 520.0));
    app.settle();
    app.expect_golden(&golden(), "text-decorations");
    app.expect_no_problems();
}
