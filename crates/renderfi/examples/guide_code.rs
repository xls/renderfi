//! Guide: the code editor (docs/guide/code-editor.md).
//!
//!   cargo run --release -p renderfi --example guide_code   # -> out/guide/code-editor.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::{Harness, base_ui};
use renderfi::{Action, Input, Key, Modifiers, NodeId, Ui};
use rf_complete::{Assist, Language, Provider};
use rf_lsp::{Config, Lsp, LspEvent};
use std::path::Path;
use rf_widgets::code::{self, CodeCommand, CodeEvent, CompletionItem, CompletionKind, Completions, Diagnostic, FindOptions, Marker, MarkerKind, Pos, SemanticToken, Severity, SignatureHelp, TextEdit};

pub fn main() {
    editor();
    grammar();
    servers();
    completion();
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
/// The app's part: saving, breakpoints and language services. Call it
/// with every action of the editor (event "emit"). Copy and paste work by
/// themselves in a window (rf-app serves the clipboard); this app keeps
/// the clipboard itself, a `String`, so it turned that off with
/// `ui.set_clipboard_keys(false)`.
pub fn on_action(ui: &mut Ui, src: NodeId, a: &Action, clipboard: &mut String) {
    if !a.name.starts_with("src.") {
        return;
    }
    for event in code::take_events(ui, src) {
        match event {
            // (only for an app that keeps the clipboard itself)
            CodeEvent::Copy(text) | CodeEvent::Cut(text) => *clipboard = text,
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

// region: code-commands
/// A menu of your own: every command of the editor with its key in the
/// UI's key table (Ctrl+F, or Cmd+F on macOS).
pub fn command_menu(ui: &Ui) -> Vec<String> {
    code::commands(ui).into_iter().map(|(_, name, key)| format!("{name}  {key}")).collect()
}

/// A choice of the menu runs the command, as its key does.
pub fn comment_lines(ui: &mut Ui, src: NodeId) {
    code::run(ui, src, CodeCommand::ToggleComment);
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

// region: code-lsp
/// Language servers for the editors of an app (rf-lsp). The config has
/// the built-in servers (used when their program is on PATH), then the
/// app's `lsp.toml`, then the folder's `.lsp.toml`.
pub fn start_servers(folder: &Path, wake: impl Fn() + Send + Sync + 'static) -> Lsp {
    let (config, problems) = Config::load("my-editor", Some(folder));
    for p in problems {
        eprintln!("{p}");
    }
    let mut lsp = Lsp::new(config);
    lsp.add_folder(folder);
    // a server answered on another thread: wake the event loop
    // (rf_platform::Waker::wake), then call after_frame
    lsp.set_wake_callback(wake);
    lsp
}

/// A file is in the editor (from `ui.load_file`): its server gets it.
/// False when no server takes its language.
pub fn file_loaded(ui: &mut Ui, lsp: &mut Lsp, src: NodeId, file: &Path, text: &str) -> bool {
    code::set_text(ui, src, text);
    lsp.open(ui, src, file)
}

/// Every editor action: the events go to the server first. It sends the
/// changes and takes the requests it can answer.
pub fn on_editor_action(ui: &mut Ui, lsp: &mut Lsp, src: NodeId) {
    for event in code::take_events(ui, src) {
        if !lsp.handle(ui, src, &event) {
            language_service(ui, src, &event);
        }
    }
}

/// After each frame (and when the wake callback ran): the answers go into
/// the editors; the app does what only it can do.
pub fn after_frame(ui: &mut Ui, lsp: &mut Lsp, status: &mut String) {
    lsp.update(ui);
    for event in lsp.take_events() {
        match event {
            // a definition in a file that is not open: open it in a tab,
            // and when it is in, `lsp.reveal(ui, tab_editor, &place)`
            LspEvent::Show(place) => *status = format!("open {}", place.path.display()),
            LspEvent::Message { text, .. } => *status = text,
            _ => {}
        }
    }
}
// endregion

fn editor() {
    let mut h = Harness::new(base_ui(), EDITOR, (560.0, 260.0));
    let src = h.ui.find("src").unwrap();
    open(&mut h.ui, src);
    h.frame();
    // this example keeps the clipboard itself (see on_action)
    h.ui.set_clipboard_keys(false);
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
    // the command list, and a command from it (one undo step)
    assert!(command_menu(&h.ui).iter().any(|m| m.starts_with("Toggle Line Comment")));
    code::set_selections(&mut h.ui, src, &[(0, 0)]);
    comment_lines(&mut h.ui, src);
    assert!(code::text(&mut h.ui, src).unwrap().starts_with("// fn area"));
    code::undo(&mut h.ui, src);
    // Ctrl+Space after `ar` asks for completions; the "server" answers
    let at = code::with_doc(&mut h.ui, src, |d| d.search_text("area(3", 0)).unwrap().unwrap() + 2;
    code::set_selections(&mut h.ui, src, &[(at, at)]);
    let a = h.press(Key::Char(' '), ctrl);
    run(&mut h, a, &mut clipboard);
    h.png("code-editor");
}

/// The language server calls with a file no server takes (so nothing
/// starts here): the editor keeps the app's own service.
fn servers() {
    let mut h = Harness::new(base_ui(), EDITOR, (560.0, 260.0));
    let src = h.ui.find("src").unwrap();
    let folder = std::env::temp_dir();
    let mut lsp = start_servers(&folder, || {});
    assert!(!file_loaded(&mut h.ui, &mut lsp, src, &folder.join("notes.unknown-language"), SOURCE));
    on_editor_action(&mut h.ui, &mut lsp, src);
    let mut status = String::new();
    after_frame(&mut h.ui, &mut lsp, &mut status);
    assert!(status.is_empty());
}

// region: code-complete
const SHEET_EDITOR: &str = r##"
<box class="app">
  <code-editor id="sheet" class="grow" language="css" on-change="sheet.change" on-request="sheet.ask"/>
</box>"##;

/// Completion, hover docs, color squares and image previews for an editor
/// that holds CSS (`Language::Markup` for RFML). Once, when the editor is
/// there:
pub fn start_assist(ui: &mut Ui, editor: NodeId) -> Assist {
    let mut assist = Assist::new();
    assist.attach(ui, editor, Language::Css);
    assist
}

/// With every action of the editor (event "emit"). The requests are
/// answered from the registry, the stylesheets and the assets of the UI.
/// This app applies the text as a stylesheet when it changes, so the
/// assist looks at the stylesheets again.
pub fn on_sheet_action(ui: &mut Ui, assist: &mut Assist, editor: NodeId) {
    let mut changed = false;
    for event in code::take_events(ui, editor) {
        match event {
            CodeEvent::Change(_) | CodeEvent::Resync => changed = true,
            // a completion list, a hover doc, an image preview
            other => {
                assist.handle(ui, editor, &other);
            }
        }
    }
    if changed {
        let text = code::text(ui, editor).unwrap_or_default();
        if ui.set_stylesheet("edited", &text).is_ok() {
            assist.refresh(ui);
        }
    }
}
// endregion

// region: code-provider
/// The provider alone: what fits after `<slider value="3" `, and the doc
/// of the tag.
pub fn what_fits(ui: &Ui) -> Vec<String> {
    let mut provider = Provider::new();
    let text = "<slider value=\"3\" ";
    let list = provider.complete(ui, Language::Markup, text, text.len()).expect("the attributes of a slider");
    let doc = provider.hover(ui, Language::Markup, text, 3).expect("the doc of the tag");
    assert!(doc.text.starts_with("<slider>"));
    // "min", "max", "step", "on-change", ... and every CSS property
    list.items.into_iter().map(|item| item.label).collect()
}
// endregion

// region: code-serve
/// An app as the language server of its own widgets and components. Make
/// the `Ui` as always, then serve on stdin and stdout in place of a
/// window. True: the editor ended the session in the right way.
pub fn serve_own_registry(ui: &mut Ui) -> std::io::Result<bool> {
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    rf_lsp::serve::run(ui, &mut stdin.lock(), &mut stdout.lock())
}
// endregion

/// The assist on a CSS editor: a list for a property's values, and a
/// color square for a variable of the sheet.
fn completion() {
    let mut h = Harness::new(base_ui(), SHEET_EDITOR, (560.0, 260.0));
    let sheet = h.ui.find("sheet").unwrap();
    let mut assist = start_assist(&mut h.ui, sheet);
    code::set_text(&mut h.ui, sheet, ":root { --accent: #4a8cff }\n.card {\n  color: var(--accent);\n  align-items: center;\n}\n");
    h.frame();
    on_sheet_action(&mut h.ui, &mut assist, sheet);
    h.frame();
    assert!(h.ui.stylesheet_names().any(|n| n == "edited"));
    // the variable of the sheet is a color now: it has a square
    let squares = code::inlines(&mut h.ui, sheet, 2);
    assert_eq!(squares, [code::Inline { start: 9, end: 22, kind: code::InlineKind::Color(0xFF4A_8CFF) }]);
    // a request after `align-items: `
    let at = code::with_doc(&mut h.ui, sheet, |d| d.line_start(3)).unwrap() + "  align-items: ".len();
    h.ui.focus(Some(sheet));
    code::set_selections(&mut h.ui, sheet, &[(at, at)]);
    assert!(assist.handle(&mut h.ui, sheet, &CodeEvent::Completion { offset: at, trigger: None }));
    let shown = code::popups(&mut h.ui, sheet).completions;
    assert!(shown.contains(&"center".to_string()) && shown.contains(&"flex-start".to_string()), "{shown:?}");
    let attributes = what_fits(&h.ui);
    assert!(attributes.contains(&"min".to_string()) && attributes.contains(&"align-items".to_string()) && !attributes.contains(&"value".to_string()));
}

fn grammar() {
    add_ini_grammar();
    let spans = rf_syntax::grammar("ini").unwrap().highlight("[main]\nname = \"x\" ; note");
    assert_eq!(spans.len(), 5);
}
