//! `Ui::set_stylesheet_with`: a sheet with a parse error is refused
//! (`SheetErrors::Reject`, the default) or keeps its good rules
//! (`SheetErrors::KeepGoodRules`, as a browser and a `<link>` do). The
//! errors come back either way.

use renderfi::{SheetErrors, StylesheetInfo, Ui};

const CSS: &str = "#a { width: 30 } #a { color: } #a { height: 20 }";

fn ui() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><box id="a"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui
}

fn size(ui: &mut Ui) -> (f32, f32) {
    ui.update(300.0, 200.0);
    let r = ui.layout(ui.find("a").unwrap()).unwrap().rect;
    (r.width, r.height)
}

#[test]
fn reject_changes_nothing_and_gives_the_errors() {
    let mut ui = ui();
    let before = size(&mut ui);
    let errors = ui.set_stylesheet_with(&StylesheetInfo { name: "web", css: CSS, ..Default::default() }).unwrap_err();
    assert!(!errors.is_empty());
    assert_eq!(size(&mut ui), before);
    // the same as set_stylesheet
    assert!(ui.set_stylesheet("web", CSS).is_err());
}

#[test]
fn keep_good_rules_uses_them_and_gives_the_errors() {
    let mut ui = ui();
    let errors = ui.set_stylesheet_with(&StylesheetInfo { name: "web", css: CSS, file: Some("page.css"), errors: SheetErrors::KeepGoodRules }).unwrap();
    assert!(!errors.is_empty(), "the bad rule is reported");
    assert_eq!(size(&mut ui).0, 30.0);
    assert_eq!(size(&mut ui).1, 20.0);
    // a sheet without errors: no errors
    let errors = ui.set_stylesheet_with(&StylesheetInfo { name: "web", css: "#a { width: 40 }", errors: SheetErrors::KeepGoodRules, ..Default::default() }).unwrap();
    assert!(errors.is_empty());
    assert_eq!(size(&mut ui).0, 40.0);
}
