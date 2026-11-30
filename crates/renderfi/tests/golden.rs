//! Golden tests: render known scenes and compare with stored results.
//!
//! - `<name>.txt`: the tree dump (layout as text). Readable diffs.
//! - `<name>.hash`: a hash of the pixels (fatmap output is the same on every
//!   machine, thread count and SIMD level).
//!
//! On a mismatch the actual files go to `out/golden/` for a look.
//! Run with `RF_BLESS=1` to accept the new output (see `rf_testkit::Golden`).

mod common;

use common::modeler;
use renderfi::Ui;
use rf_testkit::Golden;
use std::path::PathBuf;

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

#[test]
fn theme_swap_at_runtime_matches_fresh_load() {
    let mut a = Ui::with_threads(1);
    a.set_time(0.0);
    modeler::load(&mut a, "dark", "en");
    a.render(800, 600, 1.0);
    modeler::set_theme(&mut a, "light");
    // a new theme starts the transitions of the rules that change (as in a
    // browser, for example the fade of the menu bar): compare after them
    a.render(800, 600, 1.0);
    a.set_time(10.0);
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

/// Round corners with borders, as CSS draws them, at 1x, 1.25x and 1.5x
/// (one picture, the three one below the other): one width and one color,
/// widths that differ, a color per side, a border wider than the radius,
/// radii that do not fit (made smaller by one factor), elliptical corners,
/// a see-through border over the background, and the frame of a document
/// that is not trusted inside a container with round corners (the sandbox
/// demo of the showcase). The pixel rules (nothing outside the curve, no
/// gap, no seam, no fringe) are checked in crates/rf-render/tests/gpu/boxes.rs.
#[test]
fn border_corners() {
    const MARKUP: &str = r#"<box style="flex-direction: row; flex-wrap: wrap; align-content: flex-start; gap: 12; padding: 12; width: 400; background-color: #1d1f23">
      <style>
        .b { width: 80; height: 56; background-color: #2f5fb8; border-color: #f2b84b }
      </style>
      <box class="b" style="border-radius: 6; border-width: 1"/>
      <box class="b" style="border-radius: 12; border-width: 3"/>
      <box class="b" style="border-radius: 14 10 16 8; border-width: 2 6 4 1"/>
      <box class="b" style="border-radius: 12; border-width: 4; border-color: #e04040 #40c060 #f2b84b #40c060"/>
      <box class="b" style="border-radius: 10 0 16 6; border-width: 2 8 5 3; border-color: #e04040 #40c060 #e04040 #f2b84b"/>
      <box class="b" style="border-radius: 5 8 5 3; border-width: 9 7 9 7"/>
      <box class="b" style="height: 40; width: 112; border-radius: 40 30 30 40; border-width: 3"/>
      <box class="b" style="border-radius: 30px / 12px; border-width: 3 6"/>
      <box class="b" style="border-radius: 12; border-width: 4; border-color: #f2b84b80"/>
      <box id="frame" style="width: 120; height: 64; border-radius: 6; border-width: 1; border-color: #3a3d44; background-color: #1d1f23"/>
    </box>"#;
    const PAGE: &str = r#"<box style="padding: 8"><box style="position: fixed; left: 0; top: 0; width: 3000; height: 3000; background-color: #e0505030"/><text style="color: #f2b84b">Hello</text></box>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(MARKUP).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    let frame = ui.find("frame").unwrap();
    let policy = renderfi::DocumentPolicy::untrusted().badge("Not trusted");
    ui.load_document(frame, renderfi::DocumentSource::Markup { text: PAGE, base: None }, &policy).unwrap();
    let (w, h) = (400.0, 260.0);
    ui.update(w, h);
    let shots: Vec<_> = [1.0f32, 1.25, 1.5].iter().map(|&s| ui.render(w as u32, h as u32, s)).collect();
    // one picture: the three one below the other
    let mut all = renderfi::Surface::new(shots[2].width(), shots.iter().map(|s| s.height()).sum());
    let mut top = 0;
    for shot in &shots {
        let (to, stride) = all.pixels_mut();
        for (y, row) in shot.rows().enumerate() {
            let at = ((top + y as u32) * stride) as usize;
            to[at..at + row.len()].copy_from_slice(row);
        }
        top += shot.height();
    }
    golden().check("border-corners").text("txt", &ui.dump_tree()).hash(&all).finish();
}
