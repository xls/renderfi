//! `--rf-radius` on a node sets the corners of the widgets below it, in
//! every built-in skin, and without it the corners are the skin's own.

use renderfi::NodeId;
use rf_widgets::skin::{self, Skin};
use rf_widgets::tree::part;

mod common;
use common::{Test, WidgetTest};

const PAGE: &str = r#"
<box id="holder" style="flex-direction: column; gap: 8; padding: 8; align-items: flex-start">
  <button id="button">Button</button>
  <input id="input" style="width: 100"/>
  <select id="select" value="3" style="width: 120"><option value="3">March</option></select>
  <checkbox id="check" checked>Check</checkbox>
  <slider id="slider" value="0.5" style="width: 100"/>
  <progress id="progress" value="0.5" style="width: 100"/>
</box>"#;

const NAMES: [&str; 6] = ["button", "input", "select", "check-box", "slider-track", "progress"];

fn radius(t: &Test, node: NodeId) -> f32 {
    t.ui.layout(node).unwrap_or_else(|| panic!("{node:?} has no layout")).style.paint.border_radius
}

/// The corners of a button, an input, a select, a check box, a slider
/// track and a progress bar.
fn corners(t: &Test) -> [f32; 6] {
    let slider = t.by_id("slider");
    let nodes = [t.by_id("button"), t.by_id("input"), t.by_id("select"), part(&t.ui, t.by_id("check"), 0).unwrap(), part(&t.ui, slider, 0).unwrap(), t.by_id("progress")];
    nodes.map(|n| radius(t, n))
}

/// What each skin has today (the default look has 4 as its radius, Slate 8,
/// Harbor and Tokyo 10).
fn today(skin: Skin) -> ([f32; 6], f32) {
    match skin {
        Skin::Default => ([4.0, 4.0, 4.0, 3.0, 2.0, 3.0], 4.0),
        Skin::Slate => ([4.0, 4.0, 4.0, 4.0, 2.0, 1.5], 8.0),
        Skin::Harbor => ([5.0, 3.0, 5.0, 3.5, 2.0, 3.0], 10.0),
        Skin::Tokyo => ([7.0, 7.0, 7.0, 4.0, 2.0, 3.0], 10.0),
        _ => unreachable!(),
    }
}

#[test]
fn the_skins_keep_their_corners_and_follow_the_variable() {
    let mut t = Test::open(PAGE);
    let holder = t.by_id("holder");
    for s in [Skin::Default, Skin::Slate, Skin::Harbor, Skin::Tokyo] {
        skin::set(&mut t.ui, s).unwrap();
        t.ui.set_css_var(holder, "--rf-radius", None).unwrap();
        t.update();
        let (own, base) = today(s);
        assert_eq!(corners(&t), own, "{}: the corners of the skin", s.name());
        // a value with a unit, as a page writes it: the corners scale with it
        t.ui.set_css_var(holder, "--rf-radius", Some("20px")).unwrap();
        t.update();
        let scaled = corners(&t);
        for i in 0..6 {
            assert_eq!(scaled[i], own[i] * 20.0 / base, "{}: {} at 20px", s.name(), NAMES[i]);
        }
        t.ui.set_css_var(holder, "--rf-radius", Some("0px")).unwrap();
        t.update();
        assert_eq!(corners(&t), [0.0; 6], "{}: square at 0px", s.name());
    }
}

#[test]
fn mono_is_square_and_follows_the_variable() {
    let mut t = Test::open(PAGE);
    let holder = t.by_id("holder");
    skin::set(&mut t.ui, Skin::Mono).unwrap();
    t.update();
    assert_eq!(corners(&t), [0.0; 6]);
    t.ui.set_css_var(holder, "--rf-radius", Some("6px")).unwrap();
    t.update();
    let c = corners(&t);
    assert_eq!((c[0], c[1], c[2]), (6.0, 6.0, 6.0), "{c:?}");
}
