//! The scroll bars of the native widgets (the data grid, the code editor)
//! work like the ones of scroll containers (renderfi::scrollbar): drag the
//! thumb, page on the track, hover, screen readers. And the bars look
//! right in every skin (goldens: the tree and a hash of the pixels).

mod common;

use common::{Test, WidgetTest};
use renderfi::{AccessNode, Input, Modifiers, NodeId, PointerButton};
use rf_testkit::Golden;
use rf_widgets::code::{self, FindOptions};
use rf_widgets::datagrid::{self, CellValue, Column, VecSource};
use rf_widgets::skin::{self, Scheme, Skin};
use std::path::PathBuf;

const GRID: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <data-grid id="grid" style="flex-grow: 1"/>
</box>"#;

const EDITOR: &str = r#"<box style="flex-direction: column; width: 800; height: 600">
  <code-editor id="ed" language="rust" style="flex-grow: 1; font-size: 13"/>
</box>"#;

fn grid(rows: usize) -> (Test, NodeId) {
    let mut t = Test::open(GRID);
    let g = t.by_id("grid");
    let mut s = VecSource::new(vec![Column::text("Name").width(200.0), Column::number("Qty", 0).width(200.0)]);
    s.extend((0..rows).map(|i| vec![CellValue::from(format!("item {i}")), (i as i32).into()]));
    assert!(datagrid::set_source(&mut t.ui, g, Box::new(s)));
    t.update();
    (t, g)
}

fn editor(lines: usize) -> (Test, NodeId) {
    let mut t = Test::open(EDITOR);
    let ed = t.by_id("ed");
    let text: String = (0..lines).map(|i| format!("let line_{i} = {i};\n")).collect();
    assert!(code::set_text(&mut t.ui, ed, &text));
    paint(&mut t);
    (t, ed)
}

/// A frame as an app makes it: the display list is built (the editor
/// measures its lines when it paints; native widgets get their
/// `Event::Frame` after a shown frame).
fn paint(t: &mut Test) {
    t.ui.prepare_frame(800.0, 600.0);
    t.update();
}

/// The scroll bars screen readers see inside `node` (vertical ones first).
fn bars(t: &Test, node: NodeId) -> Vec<AccessNode> {
    fn walk(n: &AccessNode, node: NodeId, out: &mut Vec<AccessNode>) {
        if n.role == "scrollbar" && n.node == node {
            out.push(n.clone());
        }
        for c in &n.children {
            walk(c, node, out);
        }
    }
    let mut out = Vec::new();
    walk(&t.ui.accessibility_tree().unwrap(), node, &mut out);
    out.sort_by_key(|b| !b.vertical);
    out
}

fn value(t: &Test, node: NodeId, vertical: bool) -> f64 {
    bars(t, node).iter().find(|b| b.vertical == vertical).and_then(|b| b.range).expect("a bar").value
}

fn down(t: &mut Test, x: f32, y: f32, mods: Modifiers) {
    t.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods });
}

fn up(t: &mut Test, x: f32, y: f32) {
    t.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

/// The thumb's length for a bar of `len` px over `max` px of scrolling.
fn thumb(len: f32, view: f32, max: f64, min: f32) -> f32 {
    (len * view / (view + max as f32)).max(min).min(len)
}

#[test]
fn the_grid_bars_drag_page_and_hover() {
    let (mut t, g) = grid(200);
    let b = bars(&t, g);
    assert_eq!(b.len(), 1, "only a vertical bar: the columns fit");
    let (r, range) = (b[0].bounds, b[0].range.unwrap());
    assert_eq!((r.x + r.width, range.min, range.value), (800.0, 0.0, 0.0));
    // the view is as long as the bar: grab the thumb 5 px below its top, drag 40 px
    let len = thumb(r.height, r.height, range.max, 24.0);
    let x = r.x + r.width / 2.0;
    down(&mut t, x, r.y + 5.0, Modifiers::default());
    t.input(Input::PointerMove { x: x - 300.0, y: r.y + 45.0 });
    let want = 40.0 / (r.height - len) as f64 * range.max;
    let got = datagrid::scroll(&mut t.ui, g).1;
    assert!((got - want).abs() < 0.5, "the thumb follows the pointer: {got} {want}");
    assert_eq!(datagrid::selection(&mut t.ui, g).active, Some((0, 0)), "no cell was picked");
    up(&mut t, x - 300.0, r.y + 45.0);
    // a press on the track below the thumb: a page (at once with reduced motion)
    t.ui.set_reduced_motion(true);
    datagrid::set_scroll(&mut t.ui, g, 0.0, 0.0);
    t.update();
    down(&mut t, x, r.y + r.height - 5.0, Modifiers::default());
    let page = datagrid::scroll(&mut t.ui, g).1;
    assert!((page - r.height as f64 * 0.875).abs() < 0.5, "{page}");
    // held, it pages again after the delay
    let now = t.ui.now();
    t.ui.set_time(now + renderfi::scrollbar::REPEAT_DELAY + 0.01);
    t.ui.prepare_frame(800.0, 600.0);
    t.update();
    t.update();
    assert!(datagrid::scroll(&mut t.ui, g).1 > page + 1.0, "it repeats");
    up(&mut t, x, r.y + r.height - 5.0);
    // Shift+click jumps the thumb's middle to the pointer
    down(&mut t, x, r.y + r.height / 2.0, Modifiers { shift: true, ..Default::default() });
    let mid = datagrid::scroll(&mut t.ui, g).1;
    assert!((mid - range.max / 2.0).abs() < range.max * 0.01, "{mid} of {}", range.max);
    up(&mut t, x, r.y + r.height / 2.0);
}

#[test]
fn the_grid_horizontal_bar_and_screen_readers() {
    let (mut t, g) = grid(5);
    datagrid::set_column_width(&mut t.ui, g, 1, 1500.0);
    t.update();
    let b = bars(&t, g);
    assert_eq!(b.len(), 1, "only a horizontal bar: the rows fit");
    let (r, range) = (b[0].bounds, b[0].range.unwrap());
    assert!(!b[0].vertical);
    let len = thumb(r.width, r.width + (800.0 - r.x - r.width), range.max, 24.0);
    let y = r.y + r.height / 2.0;
    down(&mut t, r.x + 5.0, y, Modifiers::default());
    t.input(Input::PointerMove { x: r.x + 105.0, y });
    up(&mut t, r.x + 105.0, y);
    let got = datagrid::scroll(&mut t.ui, g).0;
    assert!(got > 0.0 && got < range.max, "{got}");
    let _ = len;
    // a screen reader sets the bar
    assert!(t.ui.access_set_value(g, b[0].virtual_id, 50.0));
    assert_eq!(datagrid::scroll(&mut t.ui, g).0, 50.0);
    t.update();
    assert_eq!(value(&t, g, false), 50.0);
}

#[test]
fn the_code_editor_bars_drag_and_the_marks_stay_clickable() {
    let (mut t, ed) = editor(400);
    let b = bars(&t, ed);
    assert_eq!(b.len(), 1);
    let (r, range) = (b[0].bounds, b[0].range.unwrap());
    let x = r.x + r.width / 2.0;
    // drag the thumb: the text scrolls, the caret stays
    let carets = code::selections(&mut t.ui, ed);
    down(&mut t, x, r.y + 5.0, Modifiers::default());
    t.input(Input::PointerMove { x, y: r.y + 105.0 });
    up(&mut t, x, r.y + 105.0);
    paint(&mut t);
    let len = thumb(r.height, r.height, range.max, 20.0);
    let want = 100.0 / (r.height - len) as f64 * range.max;
    let got = value(&t, ed, true);
    assert!((got - want).abs() < 1.0, "{got} {want}");
    assert_eq!(code::selections(&mut t.ui, ed), carets);
    // a find match far down marks the bar; a click on the mark goes there
    code::find(&mut t.ui, ed, "line_350 ", FindOptions::default()).unwrap();
    paint(&mut t);
    // (find showed the match: back to the top, so the mark is on the track)
    t.ui.access_set_value(ed, b[0].virtual_id, 0.0);
    paint(&mut t);
    let mark = r.y + (350.0 / 401.0 * (r.height - 2.0)).floor() + 1.0;
    down(&mut t, x, mark, Modifiers::default());
    up(&mut t, x, mark);
    paint(&mut t);
    let at = value(&t, ed, true);
    let thumb_mid = (at / range.max) as f32 * (r.height - len) + len / 2.0;
    assert!((r.y + thumb_mid - mark).abs() < 1.0, "the thumb's middle went to the mark: {thumb_mid} {mark}");
    // a press on the track without a mark pages
    let before = value(&t, ed, true);
    down(&mut t, x, r.y + r.height - 3.0, Modifiers::default());
    up(&mut t, x, r.y + r.height - 3.0);
    t.ui.set_time(t.ui.now() + 1.0);
    paint(&mut t);
    paint(&mut t);
    assert!(value(&t, ed, true) > before, "it paged down");
}

#[test]
fn widget_bars_show_the_arrow() {
    let (mut t, ed) = editor(400);
    let r = bars(&t, ed)[0].bounds;
    t.input(Input::PointerMove { x: 300.0, y: 100.0 });
    assert_eq!(t.ui.context().atom_name(t.ui.cursor()).as_deref(), Some("text"));
    t.input(Input::PointerMove { x: r.x + r.width / 2.0, y: 100.0 });
    assert_eq!(t.ui.context().atom_name(t.ui.cursor()).as_deref(), Some("default"));
}

fn golden() -> Golden {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Golden::new(here.join("tests/golden"), here.join("../../out/golden"))
}

/// A list (a scroll container), a grid and a code editor that all scroll,
/// with the list's thumb held, then with the pointer over the grid's bar.
const PAGE: &str = r#"<box id="page">
  <style>
    #page { flex-direction: row; gap: 8; padding: 8; width: 640; height: 240; background-color: var(--rf-bg, #1d1f23) }
    #list { flex-direction: column; width: 140; overflow: scroll; background-color: var(--rf-panel, #26282d) }
  </style>
  <box id="list"/>
  <data-grid id="grid" style="width: 220"/>
  <code-editor id="ed" language="rust" style="flex-grow: 1; font-size: 12"/>
</box>"#;

#[test]
fn golden_bars_in_every_skin() {
    for s in Skin::ALL {
        for scheme in [Scheme::Dark, Scheme::Light] {
            let mut t = Test::open(PAGE);
            skin::set(&mut t.ui, s).unwrap();
            skin::set_scheme(&mut t.ui, scheme);
            let list = t.by_id("list");
            for i in 0..30 {
                let row = t.ui.add(Some(list), "text", "height: 22; flex-shrink: 0; padding: 0 6").unwrap();
                t.ui.set(row, "text", format!("Row {i}")).unwrap();
            }
            let g = t.by_id("grid");
            let mut src = VecSource::new(vec![Column::text("Name").width(160.0), Column::number("Qty", 0).width(120.0)]);
            src.extend((0..50).map(|i| vec![CellValue::from(format!("item {i}")), i.into()]));
            datagrid::set_source(&mut t.ui, g, Box::new(src));
            let ed = t.by_id("ed");
            code::set_text(&mut t.ui, ed, &(0..60).map(|i| format!("let value_{i} = {i} * 2; // a long line that goes on and on\n")).collect::<String>());
            paint(&mut t);
            t.ui.set_scroll_offset(list, 0.0, 120.0);
            paint(&mut t);
            // the list's thumb held: wide, in its active color, with a track
            let lb = bars(&t, list)[0].bounds;
            down(&mut t, lb.x + lb.width / 2.0, lb.y + 60.0, Modifiers::default());
            paint(&mut t);
            let name = format!("scrollbars-{}-{}", s.name(), scheme.class());
            let picture = t.screenshot_of(&rf_testkit::id("page"));
            golden().check(&name).text("txt", &t.ui.dump_accessibility()).hash(&picture).finish();
            up(&mut t, lb.x + lb.width / 2.0, lb.y + 60.0);
            // the pointer over the grid's track: the bar is wide, with a track
            let gb = bars(&t, g)[0].bounds;
            t.input(Input::PointerMove { x: gb.x + gb.width / 2.0, y: gb.y + gb.height - 4.0 });
            paint(&mut t);
            let name = format!("{name}-hover");
            let picture = t.screenshot_of(&rf_testkit::id("page"));
            golden().check(&name).text("txt", &t.ui.dump_accessibility()).hash(&picture).finish();
        }
    }
}
