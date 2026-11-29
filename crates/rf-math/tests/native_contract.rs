//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for `math`: Tab, the focus ring, disabled, `user-select`, copy, the
//! cursor and the screen reader's name. A formula that breaks a rule of
//! the engine fails here.

use renderfi::Ui;
use rf_testkit::{NativeCase, check_native_widgets};

#[test]
fn math_keeps_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        rf_math::register(&mut ui).unwrap();
        Box::new(ui)
    };
    let problems = check_native_widgets(&make, &[NativeCase::new("math").markup(r#"<math id="w" tex="\frac{a}{b}"/>"#)]);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
