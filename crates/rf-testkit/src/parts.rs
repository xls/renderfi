//! A check for ports: no rule of the page reaches an inner part of a
//! built-in widget (see the porting guide, "Page rules and widget parts").

use renderfi::Ui;

/// Fail when a rule of a page or app sheet reached an inner part of a
/// built-in widget (the field of a `date-picker`, the thumb of a
/// `slider`): the message lists every note of the part report, with the
/// file, the line and the fix. The report must be on: call
/// `ui.set_part_reach_report(true)` before the frames of the screens to
/// check (or set `RF_PART_REPORT=1`).
///
/// ```
/// use rf_testkit::{TestApp, assert_no_page_rules_reach_parts};
///
/// let mut app = TestApp::markup(r#"<box>
///   <style> *:not([part]) { padding: 0 } </style>
///   <slider value="0.5"/>
/// </box>"#, (300.0, 100.0));
/// app.ui.set_part_reach_report(true);
/// app.frame();
/// assert_no_page_rules_reach_parts(&app.ui);
/// ```
#[track_caller]
pub fn assert_no_page_rules_reach_parts(ui: &Ui) {
    assert!(ui.part_reach_report(), "the part report is off: call ui.set_part_reach_report(true) before the frames to check");
    let notes = ui.rules_reaching_parts();
    if notes.is_empty() {
        return;
    }
    let mut text = format!("{} page rule(s) reach inner parts of widgets:\n", notes.len());
    for n in &notes {
        text.push_str("  ");
        text.push_str(&n.to_string());
        text.push('\n');
    }
    panic!("{text}");
}
