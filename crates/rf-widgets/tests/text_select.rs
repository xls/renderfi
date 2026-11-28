//! Selecting and copying text: selection is opt-in, so the page sets
//! `user-select: text` on its root. Then plain text (labels, values) can be
//! selected with the mouse and copied with Ctrl+C or the right-click menu;
//! widget chrome (buttons, sliders, menus) cannot. The copy is a
//! request to the host (the headless clipboard: read from the UI here,
//! never the real one).

use renderfi::{Clip, ClipboardRequest, EditKeys, Key, Modifiers, NodeId, Value};

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box id="root" style="flex-direction: column; padding: 10; gap: 8; align-items: flex-start; user-select: text">
  <text id="title" text="Vertices 1024"/>
  <button id="ok" style="width: 120"><text id="ok-text" text="Press me"/></button>
  <text id="below" text="Edges 2048"/>
  <slider id="amount" value="0.5" style="width: 200; height: 20"/>
  <text id="after" text="Faces 512"/>
  <number-field id="count" value="12" precision="0" readonly="true" style="width: 120"/>
</box>"#;

fn copy(text: &str) -> ClipboardRequest {
    ClipboardRequest::Set { primary: false, clip: Clip { text: text.into(), html: None } }
}

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, logo: false };

/// A point in the first line of a text node: `frac` of the way along it.
fn in_text(t: &Test, id: &str, frac: f32) -> (f32, f32) {
    let l = t.ui.layout(t.by_id(id)).unwrap();
    let line = l.text.as_ref().unwrap().lines[0];
    (l.content.x + line.width * frac, l.content.y + line.top + line.height * 0.5)
}

fn open() -> Test {
    let mut t = Test::open(PAGE);
    t.ui.set_edit_keys(EditKeys::Pc);
    t
}

#[test]
fn a_label_selects_with_a_drag_and_copies() {
    let mut t = open();
    t.drag(in_text(&t, "title", 0.0), in_text(&t, "title", 1.0));
    assert_eq!(t.ui.selected_text().as_deref(), Some("Vertices 1024"));
    t.key_with(Key::Char('c'), CTRL);
    assert_eq!(t.ui.take_clipboard_requests(), [copy("Vertices 1024")]);
    // the text cursor shows over it, the arrow over the button
    t.move_to(in_text(&t, "title", 0.5));
    assert_eq!(t.ui.context().atom_name(t.ui.cursor()).as_deref(), Some("text"));
    t.move_to(in_text(&t, "ok-text", 0.5));
    assert_ne!(t.ui.context().atom_name(t.ui.cursor()).as_deref(), Some("text"));
}

#[test]
fn double_and_triple_click_select_a_word_and_the_line() {
    let mut t = open();
    let at = in_text(&t, "below", 0.9);
    let (down, up) = (renderfi::Input::PointerDown { x: at.0, y: at.1, button: renderfi::PointerButton::Primary, mods: Modifiers::default() }, renderfi::Input::PointerUp { x: at.0, y: at.1, button: renderfi::PointerButton::Primary });
    for (clicks, want) in [(1, ""), (2, "2048"), (3, "Edges 2048")] {
        t.input(down.clone());
        t.input(up.clone());
        assert_eq!(t.ui.selected_text().unwrap_or_default(), want, "{clicks} clicks");
    }
}

#[test]
fn a_button_is_not_selected() {
    let mut t = open();
    // a drag that starts on the button selects nothing
    t.drag(in_text(&t, "ok-text", 0.0), in_text(&t, "ok-text", 1.0));
    assert!(t.ui.text_selection().is_empty(), "{:?}", t.ui.text_selection());
    // a drag across it leaves its text out
    t.drag(in_text(&t, "title", 0.0), in_text(&t, "below", 1.0));
    assert_eq!(t.ui.selected_text().as_deref(), Some("Vertices 1024\nEdges 2048"));
}

#[test]
fn dragging_a_slider_does_not_select() {
    let mut t = open();
    let slider = t.by_id("amount");
    let r = t.rect_of(slider);
    t.drag((r.x + r.width * 0.5, r.y + r.height * 0.5), in_text(&t, "after", 1.0));
    assert!(t.ui.text_selection().is_empty(), "{:?}", t.ui.text_selection());
    assert_ne!(t.ui.get(slider, "value"), Ok(Value::Float(0.5)), "the slider moved");
}

#[test]
fn a_readonly_number_field_selects_and_copies() {
    let mut t = open();
    let field = t.by_id("count");
    let value = number_value(&t, field);
    let r = t.rect_of(value);
    t.double_click((r.x + r.width * 0.5, r.y + r.height * 0.5));
    assert_eq!(t.ui.selected_text().as_deref(), Some("12"));
    t.key_with(Key::Char('c'), CTRL);
    assert_eq!(t.ui.take_clipboard_requests(), [copy("12")]);
    // a drag over it does not change the number, keys do not step it
    t.drag((r.x + 2.0, r.y + r.height * 0.5), (r.x + r.width - 2.0, r.y + r.height * 0.5));
    t.ui.focus(Some(field));
    t.key(Key::Up);
    assert_eq!(rf_widgets::widgets::number::value(&t.ui, field), 12.0);
    // without readonly it is a number field again: a drag changes it and selects nothing
    t.ui.set(field, "readonly", false).unwrap();
    t.frame();
    t.drag_by(t.center_of(field), 40.0, 0.0);
    assert!(rf_widgets::widgets::number::value(&t.ui, field) > 12.0);
    assert!(t.ui.text_selection().is_empty());
}

/// The node that shows the number of a number-field.
fn number_value(t: &Test, field: NodeId) -> NodeId {
    let kids = t.ui.context().node(field).unwrap().children.clone();
    kids.into_iter().find(|&k| t.ui.get(k, "text").ok().and_then(|v| v.as_str().map(str::to_string)).is_some_and(|s| s == "12")).expect("the value part")
}

#[test]
fn the_right_click_menu_copies_selected_text() {
    let mut t = open();
    t.drag(in_text(&t, "title", 0.0), in_text(&t, "title", 1.0));
    t.right_click(in_text(&t, "title", 0.5));
    assert_eq!(t.row_texts(), ["Copy", "Select All"]);
    let copy_row = t.rows()[0];
    assert_eq!(t.ui.get(copy_row, "disabled"), Ok(Value::Bool(false)));
    t.click(t.center_of(copy_row));
    assert!(t.popup().is_none());
    assert_eq!(t.ui.take_clipboard_requests(), [copy("Vertices 1024")]);
    // nothing selected: Copy is off; Select All selects all the text
    t.click(t.outside());
    t.right_click(in_text(&t, "below", 0.5));
    assert_eq!(t.ui.get(t.rows()[0], "disabled"), Ok(Value::Bool(true)));
    let all = t.rows()[1];
    t.click(t.center_of(all));
    let text = t.ui.selected_text().unwrap_or_default();
    assert!(text.starts_with("Vertices 1024\nEdges 2048\nFaces 512"), "{text:?}");
    assert!(!text.contains("Press me"), "the button's text is not selected: {text:?}");
    // a field still gets the whole edit menu
    t.key(Key::Escape);
    assert!(t.popup().is_none());
}
