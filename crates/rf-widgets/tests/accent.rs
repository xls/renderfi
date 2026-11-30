//! `accent-color` colors the filled parts of the built-in controls, in
//! every built-in skin; `appearance: none` hides their parts but the label.

use renderfi::{NodeId, Value};
use rf_widgets::skin::{self, Skin};
use rf_widgets::tree::part;

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box style="flex-direction: column; gap: 8; padding: 8; align-items: flex-start">
  <checkbox id="plain" checked>Plain</checkbox>
  <box style="accent-color: #ff0000">
    <checkbox id="check" checked>Red</checkbox>
    <toggle id="toggle" checked>Red</toggle>
    <radio id="radio" checked>Red</radio>
    <slider id="slider" value="0.5" style="width: 100"/>
    <progress id="progress" value="0.5" style="width: 100"/>
  </box>
  <checkbox id="bare" checked style="appearance: none; width: 30; height: 16; background-color: #00ff00">Bare</checkbox>
  <select id="menu" value="3" style="appearance: none; width: 120"><option value="3">March</option></select>
</box>"#;

fn background(t: &Test, node: NodeId) -> u32 {
    t.ui.layout(node).unwrap_or_else(|| panic!("{node:?} has no layout")).style.paint.background
}

/// The first part of the widget, and in it the first part (`depth` levels).
fn inner(t: &Test, id: &str, depth: usize) -> NodeId {
    let mut n = t.by_id(id);
    for _ in 0..depth {
        n = part(&t.ui, n, 0).unwrap();
    }
    n
}

#[test]
fn the_filled_parts_take_the_accent_color() {
    let mut t = Test::open(PAGE);
    for s in [Skin::Default, Skin::Slate, Skin::Harbor] {
        skin::set(&mut t.ui, s).unwrap();
        t.update();
        let plain = background(&t, inner(&t, "plain", 1));
        assert_ne!(plain, 0xFFFF_0000, "{s:?}: auto keeps the skin's accent");
        assert_eq!(background(&t, inner(&t, "check", 1)), 0xFFFF_0000, "{s:?}: check-box");
        assert_eq!(background(&t, inner(&t, "toggle", 1)), 0xFFFF_0000, "{s:?}: toggle-track");
        assert_eq!(background(&t, inner(&t, "radio", 1)), 0xFFFF_0000, "{s:?}: radio-circle");
    }
    skin::set(&mut t.ui, Skin::Default).unwrap();
    t.update();
    // slider-track > slider-fill, and progress-fill
    assert_eq!(background(&t, inner(&t, "slider", 2)), 0xFFFF_0000, "slider-fill");
    assert_eq!(background(&t, inner(&t, "progress", 1)), 0xFFFF_0000, "progress-fill");
    // auto again: the skin's accent
    let plain = background(&t, inner(&t, "plain", 1));
    let holder = t.ui.context().node(t.by_id("check")).unwrap().parent.unwrap();
    t.ui.set(holder, "accent-color", "auto").unwrap();
    t.update();
    assert_eq!(background(&t, inner(&t, "check", 1)), plain);
    // a color from code works too
    t.ui.set(holder, "accent-color", "rgb(0 0 255)").unwrap();
    t.update();
    assert_eq!(background(&t, inner(&t, "check", 1)), 0xFF00_00FF);
}

#[test]
fn appearance_none_leaves_the_drawing_to_the_node() {
    let mut t = Test::open(PAGE);
    t.update();
    let bare = t.by_id("bare");
    let look = part(&t.ui, bare, 0).unwrap();
    let label = part(&t.ui, bare, 1).unwrap();
    assert!(t.ui.layout(look).is_none_or(|l| l.rect.width == 0.0), "the box is not drawn");
    assert!(t.ui.layout(label).is_some_and(|l| l.rect.width > 0.0), "the label stays");
    assert_eq!(background(&t, bare), 0xFF00_FF00);
    // auto brings the parts back
    t.ui.set(bare, "appearance", "auto").unwrap();
    t.update();
    assert!(t.ui.layout(look).is_some_and(|l| l.rect.width > 0.0));
    assert_eq!(t.ui.get(bare, "appearance"), Ok(Value::Atom(renderfi::atoms::AUTO)));
    // -webkit-appearance is the same, in a sheet
    let plain = t.by_id("plain");
    let plain_box = part(&t.ui, plain, 0).unwrap();
    assert!(t.ui.layout(plain_box).is_some_and(|l| l.rect.width > 0.0));
    t.ui.set_stylesheet("bare", "#plain { -webkit-appearance: none }").unwrap();
    t.update();
    assert!(t.ui.layout(plain_box).is_none_or(|l| l.rect.width == 0.0));
    assert!(t.ui.take_warnings().is_empty());
}

/// As in browsers: `appearance: none` on a select takes away its arrow but
/// not the chosen option's text (apps draw an arrow of their own).
#[test]
fn appearance_none_keeps_the_text_of_a_select() {
    let mut t = Test::open(PAGE);
    t.update();
    let menu = t.by_id("menu");
    let text = part(&t.ui, menu, 0).unwrap();
    let arrow = part(&t.ui, menu, 1).unwrap();
    assert_eq!(t.ui.get(text, "text"), Ok(Value::from("March")));
    assert!(t.ui.layout(text).is_some_and(|l| l.rect.width > 20.0 && l.rect.height > 5.0), "the text stays");
    assert!(t.ui.layout(arrow).is_none_or(|l| l.rect.width == 0.0), "the arrow goes");
    t.ui.set(menu, "appearance", "auto").unwrap();
    t.update();
    assert!(t.ui.layout(arrow).is_some_and(|l| l.rect.width > 0.0));
}
