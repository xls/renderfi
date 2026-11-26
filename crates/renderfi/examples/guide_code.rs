//! Guide: the code editor (docs/guide/code-editor.md).
//!
//!   cargo run --release -p renderfi --example guide_code   # -> out/guide/code-editor.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, Ui};
use rf_widgets::code::{self, CodeEvent, CompletionItem, CompletionKind, Completions, Diagnostic, FindOptions, Marker, MarkerKind, Pos, SemanticToken, Severity, SignatureHelp, TextEdit};

pub fn main() {
    editor();
    grammar();
}

// region: code-markup
const EDITOR: &str = r##"
<box class="app">
  <code-editor id="src" class="grow" language="rust"
               on-change="src.change" on-save="src.save" on-clipboard="src.clip"
               on-request="src.ask" on-gutter="src.gutter"/>
</box>"##;

const SOURCE: &str = "fn area(w: f32, h: f32) -> f32 {\n    w * h\n}\n\nfn main() {\n    let a = area(3.0, 4.0);\n    println!(\"{a}\");\n}\n";

/// Show a file: the text, a problem and a breakpoint. The language came
/// from the markup; `code::set_language` changes it.
pub fn open(ui: &mut Ui, src: NodeId) {
    code::set_text(ui, src, SOURCE);
    code::set_diagnostics(
        ui,
        src,
        vec![Diagnostic { start: Pos::new(5, 8), end: Pos::new(5, 9), severity: Severity::Warning, message: "unused variable `a`".into(), source: "rustc".into() }],
    );
    code::set_markers(ui, src, vec![Marker { line: 5, kind: MarkerKind::Breakpoint }]);
}
// endregion

// region: code-events
/// The app's part: the clipboard, saving and breakpoints. Call it with
/// every action of the editor (event "emit").
pub fn on_action(ui: &mut Ui, src: NodeId, a: &Action, clipboard: &mut String) {
    if !a.name.starts_with("src.") {
        return;
    }
    for event in code::take_events(ui, src) {
        match event {
            // a real app calls window.set_clipboard(&text) ...
            CodeEvent::Copy(text) | CodeEvent::Cut(text) => *clipboard = text,
            // ... and window.request_clipboard(); the text comes back and
            // goes to the editor (rf-app does this through Ui::insert_text)
            CodeEvent::Paste => code::paste(ui, src, clipboard),
            CodeEvent::Save => {
                let text = code::text(ui, src).unwrap_or_default();
                ui.set_data("src.status", format!("saved {} bytes", text.len()));
            }
            CodeEvent::GutterClick { line } => code::set_markers(ui, src, vec![Marker { line, kind: MarkerKind::Breakpoint }]),
            CodeEvent::Completion { .. } | CodeEvent::Hover { .. } | CodeEvent::Signature { .. } | CodeEvent::Definition { .. } => {
                language_service(ui, src, &event)
            }
            _ => {}
        }
    }
}
// endregion

// region: code-services
/// What a language server does, made of fixed answers: an LSP client
/// (rf-lsp) has the same shape. It gets the request, asks the server,
/// and answers with the code:: functions.
pub fn language_service(ui: &mut Ui, src: NodeId, request: &CodeEvent) {
    match *request {
        CodeEvent::Completion { offset, .. } => {
            // the word being typed is replaced by the item chosen
            let start = code::with_doc(ui, src, |d| d.word_at(offset).0).unwrap();
            let items = vec![
                CompletionItem { detail: "fn(f32, f32) -> f32".into(), ..CompletionItem::new("area", CompletionKind::Function) },
                CompletionItem::new("as_ref", CompletionKind::Method),
            ];
            code::set_completions(ui, src, Some(Completions { items, start, end: None }));
        }
        CodeEvent::Hover { offset } => {
            let (a, b) = code::with_doc(ui, src, |d| d.word_at(offset)).unwrap();
            code::set_hover(ui, src, (a, b), "fn area(w: f32, h: f32) -> f32");
        }
        CodeEvent::Signature { .. } => {
            let label = "area(w: f32, h: f32) -> f32".to_string();
            code::set_signature(ui, src, Some(SignatureHelp { label, params: vec![(5, 11), (13, 19)], active: 0, doc: String::new() }));
        }
        CodeEvent::Definition { .. } => code::go_to_line(ui, src, 0),
        _ => {}
    }
}

/// LSP counts columns in UTF-16 code units: a change event has both.
/// This makes the `contentChanges` entry of `textDocument/didChange`.
pub fn lsp_change(event: &CodeEvent) -> Option<String> {
    let CodeEvent::Change(c) = event else { return None };
    Some(format!(
        r#"{{"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}},"text":{:?}}}"#,
        c.start.line, c.start_utf16, c.end.line, c.end_utf16, c.text
    ))
}

/// A formatter's edits (or `textDocument/formatting`) are one undo step.
/// Positions from a server convert with `code::offset_utf16`.
pub fn format_document(ui: &mut Ui, src: NodeId) {
    let at = code::offset_utf16(ui, src, 1, 4);
    code::apply_edits(ui, src, vec![TextEdit::new(at, at + 5, "(w * h)")]);
    // semantic tokens color ranges over the tokenizer
    code::set_semantic_tokens(ui, src, vec![SemanticToken { start: Pos::new(1, 5), end: Pos::new(1, 6), kind: rf_syntax::Kind::Variable }]);
}
// endregion

// region: code-find
/// Find with a regex, then replace every match as one undo step.
pub fn rename_parameter(ui: &mut Ui, src: NodeId) -> usize {
    let options = FindOptions { regex: true, case_sensitive: true, whole_word: true };
    let found = code::find(ui, src, r"w|width", options).expect("a valid regex");
    assert_eq!(found, 2);
    code::replace_all(ui, src, "width")
}
// endregion

// region: code-grammar
/// A grammar is a small data file: states with regex rules and word lists.
const INI: &str = r#"
name INI
aliases ini cfg
comment ;
constant true false
state main
  ;.*                 comment
  \[[^\]]*\]          heading
  [A-Za-z_][\w.]*(?=\s*=)  property
  =                   operator
  "[^"]*"             string
  [0-9]+(\.[0-9]+)?   number
  [A-Za-z_]\w*        word
"#;

pub fn add_ini_grammar() {
    let grammar = rf_syntax::Grammar::parse(INI).expect("a valid grammar");
    rf_syntax::register(grammar);
    // every editor and Markdown code block can now color INI files
    assert!(rf_syntax::grammar("cfg").is_some());
}
// endregion

fn editor() {
    let mut h = Harness::new(base_ui(), EDITOR, (560.0, 260.0));
    let src = h.ui.find("src").unwrap();
    open(&mut h.ui, src);
    h.frame();
    let mut clipboard = String::new();
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    let run = |h: &mut Harness, actions: Vec<Action>, clipboard: &mut String| {
        for a in &actions {
            on_action(&mut h.ui, src, a, clipboard);
        }
        h.frame();
    };
    h.ui.focus(Some(src));
    // the caret after `let a = ` on line 6, then Ctrl+D twice selects `area`... and its other use
    let at = code::with_doc(&mut h.ui, src, |d| d.search_text("area(3", 0)).unwrap().unwrap();
    code::set_selections(&mut h.ui, src, &[(at, at)]);
    for _ in 0..2 {
        let a = h.press(Key::Char('d'), ctrl);
        run(&mut h, a, &mut clipboard);
    }
    assert_eq!(code::selections(&mut h.ui, src).len(), 2);
    // copy, then a change event in LSP form
    let a = h.press(Key::Char('c'), ctrl);
    run(&mut h, a, &mut clipboard);
    assert_eq!(clipboard, "area\narea");
    code::take_events(&mut h.ui, src);
    // (the actions are not handled here, so the events stay for us)
    h.input(Input::Text("size".into()));
    let events = code::take_events(&mut h.ui, src);
    let first = events.iter().find_map(lsp_change).unwrap();
    assert!(first.starts_with(r#"{"range":{"start":{"line":5,"character":12}"#), "{first}");
    // one undo step for both carets
    let a = h.press(Key::Char('z'), ctrl);
    run(&mut h, a, &mut clipboard);
    assert_eq!(code::text(&mut h.ui, src).unwrap(), SOURCE);
    format_document(&mut h.ui, src);
    assert!(code::text(&mut h.ui, src).unwrap().contains("    (w * h)"));
    assert_eq!(rename_parameter(&mut h.ui, src), 2);
    // Ctrl+Space after `ar` asks for completions; the "server" answers
    let at = code::with_doc(&mut h.ui, src, |d| d.search_text("area(3", 0)).unwrap().unwrap() + 2;
    code::set_selections(&mut h.ui, src, &[(at, at)]);
    let a = h.press(Key::Char(' '), ctrl);
    run(&mut h, a, &mut clipboard);
    h.png("code-editor");
}

fn grammar() {
    add_ini_grammar();
    let spans = rf_syntax::grammar("ini").unwrap().highlight("[main]\nname = \"x\" ; note");
    assert_eq!(spans.len(), 5);
}
