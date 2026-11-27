//! Copy, cut and paste in the UI: the key tables of each platform and the
//! requests a host gets (clipboard.rs). The real round trip through a
//! window's clipboard is tested in rf-app (tests/clipboard.rs).

use crate::{Clip, ClipboardRequest, EditCommand, EditKeys, Input, Key, Modifiers, NodeId, PointerButton, Ui};

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CMD: Modifiers = Modifiers { logo: true, ..NONE };

#[test]
fn the_mac_table() {
    let k = |c: char, m: Modifiers| EditKeys::Mac.command(&Key::Char(c), m);
    assert_eq!(k('c', CMD), Some(EditCommand::Copy));
    assert_eq!(k('x', CMD), Some(EditCommand::Cut));
    assert_eq!(k('v', CMD), Some(EditCommand::Paste));
    assert_eq!(k('a', CMD), Some(EditCommand::SelectAll));
    assert_eq!(k('z', CMD), Some(EditCommand::Undo));
    assert_eq!(k('Z', Modifiers { shift: true, ..CMD }), Some(EditCommand::Redo));
    assert_eq!(k('y', CMD), Some(EditCommand::Redo));
    // (rf-app sets ctrl too for Command on a Mac: it still works)
    assert_eq!(k('c', Modifiers { ctrl: true, ..CMD }), Some(EditCommand::Copy));
    // Ctrl alone is no command key on a Mac, and the Insert keys are not either
    assert_eq!(k('c', CTRL), None);
    assert_eq!(EditKeys::Mac.command(&Key::Insert, CTRL), None);
    assert_eq!(EditKeys::Mac.command(&Key::Insert, SHIFT), None);
    assert_eq!(EditKeys::Mac.command(&Key::Delete, SHIFT), None);
    // Option is for characters
    assert_eq!(k('c', Modifiers { alt: true, ..CMD }), None);
}

#[test]
fn the_windows_and_linux_table() {
    let k = |key: Key, m: Modifiers| EditKeys::Pc.command(&key, m);
    let c = |ch: char, m: Modifiers| k(Key::Char(ch), m);
    assert_eq!(c('c', CTRL), Some(EditCommand::Copy));
    assert_eq!(c('x', CTRL), Some(EditCommand::Cut));
    assert_eq!(c('v', CTRL), Some(EditCommand::Paste));
    assert_eq!(c('a', CTRL), Some(EditCommand::SelectAll));
    assert_eq!(c('z', CTRL), Some(EditCommand::Undo));
    assert_eq!(c('y', CTRL), Some(EditCommand::Redo));
    assert_eq!(c('Z', Modifiers { shift: true, ..CTRL }), Some(EditCommand::Redo));
    // the classic keys
    assert_eq!(k(Key::Insert, CTRL), Some(EditCommand::Copy));
    assert_eq!(k(Key::Insert, SHIFT), Some(EditCommand::Paste));
    assert_eq!(k(Key::Delete, SHIFT), Some(EditCommand::Cut));
    assert_eq!(k(Key::Insert, NONE), None);
    assert_eq!(k(Key::Delete, NONE), None);
    assert_eq!(k(Key::Delete, CTRL), None);
    // Super+C, V, X when the desktop passes them on, and Omarchy's Ctrl+C
    // while Super is still held
    assert_eq!(c('c', CMD), Some(EditCommand::Copy));
    assert_eq!(c('v', CMD), Some(EditCommand::Paste));
    assert_eq!(c('x', CMD), Some(EditCommand::Cut));
    assert_eq!(c('c', Modifiers { logo: true, ..CTRL }), Some(EditCommand::Copy));
    // AltGr (Ctrl+Alt) types characters
    assert_eq!(c('c', Modifiers { alt: true, ..CTRL }), None);
    assert_eq!(c('c', NONE), None);
    assert_eq!(c('s', CTRL), None);
}

#[test]
fn command_names() {
    for c in EditCommand::ALL {
        assert_eq!(EditCommand::from_name(c.name()), Some(c));
    }
    assert!(EditCommand::Paste.uses_clipboard() && !EditCommand::Undo.uses_clipboard());
}

/// An input and a textarea, laid out.
fn fields(ui: &mut Ui) -> (NodeId, NodeId) {
    let root = ui.add(None, "box", "padding: 10; flex-direction: column; gap: 10; align-items: flex-start").unwrap();
    let input = ui.add(Some(root), "input", "width: 200; height: 24; font-size: 10").unwrap();
    let area = ui.add(Some(root), "textarea", "width: 200; height: 90; font-size: 10").unwrap();
    ui.set(input, "text", "hello world").unwrap();
    ui.set(area, "text", "one\ntwo").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    (input, area)
}

fn key(ui: &mut Ui, k: Key, mods: Modifiers) {
    ui.input(Input::Key { key: k, pressed: true, mods });
}

fn text(ui: &Ui, n: NodeId) -> String {
    ui.get(n, "text").unwrap().as_str().unwrap().to_string()
}

fn set(text: &str) -> ClipboardRequest {
    ClipboardRequest::Set { primary: false, clip: Clip { text: text.into(), html: None } }
}

const PASTE: ClipboardRequest = ClipboardRequest::Paste { primary: false, rich: false };

#[test]
fn field_keys_become_clipboard_requests_with_each_table() {
    for (keys, cmd) in [(EditKeys::Pc, CTRL), (EditKeys::Mac, CMD)] {
        let mut ui = Ui::with_threads(1);
        ui.set_edit_keys(keys);
        let (input, _) = fields(&mut ui);
        ui.select_text(input, 0, 5);
        key(&mut ui, Key::Char('c'), cmd);
        assert_eq!(ui.take_clipboard_requests(), [set("hello")], "{keys:?}");
        key(&mut ui, Key::Char('x'), cmd);
        assert_eq!(ui.take_clipboard_requests(), [set("hello")]);
        assert_eq!(text(&ui, input), " world");
        key(&mut ui, Key::Char('v'), cmd);
        assert_eq!(ui.take_clipboard_requests(), [PASTE]);
        // the host answers
        ui.paste(Some("HELLO"), None);
        assert_eq!(text(&ui, input), "HELLO world");
        // select all, undo, redo
        key(&mut ui, Key::Char('a'), cmd);
        assert_eq!(ui.selection(), Some((input, 0, 11)));
        key(&mut ui, Key::Char('z'), cmd);
        assert_eq!(text(&ui, input), " world");
        key(&mut ui, Key::Char('z'), Modifiers { shift: true, ..cmd });
        assert_eq!(text(&ui, input), "HELLO world");
        key(&mut ui, Key::Char('z'), cmd);
        key(&mut ui, Key::Char('y'), cmd);
        assert_eq!(text(&ui, input), "HELLO world");
    }
}

#[test]
fn insert_keys_copy_paste_and_cut() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    let (input, _) = fields(&mut ui);
    ui.select_text(input, 6, 11);
    key(&mut ui, Key::Insert, CTRL);
    assert_eq!(ui.take_clipboard_requests(), [set("world")]);
    key(&mut ui, Key::Delete, SHIFT);
    assert_eq!(ui.take_clipboard_requests(), [set("world")]);
    assert_eq!(text(&ui, input), "hello ");
    key(&mut ui, Key::Insert, SHIFT);
    assert_eq!(ui.take_clipboard_requests(), [PASTE]);
    // Shift+Delete with nothing selected deletes, as Delete does
    ui.select_text(input, 0, 0);
    key(&mut ui, Key::Delete, SHIFT);
    assert_eq!(text(&ui, input), "ello ");
    assert!(ui.take_clipboard_requests().is_empty());
}

#[test]
fn the_app_can_keep_the_keys() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    ui.set_clipboard_keys(false);
    let (input, _) = fields(&mut ui);
    ui.select_text(input, 0, 5);
    key(&mut ui, Key::Char('x'), CTRL);
    key(&mut ui, Key::Char('v'), CTRL);
    assert!(ui.take_clipboard_requests().is_empty());
    assert_eq!(text(&ui, input), "hello world", "the field leaves the keys alone");
    // undo still works, and an explicit command still asks
    ui.edit_command(EditCommand::Copy);
    assert_eq!(ui.take_clipboard_requests(), [set("hello")]);
}

#[test]
fn a_rich_textarea_copies_and_pastes_html() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    let (_, area) = fields(&mut ui);
    ui.set_rich_text(area, true);
    ui.select_text(area, 4, 7);
    ui.field_toggle_style(area, crate::FieldStyle::Bold);
    key(&mut ui, Key::Char('c'), CTRL);
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Set { primary: false, clip: Clip { text: "two".into(), html: Some("<b>two</b>".into()) } }]);
    key(&mut ui, Key::Char('v'), CTRL);
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Paste { primary: false, rich: true }]);
    ui.paste(None, Some("<i>2</i>"));
    assert_eq!(ui.field_html(area), "one\n<i>2</i>".replace('\n', "<br>"));
}

#[test]
fn selected_plain_text_is_copied() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    let root = ui.load_markup(r#"<box style="padding: 10; user-select: text"><text id="t" style="font-size: 10">some words</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let t = ui.find("t").unwrap();
    let r = ui.layout(t).unwrap().rect;
    // a double click selects a word
    for _ in 0..2 {
        ui.input(Input::PointerDown { x: r.x + 2.0, y: r.y + 4.0, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerUp { x: r.x + 2.0, y: r.y + 4.0, button: PointerButton::Primary });
    }
    assert_eq!(ui.selected_text().as_deref(), Some("some"));
    key(&mut ui, Key::Char('c'), CTRL);
    assert_eq!(ui.take_clipboard_requests(), [set("some")]);
}

#[test]
fn primary_selection_and_middle_click() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    let (input, area) = fields(&mut ui);
    // off (macOS, Windows): nothing goes to a primary selection
    ui.select_text(input, 0, 5);
    assert!(ui.take_clipboard_requests().is_empty());
    ui.set_primary_selection(true);
    // a drag selects; the primary selection is set once the button is up
    let r = ui.layout(input).unwrap().rect;
    let (y, x0) = (r.y + r.height / 2.0, r.x + 1.0);
    ui.input(Input::PointerDown { x: x0, y, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerMove { x: x0 + 200.0, y });
    assert!(ui.take_clipboard_requests().is_empty(), "not while dragging");
    ui.input(Input::PointerUp { x: x0 + 200.0, y, button: PointerButton::Primary });
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Set { primary: true, clip: Clip { text: "hello world".into(), html: None } }]);
    assert!(ui.take_clipboard_requests().is_empty(), "only once");
    // a middle click in the textarea: the caret goes there, the primary selection is asked for
    let a = ui.layout(area).unwrap().rect;
    ui.input(Input::PointerDown { x: a.x + 1.0, y: a.y + 2.0, button: PointerButton::Middle, mods: NONE });
    ui.input(Input::PointerUp { x: a.x + 1.0, y: a.y + 2.0, button: PointerButton::Middle });
    assert_eq!(ui.editing(), Some(area));
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Paste { primary: true, rich: false }]);
    ui.paste(Some("hello world"), None);
    assert_eq!(text(&ui, area), "hello worldone\ntwo");
    // the selection by keys is offered too
    key(&mut ui, Key::Char('a'), CTRL);
    assert_eq!(ui.take_clipboard_requests(), [ClipboardRequest::Set { primary: true, clip: Clip { text: "hello worldone\ntwo".into(), html: None } }]);
}

#[test]
fn a_password_is_never_copied() {
    let mut ui = Ui::with_threads(1);
    ui.set_edit_keys(EditKeys::Pc);
    ui.set_primary_selection(true);
    let (input, _) = fields(&mut ui);
    ui.set(input, "password", true).unwrap();
    ui.update(400.0, 300.0);
    ui.select_text(input, 0, 5);
    key(&mut ui, Key::Char('c'), CTRL);
    key(&mut ui, Key::Char('x'), CTRL);
    assert!(ui.take_clipboard_requests().is_empty());
    assert_eq!(text(&ui, input), "hello world");
}
