//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for the native widgets of rf-widgets: the code editor, the data grid
//! and the carousel. Tab, the focus ring, disabled, `user-select`, copy,
//! the cursor and the screen reader's name: a widget that breaks a rule
//! of the engine fails here. The cases (the data in each widget, and the
//! rules that do not hold for it) are `rf_testkit::widget_cases`, which
//! apps use too.

use renderfi::Ui;
use rf_testkit::{NativeCase, check_native_widgets, widget_cases};
use rf_widgets::{Widgets, WidgetsInfo};

/// A UI with the widgets, as an app has them.
fn make() -> Box<Ui> {
    let mut ui = Ui::with_threads(1);
    Widgets::install(&mut ui, &WidgetsInfo::default()).unwrap().attach(&mut ui);
    Box::new(ui)
}

#[test]
fn the_native_widgets_of_rf_widgets_keep_the_rules() {
    let problems = check_native_widgets(&make, &widget_cases());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_widgets_keep_the_rules_when_they_are_empty() {
    // no text, no rows, no slides: the default case of every type
    let cases = [NativeCase::new("code-editor").skip(rf_testkit::Rule::TabOut, "Tab and Shift+Tab indent in a code editor")];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
