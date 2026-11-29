//! The code editor's built-in find bar and its editing commands, through
//! the `Ui` and the widgets as an app runs them: keys in, nodes and text
//! out. No window, no real clipboard.

mod common;

use common::{Test, WidgetTest};
use renderfi::{EditKeys, Key, NodeId};
use rf_widgets::code::{self, CodeCommand, CodeEvent};
use rf_widgets::{FindBarNodes, FindMode};

const MARKUP: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed" language="rust" on-find="ed.find" style="flex-grow: 1; font-size: 13"/>
</box>"#;

const SAMPLE: &str = "fn alpha() {}\nlet a = alpha;\nlet b = beta;\n// alpha again\nlet c = alpha_two;\n";

fn open(text: &str) -> (Test, NodeId) {
    open_with(MARKUP, text)
}

fn open_with(markup: &str, text: &str) -> (Test, NodeId) {
    let mut t = Test::open(markup);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, text));
    t.update();
    let r = t.rect_of(ed);
    t.click((r.x + 300.0, r.y + 5.0));
    // the search starts at the caret: at the start
    code::set_selections(&mut t.ui, ed, &[(0, 0)]);
    (t, ed)
}

fn text(t: &mut Test, ed: NodeId) -> String {
    code::text(&mut t.ui, ed).unwrap()
}

fn bar(t: &Test, ed: NodeId) -> FindBarNodes {
    t.app.find_bar(ed).expect("the find bar was made")
}

fn count(t: &Test, ed: NodeId) -> String {
    t.ui.get(bar(t, ed).count, "text").unwrap().as_str().unwrap().to_string()
}

fn sel(t: &mut Test, ed: NodeId) -> (usize, usize) {
    code::selections(&mut t.ui, ed)[0]
}

#[test]
fn ctrl_f_opens_the_bar_and_typing_counts() {
    let (mut t, ed) = open(SAMPLE);
    assert!(t.app.find_bar(ed).is_none(), "no bar before the first Ctrl+F");
    t.press("Ctrl+F");
    t.update();
    let b = bar(&t, ed);
    assert!(b.open && b.mode == FindMode::Find);
    assert_eq!(t.ui.focused(), Some(b.input), "the find field has the focus");
    assert!(code::find_bar_open(&mut t.ui, ed));
    // the event still tells the app
    assert!(code::take_events(&mut t.ui, ed).contains(&CodeEvent::Find { replace: false }));
    // it sits at the top right of the editor, inside it
    let (er, br) = (t.rect_of(ed), t.rect_of(b.bar));
    assert!(br.width > 100.0 && br.height > 10.0, "{br:?}");
    assert!(br.y <= er.y + 1.0 && br.x + br.width <= er.x + er.width && br.x > er.x + er.width / 3.0, "bar {br:?} in {er:?}");
    t.type_text("alpha");
    t.update();
    assert_eq!(count(&t, ed), "1 of 4");
    assert_eq!(sel(&mut t, ed), (3, 8));
    t.key(Key::Enter);
    t.update();
    assert_eq!(count(&t, ed), "2 of 4");
    t.press("F3");
    t.update();
    assert_eq!(count(&t, ed), "3 of 4");
    t.press("Shift+Enter");
    t.press("Shift+F3");
    t.update();
    assert_eq!(count(&t, ed), "1 of 4");
    // going round
    t.press("Shift+Enter");
    t.update();
    assert_eq!(count(&t, ed), "4 of 4");
    // no match
    t.type_text("zzz");
    t.update();
    assert_eq!(count(&t, ed), "No results");
}

#[test]
fn toggles_case_word_and_regex() {
    let (mut t, ed) = open("Alpha alpha alphabet\n");
    t.press("Ctrl+F");
    t.type_text("alpha");
    t.update();
    assert_eq!(count(&t, ed), "1 of 3");
    t.press("Alt+C");
    t.update();
    assert!(count(&t, ed).ends_with("of 2"), "{}", count(&t, ed));
    t.press("Alt+W");
    t.update();
    assert!(count(&t, ed).ends_with("of 1"), "{}", count(&t, ed));
    t.press("Alt+C");
    t.press("Alt+W");
    // a regex, and a bad one
    t.press("Alt+R");
    t.press("Ctrl+A");
    t.type_text("al(pha|x)b");
    t.update();
    assert!(count(&t, ed).ends_with("of 1"), "{}", count(&t, ed));
    t.type_text("(");
    t.update();
    assert!(count(&t, ed).starts_with("Bad regex"), "{}", count(&t, ed));
    // the toggles are checkboxes for a screen reader
    let toggle = t.ui.select("code-find-toggle.regex").unwrap()[0];
    assert_eq!(t.ui.get(toggle, "checked").unwrap(), renderfi::Value::Bool(true));
    assert_eq!(t.ui.get(toggle, "role").unwrap().as_str(), Some("checkbox"));
}

#[test]
fn the_selection_prefills_the_search() {
    let (mut t, ed) = open(SAMPLE);
    code::set_selections(&mut t.ui, ed, &[(22, 27)]); // "alpha" on line 2
    t.press("Ctrl+F");
    t.update();
    let b = bar(&t, ed);
    assert_eq!(t.ui.get(b.input, "text").unwrap().as_str(), Some("alpha"));
    // the selected match stays the current one
    assert_eq!(count(&t, ed), "2 of 4");
    // typing replaces the prefilled text (it is selected)
    t.type_text("beta");
    t.update();
    assert_eq!(t.ui.get(b.input, "text").unwrap().as_str(), Some("beta"));
    assert_eq!(count(&t, ed), "1 of 1");
}

#[test]
fn replace_and_replace_all_with_one_undo_step() {
    let (mut t, ed) = open(SAMPLE);
    t.press("Ctrl+H");
    t.update();
    let b = bar(&t, ed);
    assert_eq!(b.mode, FindMode::Replace);
    assert!(t.ui.layout(b.replace).is_some_and(|l| l.rect.height > 0.0), "the replace field shows");
    t.type_text("alpha");
    t.ui.focus(Some(b.replace));
    t.type_text("omega");
    t.key(Key::Enter);
    t.update();
    assert!(text(&mut t, ed).starts_with("fn omega()"), "{}", text(&mut t, ed));
    assert_eq!(count(&t, ed), "1 of 3");
    // replace all: one undo step for all of them
    t.press("Ctrl+Alt+Enter");
    t.update();
    assert_eq!(text(&mut t, ed), "fn omega() {}\nlet a = omega;\nlet b = beta;\n// omega again\nlet c = omega_two;\n");
    assert_eq!(count(&t, ed), "No results");
    t.press("Escape");
    t.update();
    assert_eq!(t.ui.focused(), Some(ed));
    t.press("Ctrl+Z");
    assert!(text(&mut t, ed).starts_with("fn omega() {}\nlet a = alpha;"), "{}", text(&mut t, ed));
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), SAMPLE);
}

#[test]
fn a_regex_replacement_uses_groups() {
    let (mut t, ed) = open("let a = 1;\nlet bb = 22;\n");
    t.press("Ctrl+H");
    t.press("Alt+R");
    t.type_text(r"let (\w+) = (\d+)");
    t.ui.focus(Some(bar(&t, ed).replace));
    t.type_text("const $1: u32 = $2");
    t.update();
    assert_eq!(count(&t, ed), "1 of 2");
    // the button does what Ctrl+Alt+Enter does
    let all = t.ui.select("code-find-button.replace-all").unwrap()[0];
    let at = t.center_of(all);
    t.click(at);
    assert_eq!(text(&mut t, ed), "const a: u32 = 1;\nconst bb: u32 = 22;\n");
}

#[test]
fn escape_closes_and_the_focus_goes_back() {
    let (mut t, ed) = open(SAMPLE);
    t.press("Ctrl+F");
    t.type_text("alpha");
    t.update();
    assert!(code::with_doc(&mut t.ui, ed, |d| d.find.is_some()).unwrap());
    t.key(Key::Escape);
    t.update();
    let b = bar(&t, ed);
    assert!(!b.open);
    assert!(!code::find_bar_open(&mut t.ui, ed));
    assert_eq!(t.ui.focused(), Some(ed), "the text has the focus again");
    assert!(code::with_doc(&mut t.ui, ed, |d| d.find.is_none()).unwrap(), "the matches are gone");
    // typing goes to the text now
    t.type_text("X");
    assert!(text(&mut t, ed).contains('X'));
    // opening again keeps the last query
    t.press("Ctrl+F");
    t.update();
    assert_eq!(t.ui.get(b.input, "text").unwrap().as_str(), Some("alpha"));
    // Escape in the text closes it too
    t.ui.focus(Some(ed));
    t.key(Key::Escape);
    t.update();
    assert!(!bar(&t, ed).open);
}

#[test]
fn the_close_button_and_a_click_on_the_bar() {
    let (mut t, ed) = open(SAMPLE);
    t.press("Ctrl+F");
    t.update();
    let before = sel(&mut t, ed);
    // a press on the bar is not a press on the text under it
    let br = t.rect_of(bar(&t, ed).bar);
    t.click((br.x + br.width - 3.0, br.y + 2.0));
    assert_eq!(sel(&mut t, ed), before);
    let close = t.ui.select("code-find-button.close").unwrap()[0];
    let at = t.center_of(close);
    t.click(at);
    t.update();
    assert!(!bar(&t, ed).open);
}

#[test]
fn go_to_line() {
    let (mut t, ed) = open(SAMPLE);
    t.press("Ctrl+G");
    t.update();
    let b = bar(&t, ed);
    assert_eq!(b.mode, FindMode::GoToLine);
    assert_eq!(t.ui.focused(), Some(b.goto));
    t.type_text("3:5");
    t.key(Key::Enter);
    t.update();
    let line3 = SAMPLE.match_indices('\n').nth(1).unwrap().0 + 1;
    assert_eq!(sel(&mut t, ed), (line3 + 4, line3 + 4));
    assert!(!bar(&t, ed).open);
    assert_eq!(t.ui.focused(), Some(ed));
}

#[test]
fn the_bar_keeps_the_caret_line_visible() {
    let long: String = (0..400).map(|i| format!("line {i} alpha\n")).collect();
    let (mut t, ed) = open(&long);
    t.press("Ctrl+F");
    t.type_text("line 200 ");
    t.update();
    let b = bar(&t, ed);
    let br = t.rect_of(b.bar);
    // the match is in view, below the bar
    let parts = t.ui.regions(ed).unwrap();
    let s = parts.iter().find(|r| r.kind == "selection").expect("the match is selected and in view");
    assert!(s.rect.y >= br.y + br.height - 1.0, "match {:?} under the bar {br:?}", s.rect);
    let (a, _) = sel(&mut t, ed);
    assert!(text(&mut t, ed)[a..].starts_with("line 200 "));
}

#[test]
fn find_bar_none_leaves_it_to_the_app() {
    let markup = MARKUP.replace("on-find", "find-bar=\"none\" on-find");
    let (mut t, ed) = open_with(&markup, SAMPLE);
    let acts = t.press("Ctrl+F");
    assert!(acts.has("ed.find"), "{:?}", acts.names());
    t.update();
    assert!(t.app.find_bar(ed).is_none());
    assert!(code::take_events(&mut t.ui, ed).contains(&CodeEvent::Find { replace: false }));
    t.press("Ctrl+G");
    assert!(code::take_events(&mut t.ui, ed).contains(&CodeEvent::GoToLine));
}

#[test]
fn read_only_has_no_replace() {
    let markup = MARKUP.replace("on-find", "read-only on-find");
    let (mut t, ed) = open_with(&markup, SAMPLE);
    t.press("Ctrl+H");
    t.update();
    assert_eq!(bar(&t, ed).mode, FindMode::Find);
}

#[test]
fn commands_run_from_code_and_the_list_has_their_keys() {
    let (mut t, ed) = open(SAMPLE);
    let list = code::commands(&t.ui);
    assert_eq!(list.len(), CodeCommand::ALL.len());
    let keys = t.ui.edit_keys();
    let find = list.iter().find(|c| c.0 == CodeCommand::Find).unwrap();
    assert_eq!(find.2, if keys == EditKeys::Mac { "Cmd+F" } else { "Ctrl+F" });
    assert!(code::run(&mut t.ui, ed, CodeCommand::GoToLine));
    // (the widgets are not attached here: the app opens the bar itself)
    t.app.open_find_bar(&mut t.ui, ed, FindMode::Find).unwrap();
    t.update();
    assert!(bar(&t, ed).open);
}

/// The Mac keys: Cmd, not Ctrl.
#[test]
fn mac_keys() {
    let (mut t, ed) = open(SAMPLE);
    t.ui.set_edit_keys(EditKeys::Mac);
    t.press("Ctrl+F");
    t.update();
    assert!(t.app.find_bar(ed).is_none(), "Ctrl+F is no find key on a Mac");
    t.press("Cmd+F");
    t.update();
    assert!(bar(&t, ed).open);
    t.type_text("alpha");
    t.press("Cmd+G");
    t.update();
    assert_eq!(count(&t, ed), "2 of 4");
    t.key(Key::Escape);
    // Cmd+Alt+F: replace
    t.ui.focus(Some(ed));
    t.press("Cmd+Alt+F");
    t.update();
    assert_eq!(bar(&t, ed).mode, FindMode::Replace);
}

// ---- the editing commands ---------------------------------------------------------

fn caret_at(t: &mut Test, ed: NodeId, at: usize) {
    code::set_selections(&mut t.ui, ed, &[(at, at)]);
}

#[test]
fn ctrl_d_adds_the_next_match_as_a_caret() {
    let (mut t, ed) = open("foo bar foo baz foo");
    caret_at(&mut t, ed, 1);
    t.press("Ctrl+D");
    t.press("Ctrl+D");
    assert_eq!(code::selections(&mut t.ui, ed).len(), 2);
    t.type_text("x");
    assert_eq!(text(&mut t, ed), "x bar x baz foo");
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "foo bar foo baz foo");
}

#[test]
fn ctrl_slash_comments_with_the_language_marks() {
    let (mut t, ed) = open("a\nb");
    code::set_selections(&mut t.ui, ed, &[(0, 3)]);
    t.press("Ctrl+/");
    assert_eq!(text(&mut t, ed), "// a\n// b");
    t.press("Ctrl+/");
    assert_eq!(text(&mut t, ed), "a\nb");
    code::set_language(&mut t.ui, ed, "py");
    t.update();
    t.press("Ctrl+/");
    assert!(text(&mut t, ed).starts_with("# "), "{}", text(&mut t, ed));
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "a\nb");
}

#[test]
fn tab_and_shift_tab_indent_the_lines() {
    let (mut t, ed) = open("a\nb\nc");
    code::set_selections(&mut t.ui, ed, &[(0, 3)]);
    t.key(Key::Tab);
    assert_eq!(text(&mut t, ed), "    a\n    b\nc");
    t.press("Shift+Tab");
    assert_eq!(text(&mut t, ed), "a\nb\nc");
    t.press("Ctrl+]");
    assert_eq!(text(&mut t, ed), "    a\n    b\nc");
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "a\nb\nc");
}

#[test]
fn alt_arrows_move_and_copy_lines() {
    let (mut t, ed) = open("a\nb\nc");
    caret_at(&mut t, ed, 0);
    t.press("Alt+Down");
    assert_eq!(text(&mut t, ed), "b\na\nc");
    t.press("Alt+Up");
    assert_eq!(text(&mut t, ed), "a\nb\nc");
    t.press("Shift+Alt+Down");
    assert_eq!(text(&mut t, ed), "a\na\nb\nc");
    assert_eq!(sel(&mut t, ed), (2, 2), "the caret is on the copy below");
    t.press("Ctrl+Z");
    caret_at(&mut t, ed, 0);
    t.press("Shift+Alt+Up");
    assert_eq!(text(&mut t, ed), "a\na\nb\nc");
    assert_eq!(sel(&mut t, ed), (0, 0), "the caret stays on the upper line");
    t.press("Ctrl+Z");
    assert_eq!(text(&mut t, ed), "a\nb\nc");
}

#[test]
fn brackets_and_quotes_close_and_type_over() {
    let (mut t, ed) = open("");
    t.type_text("f(\"x");
    assert_eq!(text(&mut t, ed), "f(\"x\")");
    t.type_text("\")");
    assert_eq!(text(&mut t, ed), "f(\"x\")", "the closing ones are typed over");
    // the matching bracket is known (and drawn)
    caret_at(&mut t, ed, 1);
    let m = code::with_doc(&mut t.ui, ed, |d| d.matching_bracket(1)).unwrap();
    assert_eq!(m, Some((1, 5)));
    t.press("Ctrl+Shift+\\");
    assert_eq!(sel(&mut t, ed), (5, 5));
}

#[test]
fn the_edit_menu_has_the_find_commands_with_keys() {
    let (mut t, ed) = open(SAMPLE);
    let at = t.center_of(ed);
    t.right_click(at);
    t.update();
    let items: Vec<(String, String)> = t
        .ui
        .select("#rf-edit-menu menu-item")
        .unwrap()
        .into_iter()
        .map(|n| (t.ui.get(n, "text").unwrap().as_str().unwrap_or("").to_string(), t.ui.get(n, "shortcut").unwrap().as_str().unwrap_or("").to_string()))
        .collect();
    let keys = t.ui.edit_keys();
    let want = |c: CodeCommand| (c.name().to_string(), code::keys::shortcut(keys, c).to_string());
    for c in [CodeCommand::Find, CodeCommand::Replace, CodeCommand::GoToLine, CodeCommand::ToggleComment] {
        assert!(items.contains(&want(c)), "{c:?} in {items:?}");
    }
    // choosing Find opens the bar
    let find = t.ui.select("#rf-edit-menu menu-item").unwrap().into_iter().find(|&n| t.ui.get(n, "text").unwrap().as_str() == Some("Find")).unwrap();
    t.update();
    let at = t.center_of(find);
    t.click(at);
    t.update();
    assert!(bar(&t, ed).open);
}
