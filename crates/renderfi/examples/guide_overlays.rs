//! Dialogs, toasts, the combo-box and the date and time pickers of
//! rf-widgets, as used in docs/guide/widgets.md.
//!
//!   cargo run --release -p renderfi --example guide_overlays   # -> out/guide/overlays-*.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Key, Modifiers, Ui, Value};
use rf_widgets::date::{Date, Time, Weekday};
use rf_widgets::dialog::DialogSpec;
use rf_widgets::toast::{ToastKind, ToastPlacement, ToastSpec};
use rf_widgets::{Widgets, combo, date_picker, dialog, time_picker};

pub fn main() {
    dialog_demo();
    toast_demo();
    combo_demo();
    pickers_demo();
    date_math();
}

// region: dialog-api
/// What the app keeps about its questions.
#[derive(Default)]
pub struct Answers {
    pub delete: Option<bool>,
    pub name: Option<String>,
    pub export: Option<String>,
}

/// Ask: each call opens a dialog and returns at once. The answer comes
/// later as a "close" action with the name given here.
pub fn ask(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
    widgets.confirm(ui, "Delete preset?", "This cannot be undone.", "preset.delete")?;
    widgets.prompt(ui, "Rename", "New name:", "Studio light", "preset.rename")?;
    let buttons = [("cancel", "Cancel", "rf.cancel"), ("png", "PNG", ""), ("exr", "OpenEXR", "")];
    let spec = DialogSpec { message: "Export as:", buttons: &buttons, default: "png", ..DialogSpec::new("Export", "export") };
    widgets.open_dialog(ui, &spec)?;
    Ok(())
}

/// Read the answers from the actions.
pub fn answer(a: &Action, answers: &mut Answers) {
    if a.event != "close" {
        return;
    }
    match (&*a.name, dialog::result(a)) {
        ("preset.delete", Value::Bool(yes)) => answers.delete = Some(*yes), // confirm: true or false
        ("preset.rename", Value::String(s)) => answers.name = Some(s.to_string()), // prompt: the text
        ("preset.rename", _) => answers.name = None,                               // prompt: null when cancelled
        ("export", v) => answers.export = v.as_str().map(str::to_string),          // the button's value
        _ => {}
    }
}
// endregion

// region: dialog-markup
const SETTINGS: &str = r##"
<box class="app">
  <button id="open" class="btn" on-click="settings.open"><text>Settings...</text></button>
  <dialog id="settings" title="Settings" modal on-close="settings.closed">
    <checkbox id="autosave" checked>Save every 5 minutes</checkbox>
    <dialog-buttons>
      <dialog-button value="cancel" cancel text-key="rf.cancel">Cancel</dialog-button>
      <dialog-button value="ok" default text-key="rf.ok">OK</dialog-button>
    </dialog-buttons>
  </dialog>
</box>"##;

/// A dialog in markup opens when `open` is set, and clears it when it closes.
pub fn settings_action(ui: &mut Ui, a: &Action) {
    match &*a.name {
        "settings.open" => ui.set(ui.find("settings").unwrap(), "open", true).unwrap(),
        "settings.closed" if dialog::result(a) == &Value::from("ok") => { /* keep the settings */ }
        _ => {}
    }
}
// endregion

fn dialog_demo() {
    let mut h = Harness::new(base_ui(), SETTINGS, (520.0, 260.0));
    for a in h.click("open") {
        settings_action(&mut h.ui, &a);
    }
    h.frame();
    let settings = h.ui.find("settings").unwrap();
    assert_eq!(h.ui.modal_scope(), Some(settings));
    h.png("overlays-dialog");
    let acts = h.press(Key::Enter, Modifiers::default());
    assert_eq!(dialog::result(&acts[0]), &Value::from("ok"));

    let mut answers = Answers::default();
    ask(&mut h.ui, &mut h.widgets).unwrap();
    h.frame();
    // three dialogs: the newest is on top and gets the keys
    for key in [Key::Enter, Key::Escape, Key::Enter] {
        for a in h.press(key, Modifiers::default()) {
            answer(&a, &mut answers);
        }
        h.advance(0.5);
    }
    assert_eq!((answers.export.as_deref(), answers.name.as_deref(), answers.delete), (Some("png"), None, Some(true)));
    h.no_problems("dialogs");
}

// region: toast-api
/// Tell the user something without stopping them.
pub fn notify(ui: &mut Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
    widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 4.0)?; // gone after 4 s
    let t = widgets.toast(ui, "12 objects deleted", ToastKind::Info, 6.0)?;
    widgets.toast_action(ui, t, "Undo", "edit.undo")?; // a click sends edit.undo
    widgets.toast(ui, "Render failed: no camera", ToastKind::Error, 0.0)?; // stays until closed
    Ok(())
}
// endregion

// region: toast-pile
/// New mail: one pile for all of it, at the top right, with a title and
/// a time stamp. A click on a toast of an open pile sends mail.toast
/// "click"; a toast that closes sends "close" and why.
pub fn new_mail(ui: &mut Ui, widgets: &mut Widgets, from: &str) -> Result<(), renderfi::Error> {
    widgets.set_toast_placement(ui, Some(ToastPlacement::TopRight))?;
    let text = format!("New message from {from}");
    let spec = ToastSpec { title: "Mail", text: &text, group: "mail", timeout: 8.0, on_event: "mail.toast", ..Default::default() };
    widgets.show_toast(ui, &spec)?;
    Ok(())
}
// endregion

fn toast_demo() {
    let mut h = Harness::new(base_ui(), r#"<box class="app"><text>Scene</text></box>"#, (520.0, 260.0));
    notify(&mut h.ui, &mut h.widgets).unwrap();
    h.frame();
    assert_eq!(h.widgets.toasts().len(), 3);
    h.png("overlays-toasts");
    h.advance(10.0); // the first two time out (png() moved the clock 0.3 s)
    assert_eq!(h.widgets.toasts().len(), 1);
    // three mails make one pile with a count
    let mut h = Harness::new(base_ui(), r#"<box class="app"><text>Inbox</text></box>"#, (520.0, 260.0));
    for from in ["Ana", "Ben", "Chen"] {
        new_mail(&mut h.ui, &mut h.widgets, from).unwrap();
    }
    h.frame();
    let toasts = h.widgets.toasts();
    assert_eq!(toasts.len(), 3);
    assert!(toasts.iter().all(|&t| h.widgets.toast_group_of(t) == h.widgets.toast_group_of(toasts[0])));
    h.png("overlays-toast-pile");
}

// region: combo-async
const FONTS: &str = r##"
<box class="app">
  <combo-box id="font" value="Noto Sans" on-change="font" on-input="font.search" style="width: 200">
    <option>Noto Sans</option><option>Noto Serif</option>
  </combo-box>
</box>"##;

/// Suggestions from the app: look them up when the text changes.
pub fn font_action(ui: &mut Ui, widgets: &mut Widgets, a: &Action, all_fonts: &[&str]) {
    if &*a.name == "font.search" {
        let typed = combo::text(ui, a.node).to_lowercase();
        let found: Vec<(&str, &str)> = all_fonts.iter().filter(|f| f.to_lowercase().contains(&typed)).map(|f| (*f, *f)).collect();
        widgets.set_combo_options(ui, a.node, &found).unwrap();
    }
}
// endregion

fn combo_demo() {
    let mut h = Harness::new(base_ui(), FONTS, (520.0, 200.0));
    let font = h.ui.find("font").unwrap();
    let input = rf_widgets::tree::children(&h.ui, font)[0];
    h.ui.focus(Some(input));
    let fonts = ["Fira Code", "Fira Sans", "Inter", "Noto Sans"];
    for a in h.input(renderfi::Input::Text("fira".into())) {
        font_action(&mut h.ui, &mut h.widgets, &a, &fonts);
    }
    h.frame();
    h.png("overlays-combo");
    let acts = h.press(Key::Tab, Modifiers::default()); // completes to the first suggestion
    assert_eq!(acts.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["font"]);
    assert_eq!(combo::value(&h.ui, font), "Fira Code");
}

const PICKERS: &str = r##"
<box class="app">
  <box class="row"><text class="label">Due</text><date-picker id="due" value="2026-11-26" today="2026-11-26" on-change="due" style="width: 150"/></box>
  <box class="row"><text class="label">Alarm</text><time-picker id="alarm" value="07:30" hour12 on-change="alarm"/></box>
</box>"##;

fn pickers_demo() {
    let mut h = Harness::new(base_ui(), PICKERS, (520.0, 360.0));
    let due = h.ui.find("due").unwrap();
    let button = rf_widgets::tree::children(&h.ui, due)[1];
    let at = h.center_of(button);
    h.click_at(at, renderfi::PointerButton::Primary);
    h.press(Key::Right, Modifiers::default());
    h.png("overlays-date");
    h.press(Key::Enter, Modifiers::default());
    assert_eq!(date_picker::value(&h.ui, due), Date::new(2026, 11, 27));
    let alarm = h.ui.find("alarm").unwrap();
    time_picker::set_value(&mut h.ui, alarm, Time::new(19, 45, 0)).unwrap();
    assert_eq!(h.ui.get(alarm, "value").unwrap().as_str(), Some("19:45"));
}

// region: date-math
/// Calendar math without crates: the Gregorian calendar, ISO 8601 text.
pub fn date_math() {
    let d = Date::parse("2024-02-28").unwrap();
    assert_eq!(d.add_days(1).to_string(), "2024-02-29"); // a leap year
    assert_eq!(d.add_months(1).to_string(), "2024-03-28");
    assert_eq!(Date::new(2024, 1, 31).unwrap().add_months(1).to_string(), "2024-02-29"); // the last day of a shorter month
    assert_eq!(d.weekday(), Weekday::Wed);
    assert_eq!(Date::new(2021, 1, 3).unwrap().iso_week(), (2020, 53)); // ISO week numbers
    let grid = d.month_grid(Weekday::Mon); // the 42 days a calendar shows
    assert_eq!(grid[0].to_string(), "2024-01-29");
    assert_eq!(Time::parse("07:30").unwrap().hour12(), (7, false));
}
// endregion
