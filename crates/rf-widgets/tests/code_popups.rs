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
