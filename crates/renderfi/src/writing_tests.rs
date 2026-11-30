//! Writing modes (`writing-mode`, `text-orientation`) and the logical
//! properties (`inline-size`, `margin-block-start`, `border-inline-end`,
//! `border-start-end-radius`, ...), with the CSS spellings of the web.

use crate::*;

fn load(ui: &mut Ui, markup: &str, size: (f32, f32)) {
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(size.0, size.1);
}

fn ui_with(markup: &str) -> Ui {
    let mut ui = Ui::with_threads(1);
    load(&mut ui, markup, (400.0, 300.0));
    assert!(ui.take_warnings().is_empty());
    ui
}

fn rect(ui: &Ui, id: &str) -> Rect {
    ui.layout(ui.find(id).unwrap()).unwrap().rect
}

fn style(ui: &Ui, id: &str) -> std::sync::Arc<rf_core::style::ComputedStyle> {
    ui.layout(ui.find(id).unwrap()).unwrap().style.clone()
}

/// The markup of a box in writing mode `mode` (and `dir`) with one child
/// styled `child`.
fn one_child(mode: &str, dir: &str, child: &str) -> String {
    format!(
        r#"<box style="display: block; width: 400px; height: 300px">
             <box id="v" style="display: block; overflow: hidden; writing-mode: {mode}; direction: {dir}; width: 300px; height: 200px">
               <box id="c" style="display: block; {child}"/>
             </box>
           </box>"#
    )
}

#[test]
fn inline_size_and_block_size_follow_the_writing_mode() {
    let sizes = "inline-size: 100px; block-size: 40px";
    let ui = ui_with(&one_child("horizontal-tb", "ltr", sizes));
    assert_eq!((rect(&ui, "c").width, rect(&ui, "c").height), (100.0, 40.0));
    for mode in ["vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr"] {
        let ui = ui_with(&one_child(mode, "ltr", sizes));
        assert_eq!((rect(&ui, "c").width, rect(&ui, "c").height), (40.0, 100.0), "{mode}");
    }
    // the minimum and the maximum sizes
    let limits = "inline-size: 500px; max-inline-size: 150px; block-size: 1px; min-block-size: 30px";
    let ui = ui_with(&one_child("horizontal-tb", "ltr", limits));
    assert_eq!((rect(&ui, "c").width, rect(&ui, "c").height), (150.0, 30.0));
    let ui = ui_with(&one_child("vertical-rl", "ltr", limits));
    assert_eq!((rect(&ui, "c").width, rect(&ui, "c").height), (30.0, 150.0));
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "width: 100px; min-inline-size: 120px; height: 90px; max-block-size: 50px"));
    assert_eq!((rect(&ui, "c").width, rect(&ui, "c").height), (120.0, 50.0));
}

#[test]
fn the_block_sides_follow_the_writing_mode() {
    let child = "width: 50px; height: 20px; margin-block-start: 10px; margin-inline-start: 7px";
    // horizontal: the top and the left
    let ui = ui_with(&one_child("horizontal-tb", "ltr", child));
    let (v, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((c.x - v.x, c.y - v.y), (7.0, 10.0));
    // vertical-rl: block start is the right side, inline start the top
    let ui = ui_with(&one_child("vertical-rl", "ltr", child));
    let (v, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((v.x + v.width - (c.x + c.width), c.y - v.y), (10.0, 7.0));
    // vertical-lr: the left side; with rtl the inline start is the bottom
    let ui = ui_with(&one_child("vertical-lr", "rtl", child));
    let (v, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((c.x - v.x, v.y + v.height - (c.y + c.height)), (10.0, 7.0));
    // sideways-lr: the text runs up, so the inline start is the bottom
    let ui = ui_with(&one_child("sideways-lr", "ltr", child));
    let (v, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((c.x - v.x, v.y + v.height - (c.y + c.height)), (10.0, 7.0));
    // the paddings and the insets go the same way
    let ui = ui_with(&one_child("vertical-rl", "ltr", "padding-block: 3px 4px; padding-inline-end: 6px"));
    let p = style(&ui, "c").layout.padding;
    assert_eq!(p, rf_layout::Edges { top: rf_layout::Dimension::Px(0.0), right: rf_layout::Dimension::Px(3.0), bottom: rf_layout::Dimension::Px(6.0), left: rf_layout::Dimension::Px(4.0) });
    let ui = ui_with(&one_child("vertical-lr", "ltr", "position: absolute; inset-block-start: 5px; inset-inline-start: 9px; width: 10px; height: 10px"));
    let (v, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((c.x - v.x, c.y - v.y), (5.0, 9.0));
}

#[test]
fn margin_inline_auto_centers_a_block() {
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "width: 100px; margin-inline: auto"));
    assert_eq!(rect(&ui, "c").x - rect(&ui, "v").x, 100.0);
    // margin-block: auto centers in a flex column
    let ui = ui_with(r#"<box style="flex-direction: column; width: 400px; height: 300px"><box id="c" style="height: 100px; margin-block: auto"/></box>"#);
    assert_eq!(rect(&ui, "c").y, 100.0);
}

#[test]
fn a_logical_value_wins_over_the_physical_one() {
    // (CSS lets the later one win; renderfi does not know the order)
    for decl in ["margin-inline-start: 10px; margin-left: 3px", "margin-left: 3px; margin-inline-start: 10px", "margin: 3px; margin-inline-start: 10px"] {
        let ui = ui_with(&one_child("horizontal-tb", "ltr", &format!("width: 10px; height: 10px; {decl}")));
        assert_eq!(rect(&ui, "c").x - rect(&ui, "v").x, 10.0, "{decl}");
    }
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "inline-size: 30px; width: 20px; height: 10px"));
    assert_eq!(rect(&ui, "c").width, 30.0);
}

#[test]
fn logical_borders_go_on_the_physical_sides() {
    let side_widths = |ui: &Ui| style(ui, "c").layout.border;
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "border-block-start: 4px solid red; border-inline-end-width: 2px; border-inline-end-style: solid"));
    assert_eq!(side_widths(&ui), rf_layout::Edges { top: 4.0, right: 2.0, bottom: 0.0, left: 0.0 });
    let ui = ui_with(&one_child("horizontal-tb", "rtl", "border-block-start: 4px solid red; border-inline-end: 2px solid blue"));
    assert_eq!(side_widths(&ui), rf_layout::Edges { top: 4.0, right: 0.0, bottom: 0.0, left: 2.0 });
    let ui = ui_with(&one_child("vertical-rl", "ltr", "border-block: 4px solid red; border-inline-start: 1px solid"));
    assert_eq!(side_widths(&ui), rf_layout::Edges { top: 1.0, right: 4.0, bottom: 0.0, left: 4.0 });
    // border-inline-color gives both inline sides a color
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "border: 1px solid black; border-inline-color: red"));
    let sides = style(&ui, "c").paint.border_sides();
    assert_eq!((sides[1].1, sides[3].1, sides[0].1), (0xFFFF0000, 0xFFFF0000, 0xFF000000));
    // the corners: start-end is the top right in horizontal-tb ltr, the
    // bottom right in vertical-rl
    let radius = |ui: &Ui| style(ui, "c").paint.deco.as_ref().map(|d| d.corners.map(|c| c.is_some())).unwrap_or_default();
    let ui = ui_with(&one_child("horizontal-tb", "ltr", "border-start-end-radius: 4px"));
    assert_eq!(radius(&ui), [false, true, false, false]);
    let ui = ui_with(&one_child("vertical-rl", "ltr", "border-start-end-radius: 4px; border-end-start-radius: 2px"));
    assert_eq!(radius(&ui), [true, false, true, false]);
    let ui = ui_with(&one_child("horizontal-tb", "rtl", "border-start-start-radius: 4px; border-end-end-radius: 4px"));
    assert_eq!(radius(&ui), [false, true, false, true]);
}

#[test]
fn vertical_text_runs_down_and_stacks_lines_from_the_right() {
    let ui = ui_with(
        r#"<box style="display: block; width: 400px; height: 300px">
             <text id="t" style="display: block; writing-mode: vertical-rl; height: 120px; font-size: 16px; line-height: 20px">one two three four five six seven</text>
           </box>"#,
    );
    let l = ui.layout(ui.find("t").unwrap()).unwrap();
    let t = l.text.as_ref().unwrap();
    // the lines are as long as the box is high, and there are several
    assert!(t.width <= 120.5, "{}", t.width);
    assert!(t.lines.len() >= 2);
    // the box is as wide as the lines are high together (its block size),
    // at the right of its parent, which it fills
    assert_eq!(l.rect.height, 120.0);
    assert_eq!(l.rect.width, 400.0);
    // a point on the first line (at the right) hits the text
    assert_eq!(ui.hit_test(l.rect.x + l.rect.width - 5.0, l.rect.y + 5.0), ui.find("t"));
}

#[test]
fn a_vertical_box_without_a_height_wraps_at_the_window() {
    let ui = ui_with(
        r#"<box style="display: block; width: 400px">
             <box id="v" style="display: block; writing-mode: vertical-rl">
               <text id="t" style="font-size: 16px; line-height: 20px">one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen</text>
             </box>
           </box>"#,
    );
    // the lines wrap at the 300 px of the window, not at the length of the text
    let v = rect(&ui, "v");
    assert!(v.height <= 300.0, "{v:?}");
    assert!(ui.layout(ui.find("t").unwrap()).unwrap().text.as_ref().unwrap().lines.len() >= 2);
}

#[test]
fn a_flex_row_in_a_vertical_box_runs_down() {
    let ui = ui_with(
        r#"<box style="display: block; width: 400px; height: 300px">
             <box id="v" style="writing-mode: vertical-lr; width: 300px; height: 200px">
               <box id="a" style="inline-size: 30px; block-size: 20px"/>
               <box id="b" style="inline-size: 40px; block-size: 20px"/>
             </box>
           </box>"#,
    );
    let (v, a, b) = (rect(&ui, "v"), rect(&ui, "a"), rect(&ui, "b"));
    assert_eq!((a.x - v.x, a.y - v.y, a.width, a.height), (0.0, 0.0, 20.0, 30.0));
    assert_eq!((b.x - v.x, b.y - v.y), (0.0, 30.0));
}

#[test]
fn writing_mode_changes_lay_out_again() {
    let mut ui = ui_with(&one_child("horizontal-tb", "ltr", "inline-size: 100px; block-size: 40px"));
    assert_eq!(rect(&ui, "c").width, 100.0);
    let v = ui.find("v").unwrap();
    ui.set(v, "writing-mode", "vertical-rl").unwrap();
    ui.update(400.0, 300.0);
    let (vr, c) = (rect(&ui, "v"), rect(&ui, "c"));
    assert_eq!((c.width, c.height), (40.0, 100.0));
    assert_eq!(c.x + c.width, vr.x + vr.width);
    ui.set(v, "writing-mode", "horizontal-tb").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, "c").width, 100.0);
}

#[test]
fn text_orientation_is_read() {
    let ui = ui_with(r#"<box id="c" style="writing-mode: vertical-rl; text-orientation: upright"/>"#);
    let t = style(&ui, "c").text;
    assert_eq!(t.writing_mode(), 1);
    assert_eq!((t.bits & rf_core::style::TextStyle::ORIENTATION) >> rf_core::style::TextStyle::ORIENTATION_SHIFT, 1);
}
