//! Tests of dialogs, toasts, the combo-box and the date and time pickers.
//! Headless: load markup, feed input events, look at properties and actions.

use renderfi::{Action, Input, Key, Modifiers, Value};
use rf_widgets::date::{Date, Time};
use rf_widgets::dialog::DialogSpec;
use rf_widgets::toast::{TOAST_CLOSE_TIME, ToastKind};
use rf_widgets::{combo, date_picker, dialog, time_picker, tree};

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <button id="before" on-click="before" style="width: 60; height: 20"/>
  <box id="area" on-press="area.press" style="width: 300; height: 100"/>
  <dialog id="settings" title="Settings" modal on-close="settings">
    <input id="name" text="Cube"/>
    <checkbox id="smooth">Smooth</checkbox>
    <dialog-buttons>
      <dialog-button id="cancel" value="cancel" cancel>Cancel</dialog-button>
      <dialog-button id="apply" value="apply">Apply</dialog-button>
      <dialog-button id="ok" value="ok" default>OK</dialog-button>
    </dialog-buttons>
  </dialog>
</box>"#;

fn closes(actions: &[Action]) -> Vec<(String, Value)> {
    actions.iter().filter(|a| a.event == "close").map(|a| (a.name.to_string(), a.payload.clone())).collect()
}

// ---- dialogs --------------------------------------------------------------------

#[test]
fn a_markup_dialog_opens_traps_the_focus_and_closes_with_results() {
    let mut t = Test::open(PAGE);
    let (before, settings) = (t.by_id("before"), t.by_id("settings"));
    t.ui.focus(Some(before));
    t.update();
    assert!(t.ui.layout(settings).unwrap().rect.width == 0.0, "hidden until open");
    t.ui.set(settings, "open", true).unwrap();
    t.update();
    assert_eq!(t.app.open_dialogs(), [settings]);
    assert_eq!(t.ui.modal_scope(), Some(settings));
    assert_eq!(t.ui.focused(), Some(t.by_id("ok")), "the default button has the focus");
    // the page behind is inert
    assert!(t.click(t.at("area")).is_empty());
    // Tab goes round inside: name, checkbox, three buttons
    let mut seen = Vec::new();
    for _ in 0..5 {
        t.key(Key::Tab);
        seen.push(t.ui.focused().or(t.ui.editing()).unwrap());
    }
    assert_eq!(seen[..2], [t.by_id("name"), t.by_id("smooth")]);
    assert_eq!(seen[4], t.by_id("ok"), "back round to the start");
    // Enter on a focused button picks it
    t.ui.focus(Some(t.by_id("apply")));
    let a = t.key(Key::Enter);
    assert_eq!(closes(&a), [("settings".to_string(), Value::from("apply"))]);
    assert_eq!(t.ui.get(settings, "open"), Ok(Value::Bool(false)));
    assert_eq!(t.ui.focused(), Some(before), "the focus goes back");
    // it plays its closing animation, then goes back where it was, hidden
    assert!(t.ui.has_class(settings, "closing"));
    t.ui.set_time(1.0);
    t.update();
    assert_eq!(tree::parent(&t.ui, settings), Some(t.by_id("root")));
    assert!(t.app.open_dialogs().is_empty() && t.ui.modal_scope().is_none());
    assert!(t.click(t.at("area")).iter().any(|a| &*a.name == "area.press"));
}

#[test]
fn enter_and_escape_pick_default_and_cancel() {
    let mut t = Test::open(PAGE);
    let settings = t.by_id("settings");
    for (key, want) in [(Key::Escape, "cancel"), (Key::Enter, "ok")] {
        t.ui.set(settings, "open", true).unwrap();
        t.update();
        // Enter and Escape while typing in the dialog's field
        t.ui.focus(Some(t.by_id("name")));
        let a = t.key(key);
        assert_eq!(closes(&a), [("settings".to_string(), Value::from(want))]);
        t.ui.set_time(t.ui.now() + 1.0);
        t.update();
    }
    // the close button is the same as Escape
    t.ui.set(settings, "open", true).unwrap();
    t.update();
    let close = tree::children(&t.ui, tree::children(&t.ui, settings)[0])[1];
    let a = t.click(t.center_of(close));
    assert_eq!(closes(&a), [("settings".to_string(), Value::from("cancel"))]);
}

#[test]
fn confirm_and_prompt_send_their_results() {
    let mut t = Test::open(PAGE);
    let d = t.app.confirm(&mut t.ui, "Delete?", "It goes for good.", "del").unwrap();
    t.update();
    assert_eq!(t.ui.get(d, "role"), Ok(Value::Atom(t.ui.context().intern("alertdialog"))));
    assert!(t.ui.dump_accessibility().contains("alertdialog \"Delete?\""), "{}", t.ui.dump_accessibility());
    let a = t.key(Key::Enter);
    assert_eq!(closes(&a), [("del".to_string(), Value::Bool(true))]);
    t.ui.set_time(1.0);
    t.update();
    assert!(t.ui.context().node(d).is_none(), "made by code: destroyed when closed");

    t.app.prompt(&mut t.ui, "Rename", "Name:", "Cube", "rename").unwrap();
    t.update();
    assert!(t.ui.editing().is_some(), "the field has the focus");
    t.input(Input::Text("Sphere".into()));
    let a = t.key(Key::Enter);
    assert_eq!(closes(&a), [("rename".to_string(), Value::from("Sphere"))]);
    t.ui.set_time(2.0);
    t.update();
    t.app.prompt(&mut t.ui, "Rename", "Name:", "Cube", "rename").unwrap();
    t.update();
    let a = t.key(Key::Escape);
    assert_eq!(closes(&a), [("rename".to_string(), Value::Null)]);
}

#[test]
fn dialogs_stack_and_give_the_focus_back_in_order() {
    let mut t = Test::open(PAGE);
    let settings = t.by_id("settings");
    t.ui.set(settings, "open", true).unwrap();
    t.update();
    t.ui.focus(Some(t.by_id("apply")));
    t.update();
    let inner = t.app.confirm(&mut t.ui, "Sure?", "", "sure").unwrap();
    t.update();
    assert_eq!(t.app.open_dialogs(), [settings, inner]);
    assert_eq!(t.ui.modal_scope(), Some(inner), "the newest is on top");
    // Escape closes only the top one
    let a = t.key(Key::Escape);
    assert_eq!(closes(&a), [("sure".to_string(), Value::Bool(false))]);
    t.ui.set_time(1.0);
    t.update();
    assert_eq!(t.ui.modal_scope(), Some(settings));
    assert_eq!(t.ui.focused(), Some(t.by_id("apply")), "the focus is back in the first dialog");
    // a popup opened inside the dialog goes into it and works
    let d = t.app.open_dialog(&mut t.ui, &DialogSpec { content: None, ..DialogSpec::new("Third", "third") }).unwrap();
    t.update();
    assert_eq!(dialog::result(&t.key(Key::Enter)[0]), &Value::from("ok"));
    let _ = d;
}

#[test]
fn popups_work_inside_a_modal_dialog() {
    let mut t = Test::open(PAGE);
    let content = t.ui.load_markup(r#"<select id="mode" value="a" on-change="mode" style="width: 120"><option value="a">A</option><option value="b">B</option></select>"#).unwrap();
    let d = t.app.open_dialog(&mut t.ui, &DialogSpec { content: Some(content), ..DialogSpec::new("Mode", "mode.dialog") }).unwrap();
    t.update();
    let select = t.by_id("mode");
    t.click(t.center_of(select));
    let popup = t.popup().expect("the list opens");
    assert!(tree::inside(&t.ui, popup, d), "inside the dialog, so it is not inert");
    let a = t.click(t.center_of(t.rows()[1]));
    assert_eq!(Test::names(&a), ["mode/change"]);
    // Escape closes a list first, then the dialog
    t.click(t.center_of(select));
    t.key(Key::Escape);
    assert!(t.popup().is_none() && t.app.open_dialogs() == [d]);
    let a = t.key(Key::Escape);
    assert_eq!(closes(&a), [("mode.dialog".to_string(), Value::from("cancel"))]);
}

#[test]
fn a_floating_dialog_drags_by_its_title() {
    let mut t = Test::open(PAGE);
    let spec = DialogSpec { modal: false, ..DialogSpec::new("Tools", "tools") };
    let d = t.app.open_dialog(&mut t.ui, &spec).unwrap();
    t.update();
    assert_eq!(t.ui.modal_scope(), None, "not modal: the page still takes input");
    assert!(t.click(t.at("area")).iter().any(|a| &*a.name == "area.press"));
    let r = t.rect_of(d);
    let from = (r.x + 30.0, r.y + 10.0);
    t.drag_mods(from, (from.0 - 50.0, from.1 + 40.0), Modifiers::default());
    let r2 = t.rect_of(d);
    assert_eq!((r2.x - r.x, r2.y - r.y), (-50.0, 40.0));
    // Escape with the focus inside closes it
    let row = *tree::children(&t.ui, d).last().unwrap();
    t.ui.focus(Some(tree::children(&t.ui, row)[0]));
    let a = t.key(Key::Escape);
    assert_eq!(closes(&a), [("tools".to_string(), Value::from("cancel"))]);
}

// ---- toasts ---------------------------------------------------------------------

#[test]
fn toasts_time_out_pause_on_hover_and_dismiss() {
    let mut t = Test::open(PAGE);
    let a = t.app.toast(&mut t.ui, "Saved", ToastKind::Success, 3.0).unwrap();
    let b = t.app.toast(&mut t.ui, "Disk full", ToastKind::Error, 0.0).unwrap();
    t.update();
    assert_eq!(t.app.toasts(), [a, b]);
    assert!(t.ui.dump_accessibility().contains("status"), "{}", t.ui.dump_accessibility());
    assert!(t.ui.dump_accessibility().contains("alert"));
    assert_eq!(t.app.wake_at(), Some(3.0));
    // the pointer over it pauses the timer
    t.ui.set_time(1.0);
    t.input(Input::PointerMove { x: t.center_of(a).0, y: t.center_of(a).1 });
    t.ui.set_time(10.0);
    t.update();
    assert_eq!(t.app.toasts(), [a, b], "paused");
    t.input(Input::PointerLeave);
    t.ui.set_time(11.9);
    t.update();
    assert_eq!(t.app.toasts(), [a, b], "2 seconds were left");
    t.ui.set_time(12.0);
    t.update();
    assert_eq!(t.app.toasts(), [b], "closing");
    assert!(t.ui.context().node(a).is_some() && t.ui.has_class(a, "closing"));
    t.ui.set_time(12.0 + TOAST_CLOSE_TIME);
    t.update();
    assert!(t.ui.context().node(a).is_none(), "gone after the slide out");
    // an action button sends its action and dismisses
    t.app.toast_action(&mut t.ui, b, "Retry", "disk.retry").unwrap();
    t.update();
    let retry = tree::children(&t.ui, b)[2];
    let acts = t.click(t.center_of(retry));
    assert_eq!(Test::names(&acts), ["disk.retry/click"]);
    assert!(t.app.toasts().is_empty());
}

#[test]
fn toasts_stack_up_to_a_limit() {
    let mut t = Test::open(PAGE);
    let ids: Vec<_> = (0..7).map(|i| t.app.toast(&mut t.ui, &format!("n{i}"), ToastKind::Info, 0.0).unwrap()).collect();
    t.update();
    assert_eq!(t.app.toasts(), ids[2..]);
    // the newest is at the bottom
    assert!(t.rect_of(ids[6]).y > t.rect_of(ids[5]).y);
}

// ---- combo-box ------------------------------------------------------------------

const COMBO: &str = r#"
<box style="flex-direction: column; padding: 10; gap: 8">
  <combo-box id="font" value="inter" on-change="font" on-input="font.typed" style="width: 200">
    <option value="noto">Noto Sans</option><option value="serif">Noto Serif</option>
    <option value="fira">Fira Code</option><option value="inter">Inter</option>
  </combo-box>
  <combo-box id="strict" restrict filter="prefix" value="b" on-change="strict" style="width: 200">
    <option>alpha</option><option>beta</option><option>Bravo</option>
  </combo-box>
  <button id="other" on-click="other" style="width: 50; height: 20"/>
</box>"#;

fn type_in(t: &mut Test, id: &str, text: &str) -> Vec<Action> {
    let input = tree::children(&t.ui, t.by_id(id))[0];
    t.ui.focus(Some(input));
    t.input(Input::Text(text.into()))
}

#[test]
fn combo_filters_as_you_type() {
    let mut t = Test::open(COMBO);
    let font = t.by_id("font");
    assert_eq!(combo::text(&t.ui, font), "Inter", "shows the option's text");
    let a = type_in(&mut t, "font", "SANS");
    assert_eq!(Test::names(&a), ["font.typed/input"]);
    assert_eq!(t.row_texts(), ["Noto Sans"], "contains, any case");
    let input = tree::children(&t.ui, font)[0];
    assert_eq!(t.ui.editing(), Some(input), "the focus stays in the field");
    assert_eq!(t.ui.get(input, "expanded"), Ok(Value::Atom(t.ui.context().intern("true"))));
    t.input(Input::Text("x".into()));
    assert!(t.popup().is_none(), "nothing matches: no list");
    // prefix filter
    type_in(&mut t, "strict", "B");
    assert_eq!(t.row_texts(), ["beta", "Bravo"]);
}

/// `:open` matches a combo box while its list shows (no class needed).
#[test]
fn open_matches_a_combo_box_and_a_date_picker_while_the_popup_shows() {
    let opacity = |t: &Test, n| t.ui.layout(n).unwrap().style.paint.opacity;
    let mut t = Test::open(COMBO);
    t.ui.set_stylesheet("page", "combo-box:open { opacity: 0.5 }").unwrap();
    t.update();
    let font = t.by_id("font");
    assert_eq!(opacity(&t, font), 1.0);
    type_in(&mut t, "font", "noto");
    t.update();
    assert!(t.popup().is_some());
    assert_eq!(opacity(&t, font), 0.5, "the list shows");
    t.key(Key::Escape);
    t.update();
    assert!(t.popup().is_none());
    assert_eq!(opacity(&t, font), 1.0, "the list is gone");

    let mut t = Test::open(DATES);
    t.ui.set_stylesheet("page", "date-picker:open { opacity: 0.5 }").unwrap();
    t.update();
    let due = t.by_id("due");
    open_calendar(&mut t, "due");
    t.update();
    assert_eq!(opacity(&t, due), 0.5, "the calendar shows");
    t.key(Key::Escape);
    t.update();
    assert_eq!(opacity(&t, due), 1.0);
}

#[test]
fn combo_keys_choose_complete_and_cancel() {
    let mut t = Test::open(COMBO);
    let font = t.by_id("font");
    type_in(&mut t, "font", "noto");
    assert_eq!(t.row_texts(), ["Noto Sans", "Noto Serif"]);
    t.key(Key::Down);
    t.key(Key::Down);
    let input = tree::children(&t.ui, font)[0];
    let active = t.ui.get(input, "active-descendant").unwrap();
    assert_eq!(active.as_str(), Some("rf-popup-row-1"));
    assert!(t.ui.dump_accessibility().lines().any(|l| l.contains("option \"Noto Serif\"") && l.contains("focused")), "{}", t.ui.dump_accessibility());
    let a = t.key(Key::Enter);
    assert_eq!(Test::names(&a), ["font/change"]);
    assert_eq!((combo::value(&t.ui, font), combo::text(&t.ui, font)), ("serif".to_string(), "Noto Serif".to_string()));
    assert!(t.popup().is_none());
    // Tab completes to the first suggestion and stays
    type_in(&mut t, "font", "fi");
    let a = t.key(Key::Tab);
    assert_eq!(Test::names(&a), ["font/change"]);
    assert_eq!(combo::value(&t.ui, font), "fira");
    assert_eq!(t.ui.editing(), Some(input));
    // Tab with nothing to complete moves on
    t.key(Key::Tab);
    assert_ne!(t.ui.editing(), Some(input));
    // Escape closes the list, a second one puts the text back
    type_in(&mut t, "font", "in");
    t.key(Key::Escape);
    assert!(t.popup().is_none());
    assert_eq!(combo::text(&t.ui, font), "in");
    t.key(Key::Escape);
    assert_eq!(combo::text(&t.ui, font), "Fira Code");
    // free text is a value
    type_in(&mut t, "font", "Comic");
    let a = t.key(Key::Enter);
    assert_eq!(Test::names(&a), ["font/change"]);
    assert_eq!(combo::value(&t.ui, font), "Comic");
}

#[test]
fn a_restricted_combo_keeps_only_options() {
    let mut t = Test::open(COMBO);
    let strict = t.by_id("strict");
    type_in(&mut t, "strict", "zzz");
    // leaving the field keeps only options: the text goes back
    let a = t.click(t.at("other"));
    assert!(!Test::names(&a).contains(&"strict/change".to_string()));
    assert_eq!(combo::text(&t.ui, strict), "b");
    // the first suggestion is highlighted: Enter takes it
    type_in(&mut t, "strict", "al");
    let a = t.key(Key::Enter);
    assert_eq!(Test::names(&a), ["strict/change"]);
    assert_eq!(combo::value(&t.ui, strict), "alpha");
    // a click on a row chooses it
    type_in(&mut t, "strict", "b");
    let row = t.rows()[1];
    let a = t.click(t.center_of(row));
    assert_eq!(Test::names(&a), ["strict/change"]);
    assert_eq!(combo::value(&t.ui, strict), "Bravo");
}

#[test]
fn combo_options_from_the_app() {
    let mut t = Test::open(COMBO);
    let font = t.by_id("font");
    let a = type_in(&mut t, "font", "ub");
    assert_eq!(Test::names(&a), ["font.typed/input"]);
    assert!(t.popup().is_none());
    t.app.set_combo_options(&mut t.ui, font, &[("ubuntu", "Ubuntu"), ("ubuntu-mono", "Ubuntu Mono")]).unwrap();
    t.update();
    assert_eq!(t.row_texts(), ["Ubuntu", "Ubuntu Mono"]);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(combo::value(&t.ui, font), "ubuntu");
}

// ---- date-picker ----------------------------------------------------------------

const DATES: &str = r#"
<box style="flex-direction: column; padding: 10; gap: 8">
  <date-picker id="due" value="2024-02-28" today="2024-02-10" min="2024-01-15" max="2024-03-20" on-change="due" style="width: 150"/>
  <date-picker id="sun" week-start="7" today="2026-11-26" on-change="sun" style="width: 150"/>
  <button id="other" on-click="other" style="width: 50; height: 20"/>
</box>"#;

fn open_calendar(t: &mut Test, id: &str) {
    let button = tree::children(&t.ui, t.by_id(id))[1];
    t.click(t.center_of(button));
    assert!(t.popup().is_some());
}

fn d(s: &str) -> Date {
    Date::parse(s).unwrap()
}

/// The calendar is the widget's own UI, as a browser's is: a page's large
/// italic font with wide letters and a `.field > *` rule with a
/// max-width reach the field but not the calendar. Its panel holds every
/// day; with a larger skin font the cells and the panel grow.
#[test]
fn the_calendar_keeps_the_skin_font_and_holds_its_days() {
    let page = r#"<box class="page" style="padding: 10; font-size: 20; font-style: italic; letter-spacing: 2; word-spacing: 4; color: #ff0000; text-transform: uppercase">
  <box class="field"><date-picker id="due" value="2026-12-04"/></box>
</box>"#;
    for (sheet, size) in [("", 13.0), (".ui-font { font-size: 22 }", 22.0)] {
        let mut t = Test::open(page);
        t.ui.set_stylesheet("page", &format!(".field > * {{ flex: 1 1 0; min-width: 0; max-width: 160 }} {sheet}")).unwrap();
        t.update();
        open_calendar(&mut t, "due");
        t.update();
        let popup = t.popup().unwrap();
        let s = t.ui.layout(popup).unwrap().style.text;
        assert_eq!((s.font_size, s.italic, s.letter_spacing), (size, false, 0.0), "the calendar has the skin's font");
        let input = tree::children(&t.ui, t.by_id("due"))[0];
        let f = t.ui.layout(input).unwrap().style.text;
        assert_eq!((f.font_size, f.italic, f.letter_spacing), (20.0, true, 2.0), "the field has the page's font");
        let p = t.ui.screen_rect(popup).unwrap();
        let days = t.ui.select("calendar-day").unwrap();
        assert_eq!(days.len(), 42);
        for d in days {
            let r = t.ui.screen_rect(d).unwrap();
            assert!(r.x >= p.x && r.y >= p.y && r.x + r.width <= p.x + p.width + 0.01 && r.y + r.height <= p.y + p.height + 0.01, "{sheet}: a day {r:?} is inside the panel {p:?}");
        }
    }
}

#[test]
fn calendar_keys_move_and_choose() {
    let mut t = Test::open(DATES);
    let due = t.by_id("due");
    open_calendar(&mut t, "due");
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-02-28")));
    t.key(Key::Right);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-02-29")), "a leap year");
    t.key(Key::Down);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-03-07")), "a week on, into March");
    t.key(Key::End);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-03-10")), "the Sunday of a Monday week");
    t.key(Key::Home);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-03-04")));
    t.key(Key::PageDown);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-03-20")), "kept inside max");
    t.key(Key::PageUp);
    t.key(Key::PageUp);
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-01-20")));
    t.key_with(Key::PageUp, Modifiers { shift: true, ..Default::default() });
    assert_eq!(t.app.calendar_cursor(), Some(d("2024-01-15")), "a year back, kept inside min");
    t.key(Key::Right);
    let a = t.key(Key::Enter);
    assert_eq!(Test::names(&a), ["due/change"]);
    assert_eq!(date_picker::value(&t.ui, due), Some(d("2024-01-16")));
    assert!(t.popup().is_none());
}

#[test]
fn calendar_grid_and_clicks() {
    let mut t = Test::open(DATES);
    open_calendar(&mut t, "sun");
    let p = t.popup().unwrap();
    let day_ty = t.ui.context().registry().find(t.ui.context().intern("calendar-day")).unwrap();
    let mut days = Vec::new();
    let mut stack = vec![p];
    while let Some(n) = stack.pop() {
        if tree::is(&t.ui, n, day_ty) {
            days.push(n);
        }
        stack.extend(tree::children(&t.ui, n).iter().rev());
    }
    assert_eq!(days.len(), 42);
    // November 2026 starts on a Sunday: the first cell is the 1st
    let text = |n| t.ui.get(n, "text").unwrap().as_str().unwrap().to_string();
    assert_eq!((text(days[0]), text(days[29]), text(days[30])), ("1".into(), "30".into(), "1".into()));
    assert!(t.ui.has_class(days[25], "today") && t.ui.has_class(days[30], "outside"));
    let a = t.click(t.center_of(days[2]));
    assert_eq!(Test::names(&a), ["sun/change"]);
    assert_eq!(date_picker::value(&t.ui, t.by_id("sun")), Some(d("2026-11-03")));
}

/// The shown texts of the calendar's title and weekday header cells.
fn calendar_names(t: &Test) -> (String, Vec<String>) {
    let p = t.popup().unwrap();
    let title = tree::find_class(&t.ui, p, "calendar-title").unwrap();
    let month = t.ui.shown_text(tree::children(&t.ui, title)[0]).to_string();
    let grid = tree::find_class(&t.ui, p, "calendar-grid").unwrap();
    let days = tree::children(&t.ui, grid).iter().filter(|&&c| t.ui.has_class(c, "calendar-weekday")).map(|&c| t.ui.shown_text(c).to_string()).collect();
    (month, days)
}

#[test]
fn calendar_names_come_from_the_locale_keys() {
    let mut t = Test::open(DATES);
    open_calendar(&mut t, "sun");
    let (month, days) = calendar_names(&t);
    assert_eq!(month, "November");
    assert_eq!(days, ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"], "week-start=7");
    // the same keys as {d:date} placeholders; the open calendar follows a switch
    // an app with a German table of its own: the widgets speak German too
    t.ui.set_language_text("de", "app.title = Mein Programm");
    t.update();
    let (month, days) = calendar_names(&t);
    assert_eq!(month, "November");
    assert_eq!(days[..2], ["So.", "Mo."]);
    t.key(Key::PageDown);
    assert_eq!(calendar_names(&t).0, "Dezember");
    assert_eq!(t.ui.locale().month_name(12, false), "Dezember");
}

#[test]
fn typed_dates_are_checked() {
    let mut t = Test::open(DATES);
    let due = t.by_id("due");
    let input = tree::children(&t.ui, due)[0];
    t.ui.focus(Some(input));
    // (a whole date in range is the value as it is typed, as in a browser)
    let a = t.input(Input::Text("2024-03-01".into()));
    assert_eq!(Test::names(&a), ["due/change"]);
    assert!(Test::names(&t.key(Key::Enter)).is_empty());
    assert_eq!(date_picker::value(&t.ui, due), Some(d("2024-03-01")));
    // out of range, or not a date: the text goes back
    for bad in ["2024-04-01", "2024-02-30", "soon"] {
        t.ui.focus(Some(input));
        t.input(Input::Text(bad.into()));
        let a = t.click(t.at("other"));
        assert!(!Test::names(&a).contains(&"due/change".to_string()), "{bad}");
        assert_eq!(t.ui.get(input, "text").unwrap().as_str(), Some("2024-03-01"), "{bad}");
    }
}

// ---- time-picker ----------------------------------------------------------------

const TIMES: &str = r#"
<box style="flex-direction: column; padding: 10; gap: 8">
  <time-picker id="t24" value="23:59" on-change="t24"/>
  <time-picker id="t12" value="09:05:00" seconds hour12 on-change="t12"/>
</box>"#;

fn segment(t: &Test, id: &str, class: &str) -> renderfi::NodeId {
    tree::find_class(&t.ui, t.by_id(id), class).unwrap()
}

#[test]
fn time_fields_step_and_type() {
    let mut t = Test::open(TIMES);
    let t24 = t.by_id("t24");
    t.ui.focus(Some(segment(&t, "t24", "minute")));
    let a = t.key(Key::Up);
    assert_eq!(Test::names(&a), ["t24/change"]);
    assert_eq!(time_picker::value(&t.ui, t24), Time::new(23, 0, 0), "minutes go round; hours stay");
    t.key(Key::Left);
    assert_eq!(t.ui.focused(), Some(segment(&t, "t24", "hour")));
    t.key(Key::Up);
    assert_eq!(time_picker::value(&t.ui, t24), Time::new(0, 0, 0));
    // two digits, then the next field
    t.key(Key::Char('1'));
    t.key(Key::Char('7'));
    assert_eq!(time_picker::value(&t.ui, t24), Time::new(17, 0, 0));
    assert_eq!(t.ui.focused(), Some(segment(&t, "t24", "minute")));
    // a digit that cannot start two moves on at once
    t.key(Key::Char('7'));
    assert_eq!(time_picker::value(&t.ui, t24), Time::new(17, 7, 0));
    assert_eq!(t.ui.get(t24, "value").unwrap().as_str(), Some("17:07"));
}

#[test]
fn twelve_hour_clock_and_seconds() {
    let mut t = Test::open(TIMES);
    let t12 = t.by_id("t12");
    let text = |t: &Test, c| t.ui.get(segment(t, "t12", c), "text").unwrap().as_str().unwrap().to_string();
    assert_eq!((text(&t, "hour"), text(&t, "second"), text(&t, "ampm")), ("09".into(), "00".into(), "AM".into()));
    t.ui.focus(Some(segment(&t, "t12", "ampm")));
    t.key(Key::Char('p'));
    assert_eq!(t.ui.get(t12, "value").unwrap().as_str(), Some("21:05:00"));
    assert_eq!(text(&t, "ampm"), "PM");
    t.ui.focus(Some(segment(&t, "t12", "hour")));
    t.key(Key::Char('1'));
    t.key(Key::Char('2'));
    assert_eq!(time_picker::value(&t.ui, t12), Time::new(12, 5, 0), "12 PM is noon");
    t.ui.focus(Some(segment(&t, "t12", "second")));
    t.key(Key::Down);
    assert_eq!(time_picker::value(&t.ui, t12), Time::new(12, 5, 59));
    // German names come from the language table
    // the app's own key wins over the CLDR name
    t.ui.set_language_text("de", "locale.pm = nachm.");
    t.update();
    assert!(t.ui.dump_tree().contains("nachm."), "{}", t.ui.dump_tree());
}
