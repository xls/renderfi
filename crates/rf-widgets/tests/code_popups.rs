//! The code editor's popups are nodes in the top layer: a completion list
//! of an editor in a small box is drawn whole, outside the box, inside the
//! window. Keys stay with the editor.

mod common;

use common::{Test, WidgetTest};
use renderfi::{Key, NodeId, Rect, Value};
use rf_widgets::code::{self, CompletionItem, CompletionKind, Completions, SignatureHelp};

/// An editor in a small box that cuts what is in it, near the bottom right.
const MARKUP: &str = r#"<box style="width: 800; height: 600; background-color: #101010">
  <box id="frame" style="position: absolute; left: 560; top: 520; width: 200; height: 60; overflow: hidden">
    <code-editor id="ed" style="width: 200; height: 60; font-size: 13"/>
  </box>
</box>"#;

fn open() -> (Test, NodeId) {
    let mut t = Test::open(MARKUP);
    let ed = t.by_id("ed");
    code::set_text(&mut t.ui, ed, "le\n");
    t.update();
    let r = t.rect_of(ed);
    t.click((r.x + 100.0, r.y + 5.0));
    code::set_selections(&mut t.ui, ed, &[(2, 2)]);
    (t, ed)
}

fn list(t: &mut Test, ed: NodeId) {
    let items = ["let", "len", "left", "length", "level", "lexer", "lend", "ledger"].iter().map(|l| CompletionItem::new(*l, CompletionKind::Keyword)).collect();
    code::set_completions(&mut t.ui, ed, Some(Completions { items, start: 0, end: None }));
    t.update();
}

fn popup(t: &Test, ed: NodeId) -> Rect {
    let pops = t.app.overlays_of(ed);
    assert_eq!(pops.len(), 1, "one popup");
    t.ui.screen_rect(pops[0]).unwrap()
}

fn inside(a: Rect, b: Rect) -> bool {
    a.x >= b.x - 0.5 && a.y >= b.y - 0.5 && a.x + a.width <= b.x + b.width + 0.5 && a.y + a.height <= b.y + b.height + 0.5
}

#[test]
fn the_list_is_drawn_whole_outside_the_box() {
    let (mut t, ed) = open();
    let before = t.screenshot();
    list(&mut t, ed);
    let p = popup(&t, ed);
    let frame = t.rect_of(t.by_id("frame"));
    // eight rows do not fit in a 60 px box: the list is above the line, out of the box, in the window
    assert!(p.height > 100.0, "{p:?}");
    assert!(p.y + p.height <= frame.y + 20.0, "above the caret's line: {p:?}");
    assert!(inside(p, Rect::new(0.0, 0.0, 800.0, 600.0)), "in the window: {p:?}");
    assert_eq!(t.ui.select("native-popup-row").unwrap().len(), 8);
    // and it is in the picture: the pixels of the list outside the box changed
    let after = t.screenshot();
    let (mut changed, mut total) = (0, 0);
    for y in p.y as u32 + 2..(p.y + p.height) as u32 - 2 {
        for x in p.x as u32 + 2..(p.x + p.width).min(799.0) as u32 - 2 {
            if y as f32 >= frame.y {
                continue;
            }
            total += 1;
            changed += (before.pixel(x, y) != after.pixel(x, y)) as usize;
        }
    }
    assert!(total > 1000 && changed * 10 > total * 9, "{changed} of {total} pixels of the list changed");
}

#[test]
fn keys_stay_with_the_editor_and_a_click_picks() {
    let (mut t, ed) = open();
    list(&mut t, ed);
    assert_eq!(t.ui.focused(), Some(ed));
    t.key(Key::Down);
    t.update();
    let sel = t.ui.select("native-popup-row.selected").unwrap();
    assert_eq!(t.ui.get(sel[0], "label").unwrap(), Value::from("len"));
    t.key(Key::Enter);
    t.update();
    assert_eq!(code::text(&mut t.ui, ed).unwrap(), "len\n");
    assert!(t.app.overlays_of(ed).is_empty(), "the list closed");
    // a click on a row puts it in; the editor keeps the focus
    code::set_selections(&mut t.ui, ed, &[(3, 3)]);
    list(&mut t, ed);
    let row = t.ui.select("native-popup-row").unwrap().into_iter().find(|&r| t.ui.get(r, "label").unwrap() == Value::from("length")).expect("length is listed");
    let at = t.center_of(row);
    t.click(at);
    t.update();
    assert_eq!(code::text(&mut t.ui, ed).unwrap(), "length\n");
    assert_eq!(t.ui.focused(), Some(ed));
    // Escape closes it
    code::set_selections(&mut t.ui, ed, &[(6, 6)]);
    list(&mut t, ed);
    t.key(Key::Escape);
    t.update();
    assert!(t.app.overlays_of(ed).is_empty());
}

#[test]
fn signature_help_and_losing_the_focus() {
    let (mut t, ed) = open();
    code::set_signature(&mut t.ui, ed, Some(SignatureHelp { label: "len(a: u32, b: u32)".into(), params: vec![(4, 10), (12, 18)], active: 1, doc: String::new() }));
    t.update();
    popup(&t, ed);
    let active = t.ui.select("native-popup.signature native-popup-text.active").unwrap();
    assert_eq!(t.ui.get(active[0], "text").unwrap(), Value::from("b: u32"));
    // the focus goes elsewhere: the popups close
    t.ui.focus(None);
    t.update();
    assert!(t.app.overlays_of(ed).is_empty());
}

#[test]
fn the_parts_reach_the_popup() {
    let (mut t, ed) = open();
    t.ui.set_stylesheet("skin", "code-editor::part(completion) { background-color: #ff0000 }").unwrap();
    list(&mut t, ed);
    let p = t.app.overlays_of(ed)[0];
    assert_eq!(t.computed(&rf_testkit::node(p), "background-color"), Value::Color(0xFFFF_0000));
}

/// A node of the accessibility tree for `node` with `role`, anywhere.
fn has_access(n: &renderfi::AccessNode, node: NodeId, role: &str) -> bool {
    (n.node == node && n.role == role) || n.children.iter().any(|c| has_access(c, node, role))
}

/// An editor with room around it.
const BIG: &str = r#"<box style="width: 800; height: 600"><code-editor id="ed" style="width: 800; height: 600; font-size: 13"/></box>"#;

fn open_big(items: Vec<CompletionItem>) -> (Test, NodeId) {
    let mut t = Test::open(BIG);
    let ed = t.by_id("ed");
    code::set_text(&mut t.ui, ed, "x\n");
    t.update();
    t.click((300.0, 5.0));
    code::set_selections(&mut t.ui, ed, &[(0, 0)]);
    code::set_completions(&mut t.ui, ed, Some(Completions { items, start: 0, end: None }));
    t.update();
    (t, ed)
}

#[test]
fn a_long_list_scrolls_with_a_scroll_bar_and_keeps_its_width() {
    let items: Vec<CompletionItem> = (0..40).map(|i| CompletionItem::new(format!("item{i:02}"), CompletionKind::Variable)).collect();
    let (mut t, ed) = open_big(items);
    let pop = t.app.overlays_of(ed)[0];
    let list = t.ui.select("native-popup-list").unwrap()[0];
    let (pr, lr) = (t.ui.screen_rect(pop).unwrap(), t.ui.screen_rect(list).unwrap());
    // twelve rows in view, the rest scrolls, with a scroll bar
    assert!(lr.height <= 12.0 * 20.0 + 1.0 && lr.height >= 11.0 * 20.0, "{lr:?}");
    let tree = t.ui.accessibility_tree().unwrap();
    assert!(has_access(&tree, list, "scrollbar"), "the list has a scroll bar");
    // the selected row stays in view
    for _ in 0..30 {
        t.key(Key::Down);
    }
    t.update();
    assert!(t.ui.scroll_offset(list).1 > 0.0, "the list scrolled");
    let sel = t.ui.select("native-popup-row.selected").unwrap()[0];
    let sr = t.ui.screen_rect(sel).unwrap();
    assert!(sr.y >= lr.y - 0.5 && sr.y + sr.height <= lr.y + lr.height + 0.5, "{sr:?} in {lr:?}");
    // typing filters the list: the width stays
    t.type_text("item19");
    t.update();
    let now = t.ui.screen_rect(t.app.overlays_of(ed)[0]).unwrap();
    assert_eq!(now.width, pr.width, "the same width while typing");
    assert!(now.height < pr.height, "fewer rows: {now:?} {pr:?} {:?}", code::popups(&mut t.ui, ed).completions);
}

#[test]
fn the_doc_is_a_window_of_its_own_and_the_list_keeps_its_size() {
    let long = format!("cursor: enum, default `auto`\n\nValues: `auto`, `default`\n\n{}", "A **long** doc with `code`. ".repeat(60));
    let items = vec![
        CompletionItem { doc: "short".into(), ..CompletionItem::new("cursor-short", CompletionKind::Property) },
        CompletionItem { doc: long, ..CompletionItem::new("cursor", CompletionKind::Property) },
        CompletionItem::new("no-doc", CompletionKind::Property),
    ];
    let (mut t, ed) = open_big(items);
    let pops = t.app.overlays_of(ed);
    assert_eq!(pops.len(), 2, "the list and the doc beside it");
    let first = t.ui.screen_rect(pops[0]).unwrap();
    t.key(Key::Down);
    t.update();
    let pops = t.app.overlays_of(ed);
    let (list, doc) = (t.ui.screen_rect(pops[0]).unwrap(), t.ui.screen_rect(pops[1]).unwrap());
    assert_eq!((list.width, list.height), (first.width, first.height), "a long doc does not change the list");
    assert!((doc.x - (list.x + list.width)).abs() <= 4.0 && (doc.y - list.y).abs() <= 1.0, "right of the list: {doc:?} {list:?}");
    assert!(doc.height <= 302.0 && doc.width <= 402.0, "its own limits: {doc:?}");
    // rich text: bold and code pieces
    assert!(!t.ui.select("native-popup-details b").unwrap().is_empty());
    assert!(!t.ui.select("native-popup-details code").unwrap().is_empty());
    // an item with no doc: no window
    t.key(Key::Down);
    t.update();
    assert_eq!(t.app.overlays_of(ed).len(), 1);
    // and in the picture: the doc's pixels are right of the list
    t.key(Key::Up);
    t.update();
    let shot = t.screenshot();
    let bg = shot.pixel(790, 590);
    let inside = (0..20).filter(|k| shot.pixel((doc.x + 20.0 + *k as f32) as u32, (doc.y + 20.0) as u32) != bg).count();
    assert!(inside > 0, "the doc window is drawn");
}
