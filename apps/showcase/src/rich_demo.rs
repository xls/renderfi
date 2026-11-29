//! The code behind the rich text demo (`assets/demos/input/rich-text.rfml`).
//! The editor is a box with `contenteditable`; the toolbar is normal
//! buttons. Each button runs one command with `Ui::text_edit`, and after
//! each edit or move of the selection the buttons show the styles at the
//! selection (`Ui::text_format`), like the toolbar of an editor of the web.
//!
//! | action | what it does |
//! |---|---|
//! | `rich.bold` ... `rich.redo` | one command of the toolbar |
//! | `rich.input` | the content changed: the status line says how |
//! | `rich.selection` | the selection moved: the toolbar follows |

use renderfi::{Action, Align, BlockKind, NodeId, TextCommand, TextEditInfo, Ui};

/// The demo's actions. True when it was one.
pub fn handle(ui: &mut Ui, a: &Action) -> bool {
    let Some(name) = a.name.strip_prefix("rich.") else { return false };
    let Some(doc) = ui.find("rich-doc") else { return true };
    let (command, level) = match name {
        "bold" => (TextCommand::Bold, 0),
        "italic" => (TextCommand::Italic, 0),
        "underline" => (TextCommand::Underline, 0),
        "strike" => (TextCommand::Strikethrough, 0),
        "code" => (TextCommand::Code, 0),
        "link" => (TextCommand::Link, 0),
        "paragraph" => (TextCommand::Paragraph, 0),
        "h1" => (TextCommand::Heading, 1),
        "h2" => (TextCommand::Heading, 2),
        "quote" => (TextCommand::Blockquote, 0),
        "bullet" => (TextCommand::BulletList, 0),
        "numbered" => (TextCommand::NumberedList, 0),
        "indent" => (TextCommand::Indent, 0),
        "outdent" => (TextCommand::Outdent, 0),
        "left" => (TextCommand::AlignStart, 0),
        "center" => (TextCommand::AlignCenter, 0),
        "right" => (TextCommand::AlignEnd, 0),
        "undo" => (TextCommand::Undo, 0),
        "redo" => (TextCommand::Redo, 0),
        "input" => {
            let words = ui.editable_text(doc).map_or(0, |t| t.split_whitespace().count());
            status(ui, &format!("input: {} ({words} words)", a.payload.as_str().unwrap_or("")));
            sync_toolbar(ui, doc);
            return true;
        }
        "selection" => {
            sync_toolbar(ui, doc);
            return true;
        }
        _ => return false,
    };
    // a link: on when the selection has none, else off
    let has_link = ui.text_format(Some(doc)).is_some_and(|f| f.marks.link.is_some());
    let text = if command == TextCommand::Link && !has_link { "https://example.org" } else { "" };
    let _ = ui.text_edit(&TextEditInfo { node: Some(doc), command, text, level });
    // the button took the focus: give it back, as editors of the web do
    ui.focus(Some(doc));
    sync_toolbar(ui, doc);
    true
}

/// The buttons show the styles at the selection.
fn sync_toolbar(ui: &mut Ui, doc: NodeId) {
    let Some(f) = ui.text_format(Some(doc)) else { return };
    let m = &f.marks;
    let states = [
        ("rt-bold", m.bold),
        ("rt-italic", m.italic),
        ("rt-underline", m.underline),
        ("rt-strike", m.strike),
        ("rt-code", m.code),
        ("rt-link", m.link.is_some()),
        ("rt-p", f.block == BlockKind::Paragraph),
        ("rt-h1", f.block == BlockKind::Heading(1)),
        ("rt-h2", f.block == BlockKind::Heading(2)),
        ("rt-quote", f.block == BlockKind::Quote),
        ("rt-bullet", f.block == BlockKind::Bullet),
        ("rt-numbered", f.block == BlockKind::Numbered),
        ("rt-left", f.align == Align::Start),
        ("rt-center", f.align == Align::Center),
        ("rt-right", f.align == Align::End),
    ];
    for (id, on) in states {
        if let Some(n) = ui.find(id) {
            let _ = ui.set_class(n, "on", on);
        }
    }
    for (id, on) in [("rt-undo", f.can_undo), ("rt-redo", f.can_redo)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set(n, "disabled", !on);
        }
    }
}

fn status(ui: &mut Ui, text: &str) {
    if let Some(n) = ui.find("rich-status") {
        let _ = ui.set(n, "text", text);
    }
}
