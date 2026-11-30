//! The edit menu: a right click on a text field, a text area or a code
//! editor opens Undo, Redo, Cut, Copy, Paste and Select All, unless the app
//! handles the click. The chosen command asks the host for the clipboard
//! as the keys do (rf-app carries the requests out; here they are read
//! from the UI).

use renderfi::{Clip, ClipboardRequest, EditKeys, Value};
use rf_widgets::code;

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start">
  <input id="name" text="hello world" style="width: 200"/>
  <textarea id="notes" text="one two" style="width: 200; height: 60"/>
  <code-editor id="code" text="let a = 1;" style="width: 300; height: 80"/>
  <box id="panel" on-press="panel.press" style="padding: 4">
    <input id="own" text="app menu" style="width: 200"/>
  </box>
</box>"#;

fn copy(text: &str) -> ClipboardRequest {
    ClipboardRequest::Set { primary: false, clip: Clip { text: text.into(), html: None } }
}

const PASTE: ClipboardRequest = ClipboardRequest::Paste { primary: false, rich: false };

/// The row of the open menu with this text.
fn choose(t: &mut Test, label: &str) {
    let row = t.rows().into_iter().find(|&r| t.row_text(r) == label).unwrap_or_else(|| panic!("no item {label}: {:?}", t.row_texts()));
    let at = t.center_of(row);
    t.click(at);
}

#[test]
fn a_right_click_on_a_field_opens_the_edit_menu() {
    let mut t = Test::open(PAGE);
    t.ui.set_edit_keys(EditKeys::Pc);
    let name = t.by_id("name");
    t.right_click(t.at("name"));
    assert!(t.popup().is_some(), "the edit menu is open");
    assert_eq!(t.row_texts(), ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    assert_eq!(t.ui.focused(), t.popup().and_then(|p| t.ui.focused().filter(|f| t.ui.context().tree().is_ancestor(p, *f))).or(t.ui.focused()));
    // nothing selected: Cut and Copy are off
    let off = |t: &Test, label: &str| {
        let row = t.rows().into_iter().find(|&r| t.row_text(r) == label).unwrap();
        t.ui.get(row, "disabled") == Ok(Value::Bool(true))
    };
    assert!(off(&t, "Copy") && off(&t, "Cut") && !off(&t, "Paste"));
    // Select All, then the menu again: Copy is on and copies
    choose(&mut t, "Select All");
    assert!(t.popup().is_none());
    assert_eq!(t.ui.selection(), Some((name, 0, 11)));
    t.right_click(t.at("name"));
    assert!(!off(&t, "Copy"));
    choose(&mut t, "Copy");
    assert_eq!(t.ui.take_clipboard_requests(), [copy("hello world")]);
    // the selection stayed: Cut takes it out
    t.right_click(t.at("name"));
    choose(&mut t, "Cut");
    assert_eq!(t.ui.take_clipboard_requests(), [copy("hello world")]);
    assert_eq!(t.ui.get(name, "text"), Ok(Value::from("")));
    // Undo puts it back; Paste asks for the clipboard and the host answers
    t.right_click(t.at("name"));
    choose(&mut t, "Undo");
    assert_eq!(t.ui.get(name, "text"), Ok(Value::from("hello world")));
    t.right_click(t.at("name"));
    choose(&mut t, "Paste");
    assert_eq!(t.ui.take_clipboard_requests(), [PASTE]);
    t.ui.paste(Some("bye"), None);
    assert_eq!(t.ui.get(name, "text"), Ok(Value::from("bye")), "the pasted text replaced the selection");
}

#[test]
fn the_edit_menu_of_a_textarea_and_the_code_editor() {
    let mut t = Test::open(PAGE);
    // a textarea: Select All, Copy
    t.right_click(t.at("notes"));
    choose(&mut t, "Select All");
    t.right_click(t.at("notes"));
    choose(&mut t, "Copy");
    assert_eq!(t.ui.take_clipboard_requests(), [copy("one two")]);
    // the code editor: a selection, then Copy and Paste from the menu
    let ed = t.by_id("code");
    t.ui.focus(Some(ed));
    code::set_selections(&mut t.ui, ed, &[(4, 5)]);
    let r = t.rect_of(ed);
    // (a right click inside the selection keeps it)
    let a = code::with(&mut t.ui, ed, |e, _| e.doc.pos(4)).unwrap();
    assert_eq!(a.col, 4);
    assert_eq!(t.ui.editable_at(r.x + r.width - 20.0, r.y + 6.0), Some(ed));
    t.right_click((r.x + r.width - 20.0, r.y + 6.0));
    assert!(t.popup().is_some(), "the editor's menu is open");
    choose(&mut t, "Select All");
    assert_eq!(code::selections(&mut t.ui, ed), [(0, 10)]);
    t.right_click((r.x + r.width - 20.0, r.y + 6.0));
    choose(&mut t, "Copy");
    assert_eq!(t.ui.take_clipboard_requests(), [copy("let a = 1;")]);
    t.right_click((r.x + r.width - 20.0, r.y + 6.0));
    choose(&mut t, "Paste");
    assert_eq!(t.ui.take_clipboard_requests(), [PASTE]);
    t.ui.paste(Some("x"), None);
    assert_eq!(code::text(&mut t.ui, ed).as_deref(), Some("x"));
}

#[test]
fn the_app_keeps_its_own_right_click() {
    let mut t = Test::open(PAGE);
    // the panel around the field has its own on-press: the app opens its menu
    let a = t.right_click(t.at("own"));
    assert!(a.0.iter().any(|a| &*a.name == "panel.press" && a.button == renderfi::PointerButton::Secondary));
    assert!(t.popup().is_none());
    // an app with menus of its own turns the edit menu off
    t.app.set_edit_menu(false);
    t.right_click(t.at("name"));
    assert!(t.popup().is_none());
    t.app.set_edit_menu(true);
    t.right_click(t.at("name"));
    assert!(t.popup().is_some());
}

#[test]
fn the_edit_menu_speaks_the_language_and_shows_the_keys() {
    let mut t = Test::open(PAGE);
    // an app with a German table of its own: the widgets speak German too
    t.ui.set_language_text("de", "app.title = Mein Programm");
    t.frame();
    t.right_click(t.at("name"));
    t.expect(rf_testkit::text("Ausschneiden")).visible();
    t.expect(rf_testkit::text("Alles auswählen")).visible();
    // the items show the keys of the table; they are no app shortcuts
    let menu = t.ui.find("rf-edit-menu").unwrap();
    let items: Vec<_> = t.ui.context().node(menu).unwrap().children.clone();
    let shortcuts: Vec<String> = items.iter().filter_map(|&i| t.ui.get(i, "shortcut").ok()).filter_map(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty()).collect();
    assert!(shortcuts.contains(&"Ctrl+C".to_string()) || shortcuts.contains(&"Cmd+C".to_string()), "{shortcuts:?}");
    t.key(renderfi::Key::Escape);
    assert!(t.popup().is_none());
    t.ui.set_edit_keys(EditKeys::Mac);
    t.right_click(t.at("name"));
    let shortcuts: Vec<String> = items.iter().filter_map(|&i| t.ui.get(i, "shortcut").ok()).filter_map(|v| v.as_str().map(str::to_string)).collect();
    assert!(shortcuts.contains(&"Cmd+C".to_string()), "{shortcuts:?}");
}

#[test]
fn a_readonly_field_has_copy_and_select_all_only() {
    let mut t = Test::open(r#"<box id="root" style="padding: 10; align-items: flex-start"><input id="ro" readonly="true" text="fixed text" style="width: 200"/></box>"#);
    t.ui.set_edit_keys(EditKeys::Pc);
    let ro = t.by_id("ro");
    t.right_click(t.at("ro"));
    assert_eq!(t.row_texts(), ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    let off = |t: &Test, label: &str| {
        let row = t.rows().into_iter().find(|&r| t.row_text(r) == label).unwrap();
        t.ui.get(row, "disabled") == Ok(Value::Bool(true))
    };
    assert!(off(&t, "Undo") && off(&t, "Redo") && off(&t, "Cut") && off(&t, "Paste") && !off(&t, "Select All"));
    choose(&mut t, "Select All");
    assert_eq!(t.ui.selection(), Some((ro, 0, 10)));
    t.right_click(t.at("ro"));
    assert!(!off(&t, "Copy") && off(&t, "Cut"));
    choose(&mut t, "Copy");
    assert_eq!(t.ui.take_clipboard_requests(), [copy("fixed text")]);
    assert_eq!(t.ui.get(ro, "text"), Ok(Value::from("fixed text")));
}

/// A finger at `at` (pointer `id`), going `phase`.
fn finger(t: &mut Test, phase: renderfi::PointerPhase, id: u32, (x, y): (f32, f32)) -> Vec<renderfi::Action> {
    let e = renderfi::PointerEvent { phase, x, y, button: renderfi::PointerButton::Primary, mods: Default::default(), kind: renderfi::PointerKind::Touch, id };
    t.input(renderfi::Input::Pointer(e))
}

/// A finger held still on a text field is a right click: the edit menu
/// opens (the core asks for it in `update`, `Ui::take_context_menu`). A
/// field inside a node with its own `on-press` keeps the app's menu.
#[test]
fn a_long_press_on_a_field_opens_the_edit_menu() {
    use renderfi::PointerPhase::{Down, Up};
    let mut t = Test::open(PAGE);
    let at = t.at("name");
    finger(&mut t, Down, 1, at);
    t.advance(0.2);
    assert!(t.popup().is_none(), "not yet");
    t.advance(0.4);
    assert!(t.popup().is_some(), "the long press opened the edit menu");
    assert_eq!(t.row_texts(), ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"]);
    let up = finger(&mut t, Up, 1, at);
    assert!(t.popup().is_some(), "lifting the finger keeps the menu: {:?}", Test::names(&up));
    choose(&mut t, "Select All");
    assert_eq!(t.ui.selection(), Some((t.by_id("name"), 0, 11)));
    // the app's own menu: its on-press gets the right click, no edit menu
    let own = t.at("own");
    finger(&mut t, Down, 2, own);
    t.ui.set_time(t.ui.now() + 0.6);
    t.ui.update(800.0, 600.0);
    let sent = t.ui.take_actions();
    assert!(sent.iter().any(|a| &*a.name == "panel.press" && a.button == renderfi::PointerButton::Secondary), "{sent:?}");
    t.frame();
    assert!(t.popup().is_none());
    finger(&mut t, Up, 2, own);
}

/// No tooltip under a held finger: the finger hovers from the moment it
/// touches, and a long press opens the context menu where the tooltip
/// would be.
#[test]
fn a_held_finger_shows_no_tooltip() {
    use renderfi::PointerPhase::{Down, Up};
    let mut t = Test::open(r#"<box id="root" style="padding: 10; gap: 8; align-items: flex-start"><button id="b" tooltip="Save the file">Save</button><button tooltip="Your name" style="padding: 4"><input id="f" style="width: 200"/></button></box>"#);
    // the mouse resting on the button: the tooltip shows
    t.input(renderfi::Input::PointerMove { x: t.at("b").0, y: t.at("b").1 });
    t.advance(0.6);
    assert!(t.app.tooltip_node().is_some(), "the mouse rests: a tooltip");
    t.input(renderfi::Input::PointerMove { x: 700.0, y: 500.0 });
    t.advance(0.6);
    assert!(t.app.tooltip_node().is_none());
    // a finger held on the button: no tooltip, also after the long press
    let b = t.at("b");
    finger(&mut t, Down, 1, b);
    for _ in 0..4 {
        t.advance(0.3);
        assert!(t.app.tooltip_node().is_none(), "a tooltip under the finger");
    }
    finger(&mut t, Up, 1, b);
    // a finger held on a field with a tooltip: the edit menu and no tooltip
    let f = t.at("f");
    finger(&mut t, Down, 2, f);
    t.advance(0.6);
    assert!(t.popup().is_some());
    assert!(t.app.tooltip_node().is_none(), "a tooltip next to the menu");
    finger(&mut t, Up, 2, f);
}
