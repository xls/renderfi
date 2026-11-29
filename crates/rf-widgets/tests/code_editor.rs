//! The code editor through the `Ui`: typing, many carets, folding, find,
//! undo, the services API and goldens in dark and light. All input goes
//! to the headless `Ui`; the clipboard is only ever a string here.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, Modifiers, NodeId, Region, Value};
use rf_testkit::Golden;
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

/// One frame as an app makes it: the clock moves and the display list is
/// built (native widgets get their `Event::Frame` after a shown frame).
fn idle(t: &mut Test, seconds: f64) {
    t.ui.set_time(t.ui.now() + seconds);
    t.ui.prepare_frame(800.0, 600.0);
    t.frame();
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
        // the tree dump and a hash of the pixels (a PNG goes to out/golden
        // only on a mismatch). The whole window: the popups are in the top
        // layer and may reach past the editor.
        let picture = t.screenshot();
        golden().check(name).text("txt", &t.ui.dump_tree()).hash(&picture).finish();
    }
}

#[test]
fn alt_drag_makes_a_column_and_alt_click_asks_for_the_definition() {
    let (mut t, ed) = open("abcdef\nabc\nabcdef\nabcdef");
    focus(&mut t, ed);
    let r = t.rect_of(ed);
    // the text starts after the gutter; a row is about 17 pixels
    let x0 = code::with_doc(&mut t.ui, ed, |_| ()).map(|_| r.x).unwrap() + 80.0;
    let alt = Modifiers { alt: true, ..Modifiers::default() };
    t.drag_mods((x0, r.y + 8.0), (x0 + 16.0, r.y + 8.0 + 17.0 * 3.0), alt);
    let sels = code::selections(&mut t.ui, ed);
    assert_eq!(sels.len(), 4, "{sels:?}");
    t.type_text("X");
    let text = text(&mut t, ed);
    assert_eq!(text.lines().map(|l| l.matches('X').count()).sum::<usize>(), 4, "{text}");
    // an Alt+click that does not move is a definition request (later
    // than a double click)
    code::take_events(&mut t.ui, ed);
    idle(&mut t, 1.0);
    t.click_with((x0, r.y + 8.0), renderfi::PointerButton::Primary, alt);
    assert!(code::take_events(&mut t.ui, ed).iter().any(|e| matches!(e, CodeEvent::Definition { .. })));
}

#[test]
fn hover_shows_the_diagnostic_and_asks_the_app() {
    let (mut t, ed) = open("let x = 1;\n");
    code::set_diagnostics(&mut t.ui, ed, vec![Diagnostic { start: Pos::new(0, 4), end: Pos::new(0, 5), severity: Severity::Error, message: "bad x".into(), source: String::new() }]);
    let r = t.rect_of(ed);
    let x = code::with_doc(&mut t.ui, ed, |_| ()).map(|_| r.x).unwrap();
    // find the x of column 4 by moving until the hover names offset 4
    code::take_events(&mut t.ui, ed);
    let mut asked = None;
    for dx in (40..200).step_by(4) {
        t.move_to((x + dx as f32, r.y + 8.0));
        idle(&mut t, 0.0);
        idle(&mut t, 0.6);
        idle(&mut t, 0.0);
        if let Some(CodeEvent::Hover { offset: 4 }) = code::take_events(&mut t.ui, ed).into_iter().find(|e| matches!(e, CodeEvent::Hover { .. })) {
            asked = Some(dx);
            break;
        }
    }
    assert!(asked.is_some(), "a hover request for the x");
    code::set_hover(&mut t.ui, ed, (4, 5), "x: i32");
    t.update();
    let shot = t.screenshot();
    // the tooltip is drawn: the picture differs from one without it
    t.move_to((x + 500.0, r.y + 300.0));
    t.update();
    assert_ne!(shot.hash(), t.screenshot().hash());
}

#[test]
fn a_big_file_tokenizes_what_is_in_view_first() {
    let text: String = (0..200_000).map(|i| format!("let v{i} = {i}; // line\n")).collect();
    let (mut t, ed) = open(&text);
    let valid = code::with_doc(&mut t.ui, ed, |d| d.hl.as_ref().unwrap().valid_lines()).unwrap();
    assert!(valid < 50_000, "only the first lines at once: {valid}");
    // the end of the file is colored from a guess; idle frames finish the rest
    code::go_to_line(&mut t.ui, ed, 199_990);
    for _ in 0..400 {
        idle(&mut t, 1.0 / 60.0);
        if code::with_doc(&mut t.ui, ed, |d| d.hl.as_ref().unwrap().is_done()).unwrap() {
            break;
        }
    }
    assert!(code::with_doc(&mut t.ui, ed, |d| d.hl.as_ref().unwrap().is_done()).unwrap());
    // typing there tokenizes one line
    let before = code::with_doc(&mut t.ui, ed, |d| d.hl.as_ref().unwrap().lines_tokenized).unwrap();
    focus(&mut t, ed);
    code::go_to_line(&mut t.ui, ed, 199_990);
    t.type_text("x");
    let after = code::with_doc(&mut t.ui, ed, |d| d.hl.as_ref().unwrap().lines_tokenized).unwrap();
    assert!(after - before <= 2, "{}", after - before);
}

#[test]
fn tools_see_the_parts_and_edit_lines() {
    let (mut t, ed) = open(SAMPLE);
    focus(&mut t, ed);
    code::set_diagnostics(&mut t.ui, ed, vec![Diagnostic { start: Pos::new(4, 3), end: Pos::new(4, 8), severity: Severity::Warning, message: "unused".into(), source: "lint".into() }]);
    code::set_markers(&mut t.ui, ed, vec![Marker { line: 2, kind: MarkerKind::Breakpoint }]);
    let at = code::with_doc(&mut t.ui, ed, |d| d.line_start(13) + 8).unwrap();
    code::set_selections(&mut t.ui, ed, &[(at, at + 5)]);
    // no tool asks: the editor is never asked for its parts
    for _ in 0..5 {
        t.update();
        t.ui.display_list();
    }
    assert_eq!(t.ui.native_stats(ed).unwrap().inspects, 0);

    let parts = t.ui.regions(ed).unwrap();
    common::check_regions(&parts, t.rect_of(ed), true);
    let lines = parts.iter().filter(|p| p.kind == "line").count();
    assert_eq!(lines, SAMPLE.lines().count() + 1, "every line fits");
    let line = Region::find(&parts, "line:4").unwrap();
    assert_eq!(line.prop("text").unwrap().value, Value::from("fn count(text: &str) -> HashMap<&str, usize> {"));
    assert_eq!(line.prop("number").unwrap().value, Value::Int(5));
    assert!(Region::find(&parts, "gutter:0/fold:4").is_some() && Region::find(&parts, "gutter:0/fold:12").is_some());
    assert!(Region::find(&parts, "gutter:0/fold:1").is_none());
    assert_eq!(Region::find(&parts, "gutter:0/marker:0").unwrap().label, "breakpoint");
    let problem = Region::find(&parts, "diagnostic:0").unwrap();
    assert_eq!((problem.label.as_str(), problem.prop("severity").unwrap().value.clone()), ("unused", Value::from("warning")));
    assert!(problem.rect.y >= line.rect.y && problem.rect.y + problem.rect.height <= line.rect.y + line.rect.height + 0.5);
    assert_eq!(Region::find(&parts, "selection:0").unwrap().prop("text").unwrap().value, Value::from("words"));
    assert_eq!(Region::find(&parts, "caret:0").unwrap().prop("offset").unwrap().value, Value::Int((at + 5) as i64));
    // a point finds the part
    assert_eq!(common::part_at_middle(&t.ui, ed, problem.rect).as_deref(), Some("diagnostic:0"));
    assert_eq!(common::part_at_middle(&t.ui, ed, Region::find(&parts, "line:0").unwrap().rect).as_deref(), Some("line:0"));

    // a tool edits a line as the user does: an event, an action, one undo step
    code::take_events(&mut t.ui, ed);
    t.ui.take_actions();
    t.ui.set_region_property(ed, "line:0", "text", "// changed".into()).unwrap();
    assert!(text(&mut t, ed).starts_with("// changed\nuse std"));
    assert!(code::take_events(&mut t.ui, ed).iter().any(|e| matches!(e, CodeEvent::Change(_))));
    assert!(t.ui.take_actions().iter().any(|a| &*a.name == "ed.change"));
    assert!(code::undo(&mut t.ui, ed));
    assert_eq!(text(&mut t, ed), SAMPLE);

    // fold through the gutter arrow; move the caret
    t.ui.set_region_property(ed, "gutter:0/fold:4", "folded", true.into()).unwrap();
    assert_eq!(code::folded(&mut t.ui, ed), vec![(4, 9)]);
    t.ui.set_region_property(ed, "caret:0", "offset", Value::Int(3)).unwrap();
    assert_eq!(code::selections(&mut t.ui, ed), vec![(3, 3)]);
    t.update();
    t.ui.display_list();
    let parts = t.ui.regions(ed).unwrap();
    assert!(Region::find(&parts, "line:5").is_none(), "folded away");
    assert!(Region::find(&parts, "selection:0").is_none());

    // the completion list and its rows
    let items = ["push", "pop", "len"].iter().map(|l| CompletionItem::new(*l, CompletionKind::Method)).collect();
    code::set_completions(&mut t.ui, ed, Some(Completions { items, start: 3, end: None }));
    let parts = t.ui.regions(ed).unwrap();
    common::check_regions(&parts, t.rect_of(ed), true);
    // the list is not a part of the editor: it is nodes in the top layer
    assert!(parts.iter().all(|p| p.kind != "completion"));
    t.update();
    let pops = t.app.overlays_of(ed);
    assert_eq!(pops.len(), 1);
    let rows = t.ui.select("native-popup.completion native-popup-row").unwrap();
    let labels: Vec<String> = rows.iter().map(|&r| t.ui.get(r, "label").unwrap().as_str().unwrap().to_string()).collect();
    assert_eq!(labels, ["push", "pop", "len"]);
    assert_eq!(t.ui.get(rows[0], "selected").unwrap(), Value::Bool(true));
}

/// A native widget that does not take text, like a 3D viewport.
struct Viewport;

impl renderfi::native::NativeWidget for Viewport {
    fn paint(&mut self, _cx: &mut renderfi::native::WidgetCx, _p: &mut renderfi::native::Painter) {}
}

#[test]
fn a_code_editor_takes_text_and_a_viewport_leaves_keys_to_the_app() {
    let mut ui = Test::widgets_ui();
    ui.register_native("view-3d", "box", Vec::new(), &[("focusable", Value::Bool(true))], |_| Box::new(Viewport)).unwrap();
    let markup = r#"<box style="flex-direction: column; width: 800; height: 600">
      <view-3d id="view" style="height: 200"/>
      <code-editor id="ed" language="rust" style="flex-grow: 1"/>
    </box>"#;
    let mut t = Test::with_widgets(ui, markup, (800.0, 600.0));
    let (view, ed) = (t.by_id("view"), t.by_id("ed"));
    let none = Modifiers::default();
    // the focused viewport: letters and digits stay shortcuts of the app
    t.ui.focus(Some(view));
    t.frame();
    assert!(t.ui.native_focused());
    assert!(!t.ui.takes_text(), "a viewport does not take typed text");
    for c in ['g', 'x', '1'] {
        assert!(!t.app.wants_key(&t.ui, &Key::Char(c), none), "'{c}' stays a shortcut");
    }
    // the focused code editor: typed text goes into the code
    t.ui.focus(Some(ed));
    t.frame();
    assert!(t.ui.takes_text(), "a code editor takes typed text");
    assert!(t.app.wants_key(&t.ui, &Key::Char('g'), none), "the app must not take a letter typed into code");
}
