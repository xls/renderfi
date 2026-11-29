//! The code behind the rich text demo (`assets/demos/input/rich-text.rfml`).
//! The editor is a box with `contenteditable`; the toolbar is normal
//! buttons. Each button runs one command with `Ui::text_edit`, and after
//! each edit or move of the selection the buttons show the styles at the
//! selection (`Ui::text_format`), like the toolbar of an editor of the web.
//!
//! | action | what it does |
//! |---|---|
//! | `rich.bold` ... `rich.redo` | one command of the toolbar |
//! | `rich.color`, `rich.highlight` | a color picker changed: the selection gets its color |
//! | `rich.size` | the size select changed |
//! | `rich.clear` | all the styles of the selection go |
//! | `rich.input` | the content changed: the status line says how |
//! | `rich.selection` | the selection moved: the toolbar follows |

use renderfi::{Action, Align, BlockKind, NodeId, TextCommand, TextEditInfo, Ui};
use rf_widgets::{color, select};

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
        "clear" => (TextCommand::RemoveFormat, 0),
        // a color picker: each move of the picker sends its color (they
        // make one undo step). The picker keeps the focus while it is open.
        "color" | "highlight" => {
            let command = if name == "color" { TextCommand::TextColor } else { TextCommand::Highlight };
            let css = css_color(color::value(ui, a.node));
            let _ = ui.text_edit(&TextEditInfo { node: Some(doc), command, text: &css, level: 0 });
            sync_toolbar(ui, doc);
            return true;
        }
        "size" => {
            let size = select::value(ui, a.node);
            let _ = ui.text_edit(&TextEditInfo { node: Some(doc), command: TextCommand::FontSize, text: &size, level: 0 });
            ui.focus(Some(doc));
            sync_toolbar(ui, doc);
            return true;
        }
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
    // the pickers show the color of the selection; "mixed" when it differs
    for (id, value, mixed) in [("rt-color", m.color, f.mixed.color), ("rt-highlight", m.background, f.mixed.background)] {
        if let Some(n) = ui.find(id) {
            if let Some(c) = value {
                let _ = color::set_value(ui, n, c);
            }
            let _ = ui.set_class(n, "mixed", mixed);
        }
    }
    if let Some(n) = ui.find("rt-size") {
        let size = m.font_size.filter(|s| s.is_multiple_of(100)).map(|s| format!("{}px", s / 100)).unwrap_or_default();
        let _ = select::set_value(ui, n, &size);
    }
    for (id, on) in [("rt-undo", f.can_undo), ("rt-redo", f.can_redo)] {
        if let Some(n) = ui.find(id) {
            let _ = ui.set(n, "disabled", !on);
        }
    }
}

/// 0xAARRGGBB as a CSS color.
fn css_color(c: u32) -> String {
    format!("#{:06x}{:02x}", c & 0xff_ffff, c >> 24)
}

fn status(ui: &mut Ui, text: &str) {
    if let Some(n) = ui.find("rich-status") {
        let _ = ui.set(n, "text", text);
    }
}
