//! Word wrap in the code editor: long lines break into rows at the width
//! of the text, nothing scrolls sideways, Up and Down move by rows, a
//! click finds the right row, and folds still work. All headless.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, NodeId, Region, Value};
use rf_widgets::code;

const MARKUP: &str = r#"<box style="flex-direction: column; width: 320; height: 400">
  <code-editor id="ed" language="rust" word-wrap style="flex-grow: 1; font-size: 13"/>
</box>"#;

fn long_line() -> String {
    "word ".repeat(40).trim_end().to_string()
}

fn open(text: &str) -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    assert!(code::set_text(&mut t.ui, ed, text));
    t.update();
    t.ui.display_list();
    (t, ed)
}

fn focus(t: &mut Test, ed: NodeId) {
    let r = t.rect_of(ed);
    t.click((r.x + r.width - 40.0, r.y + r.height - 10.0));
}

fn parts(t: &mut Test, ed: NodeId) -> std::sync::Arc<Vec<Region>> {
    t.update();
    t.ui.display_list();
    t.ui.regions(ed).unwrap()
}

/// The height of a line's region: its rows times the row height.
fn line_h(parts: &[Region], line: usize) -> f32 {
    Region::find(parts, &format!("line:{line}")).unwrap().rect.height
}

fn head(t: &mut Test, ed: NodeId) -> usize {
    code::selections(&mut t.ui, ed)[0].1
}

#[test]
fn long_lines_take_rows_and_nothing_scrolls_sideways() {
    let text = format!("{}\nshort", long_line());
    let (mut t, ed) = open(&text);
    assert!(code::word_wrap(&mut t.ui, ed));
    let p = parts(&mut t, ed);
    let (h0, h1) = (line_h(&p, 0), line_h(&p, 1));
    assert!(h0 >= h1 * 4.0, "the long line takes rows: {h0} {h1}");
    assert!(Region::find(&p, "thumb:horizontal").is_none(), "no horizontal scroll bar");
    // wrap off: one row each, and the long line scrolls sideways
    assert!(code::set_word_wrap(&mut t.ui, ed, false));
    assert!(!code::word_wrap(&mut t.ui, ed));
    let p = parts(&mut t, ed);
    assert_eq!(line_h(&p, 0), line_h(&p, 1));
    assert!(Region::find(&p, "thumb:horizontal").is_some());
    // and on again
    code::set_word_wrap(&mut t.ui, ed, true);
    let p = parts(&mut t, ed);
    assert!(line_h(&p, 0) >= line_h(&p, 1) * 4.0);
}

#[test]
fn up_and_down_move_by_rows_and_clicks_find_the_row() {
    let text = format!("{}\nshort", long_line());
    let (mut t, ed) = open(&text);
    focus(&mut t, ed);
    code::set_selections(&mut t.ui, ed, &[(0, 0)]);
    t.key(Key::Down);
    let second = head(&mut t, ed);
    let len = long_line().len();
    assert!(second > 0 && second < len, "Down stays in the long line: {second}");
    // a row starts at a word
    assert_eq!(&text[second..second + 4], "word");
    t.key(Key::Down);
    let third = head(&mut t, ed);
    assert!(third > second && third < len);
    t.key(Key::Up);
    assert_eq!(head(&mut t, ed), second);
    t.key(Key::Up);
    assert_eq!(head(&mut t, ed), 0);

    // a click at the start of the second row puts the caret there
    let p = parts(&mut t, ed);
    let line = Region::find(&p, "line:0").unwrap().rect;
    let short = line_h(&p, 1);
    t.click((line.x + 1.0, line.y + short * 1.5));
    assert_eq!(head(&mut t, ed), second);
    // and the caret shows on the second row, at the left
    let p = parts(&mut t, ed);
    let caret = Region::find(&p, "caret:0").unwrap();
    assert_eq!(caret.prop("offset").unwrap().value, Value::Int(second as i64));
    assert!((caret.rect.y - (line.y + short)).abs() < short * 0.5, "{:?} {:?}", caret.rect, line);
    assert!(caret.rect.x < line.x + 4.0);
}

#[test]
fn alt_z_turns_wrap_on_and_off() {
    let (mut t, ed) = open(&long_line());
    focus(&mut t, ed);
    t.press("Alt+Z");
    assert!(!code::word_wrap(&mut t.ui, ed));
    assert_eq!(t.ui.get(ed, "word-wrap").unwrap(), Value::Bool(false), "the property follows");
    t.press("Alt+Z");
    assert!(code::word_wrap(&mut t.ui, ed));
    assert_eq!(t.ui.get(ed, "word-wrap").unwrap(), Value::Bool(true));
}

#[test]
fn typing_that_makes_a_line_long_adds_rows() {
    let (mut t, ed) = open("a\nb\nc");
    let p = parts(&mut t, ed);
    let h = line_h(&p, 1);
    assert_eq!(line_h(&p, 0), h);
    focus(&mut t, ed);
    code::set_selections(&mut t.ui, ed, &[(3, 3)]);
    t.type_text(&" more words".repeat(10));
    let p = parts(&mut t, ed);
    assert!(line_h(&p, 1) >= h * 3.0, "{}", line_h(&p, 1));
    // the line after it moved down by the new rows
    let l2 = Region::find(&p, "line:2").unwrap().rect.y;
    let l1 = Region::find(&p, "line:1").unwrap().rect;
    assert!((l2 - (l1.y + l1.height)).abs() < 0.5);
    // undo makes it one row again
    t.press("Ctrl+Z");
    let p = parts(&mut t, ed);
    assert_eq!(line_h(&p, 1), h);
}

#[test]
fn folds_work_with_wrap() {
    let text = format!("fn a() {{\n    {}\n}}\nlast", long_line());
    let (mut t, ed) = open(&text);
    let p = parts(&mut t, ed);
    let row = line_h(&p, 0);
    assert!(line_h(&p, 1) >= row * 4.0);
    assert!(code::fold(&mut t.ui, ed, 0, None));
    let p = parts(&mut t, ed);
    assert!(Region::find(&p, "line:1").is_none(), "the folded line is hidden");
    let l2 = Region::find(&p, "line:2").unwrap().rect;
    let l0 = Region::find(&p, "line:0").unwrap().rect;
    assert!((l2.y - (l0.y + row)).abs() < 0.5, "line 2 is right under line 0");
    // Down from line 0 skips the folded long line
    focus(&mut t, ed);
    code::set_selections(&mut t.ui, ed, &[(0, 0)]);
    t.key(Key::Down);
    let at = head(&mut t, ed);
    let pos = code::with_doc(&mut t.ui, ed, |d| d.pos(at)).unwrap();
    assert_eq!(pos.line, 2);
    code::unfold_all(&mut t.ui, ed);
    let p = parts(&mut t, ed);
    assert!(line_h(&p, 1) >= row * 4.0);
}
