//! Right-to-left and mixed text (docs/guide/themes-and-languages.md).
//!
//!   cargo run --release -p renderfi --example guide_rtl   # -> out/guide/rtl-*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Font, Key, Modifiers, Ui};
use rf_widgets::slider;

pub fn main() {
    settings_form();
    mixed_text();
}

// region: fonts
/// The built-in fonts have no Arabic or Hebrew letters. Add fonts that have
/// them and put them in the fallback chain: then every text can use them.
/// (Or call `ui.enable_system_fonts()` to use the fonts of the machine.)
pub fn add_fonts(ui: &mut Ui, files: &[&std::path::Path]) -> std::io::Result<()> {
    let fonts = ui.fonts_mut();
    let mut chain = fonts.fallbacks().to_vec();
    for path in files {
        let font = Font::from_bytes(std::fs::read(path)?).map_err(|e| std::io::Error::other(format!("{}: {e:?}", path.display())))?;
        chain.push(fonts.add(font));
    }
    fonts.set_fallbacks(chain);
    Ok(())
}
// endregion

/// The small Arabic and Hebrew fonts of the tests (subsets of Noto Sans
/// Arabic UI and Noto Sans Hebrew, see scripts/make_test_bidi_fonts.py).
fn test_fonts() -> [std::path::PathBuf; 2] {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rf-text/tests/fonts");
    [dir.join("NotoSansArabicUI-subset.ttf"), dir.join("NotoSansHebrew-subset.ttf")]
}

fn rtl_ui() -> Ui {
    let mut ui = base_ui();
    let [arabic, hebrew] = test_fonts();
    add_fonts(&mut ui, &[&arabic, &hebrew]).unwrap();
    ui
}

// region: form
/// `dir="rtl"` on the root is all a right-to-left UI needs: rows run from
/// right to left, text starts at the right, and the widgets mirror.
const FORM: &str = r##"
<box id="app" class="app" dir="rtl">
  <text class="title">الإعدادات</text>
  <box class="card">
    <box id="name-row" class="row"><text id="name-label" class="label">الاسم</text>
      <input id="name" class="field grow" placeholder="اسمك"/></box>
    <box class="row"><text class="label">الصوت</text>
      <slider id="volume" class="grow" max="100" step="1" value="25" on-change="volume"/></box>
    <checkbox id="notify" checked>إظهار الإشعارات</checkbox>
    <toggle id="autosave">حفظ تلقائي</toggle>
  </box>
  <box class="row">
    <box class="grow"/>
    <button id="cancel" class="btn"><text>إلغاء</text></button>
    <button id="save" class="btn primary"><text>حفظ</text></button>
  </box>
</box>"##;

fn settings_form() {
    let mut h = Harness::new(rtl_ui(), FORM, (420.0, 260.0));
    let rect = |h: &Harness, id: &str| h.ui.layout(h.ui.find(id).unwrap()).unwrap().rect;
    // the label is right of its field, and the first button is the right one
    assert!(rect(&h, "name-label").x > rect(&h, "name").x);
    assert!(rect(&h, "cancel").x > rect(&h, "save").x);
    // a slider grows from the right: a press near its left end is a high value
    let track = rect(&h, "volume");
    h.click_at((track.x + 10.0, track.y + track.height / 2.0), renderfi::PointerButton::Primary);
    let volume = h.ui.find("volume").unwrap();
    assert!(slider::value(&h.ui, volume) > 90.0);
    // and the Left key makes it bigger still
    h.press_on("volume", Key::Left);
    assert_eq!(slider::value(&h.ui, volume), 100.0);
    h.png("rtl-settings");
    // one attribute turns it back
    let app = h.ui.find("app").unwrap();
    h.ui.set(app, "dir", "ltr").unwrap();
    h.frame();
    assert!(rect(&h, "name-label").x < rect(&h, "name").x);
}
// endregion

// region: mixed
/// Text keeps the order it is typed in. Each line is put in visual order
/// when it is laid out, so offsets (the caret, a selection) count
/// characters in typing order.
const MIXED: &str = r##"
<box class="app" style="font-size: 16">
  <text>The word שלום means hello, and سلام too.</text>
  <text style="direction: rtl">هذا نص عربي مع كلمة English في وسطه.</text>
  <text style="unicode-bidi: plaintext">שלום: this line starts with Hebrew, so it starts at the right.</text>
  <input id="field" class="field" text="abc אבג def"/>
</box>"##;

fn mixed_text() {
    let mut h = Harness::new(rtl_ui(), MIXED, (460.0, 190.0));
    let field = h.ui.find("field").unwrap();
    h.click("field");
    // Home is the start of the text; Right moves on in typing order
    let none = Modifiers::default();
    h.press(Key::Home, none);
    for _ in 0..5 {
        h.press(Key::Right, none);
    }
    // "abc ", then one Hebrew letter (two bytes): the caret is inside the Hebrew word
    assert_eq!(h.ui.selection(), Some((field, 6, 6)));
    // Shift+Right selects the next two letters, wherever they are drawn
    let shift = Modifiers { shift: true, ..none };
    h.press(Key::Right, shift);
    h.press(Key::Right, shift);
    assert_eq!(h.ui.selected_text().as_deref(), Some("בג"));
    h.png("rtl-mixed-text");
}
// endregion
