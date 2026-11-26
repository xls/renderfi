//! The code editor through the `Ui`: typing, many carets, folding, find,
//! undo, the services API and goldens in dark and light. All input goes
//! to the headless `Ui`; the clipboard is only ever a string here.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, Modifiers, NodeId};
use rf_testkit::{Golden, Tolerance};
use rf_widgets::code::{self, CodeEvent, Completions, CompletionItem, CompletionKind, Diagnostic, FindOptions, Marker, MarkerKind, Pos, Severity, SignatureHelp, TextEdit};
use std::path::PathBuf;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed" language="rust" on-change="ed.change" on-cursor="ed.cursor" on-save="ed.save"
               on-clipboard="ed.clip" on-request="ed.ask" on-gutter="ed.gutter" on-find="ed.find"
               style="flex-grow: 1; font-size: 13"/>
  <input id="other" style="height: 24"/>
</box>"#;

const SAMPLE: &str = r#"// A small program to show the editor.
use std::collections::HashMap;

/// Count the words of a text.
fn count(text: &str) -> HashMap<&str, usize> {
    let mut map = HashMap::new();
    for word in text.split_whitespace() {
        *map.entry(word).or_insert(0) += 1;
    }
    map
}

fn main() {
    let words = count("a b a c");
    println!("{} words: {:?}", words.len(), words);
    let total: usize = words.values().sum();
    assert_eq!(total, 4, "four words");
}
"#;

const CTRL: Modifiers = Modifiers { shift: false, ctrl: true, alt: false, logo: false };

fn open(text: &str) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, text));
    t.update();
    (t, ed)
}

fn focus(t: &mut Test, ed: NodeId) {
    let r = t.rect_of(ed);
    t.click((r.x + 300.0, r.y + 5.0));
}

fn text(t: &mut Test, ed: NodeId) -> String {
    code::text(&mut t.ui, ed).unwrap()
}

#[test]
fn typing_with_pairs_and_indent_then_undo() {
    let (mut t, ed) = open("");
    focus(&mut t, ed);
    t.type_text("fn f(");
    assert_eq!(text(&mut t, ed), "fn f()");
    t.type_text(") {");
    t.key(Key::Enter);
    t.type_text("x");
    assert_eq!(text(&mut t, ed), "fn f() {\n    x\n}");
    let events = code::take_events(&mut t.ui, ed);
    assert!(events.iter().any(|e| matches!(e, CodeEvent::Change(_))));
    assert!(events.iter().any(|e| matches!(e, CodeEvent::Cursor)));
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "fn f() {\n    \n}");
    t.press("Ctrl+Shift+Z");
    assert_eq!(text(&mut t, ed), "fn f() {\n    x\n}");
}

#[test]
fn ctrl_d_and_many_carets_are_one_undo_step() {
    let (mut t, ed) = open("let a = 1;\nlet b = a + a;\n");
    focus(&mut t, ed);
    code::set_selections(&mut t.ui, ed, &[(4, 4)]);
    t.press("Ctrl+D");
    t.press("Ctrl+D");
    t.press("Ctrl+D");
    assert_eq!(code::selections(&mut t.ui, ed).len(), 3);
    t.type_text("count");
    assert_eq!(text(&mut t, ed), "let count = 1;\nlet b = count + count;\n");
    // copy with many carets gives one line per selection; paste spreads them
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "let a = 1;\nlet b = a + a;\n");
    // Ctrl+click adds carets
    let r = t.rect_of(ed);
    let (x, y) = (r.x + 300.0, r.y + 5.0);
    t.click((x, y));
    t.click_with((x, y + 20.0), renderfi::PointerButton::Primary, CTRL);
    assert_eq!(code::selections(&mut t.ui, ed).len(), 2);
    t.press("Ctrl+C");
    let copied = code::take_events(&mut t.ui, ed).into_iter().find_map(|e| if let CodeEvent::Copy(s) = e { Some(s) } else { None });
    assert_eq!(copied.as_deref(), Some("let a = 1;\nlet b = a + a;\n"));
}

#[test]
fn folding_hides_lines_from_the_view() {
    let (mut t, ed) = open(SAMPLE);
    assert!(code::fold(&mut t.ui, ed, 4, None));
    assert_eq!(code::folded(&mut t.ui, ed), vec![(4, 9)]);
    t.update();
    // the caret moved down from line 4 goes to line 11 (5..=9 are hidden)
    focus(&mut t, ed);
    let at = code::with_doc(&mut t.ui, ed, |d| d.line_start(4)).unwrap();
    code::set_selections(&mut t.ui, ed, &[(at, at)]);
    t.key(Key::Down);
    let head = code::selections(&mut t.ui, ed)[0].1;
    assert_eq!(code::with_doc(&mut t.ui, ed, |d| d.pos(head).line), Some(10));
    code::unfold_all(&mut t.ui, ed);
    assert!(code::folded(&mut t.ui, ed).is_empty());
}

#[test]
fn find_replace_with_a_regex() {
    let (mut t, ed) = open(SAMPLE);
    let o = FindOptions { regex: true, case_sensitive: true, whole_word: false };
    assert_eq!(code::find(&mut t.ui, ed, r"\bwords?\b", o), Ok(9));
    assert!(code::find(&mut t.ui, ed, "(", o).is_err());
    code::find(&mut t.ui, ed, r"let (\w+)", o).unwrap();
    assert_eq!(code::replace_all(&mut t.ui, ed, "let mut $1"), 3);
    assert!(text(&mut t, ed).contains("let mut total: usize"));
    assert!(code::undo(&mut t.ui, ed));
    assert_eq!(text(&mut t, ed), SAMPLE);
}

#[test]
fn services_api() {
    let (mut t, ed) = open("fn main() {\n    vec.\n}");
    focus(&mut t, ed);
    let at = code::with_doc(&mut t.ui, ed, |d| d.line_end(1)).unwrap();
    code::set_selections(&mut t.ui, ed, &[(at, at)]);
    code::take_events(&mut t.ui, ed);
    // typing a letter after the dot asks for completions
    t.type_text("p");
    let asked = code::take_events(&mut t.ui, ed).into_iter().any(|e| matches!(e, CodeEvent::Completion { .. }));
    assert!(asked);
    let items = ["push", "pop", "len"].iter().map(|l| CompletionItem::new(*l, CompletionKind::Method)).collect();
    code::set_completions(&mut t.ui, ed, Some(Completions { items, start: at, end: None }));
    t.type_text("u");
    t.key(Key::Enter);
    assert_eq!(text(&mut t, ed), "fn main() {\n    vec.push\n}");
    // a formatter's edits are one undo step
    code::apply_edits(&mut t.ui, ed, vec![TextEdit::new(0, 2, "pub fn"), TextEdit::new(16, 19, "v")]);
    assert_eq!(text(&mut t, ed), "pub fn main() {\n    v.push\n}");
    code::undo(&mut t.ui, ed);
    assert_eq!(text(&mut t, ed), "fn main() {\n    vec.push\n}");
    // F12 asks for the definition at the caret
    t.key(Key::F(12));
    assert!(code::take_events(&mut t.ui, ed).iter().any(|e| matches!(e, CodeEvent::Definition { .. })));
    // UTF-16 columns
    code::set_text(&mut t.ui, ed, "a😀b");
    assert_eq!(code::pos_utf16(&mut t.ui, ed, 5), (0, 3));
    assert_eq!(code::offset_utf16(&mut t.ui, ed, 0, 3), 5);
}

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

/// The sample with a selection, carets, a fold, diagnostics, markers,
/// find matches, completions and signature help.
fn styled_editor(light: bool) -> Test {
    // a smaller editor than the other tests: the pictures stay small
    let mut t = Test::open(&MARKUP.replace("flex-grow: 1; font-size: 13", "width: 560; height: 330; font-size: 13"));
    let ed = t.by_id("ed");
    code::set_text(&mut t.ui, ed, SAMPLE);
    t.update();
    if light {
        t.ui.set_stylesheet("theme", &rf_syntax::theme::LIGHT.css(":root")).unwrap();
    }
    focus(&mut t, ed);
    code::set_diagnostics(
        &mut t.ui,
        ed,
        vec![
            Diagnostic { start: Pos::new(14, 8), end: Pos::new(14, 13), severity: Severity::Warning, message: "unused".into(), source: "rustc".into() },
            Diagnostic { start: Pos::new(16, 30), end: Pos::new(16, 34), severity: Severity::Error, message: "expected usize".into(), source: String::new() },
        ],
    );
    code::set_markers(&mut t.ui, ed, vec![Marker { line: 13, kind: MarkerKind::Breakpoint }, Marker { line: 5, kind: MarkerKind::Modified }, Marker { line: 6, kind: MarkerKind::Added }]);
    code::find(&mut t.ui, ed, "words", FindOptions { case_sensitive: true, ..FindOptions::default() }).unwrap();
    let at = code::with_doc(&mut t.ui, ed, |d| d.line_start(15) + 8).unwrap();
    code::set_selections(&mut t.ui, ed, &[(at, at + 5)]);
    code::fold(&mut t.ui, ed, 6, None);
    if light {
        // the minimap and signature help
        t.ui.set(ed, "minimap", true).unwrap();
        code::set_signature(&mut t.ui, ed, Some(SignatureHelp { label: "assert_eq!(left, right, msg)".into(), params: vec![(11, 15), (17, 22), (24, 27)], active: 1, doc: String::new() }));
    } else {
        // a completion list at the end of line 15
        let at = code::with_doc(&mut t.ui, ed, |d| d.line_start(16) + 4).unwrap();
        code::set_selections(&mut t.ui, ed, &[(at + 2, at + 2)]);
        let items = [("assert", CompletionKind::Module), ("assert_eq!", CompletionKind::Function), ("assert_ne!", CompletionKind::Function), ("as_ref", CompletionKind::Method)]
            .iter()
            .map(|(l, k)| CompletionItem { detail: if *k == CompletionKind::Function { "macro".into() } else { String::new() }, ..CompletionItem::new(*l, *k) })
            .collect();
        code::set_completions(&mut t.ui, ed, Some(Completions { items, start: at, end: None }));
    }
    t.update();
    t
}

#[test]
fn golden_dark_and_light() {
    for (light, name) in [(false, "code-editor-dark"), (true, "code-editor-light")] {
        let mut t = styled_editor(light);
        t.expect_screenshot_of(&rf_testkit::id("ed"), &golden(), name, Tolerance::new(8, 40));
    }
}
