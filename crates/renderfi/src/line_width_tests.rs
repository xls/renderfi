//! The widths of borders, outlines and column rules are whole device
//! pixels, as in browsers: a width between 0 and one device pixel is one
//! device pixel, a larger width is rounded down. The layout and the paint
//! use the same width. The numbers are Chromium's.

use crate::*;
use rf_render::Cmd;

/// litty's probe (half-px-border.rfml): a flex div with 9px of padding
/// and a border of 0.5px or 1.5px. Chromium at device pixel ratio 1: both
/// 100x20 (the borders are 1px); at ratio 2: 19 and 21.
const PROBE: &str = r#"<link rel="preset" href="html"><html><body style="margin: 0">
<div id="b" style="width: 100px; padding: 9px 12px; border: 0.5px solid red; box-sizing: border-box; display: flex"></div>
<div id="c" style="width: 100px; padding: 9px 12px; border: 1.5px solid red; box-sizing: border-box; display: flex"></div>
</body></html>"#;

fn load(src: &str, scale: f32) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_pixel_scale(scale);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    ui
}

fn rect(ui: &Ui, id: &str) -> (f32, f32, f32, f32) {
    let r = ui.layout(ui.find(id).unwrap_or_else(|| panic!("no #{id}"))).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

fn border(ui: &Ui, id: &str) -> [f32; 4] {
    let b = ui.layout(ui.find(id).unwrap()).unwrap().style.layout.border;
    [b.top, b.right, b.bottom, b.left]
}

/// The widths of the borders the display list draws, in order.
fn drawn_widths(ui: &mut Ui) -> Vec<f32> {
    let list = ui.display_list().flatten();
    list.cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::Border { width, .. } => Some(*width),
            Cmd::StyledBox(b) => Some(b.border[0].width),
            _ => None,
        })
        .collect()
}

#[test]
fn a_half_px_border_is_one_device_pixel() {
    let mut ui = load(PROBE, 1.0);
    assert_eq!(rect(&ui, "b"), (0.0, 0.0, 100.0, 20.0));
    assert_eq!(rect(&ui, "c"), (0.0, 20.0, 100.0, 20.0));
    assert_eq!(border(&ui, "b"), [1.0; 4]);
    assert_eq!(border(&ui, "c"), [1.0; 4]);
    assert_eq!(drawn_widths(&mut ui), [1.0, 1.0]);
    // at device pixel ratio 2, 0.5px is one device pixel and 1.5px three
    let mut ui = load(PROBE, 2.0);
    assert_eq!(rect(&ui, "b"), (0.0, 0.0, 100.0, 19.0));
    assert_eq!(rect(&ui, "c"), (0.0, 19.0, 100.0, 21.0));
    assert_eq!(border(&ui, "b"), [0.5; 4]);
    assert_eq!(border(&ui, "c"), [1.5; 4]);
    assert_eq!(drawn_widths(&mut ui), [0.5, 1.5]);
    assert!(ui.take_warnings().is_empty());
}

/// The CPU renderer draws the snapped width: one row of red pixels at
/// the top of `#b`, none below it.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
#[test]
fn the_cpu_renderer_draws_one_pixel() {
    let mut ui = load(PROBE, 1.0);
    let mut target = rf_render::Surface::new(200, 60);
    ui.render_into(&mut target, 1.0);
    let red = |y| target.pixel(50, y) & 0x00FF_FFFF == 0xFF_0000 || target.pixel(50, y) & 0x00FF_FFFF == 0x00_00FF;
    assert!(red(0), "{:08x}", target.pixel(50, 0));
    assert!(!red(1), "{:08x}", target.pixel(50, 1));
    assert!(red(19) && red(20), "the bottom of #b, the top of #c");
    assert!(!red(18) && !red(21));
}

/// Each side, the outline and the column rule are snapped; a border
/// with the style `none` or `hidden` has no width (not one pixel).
#[test]
fn sides_outlines_and_rules_snap_and_none_has_no_width() {
    let src = r#"<link rel="preset" href="html"><html><body style="margin: 0">
<div id="sides" style="border-style: solid; border-width: 0.25px 2.7px 0px 1.2px; height: 10px"></div>
<div id="none" style="border: 0.5px none red; padding: 9px"></div>
<div id="hidden" style="border: 3px hidden red; padding: 9px"></div>
<div id="ring" style="outline: 0.5px solid blue; height: 10px"></div>
<div id="cols" style="columns: 2; column-rule: 0.5px solid blue; height: 10px"><div>a</div><div>b</div></div>
</body></html>"#;
    let ui = load(src, 1.0);
    assert_eq!(border(&ui, "sides"), [1.0, 2.0, 0.0, 1.0]);
    assert_eq!(border(&ui, "none"), [0.0; 4]);
    assert_eq!(rect(&ui, "none").3, 18.0);
    assert_eq!(border(&ui, "hidden"), [0.0; 4]);
    assert_eq!(rect(&ui, "hidden").3, 18.0);
    assert_eq!(style_of(&ui, "ring").paint.deco.as_ref().unwrap().outline.width, 1.0);
    assert_eq!(style_of(&ui, "cols").column_rule.as_ref().unwrap().width, 1.0);
    let ui = load(src, 2.0);
    assert_eq!(border(&ui, "sides"), [0.5, 2.5, 0.0, 1.0]);
    assert_eq!(style_of(&ui, "ring").paint.deco.as_ref().unwrap().outline.width, 0.5);
}

fn style_of(ui: &Ui, id: &str) -> rf_core::style::ComputedStyle {
    (*ui.layout(ui.find(id).unwrap()).unwrap().style).clone()
}

/// A new pixel scale styles the lines again: the UI is the same as one
/// made at that scale.
#[test]
fn a_new_pixel_scale_equals_a_full_build() {
    let mut ui = load(PROBE, 1.0);
    for scale in [2.0, 1.5, 1.0, 3.0] {
        ui.set_pixel_scale(scale);
        ui.update(200.0, 200.0);
        let mut full = load(PROBE, scale);
        assert_eq!(ui.dump_tree(), full.dump_tree(), "scale {scale}");
        assert!(ui.display_list().flatten() == full.display_list().flatten(), "scale {scale}: display lists differ");
    }
    // at 1.5, 1px of border is one device pixel: 2/3 px
    ui.set_pixel_scale(1.5);
    ui.update(200.0, 200.0);
    let b = border(&ui, "b")[0];
    assert!((b - 1.0 / 1.5).abs() < 1e-6, "{b}");
}

/// A width that moves in a transition is whole device pixels in every
/// frame (as Chromium draws it).
#[test]
fn a_moving_width_is_snapped() {
    let src = r#"<link rel="preset" href="html"><html><body style="margin: 0">
<style>#t { border: 0.5px solid red; transition: border-width 1s linear } #t.on { border-width: 4.5px }</style>
<div id="t" style="height: 10px"></div>
</body></html>"#;
    let mut ui = load(src, 1.0);
    let t = ui.find("t").unwrap();
    ui.set_class(t, "on", true).unwrap();
    ui.update(200.0, 200.0);
    ui.set_time(0.5);
    ui.update(200.0, 200.0);
    // halfway from 1 to 4: 2.5, drawn as 2
    assert_eq!(border(&ui, "t"), [2.0; 4]);
    ui.set_time(2.0);
    ui.update(200.0, 200.0);
    assert_eq!(border(&ui, "t"), [4.0; 4]);
}
