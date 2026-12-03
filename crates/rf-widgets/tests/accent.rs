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

/// The theme variables of the widgets are `--rf-*` (gap 562). A page's own
/// variables with the common names (`--accent` as a color, as an RGB triple
/// for `rgb(var(--accent))`, as a number) do not reach the widgets: their
/// look stays and nothing warns. Browsers draw their controls the same way.
#[test]
fn page_variables_with_common_names_leave_the_widgets_alone() {
    let mut t = Test::open(PAGE);
    let parts = |t: &Test| ["plain", "check", "toggle", "radio"].map(|id| background(t, inner(t, id, 1)));
    let names = ["--accent", "--accent-fg", "--bg", "--fg", "--text", "--surface", "--border", "--line", "--panel", "--field", "--button", "--primary", "--radius", "--gap"];
    for s in [Skin::Default, Skin::Harbor, Skin::Slate, Skin::Tokyo, Skin::Mono] {
        skin::set(&mut t.ui, s).unwrap();
        t.ui.set_stylesheet("page", "").unwrap();
        t.update();
        let before = parts(&t);
        for value in ["0 156 171", "#ff0000", "12", "12px"] {
            let css = format!(":root {{ {} }}", names.map(|n| format!("{n}: {value};")).join(" "));
            t.ui.set_stylesheet("page", &css).unwrap();
            t.update();
            assert_eq!(parts(&t), before, "{s:?}, {value}");
            assert_eq!(t.ui.take_warnings(), Vec::<String>::new(), "{s:?}, {value}");
        }
    }
}

/// An app themes the widgets with the `--rf-*` variables; `accent-color`
/// (CSS) wins over the skin's accent, as in browsers.
#[test]
fn the_rf_variables_theme_the_widgets() {
    let mut t = Test::open(PAGE);
    t.ui.set_stylesheet("page", ":root { --rf-accent: #00ff00 }").unwrap();
    t.update();
    assert_eq!(background(&t, inner(&t, "plain", 1)), 0xFF00_FF00, "--rf-accent");
    assert_eq!(background(&t, inner(&t, "check", 1)), 0xFFFF_0000, "accent-color wins");
    assert!(t.ui.take_warnings().is_empty());
}

/// A `--rf-accent` that is no color: invalid at computed-value time, with
/// no warning, and the filled parts keep the default accent.
#[test]
fn a_theme_variable_that_is_no_color_keeps_the_default_look() {
    let mut t = Test::open(PAGE);
    t.update();
    let plain = background(&t, inner(&t, "plain", 1));
    for value in ["0 156 171", "12", "nocolor"] {
        t.ui.set_stylesheet("page", &format!(":root {{ --rf-accent: {value} }}")).unwrap();
        t.update();
        assert_eq!(background(&t, inner(&t, "plain", 1)), plain, "{value}");
        assert_eq!(background(&t, inner(&t, "check", 1)), 0xFFFF_0000, "{value}: accent-color still wins");
        assert_eq!(t.ui.take_warnings(), Vec::<String>::new(), "{value}");
    }
}

/// A value that var() gives and that its property cannot hold is invalid
/// at computed-value time: the property is unset (here the initial
/// transparent background, the inherited color), with no warning.
#[test]
fn an_invalid_value_from_var_unsets_the_property_quietly() {
    let mut t = Test::open(
        r#"<box id="outer" style="color: #00ff00"><box id="b" class="b"/><text id="t" class="t">a</text></box>"#,
    );
    t.ui.set_stylesheet("page", ":root { --x: 0 156 171 } .b { background-color: var(--x); border-color: var(--x) } .t { color: var(--x) }").unwrap();
    t.update();
    assert_eq!(background(&t, t.by_id("b")), 0, "background-color: initial");
    assert_eq!(t.ui.layout(t.by_id("t")).unwrap().style.text.color, 0xFF00_FF00, "color: inherited");
    assert_eq!(t.ui.take_warnings(), Vec::<String>::new());
}

/// The checkbox, radio and range of the HTML preset take `accent-color`,
/// as in browsers.
#[test]
fn html_controls_take_the_accent_color() {
    let mut t = Test::open(
        r#"<link rel="preset" href="html">
<div>
  <div style="accent-color: #ff0000">
    <input id="c" type="checkbox" checked>
    <input id="r" type="radio" checked>
    <input id="s" type="range" value="50">
  </div>
  <input id="plain" type="checkbox" checked>
</div>"#,
    );
    t.update();
    assert_eq!(background(&t, inner(&t, "c", 1)), 0xFFFF_0000, "checkbox");
    assert_eq!(background(&t, inner(&t, "r", 1)), 0xFFFF_0000, "radio");
    assert_eq!(background(&t, inner(&t, "s", 2)), 0xFFFF_0000, "range: the fill");
    assert_ne!(background(&t, inner(&t, "plain", 1)), 0xFFFF_0000, "auto: the skin's accent");
    assert!(t.ui.take_warnings().is_empty());
}
