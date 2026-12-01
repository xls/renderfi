//! Tab into a widget whose text is in an inner field: the keyboard goes to
//! that field with the whole text selected, so typing replaces the value
//! at once. The widget and its field are one Tab stop.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Input, Key, Modifiers, NodeId};
use rf_widgets::property_grid::{Category, Field, PropValue, PropertyEvent, PropertySchema};
use rf_widgets::{combo, number};

const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, logo: false };
const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };

const NUMBERS: &str = r#"
<box style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <input id="before" text="start" style="width: 120; height: 20"/>
  <number-field id="x" value="1" step="0.1" precision="2" unit=" m" on-change="x" style="width: 120"/>
  <number-field id="y" value="2" step="0.1" precision="2" unit=" m" on-change="y" style="width: 120"/>
  <number-field id="z" value="3" step="0.1" precision="2" unit=" m" on-change="z" style="width: 120"/>
  <number-field id="ro" value="8" precision="0" readonly style="width: 120"/>
  <input id="after" text="end" style="width: 120; height: 20"/>
</box>"#;

/// The text field of a number-field.
fn editor(t: &Test, field: NodeId) -> NodeId {
    *t.ui.context().node(field).unwrap().children.last().unwrap()
}

/// The first child of `node` that is a text field.
fn input_of(t: &Test, node: NodeId) -> NodeId {
    let input = t.ui.context().registry().find(renderfi::atoms::INPUT).unwrap();
    let kids = &t.ui.context().node(node).unwrap().children;
    kids.iter().copied().find(|&c| t.ui.context().registry().is_a(t.ui.context().node(c).unwrap().ty, input)).expect("a text field")
}

/// A key and the text it types, as a platform sends them: the text comes
/// only while a field is edited.
fn type_char(t: &mut Test, c: char) -> Vec<String> {
    let mut names = Test::names(&t.key(Key::Char(c)));
    if t.ui.editing().is_some() {
        names.extend(Test::names(&t.input(Input::Text(c.to_string()))));
    }
    names
}

fn type_str(t: &mut Test, s: &str) -> Vec<String> {
    s.chars().flat_map(|c| type_char(t, c)).collect()
}

/// The focused node is the text field of `field`, with all its text selected.
#[track_caller]
fn assert_typing_in(t: &Test, field: NodeId, text: &str) {
    let e = editor(t, field);
    assert_eq!(t.ui.focused(), Some(e), "the text field has the keyboard");
    assert_eq!(t.ui.editing(), Some(e));
    assert_eq!(number::editor_text(&t.ui, field).as_deref(), Some(text));
    assert_eq!(t.ui.selection(), Some((e, 0, text.len())), "the whole number is selected");
}

#[test]
fn tab_into_a_number_field_types_at_once() {
    let mut t = Test::open(NUMBERS);
    let (x, y, z) = (t.by_id("x"), t.by_id("y"), t.by_id("z"));
    t.ui.focus(Some(t.by_id("before")));
    t.update();
    t.key(Key::Tab);
    assert_typing_in(&t, x, "1.00");
    assert!(t.ui.has_class(x, "editing"));
    // typing replaces the number; Tab keeps it and goes to the next field
    assert_eq!(type_str(&mut t, "4.5"), [""; 0]);
    assert_eq!(Test::names(&t.key(Key::Tab)), ["x/change"]);
    assert_eq!(number::value(&t.ui, x), 4.5);
    assert!(!t.ui.has_class(x, "editing"));
    assert_typing_in(&t, y, "2.00");
    type_str(&mut t, "-7");
    assert_eq!(Test::names(&t.key(Key::Tab)), ["y/change"]);
    assert_eq!(number::value(&t.ui, y), -7.0);
    assert_typing_in(&t, z, "3.00");
    // Tab with nothing typed changes nothing
    assert_eq!(Test::names(&t.key(Key::Tab)), [""; 0]);
    assert_eq!(number::value(&t.ui, z), 3.0);
    // a readonly field takes the focus, but is not typed in
    assert_eq!(t.ui.focused(), Some(t.by_id("ro")));
    assert_eq!(t.ui.editing(), None);
    type_str(&mut t, "5");
    assert_eq!((t.ui.editing(), number::value(&t.ui, t.by_id("ro"))), (None, 8.0));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(t.by_id("after")));
}

#[test]
fn shift_tab_goes_back_through_the_fields() {
    let mut t = Test::open(NUMBERS);
    let (x, y, z) = (t.by_id("x"), t.by_id("y"), t.by_id("z"));
    t.ui.focus(Some(t.by_id("after")));
    t.update();
    t.key_with(Key::Tab, SHIFT);
    assert_eq!(t.ui.focused(), Some(t.by_id("ro")));
    t.key_with(Key::Tab, SHIFT);
    assert_typing_in(&t, z, "3.00");
    type_str(&mut t, "9");
    assert_eq!(Test::names(&t.key_with(Key::Tab, SHIFT)), ["z/change"]);
    assert_eq!(number::value(&t.ui, z), 9.0);
    assert_typing_in(&t, y, "2.00");
    t.key_with(Key::Tab, SHIFT);
    assert_typing_in(&t, x, "1.00");
    t.key_with(Key::Tab, SHIFT);
    // an input: the core selects its text
    let before = t.by_id("before");
    assert_eq!((t.ui.focused(), t.ui.selection()), (Some(before), Some((before, 0, 5))));
    // forward again: the value typed before is shown
    t.key(Key::Tab);
    t.key(Key::Tab);
    t.key(Key::Tab);
    assert_typing_in(&t, z, "9.00");
}

#[test]
fn a_field_and_its_text_field_are_one_tab_stop() {
    let mut t = Test::open(NUMBERS);
    let ids = ["before", "x", "y", "z", "ro", "after"];
    let stops: Vec<NodeId> = ids.iter().map(|i| t.by_id(i)).collect();
    // the widget a focused node belongs to
    let stop_of = |t: &Test| t.ui.focused().and_then(|f| t.ui.tab_stop(f));
    t.ui.focus(Some(stops[0]));
    t.update();
    let mut forward = vec![stop_of(&t)];
    for _ in 0..ids.len() {
        t.key(Key::Tab);
        forward.push(stop_of(&t));
    }
    let want: Vec<Option<NodeId>> = stops.iter().chain(&stops[..1]).copied().map(Some).collect();
    assert_eq!(forward, want, "one stop for each widget, then around");
    let mut back = vec![stop_of(&t)];
    for _ in 0..ids.len() {
        t.key_with(Key::Tab, SHIFT);
        back.push(stop_of(&t));
    }
    back.reverse();
    assert_eq!(back, want, "the same stops backwards");
    // while a number is typed, the order still has one stop for the field
    t.key(Key::Tab);
    assert_typing_in(&t, stops[1], "1.00");
    assert_eq!(t.ui.focus_order(None), stops);
}

#[test]
fn tab_twice_before_the_next_layout_moves_on() {
    // two keys in one frame: the text field is not laid out yet
    let mut t = Test::open(NUMBERS);
    let (x, y, z) = (t.by_id("x"), t.by_id("y"), t.by_id("z"));
    t.ui.focus(Some(t.by_id("before")));
    t.update();
    let tab = |t: &mut Test, mods| t.app.input(&mut t.ui, Input::Key { key: Key::Tab, pressed: true, mods });
    tab(&mut t, NONE);
    assert_eq!(t.ui.focused(), Some(editor(&t, x)));
    tab(&mut t, NONE);
    assert_eq!(t.ui.focused(), Some(editor(&t, y)));
    tab(&mut t, NONE);
    assert_eq!(t.ui.focused(), Some(editor(&t, z)));
    tab(&mut t, SHIFT);
    tab(&mut t, SHIFT);
    assert_eq!(t.ui.focused(), Some(editor(&t, x)));
    t.update();
    assert_typing_in(&t, x, "1.00");
    assert!(!t.ui.has_class(y, "editing") && !t.ui.has_class(z, "editing"));
}

#[test]
fn enter_keeps_escape_reverts_and_a_typed_key_starts_again() {
    let mut t = Test::open(NUMBERS);
    let x = t.by_id("x");
    t.ui.focus(Some(t.by_id("before")));
    t.update();
    t.key(Key::Tab);
    type_str(&mut t, "6");
    // Enter keeps the number; the field itself has the focus then
    assert_eq!(Test::names(&t.key(Key::Enter)), ["x/change"]);
    assert_eq!((number::value(&t.ui, x), t.ui.focused(), t.ui.editing()), (6.0, Some(x), None));
    // a digit typed on the focused field starts a new number with that key
    assert!(t.app.wants_key(&t.ui, &Key::Char('2'), NONE), "the app must not take the digit as a shortcut");
    assert!(!t.app.wants_key(&t.ui, &Key::Char('g'), NONE), "letters stay shortcuts");
    assert!(!t.app.wants_key(&t.ui, &Key::Char('2'), Modifiers { ctrl: true, ..NONE }));
    type_str(&mut t, "2");
    assert_eq!(number::editor_text(&t.ui, x).as_deref(), Some("2"));
    type_str(&mut t, "5");
    // Escape throws the typed text away
    t.key(Key::Escape);
    assert_eq!((number::value(&t.ui, x), t.ui.focused(), t.ui.editing()), (6.0, Some(x), None));
    assert_eq!(number::editor_text(&t.ui, x), None);
    // a sign and a decimal separator start a number too; a letter does not
    type_str(&mut t, "g");
    assert_eq!(t.ui.editing(), None);
    type_str(&mut t, "-.5");
    assert_eq!(Test::names(&t.key(Key::Enter)), ["x/change"]);
    assert_eq!(number::value(&t.ui, x), -0.5);
    // the arrow keys still step a focused field
    assert_eq!(Test::names(&t.key(Key::Up)), ["x/change"]);
    assert_eq!(number::value(&t.ui, x), -0.4);
    // Tab goes on from the field (one stop), into the next field
    t.key(Key::Tab);
    assert_typing_in(&t, t.by_id("y"), "2.00");
}

#[test]
fn a_click_and_a_drag_work_as_before() {
    let mut t = Test::open(NUMBERS);
    let (x, y) = (t.by_id("x"), t.by_id("y"));
    // a click types, with the whole number selected
    let at = t.center_of(x);
    t.click(at);
    assert_typing_in(&t, x, "1.00");
    // a click in the text field puts the caret there; the field keeps the keyboard
    let e = editor(&t, x);
    let r = t.rect_of(e);
    t.click((r.x + 2.0, r.y + r.height / 2.0));
    assert_eq!((t.ui.focused(), t.ui.editing()), (Some(e), Some(e)));
    assert_eq!(t.ui.selection(), Some((e, 0, 0)));
    type_str(&mut t, "2");
    // a click on another field keeps the number and types there
    let at = t.center_of(y);
    let names = Test::names(&t.click(at));
    assert_eq!(names, ["x/change"]);
    assert_eq!(number::value(&t.ui, x), 21.0);
    assert_typing_in(&t, y, "2.00");
    t.key(Key::Escape);
    // a drag changes the value and does not start typing
    let from = t.center_of(y);
    t.drag_mods(from, (from.0 + 40.0, from.1), NONE);
    assert!(number::value(&t.ui, y) > 2.0);
    assert_eq!((t.ui.focused(), t.ui.editing()), (Some(y), None));
}

#[test]
fn the_accessibility_focus_follows() {
    let mut t = Test::open(NUMBERS);
    t.ui.focus(Some(t.by_id("before")));
    t.update();
    t.key(Key::Tab);
    let dump = t.ui.dump_accessibility();
    let focused: Vec<&str> = dump.lines().filter(|l| l.contains(" focused")).map(str::trim).collect();
    assert_eq!(focused.len(), 1, "{dump}");
    assert!(focused[0].starts_with("textbox value=\"1.00\"") && focused[0].ends_with("focused (edit)"), "{dump}");
    assert!(dump.contains("  spinbutton value=\"1.00 m\""), "the text field is inside the spin button\n{dump}");
    // after Enter the spin button itself has it
    t.key(Key::Enter);
    let dump = t.ui.dump_accessibility();
    let focused: Vec<&str> = dump.lines().filter(|l| l.contains(" focused")).map(str::trim).collect();
    assert!(focused.len() == 1 && focused[0].starts_with("spinbutton value=\"1.00 m\""), "{dump}");
}

// ---- the other widgets with a text field inside ----------------------------------

const FIELDS: &str = r##"
<box style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <input id="before" style="width: 120; height: 20"/>
  <combo-box id="font" value="inter" on-change="font" style="width: 200">
    <option value="inter">Inter</option><option value="mono">Mono</option>
  </combo-box>
  <search-field id="find" text="old" delay="0" on-change="find" style="width: 200"/>
  <password-field id="pw" text="secret" on-change="pw" style="width: 200"/>
  <date-picker id="due" value="2024-02-28" on-change="due" style="width: 150"/>
  <time-picker id="at" value="08:30" on-change="at"/>
  <number-field id="n" value="1" precision="0" on-change="n" style="width: 120"/>
  <color-picker id="cp" value="#ff0000" on-change="cp" style="width: 40"/>
  <input id="after" style="width: 120; height: 20"/>
</box>"##;

#[test]
fn tab_types_at_once_in_every_widget_with_a_text_field() {
    let mut t = Test::open(FIELDS);
    let (font, find, pw, due, at, n, cp) = (t.by_id("font"), t.by_id("find"), t.by_id("pw"), t.by_id("due"), t.by_id("at"), t.by_id("n"), t.by_id("cp"));
    t.ui.focus(Some(t.by_id("before")));
    t.update();
    // (the whole text of the field Tab came to is selected)
    #[track_caller]
    fn selected(t: &Test, field: NodeId, len: usize) {
        assert_eq!((t.ui.focused(), t.ui.editing(), t.ui.selection()), (Some(field), Some(field), Some((field, 0, len))));
    }
    // combo-box
    t.key(Key::Tab);
    selected(&t, input_of(&t, font), "Inter".len());
    type_str(&mut t, "mono");
    t.key(Key::Enter);
    assert_eq!(combo::value(&t.ui, font), "mono");
    // search-field
    t.key(Key::Tab);
    selected(&t, input_of(&t, find), 3);
    assert!(type_str(&mut t, "new").contains(&"find/change".to_string()));
    assert_eq!(t.ui.get(find, "text").unwrap().as_str(), Some("new"));
    // password-field: its text field, then its show button
    t.key(Key::Tab);
    selected(&t, input_of(&t, pw), 6);
    type_str(&mut t, "pass");
    assert_eq!(t.ui.get(pw, "text").unwrap().as_str(), Some("pass"));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused().and_then(|f| t.ui.context().node(f)).and_then(|x| x.parent), Some(pw), "the show button");
    // date-picker
    t.key(Key::Tab);
    selected(&t, input_of(&t, due), 10);
    // (a whole date is the value at once, as in a browser; Enter keeps it)
    assert!(type_str(&mut t, "2024-03-01").contains(&"due/change".to_string()));
    assert!(Test::names(&t.key(Key::Enter)).is_empty());
    assert_eq!(t.ui.get(due, "value").unwrap().as_str(), Some("2024-03-01"));
    // time-picker: the hour and the minute are a stop each; digits set them
    t.key(Key::Tab);
    assert_eq!(t.ui.focused().and_then(|f| t.ui.context().node(f)).and_then(|x| x.parent), Some(at));
    // (two digits fill the hour: the minute is next by itself)
    type_str(&mut t, "0945");
    assert_eq!(t.ui.get(at, "value").unwrap().as_str(), Some("09:45"));
    // number-field
    t.key(Key::Tab);
    assert_typing_in(&t, n, "1");
    type_str(&mut t, "12");
    assert_eq!(Test::names(&t.key(Key::Tab)), ["n/change"]);
    assert_eq!(number::value(&t.ui, n), 12.0);
    // color-picker: Enter opens it; Tab goes to the hex field in its popup
    assert_eq!(t.ui.focused(), Some(cp));
    t.key(Key::Enter);
    let popup = t.popup().expect("the picker is open");
    t.key(Key::Tab);
    let hex = t.ui.focused().expect("the hex field");
    assert!(t.ui.context().tree().is_ancestor(popup, hex));
    selected(&t, hex, "#ff0000".len());
    // (the color follows the typed text)
    assert_eq!(type_str(&mut t, "#00ff00").last().map(String::as_str), Some("cp/change"));
    assert_eq!(rf_widgets::color::value(&t.ui, cp), 0xFF00_FF00);
}

// ---- property-grid ----------------------------------------------------------------

const GRID: &str = r#"
<box style="flex-direction: column; width: 320; height: 400">
  <input id="outside" style="height: 20"/>
  <property-grid id="grid" on-change="props" style="flex-grow: 1; min-height: 0"/>
</box>"#;

#[test]
fn tab_through_the_numbers_of_a_property_grid() {
    let mut t = Test::open(GRID);
    let grid = t.by_id("grid");
    let schema = PropertySchema::new().category(
        Category::new("transform", "Transform")
            .field(Field::vec3("location", "Location").unit(" m").step(0.1).precision(2).default([0.0, 0.0, 0.0]))
            .field(Field::angle("spin", "Spin").default(0.0))
            .field(Field::text("name", "Name")),
    );
    t.app.set_property_schema(&mut t.ui, grid, schema).unwrap();
    let g = t.app.property_grid_mut(grid).unwrap();
    g.set_value("location", [1.0, 2.0, 3.0]);
    g.set_value("spin", 45.0);
    g.set_value("name", "Cube");
    t.update();
    let cell = |t: &Test, id: &str, i: usize| t.app.property_grid(grid).unwrap().editors(id)[i];
    let location = |t: &Test| t.app.property_grid(grid).unwrap().value("location").cloned();
    let (x, y, z) = (cell(&t, "location", 0), cell(&t, "location", 1), cell(&t, "location", 2));
    // from the field before the grid: its search box and its first header come first
    t.ui.focus(Some(t.by_id("outside")));
    t.update();
    for _ in 0..8 {
        t.key(Key::Tab);
        if t.ui.focused() == Some(editor(&t, x)) {
            break;
        }
    }
    assert_typing_in(&t, x, "1.00");
    type_str(&mut t, "10");
    t.key(Key::Tab);
    assert_typing_in(&t, y, "2.00");
    assert_eq!(location(&t), Some(PropValue::Vec3([10.0, 2.0, 3.0])));
    type_str(&mut t, "20");
    t.key(Key::Tab);
    assert_typing_in(&t, z, "3.00");
    type_str(&mut t, "30");
    t.key(Key::Tab);
    assert_eq!(location(&t), Some(PropValue::Vec3([10.0, 20.0, 30.0])));
    assert_typing_in(&t, cell(&t, "spin", 0), "45");
    // every typed number is one committed change
    let commits: Vec<(Option<usize>, PropValue)> = t
        .app
        .property_events(grid)
        .into_iter()
        .filter_map(|e| match e {
            PropertyEvent::Change(c) if c.commit => Some((c.component, c.value)),
            _ => None,
        })
        .collect();
    assert_eq!(commits, [(Some(0), PropValue::Number(10.0)), (Some(1), PropValue::Number(20.0)), (Some(2), PropValue::Number(30.0))]);
    // on: the text field of the next row; back: the angle again, then Z
    t.key(Key::Tab);
    let name = cell(&t, "name", 0);
    assert_eq!((t.ui.focused(), t.ui.selection()), (Some(name), Some((name, 0, 4))));
    t.key_with(Key::Tab, SHIFT);
    assert_typing_in(&t, cell(&t, "spin", 0), "45");
    t.key_with(Key::Tab, SHIFT);
    assert_typing_in(&t, z, "30.00");
    // Down while typing keeps the number and goes to the row below
    type_str(&mut t, "31");
    t.key(Key::Down);
    assert_eq!(location(&t), Some(PropValue::Vec3([10.0, 20.0, 31.0])));
    assert_eq!(t.ui.focused(), Some(cell(&t, "spin", 0)));
    // there a typed digit starts a new number
    type_str(&mut t, "90");
    t.key(Key::Enter);
    assert_eq!(t.app.property_grid(grid).unwrap().value("spin").cloned(), Some(PropValue::Number(90.0)));
}

/// A button is a Tab stop like an HTML button, also when nothing handles
/// its click (the Skinning demos have such buttons). A disabled one is not.
#[test]
fn buttons_are_tab_stops_without_on_click() {
    let mut t = Test::open(
        r#"
<box style="flex-direction: row; padding: 10; gap: 8">
  <button id="save"><text>Save</text></button>
  <button id="off" disabled><text>Off</text></button>
  <button id="cancel"><text>Cancel</text></button>
</box>"#,
    );
    t.update();
    let (save, cancel) = (t.by_id("save"), t.by_id("cancel"));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(save));
    t.key(Key::Tab);
    assert_eq!(t.ui.focused(), Some(cancel), "the disabled button is skipped");
    t.key_with(Key::Tab, SHIFT);
    assert_eq!(t.ui.focused(), Some(save));
}
