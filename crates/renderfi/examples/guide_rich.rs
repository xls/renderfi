//! Guide: rich text editing (docs/guide/rich-text.md).
//!
//!   cargo run --release -p renderfi --example guide_rich   # -> out/guide/rich-text.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, BlockKind, EditInputType, Input, Key, Modifiers, NodeId, TextCommand, TextEditInfo, TextPoint, Ui};

pub fn main() {
    editor();
    cancel();
}

// region: rich-markup
const EDITOR: &str = r##"
<box class="app">
  <style>
    .toolbar button.on { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
    .doc { display: block; min-height: 120; padding: 10 14; border-width: 1; border-color: var(--rf-line); border-radius: 6; background-color: var(--rf-field) }
    .doc:focus-visible { border-color: var(--rf-accent) }
    .doc .rf-h2 { color: var(--rf-accent) }
  </style>
  <box class="row toolbar">
    <button id="bold" on-click="fmt.bold"><text>Bold</text></button>
    <button id="italic" on-click="fmt.italic"><text>Italic</text></button>
    <button id="h2" on-click="fmt.h2"><text>Heading</text></button>
    <button id="list" on-click="fmt.list"><text>List</text></button>
  </box>
  <box id="doc" class="doc" contenteditable="true" markup={bind note.body} on-input="doc.input" on-selectionchange="doc.moved">
  </box>
</box>"##;
// endregion

// region: rich-toolbar
/// A toolbar button: one command on the editable node. The button took the
/// focus, so the editor gets it back (web editors call `editor.focus()`).
pub fn on_action(ui: &mut Ui, a: &Action) {
    let doc = ui.find("doc");
    let (command, level) = match &*a.name {
        "fmt.bold" => (TextCommand::Bold, 0),
        "fmt.italic" => (TextCommand::Italic, 0),
        "fmt.h2" => (TextCommand::Heading, 2),
        "fmt.list" => (TextCommand::BulletList, 0),
        // the content or the selection changed: the toolbar follows
        "doc.input" | "doc.moved" => return sync_toolbar(ui),
        _ => return,
    };
    let _ = ui.text_edit(&TextEditInfo { node: doc, command, text: "", level });
    ui.focus(doc);
    sync_toolbar(ui);
}

/// The buttons show the styles at the selection (is it bold?).
pub fn sync_toolbar(ui: &mut Ui) {
    let Some(f) = ui.text_format(ui.find("doc")) else { return };
    for (id, on) in [("bold", f.marks.bold), ("italic", f.marks.italic), ("h2", f.block == BlockKind::Heading(2)), ("list", f.block == BlockKind::Bullet)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
}
// endregion

fn editor() {
    let mut ui = base_ui();
    // region: rich-start
    // the content comes from a signal and goes back to it after each edit
    ui.set_data("note.body", "<h2>Notes</h2><p>Write <strong>here</strong>.</p>");
    // endregion
    let mut h = Harness::new(ui, EDITOR, (520.0, 260.0));
    let doc = h.ui.find("doc").unwrap();
    assert!(h.ui.is_contenteditable(doc));
    assert_eq!(h.ui.editable_text(doc).unwrap(), "Notes\nWrite here.");
    // a click at the end of the paragraph, then typing
    let p = h.ui.editable_block_nodes(doc).unwrap()[1];
    let r = h.ui.layout(p).unwrap().rect;
    h.input(Input::PointerDown { x: r.x + r.width - 1.0, y: r.y + r.height / 2.0, button: renderfi::PointerButton::Primary, mods: Modifiers::default() });
    h.input(Input::PointerUp { x: r.x + r.width - 1.0, y: r.y + r.height / 2.0, button: renderfi::PointerButton::Primary });
    let typed = h.ui.input(Input::Text(" More".into()));
    for a in &typed {
        on_action(&mut h.ui, a);
    }
    assert_eq!(h.ui.data("note.body").and_then(|v| v.as_str().map(str::to_string)).as_deref(), Some("<h2>Notes</h2><p>Write <strong>here</strong>. More</p>"));
    // select "More", press the Bold button
    let sel = h.ui.editable_selection(Some(doc)).unwrap();
    selection_api(&mut h.ui, doc, sel.focus.node);
    for a in h.click("bold") {
        on_action(&mut h.ui, &a);
    }
    assert!(h.ui.text_format(Some(doc)).unwrap().marks.bold);
    assert!(h.ui.editable_markup(doc).unwrap().contains("<strong>More</strong>"));
    // keys: Enter, then a list item
    h.press(Key::End, Modifiers::default());
    h.press(Key::Enter, Modifiers::default());
    h.input(Input::Text("item".into()));
    for a in h.click("list") {
        on_action(&mut h.ui, &a);
    }
    assert!(h.ui.editable_markup(doc).unwrap().ends_with("<ul><li>item</li></ul>"), "{}", h.ui.editable_markup(doc).unwrap());
    h.frame();
    h.png("rich-text");
}

// region: rich-selection
/// The Selection API: select the last four bytes of a block's text node.
pub fn selection_api(ui: &mut Ui, doc: NodeId, block: NodeId) {
    let len = ui.editable_selection(Some(doc)).unwrap().focus.offset;
    ui.select_in_editable(doc, TextPoint { node: block, offset: len - 4 }, TextPoint { node: block, offset: len });
    assert_eq!(ui.selected_text().as_deref(), Some("More"));
}
// endregion

// region: rich-cancel
/// A beforeinput callback: it sees each edit first and can cancel it,
/// like `preventDefault()` in a `beforeinput` listener. This one keeps
/// the content to one paragraph.
pub fn one_paragraph(ui: &mut Ui, doc: NodeId) {
    // (b.data is the inserted text, b.target the range the edit changes)
    ui.set_before_input(doc, Some(Box::new(|b| b.input_type != EditInputType::InsertParagraph)));
}
// endregion

fn cancel() {
    let mut h = Harness::new(base_ui(), EDITOR, (520.0, 200.0));
    let doc = h.ui.find("doc").unwrap();
    one_paragraph(&mut h.ui, doc);
    h.ui.focus(Some(doc));
    h.input(Input::Text("a".into()));
    h.press(Key::Enter, Modifiers::default());
    h.input(Input::Text("b".into()));
    assert_eq!(h.ui.editable_text(doc).unwrap(), "ab");
}
