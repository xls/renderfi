//! A fraction of a pixel of overflow does not scroll and shows no bar, as in
//! Chromium (it snaps `scrollHeight` and `clientHeight` to whole pixels).

use crate::*;

const W: f32 = 400.0;
const H: f32 = 600.0;

/// A page whose content is `extra` px higher than the window.
fn page(extra: f32) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let src = format!(r#"<link rel="preset" href="html"><body style="margin: 0"><div id="c" style="height: {}px"></div></body>"#, H + extra);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui.update(W, H);
    (ui, root)
}

/// A 100 x 100 `overflow: auto` box with content `extra` px higher.
fn boxed(extra: f32) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let src = format!(r#"<link rel="preset" href="html"><body style="margin: 0"><div id="s" style="width: 100px; height: 100px; overflow: auto"><div style="height: {}px"></div></div></body>"#, 100.0 + extra);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(W, H);
    ui.update(W, H);
    let s = ui.find("s").unwrap();
    (ui, s)
}

fn bars(ui: &Ui, node: NodeId) -> bool {
    ui.frame.bars(ui.frame.layout(node).unwrap(), ui.scroll_offset(node)).iter().any(Option::is_some)
}

fn range(ui: &mut Ui, node: NodeId) -> f32 {
    ui.scroll_to(node, ScrollOptions { y: Some(1000.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(W, H);
    ui.scroll_offset(node).1
}

#[test]
fn a_page_with_a_fraction_of_overflow_does_not_scroll() {
    for extra in [0.3, 0.4] {
        let (mut ui, root) = page(extra);
        assert_eq!(ui.frame.max_scroll(root), (0.0, 0.0), "{extra} px");
        assert_eq!(range(&mut ui, root), 0.0);
        assert!(!bars(&ui, root), "no bar for {extra} px");
    }
    let (mut ui, root) = page(1.0);
    assert_eq!(range(&mut ui, root), 1.0, "1 px scrolls");
    assert!(bars(&ui, root));
    let (mut ui, root) = page(40.0);
    assert_eq!(range(&mut ui, root), 40.0);
}

#[test]
fn a_box_with_a_fraction_of_overflow_does_not_scroll() {
    let (mut ui, s) = boxed(0.3);
    assert_eq!(range(&mut ui, s), 0.0);
    assert!(!bars(&ui, s), "no bar for 0.3 px");
    let (mut ui, s) = boxed(1.0);
    assert_eq!(range(&mut ui, s), 1.0);
    assert!(bars(&ui, s), "a bar for 1 px");
}

#[test]
fn a_fraction_of_overflow_sideways_does_not_scroll_either() {
    let mut ui = Ui::with_threads(1);
    let src = r#"<link rel="preset" href="html"><body style="margin: 0"><div id="s" style="width: 100px; height: 100px; overflow: auto"><div style="width: 100.3px; height: 10px"></div></div></body>"#;
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(W, H);
    ui.update(W, H);
    let s = ui.find("s").unwrap();
    assert_eq!(ui.frame.max_scroll(s), (0.0, 0.0));
    assert!(!bars(&ui, s));
}
