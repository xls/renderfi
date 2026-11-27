//! CSS as the web writes it: units, colors, math, shorthands.

use crate::*;
use rf_layout as L;

/// A UI with `css`, a root box and one child per entry of `children`
/// (type, style). Returns the UI, the root and the children.
fn page(css: &str, root_style: &str, children: &[(&str, &str)]) -> (Ui, NodeId, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", root_style).unwrap();
    let kids = children.iter().map(|(ty, style)| ui.add(Some(root), ty, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    (ui, root, kids)
}

fn width(ui: &Ui, n: NodeId) -> f32 {
    ui.layout(n).unwrap().rect.width
}

#[test]
fn font_relative_units() {
    let (mut ui, _, k) = page(
        ".a { width: 2em } .b { font-size: 10px; width: 2rem; height: 3em } .c { font-size: 1.5em; width: 1em } .d { font-size: 120% } .e { width: 4ch; height: 2ex }",
        "font-size: 20px; flex-direction: column; align-items: flex-start",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c"), ("box", "class: d"), ("box", "class: e")],
    );
    ui.update(800.0, 600.0);
    assert_eq!(width(&ui, k[0]), 40.0, "em is the inherited font size");
    assert_eq!(width(&ui, k[1]), 40.0, "rem is the root's font size");
    assert_eq!(ui.layout(k[1]).unwrap().rect.height, 30.0, "em is the node's own font size");
    assert_eq!(ui.layout(k[2]).unwrap().style.text.font_size, 30.0, "an em font size is of the parent's");
    assert_eq!(width(&ui, k[2]), 30.0);
    assert_eq!(ui.layout(k[3]).unwrap().style.text.font_size, 24.0);
    assert_eq!((width(&ui, k[4]), ui.layout(k[4]).unwrap().rect.height), (40.0, 20.0), "ch and ex are half an em");
    // a new root font size reaches every rem
    let root = ui.context().root().unwrap();
    ui.set(root, "font-size", 30).unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(width(&ui, k[1]), 60.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn viewport_units_follow_the_window() {
    let (mut ui, _, k) = page(
        ".a { width: 10vw; height: 10vh } .b { width: 10vmin; height: 10vmax } .c { width: calc(50vw - 2em) }",
        "font-size: 10px; flex-direction: column; align-items: flex-start",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c")],
    );
    ui.update(800.0, 600.0);
    let size = |ui: &Ui, n| (width(ui, n), ui.layout(n).unwrap().rect.height);
    assert_eq!(size(&ui, k[0]), (80.0, 60.0));
    assert_eq!(size(&ui, k[1]), (60.0, 80.0));
    assert_eq!(width(&ui, k[2]), 380.0);
    ui.update(400.0, 1000.0);
    assert_eq!(size(&ui, k[0]), (40.0, 100.0));
    assert_eq!(size(&ui, k[1]), (40.0, 100.0));
    assert_eq!(width(&ui, k[2]), 180.0);
}

#[test]
fn a_resize_without_viewport_units_restyles_only_the_root() {
    let (mut ui, _, _) = page(".a { width: 2em }", "", &[("box", "class: a"), ("box", "class: a")]);
    ui.update(800.0, 600.0);
    assert_eq!(ui.update(700.0, 600.0).styled, 1);
}

#[test]
fn min_max_clamp() {
    let (mut ui, _, k) = page(
        ".a { width: min(100%, 600px) } .b { width: max(50%, 10em) } .c { width: clamp(100px, 50%, 300px) } .d { font-size: clamp(1rem, 2.5vw, 2rem); width: 1em }",
        "font-size: 10px; flex-direction: column; align-items: flex-start",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c"), ("box", "class: d")],
    );
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), 400.0);
    assert_eq!(width(&ui, k[1]), 200.0);
    assert_eq!(width(&ui, k[2]), 200.0);
    assert_eq!(width(&ui, k[3]), 10.0);
    ui.update(1000.0, 300.0);
    assert_eq!(width(&ui, k[0]), 600.0);
    assert_eq!(width(&ui, k[1]), 500.0);
    assert_eq!(width(&ui, k[2]), 300.0);
    assert_eq!(width(&ui, k[3]), 20.0);
    ui.update(100.0, 300.0);
    assert_eq!(width(&ui, k[1]), 100.0);
    assert_eq!(width(&ui, k[2]), 100.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn colors_of_the_web() {
    let (mut ui, _, k) = page(
        ".a { color: navy; background-color: hsl(210, 50%, 40%); border-color: currentColor }
         .b { color: currentColor; background-color: hwb(120 20% 40%); border-color: color-mix(in srgb, red, blue) }
         .c { background-color: transparent; border-color: RebeccaPurple; opacity: 50% }",
        "color: #ff0000",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c")],
    );
    ui.update(400.0, 300.0);
    let style = |n| ui.layout(n).unwrap().style.clone();
    let a = style(k[0]);
    assert_eq!((a.text.color, a.paint.background, a.paint.border_color), (0xFF00_0080, 0xFF33_6699, 0xFF00_0080));
    let b = style(k[1]);
    assert_eq!((b.text.color, b.paint.background, b.paint.border_color), (0xFFFF_0000, 0xFF33_9933, 0xFF80_0080));
    let c = style(k[2]);
    assert_eq!((c.paint.background, c.paint.border_color, c.paint.opacity), (0, 0xFF66_3399, 0.5));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn number_properties_take_lengths() {
    let (mut ui, _, k) = page(
        ".a { font-size: 10px; line-height: 20px; letter-spacing: 0.1em; border-width: 0.2em; border-radius: 1em; gap: 1.5em }
         .b { font-size: 10px; line-height: 150% }",
        "",
        &[("box", "class: a"), ("box", "class: b")],
    );
    ui.update(400.0, 300.0);
    let a = ui.layout(k[0]).unwrap().style.clone();
    assert_eq!(a.text.line_height, 2.0, "a px line height is that many px");
    assert_eq!(a.text.letter_spacing, 1.0);
    assert_eq!((a.paint.border_width, a.paint.border_radius, a.layout.gap.width), (2.0, 10.0, 15.0));
    assert_eq!(ui.layout(k[1]).unwrap().style.text.line_height, 1.5);
    assert!(ui.take_warnings().is_empty());
}

fn rect(ui: &Ui, n: NodeId) -> (f32, f32, f32, f32) {
    let r = ui.layout(n).unwrap().rect;
    (r.x, r.y, r.width, r.height)
}

#[test]
fn box_shorthands_in_a_sheet() {
    let (mut ui, _, k) = page(
        ".a { width: 100px; height: 20px; margin: 0 auto }
         .b { height: 20px; padding: 1em 10% 2px; margin: 5px 10px }
         .c { height: 20px; margin: 4px; margin-left: 30px; padding-inline: 3px 6px; padding-block: 2px }
         .d { position: absolute; inset: 10px 20px 30px 40px }
         .e { height: 20px; margin-block-start: 7px; margin-inline: 11px 13px }",
        "display: block; font-size: 10px",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c"), ("box", "class: d"), ("box", "class: e")],
    );
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, k[0]), (150.0, 0.0, 100.0, 20.0), "auto margins center a block");
    let b = &ui.layout(k[1]).unwrap().style.layout;
    assert_eq!((b.padding.top, b.padding.right, b.padding.bottom, b.padding.left), (L::Dimension::Px(10.0), L::Dimension::Percent(10.0), L::Dimension::Px(2.0), L::Dimension::Percent(10.0)));
    assert_eq!(rect(&ui, k[1]).0, 10.0);
    let c = &ui.layout(k[2]).unwrap().style.layout;
    assert_eq!((c.margin.top, c.margin.left, c.margin.right), (L::Dimension::Px(4.0), L::Dimension::Px(30.0), L::Dimension::Px(4.0)), "a longhand after the shorthand wins for its side");
    assert_eq!((c.padding.left, c.padding.right, c.padding.top), (L::Dimension::Px(3.0), L::Dimension::Px(6.0), L::Dimension::Px(2.0)));
    assert_eq!(rect(&ui, k[3]), (40.0, 10.0, 340.0, 260.0));
    let e = &ui.layout(k[4]).unwrap().style.layout;
    assert_eq!((e.margin.top, e.margin.left, e.margin.right), (L::Dimension::Px(7.0), L::Dimension::Px(11.0), L::Dimension::Px(13.0)));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn shorthand_and_longhand_follow_the_cascade() {
    // the longhand is in the weaker rule: the shorthand of the stronger one wins
    let (mut ui, _, k) = page(
        "box { margin-left: 50px; padding-top: 9px; row-gap: 4px; overflow-x: scroll }
         .a { margin: 5px; padding: 1px; gap: 2px; overflow: hidden }",
        "",
        &[("box", "class: a"), ("box", "")],
    );
    ui.update(400.0, 300.0);
    let a = &ui.layout(k[0]).unwrap().style.layout;
    assert_eq!((a.margin.left, a.padding.top, a.gap.height, a.overflow), (L::Dimension::Px(5.0), L::Dimension::Px(1.0), 2.0, L::Overflow::Hidden));
    let b = &ui.layout(k[1]).unwrap().style.layout;
    assert_eq!((b.margin.left, b.padding.top, b.gap.height, b.gap.width, b.overflow), (L::Dimension::Px(50.0), L::Dimension::Px(9.0), 4.0, 0.0, L::Overflow::Scroll));
}

#[test]
fn flex_grid_and_font_shorthands() {
    let (mut ui, _, k) = page(
        ".a { flex: 1 } .b { flex: 0 0 100px } .c { flex-flow: column wrap; place-items: center; place-content: end space-between; gap: 4px 8px }
         .d { display: grid; grid-template: 20px 30px / 1fr 2fr; place-items: start end }
         .e { grid-area: 2 / 2 / 3 / 3; place-self: center stretch }
         .f { font: italic 700 20px/30px mono; font-weight: 300 }
         .g { --f: 2 0 10px; flex: var(--f); margin: var(--m, 0 auto) }",
        "width: 400px; height: 100px",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c"), ("box", "class: d"), ("box", "class: f"), ("box", "class: g")],
    );
    let cell = ui.add(Some(k[3]), "box", "class: e").unwrap();
    ui.update(400.0, 100.0);
    let style = |n| ui.layout(n).unwrap().style.clone();
    let a = style(k[0]).layout;
    assert_eq!((a.flex_grow, a.flex_shrink, a.flex_basis), (1.0, 1.0, L::Dimension::Percent(0.0)));
    let b = style(k[1]).layout;
    assert_eq!((b.flex_grow, b.flex_shrink, b.flex_basis), (0.0, 0.0, L::Dimension::Px(100.0)));
    let c = style(k[2]).layout;
    assert_eq!(
        (c.flex_direction, c.flex_wrap, c.align_items, c.align_content, c.justify_content),
        (L::FlexDirection::Column, L::FlexWrap::Wrap, L::AlignItems::Center, L::AlignContent::FlexEnd, L::JustifyContent::SpaceBetween)
    );
    assert_eq!((c.gap.height, c.gap.width), (4.0, 8.0), "row gap, then column gap");
    let d = style(k[3]).layout;
    assert_eq!((d.grid_template_rows.len(), d.grid_template_columns.len(), d.align_items, d.justify_items), (2, 2, L::AlignItems::FlexStart, L::AlignItems::FlexEnd));
    let e = style(cell).layout;
    assert_eq!((e.grid_row, e.grid_column), (L::parse_placement("2 / 3").unwrap(), L::parse_placement("2 / 3").unwrap()));
    assert_eq!((e.align_self, e.justify_self), (L::AlignSelf::Center, L::AlignSelf::Stretch));
    let f = style(k[4]).text;
    assert_eq!((f.italic, f.bold, f.font_size, f.line_height, f.family), (true, false, 20.0, 1.5, rf_core::style::FontFamily::MONO));
    let g = style(k[5]).layout;
    assert_eq!((g.flex_grow, g.flex_shrink, g.flex_basis, g.margin.left), (2.0, 0.0, L::Dimension::Px(10.0), L::Dimension::Auto), "a shorthand with var() is split when the variable is known");
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn shorthands_in_style_attributes() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "display: block").unwrap();
    let a = ui.add(Some(root), "box", "width: 100px; height: 10px; margin: 0 auto; flex: 2; inset: 1px; font-weight: 600; overflow: hidden scroll").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().rect.x, 150.0);
    let s = ui.layout(a).unwrap().style.clone();
    assert_eq!((s.layout.flex_grow, s.layout.inset.left, s.text.bold, s.layout.overflow), (2.0, L::Dimension::Px(1.0), true, L::Overflow::Scroll));
    // values the property itself holds stay one property, and the last one wins
    ui.set_style(a, "margin-left: 20px; margin: 4 8").unwrap();
    assert_eq!(ui.get(a, "margin").unwrap(), Value::Edges([4.0, 8.0, 4.0, 8.0]));
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().style.layout.margin.left, L::Dimension::Px(8.0));
    assert!(ui.set_style(a, "flex: 1 2 3 4").is_err());
    assert!(ui.set_stylesheet("bad", ".x { flex: 1 2 3 4 }").is_err());
}

#[test]
fn sides_and_gaps_animate() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet("main", ".a { margin-left: 0px; row-gap: 0px; transition: margin-left 1s linear, row-gap 1s linear } .a.on { margin-left: 100px; row-gap: 10px }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let a = ui.add(Some(root), "box", "class: a").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.add_class(a, "on").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    let s = &ui.layout(a).unwrap().style.layout;
    assert_eq!((s.margin.left, s.gap.height), (L::Dimension::Px(50.0), 5.0));
}
