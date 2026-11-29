//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for `markdown`: Tab, the focus ring, disabled, `user-select`, copy, the
//! cursor and the screen reader's name. A widget that breaks a rule of the
//! engine fails here.

use renderfi::Ui;
use rf_markdown::Markdown;
use rf_testkit::{NativeCase, check_native_widgets};
use std::ops::{Deref, DerefMut};

/// A UI and the controller that turns markdown text into nodes.
struct Page {
    ui: Ui,
    _markdown: Markdown,
}

impl Deref for Page {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl DerefMut for Page {
    fn deref_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

#[test]
fn markdown_keeps_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        let markdown = Markdown::register(&mut ui).unwrap();
        Page { ui, _markdown: markdown }
    };
    let case = NativeCase::new("markdown").markup(r##"<markdown id="w" label="Notes" text="# Title&#10;&#10;Some *text* here." style="width: 300; height: 120"/>"##);
    let problems = check_native_widgets(&make, &[case]);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
