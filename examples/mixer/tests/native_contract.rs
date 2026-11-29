//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for the mixer's own widgets: the fader, the knob and the meter. Tab,
//! the focus ring, disabled, `user-select`, copy, the cursor and the
//! screen reader's name: a widget that breaks a rule of the engine fails
//! here.

use renderfi::Ui;
use rf_testkit::check_native_widgets;

#[test]
fn the_widgets_of_the_mixer_keep_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        mixer::widgets::register(&mut ui);
        Box::new(ui)
    };
    let problems = check_native_widgets(&make, &[]);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
