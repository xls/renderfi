//! The part report (`Ui::set_part_reach_report`): the rules of a page that
//! reach the inner parts of built-in widgets, for porting agents.

mod common;
use common::{Test, WidgetTest};
use renderfi::{Input, PartReach};
use rf_testkit::{assert_no_page_rules_reach_parts, css};

const RULES: &str = "body * { padding: 0 }\n    :focus-visible { box-shadow: 0 0 0 2px black }\n    span { color: red }\n    :hover { background-color: yellow }";

fn page(rules: &str) -> String {
    format!(
        r#"<link rel="preset" href="html">
<body>
  <style>
    {rules}
  </style>
  <input id="d" type="date" value="2026-12-03">
  <input id="c" list="fruits">
  <datalist id="fruits"><option value="Apple"></option><option value="Pear"></option></datalist>
  <input id="s" type="range" min="0" max="10" value="4" style="width: 200px">
  <span id="t">Text</span>
</body>"#
    )
}

/// The page with the report on, after a frame.
fn open(rules: &str) -> Test {
    let mut t = Test::open(&page(rules));
    t.ui.set_part_reach_report(true);
    t.frame();
    t
}

/// (selector, part type, widget) of each note.
fn listed(notes: &[PartReach]) -> Vec<(String, String, String)> {
    notes.iter().map(|n| (n.selector.clone(), n.part_type.clone(), n.widget.clone())).collect()
}

fn has(notes: &[PartReach], selector: &str, part_type: &str, widget: &str) -> bool {
    listed(notes).contains(&(selector.to_string(), part_type.to_string(), widget.to_string()))
}

/// `body * { padding: 0 }` reaches the parts of the date field, the combo
/// box and the slider: each is a note with the part and the widget, once.
/// `span` and `:focus-visible` reach no part: `span` is an HTML element no
/// part is, and the focus of a control is on the control (gap 592), not
/// on its inner field. `:hover` reaches the part under the pointer (the
/// button of the date picker).
#[test]
fn page_rules_that_reach_parts_are_listed() {
    let mut t = open(RULES);
    // the focus in the inner field of the date picker
    t.focus(&css("#d date-input"));
    t.frame();
    let notes = t.ui.rules_reaching_parts();
    for (part, widget) in [("date-input", "date-picker"), ("date-button", "date-picker"), ("combo-input", "combo-box"), ("combo-arrow", "combo-box"), ("slider-thumb", "slider"), ("slider-track", "slider")] {
        assert!(has(&notes, "body *", part, widget), "body * reaches {part} of {widget}: {:#?}", listed(&notes));
    }
    let date = notes.iter().find(|n| n.part_type == "date-input").unwrap();
    assert_eq!(date.part, "input");
    assert_eq!(date.properties, [("padding".to_string(), "0".to_string())]);
    assert_eq!(date.line, 4, "the line of the rule in the markup");
    let text = date.to_string();
    assert!(text.starts_with("<style> line 4: `body * { padding: 0 }` reaches the part `input` (a date-input) of `date-picker`; add :not([part])"), "{text}");
    assert!(text.contains("date-picker::part(input)"), "{text}");
    assert!(!notes.iter().any(|n| n.selector == "span" || n.selector == ":focus-visible"), "{:#?}", listed(&notes));
    // once per rule, part and widget: more frames add nothing
    let count = notes.len();
    t.focus(&css("#c combo-input"));
    t.frame();
    assert_eq!(t.ui.rules_reaching_parts().len(), count, "{:#?}", listed(&t.ui.rules_reaching_parts()));

    // the pointer on the date picker's button: the page's :hover reaches
    // it (the slider's thumb takes no :hover: the slider has it)
    assert!(!t.ui.rules_reaching_parts().iter().any(|n| n.selector == ":hover"));
    let button = t.ui.select("#d date-button").unwrap()[0];
    let r = t.ui.layout(button).unwrap().rect;
    t.send(Input::PointerMove { x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 });
    t.frame();
    let notes = t.ui.rules_reaching_parts();
    assert!(has(&notes, ":hover", "date-button", "date-picker"), "{:#?}", listed(&notes));
}

/// The rules of the skins are never notes: they style the parts on purpose.
#[test]
fn skin_rules_are_never_listed() {
    let mut t = open("#t { color: red }");
    rf_widgets::skin::set_css(&mut t.ui, "* { padding: 1px } slider-thumb { border-width: 2px } :hover { color: blue }").unwrap();
    t.frame();
    let notes = t.ui.rules_reaching_parts();
    assert!(notes.is_empty(), "{:#?}", listed(&notes));
    assert!(t.ui.part_report_checks() > 0, "the parts were checked");
}

/// The fixes of the porting guide empty the report: `:not([part])` keeps a
/// rule out of the parts, and a rule that names a part on purpose
/// (`::part()`, the part's type) is no note.
#[test]
fn not_part_empties_the_report() {
    let fixed = "*:not([part]) { padding: 0 }\n    body *:not([part]) { margin: 0 }\n    :focus-visible:not([part]) { box-shadow: 0 0 0 2px black }\n    :hover:not([part]) { background-color: yellow }\n    date-picker::part(input) { padding: 0 4px }\n    slider-thumb { border-width: 1px }";
    let mut t = Test::open(&page(fixed));
    // region: part-report
    // a port's test: the report on, then each screen and its states
    t.ui.set_part_reach_report(true);
    t.frame();
    t.focus(&css("#d date-input"));
    t.frame();
    // fails with a note for each page rule that reaches a part
    assert_no_page_rules_reach_parts(&t.ui);
    // endregion
    let button = t.ui.select("#d date-button").unwrap()[0];
    let r = t.ui.layout(button).unwrap().rect;
    t.send(Input::PointerMove { x: r.x + r.width / 2.0, y: r.y + r.height / 2.0 });
    t.frame();
    assert_no_page_rules_reach_parts(&t.ui);
}

/// The helper of rf-testkit fails with the notes.
#[test]
fn the_testkit_check_prints_the_notes() {
    let t = open(RULES);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| assert_no_page_rules_reach_parts(&t.ui)));
    let text = failed.expect_err("the check fails").downcast::<String>().map(|s| *s).unwrap_or_default();
    assert!(text.contains("`body * { padding: 0 }` reaches the part `thumb` (a slider-thumb) of `slider`"), "{text}");
}

/// With the report off it does no work: no part is checked, and the
/// style work of the frames is the same as with the report on.
#[test]
fn no_work_while_the_report_is_off() {
    let steps = |t: &mut Test| {
        let mut work = Vec::new();
        for sel in ["#d date-input", "#c combo-input", "#d date-input"] {
            t.focus(&css(sel));
            let stats = t.ui.update(800.0, 600.0);
            work.push((stats.styled, stats.matched));
        }
        work
    };
    let mut off = Test::open(&page(RULES));
    let off_work = steps(&mut off);
    assert_eq!(off.ui.part_report_checks(), 0, "no part is checked while the report is off");
    assert!(off.ui.rules_reaching_parts().is_empty());
    let mut on = Test::open(&page(RULES));
    on.ui.set_part_reach_report(true);
    on.frame();
    let on_work = steps(&mut on);
    assert!(on.ui.part_report_checks() > 0);
    assert_eq!(off_work, on_work, "the report changes no style work");
    // turned off again: the notes go and the checks stop
    on.ui.set_part_reach_report(false);
    let checks = on.ui.part_report_checks();
    steps(&mut on);
    assert_eq!(on.ui.part_report_checks(), checks);
    assert!(on.ui.rules_reaching_parts().is_empty());
}
