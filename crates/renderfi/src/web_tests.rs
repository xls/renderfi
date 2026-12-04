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
    // ch: the advance of "0" in the font (Noto Sans: 0.572 em); ex: its
    // x-height (0.536 em)
    let (w, h) = (width(&ui, k[4]), ui.layout(k[4]).unwrap().rect.height);
    assert!((w - 4.0 * 0.572 * 20.0).abs() < 0.01 && (h - 2.0 * 0.536 * 20.0).abs() < 0.01, "{w} x {h}");
    // a new root font size reaches every rem
    let root = ui.context().root().unwrap();
    ui.set(root, "font-size", 30).unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(width(&ui, k[1]), 60.0);
    assert!(ui.take_warnings().is_empty());
}

/// `ch` follows the node's font: a new font family measures it again, and
/// the incremental update gives what a full one gives.
#[test]
fn ch_follows_the_font() {
    let (mut ui, _, k) = page(".w { width: 11ch; height: 1ex }", "font-size: 36px; flex-direction: column; align-items: flex-start", &[("box", "class: w"), ("box", "class: w; font-family: mono")]);
    ui.update(800.0, 600.0);
    let sans = width(&ui, k[0]);
    let mono = width(&ui, k[1]);
    assert!((sans - 11.0 * 0.572 * 36.0).abs() < 0.01, "{sans}");
    assert!(mono != sans && mono > 11.0 * 0.5 * 36.0, "{mono}");
    // the font changes: ch is measured again
    ui.set_style(k[0], "class: w; font-family: mono").unwrap();
    ui.update(800.0, 600.0);
    assert_eq!(width(&ui, k[0]), mono);
    let root = ui.context().root().unwrap();
    ui.set_style(root, "font-size: 36px; flex-direction: column; align-items: flex-start; font-family: mono").unwrap();
    ui.set_style(k[1], "class: w").unwrap();
    ui.update(800.0, 600.0);
    let inc: Vec<_> = k.iter().map(|&n| ui.layout(n).unwrap().rect).collect();
    ui.frame.invalidate();
    ui.update(800.0, 600.0);
    let full: Vec<_> = k.iter().map(|&n| ui.layout(n).unwrap().rect).collect();
    assert_eq!(inc, full);
    assert_eq!(inc[1].width, mono, "an inherited font measures ch too");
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
    let style = |n| (*ui.layout(n).unwrap().style).clone();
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
    assert_eq!((d.grid().rows.len(), d.grid().columns.len(), d.align_items, d.grid().justify_items), (2, 2, L::AlignItems::FlexStart, L::AlignItems::FlexEnd));
    let e = style(cell).layout;
    assert_eq!((e.grid_row, e.grid_column), (L::parse_placement("2 / 3").unwrap(), L::parse_placement("2 / 3").unwrap()));
    assert_eq!((e.align_self, e.justify_self), (L::AlignSelf::Center, L::AlignSelf::Stretch));
    let f = style(k[4]).text;
    assert_eq!((f.italic, f.bold(), f.font_size, f.line_height, f.family), (true, false, 20.0, 1.5, rf_core::style::FontFamily::MONO));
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
    assert_eq!((s.layout.flex_grow, s.layout.inset.left, s.text.bold(), s.layout.overflow), (2.0, L::Dimension::Px(1.0), true, L::Overflow::Scroll));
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

// ---- selectors ------------------------------------------------------------------

/// A page whose children are all `box`es with these classes.
fn boxes(css: &str, classes: &[&str]) -> (Ui, NodeId, Vec<NodeId>) {
    let styles: Vec<String> = classes.iter().map(|c| format!("class: {c}")).collect();
    let kids: Vec<(&str, &str)> = styles.iter().map(|s| ("box", s.as_str())).collect();
    let (mut ui, root, k) = page(css, "flex-direction: column; align-items: flex-start; width: 400px; height: 300px; min-height: 0", &kids);
    ui.update(400.0, 300.0);
    (ui, root, k)
}

#[test]
fn sibling_selectors_follow_changes() {
    let (mut ui, root, k) = boxes(".a + .b { width: 50px } .a ~ .c { width: 70px } .b:hover + .c { height: 33px } box { height: 10px }", &["x", "b", "c", "c"]);
    assert_eq!((width(&ui, k[1]), width(&ui, k[2])), (0.0, 0.0));
    ui.add_class(k[0], "a").unwrap();
    // the changed node and the three after it
    assert_eq!(ui.update(400.0, 300.0).styled, 4);
    assert_eq!((width(&ui, k[1]), width(&ui, k[2]), width(&ui, k[3])), (50.0, 70.0, 70.0));
    // a state left of `+`
    ui.input(Input::PointerMove { x: 5.0, y: 15.0 });
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(k[2]).unwrap().rect.height, 33.0);
    ui.input(Input::PointerLeave);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(k[2]).unwrap().rect.height, 10.0);
    ui.remove_class(k[0], "a").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, k[1]), width(&ui, k[2])), (0.0, 0.0));
    // a new node in between
    ui.add_class(k[0], "a").unwrap();
    let mid = ui.context_mut().create("box").unwrap();
    ui.insert_child(root, 1, mid).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, k[1]), width(&ui, k[2])), (0.0, 70.0), "+ needs the very next node, ~ does not");
}

#[test]
fn structural_selectors_follow_the_tree() {
    let (mut ui, root, k) = boxes(
        "box { height: 10px } box:nth-child(2) { width: 20px } box:nth-last-child(1) { width: 30px } box:nth-child(odd):not(:last-child) { width: 5px }
         box:empty { min-height: 14px } box:only-child { width: 44px } box:nth-child(1 of .m) { width: 61px }",
        &["x", "x", "x", "x"],
    );
    let widths = |ui: &Ui, k: &[NodeId]| k.iter().map(|&n| width(ui, n)).collect::<Vec<_>>();
    assert_eq!(widths(&ui, &k), [5.0, 20.0, 5.0, 30.0]);
    let first = ui.context_mut().create("box").unwrap();
    ui.insert_child(root, 0, first).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(widths(&ui, &k), [20.0, 5.0, 0.0, 30.0]);
    ui.destroy(k[3]).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(widths(&ui, &k[..3]), [20.0, 5.0, 30.0]);
    // :nth-child(of S): a class change of one node moves the count for all
    ui.add_class(k[2], "m").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[2]), 61.0);
    ui.add_class(k[0], "m").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, k[0]), width(&ui, k[2])), (61.0, 30.0));
    // :empty and :only-child
    assert_eq!(ui.layout(k[1]).unwrap().rect.height, 14.0);
    let inner = ui.add(Some(k[1]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((ui.layout(k[1]).unwrap().rect.height, ui.layout(inner).unwrap().rect.height), (10.0, 14.0), "the child is the empty one now");
    let wanted = |ui: &Ui| ui.layout(inner).unwrap().style.layout.size.width;
    assert_eq!(wanted(&ui), L::Dimension::Px(44.0));
    ui.add(Some(k[1]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(wanted(&ui), L::Dimension::Px(44.0));
}

#[test]
fn has_follows_changes_below_and_beside() {
    let (mut ui, _, k) = boxes(
        "box { height: 10px } .card:has(.on) { width: 80px } .card:has(> text:hover) { height: 40px } .head:has(+ .body) { width: 25px } .card:has(.on) + .after { width: 66px }",
        &["card", "after", "head", "x"],
    );
    let wrap = ui.add(Some(k[0]), "box", "").unwrap();
    let leaf = ui.add(Some(wrap), "box", "").unwrap();
    let label = ui.add_text(k[0], "hover me", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, k[0]) == 80.0, width(&ui, k[1])), (false, 0.0));
    // a class two levels below the subject
    ui.add_class(leaf, "on").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, k[0]), width(&ui, k[1])), (80.0, 66.0), "the subject and the sibling after it");
    ui.remove_class(leaf, "on").unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(width(&ui, k[0]), 80.0);
    // a node with the class comes and goes
    let on = ui.add(Some(wrap), "box", "class: on").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[0]), 80.0);
    ui.destroy(on).unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(width(&ui, k[0]), 80.0);
    // a state below
    let r = ui.layout(label).unwrap().rect;
    let at = ui.layout(k[0]).unwrap().rect;
    ui.input(Input::PointerMove { x: at.x + r.x + 2.0, y: at.y + r.y + 2.0 });
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(k[0]).unwrap().rect.height, 40.0);
    ui.input(Input::PointerLeave);
    ui.update(400.0, 300.0);
    assert_ne!(ui.layout(k[0]).unwrap().rect.height, 40.0);
    // :has(+ x): the subject is the sibling before the changed node
    assert_eq!(width(&ui, k[2]), 0.0);
    ui.add_class(k[3], "body").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, k[2]), 25.0);
}

#[test]
fn plain_sheets_restyle_only_what_changed() {
    let (mut ui, _, k) = boxes(".a { width: 50px } box:first-child { height: 5px } .a > .b:hover { height: 6px }", &["x", "x", "x", "x"]);
    ui.add_class(k[0], "a").unwrap();
    assert_eq!(ui.update(400.0, 300.0).styled, 1);
    // with :has() in the sheet: the same, when no node above fits the compound with :has()
    let (mut ui, _, k) = boxes(".a { width: 50px } .card:has(.a) { height: 5px }", &["x", "x", "x", "x"]);
    ui.add_class(k[0], "a").unwrap();
    assert_eq!(ui.update(400.0, 300.0).styled, 1);
}

#[test]
fn focus_and_placeholder_states() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "main",
        ".form:focus-within { width: 300px } input { width: 100px } input:focus-visible { width: 120px } input:placeholder-shown { height: 40px }
         .btn { width: 50px; height: 20px } .btn:focus { height: 22px } .btn:focus-visible { width: 77px } input:enabled { min-height: 9px } input:disabled { min-height: 3px }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let form = ui.add(Some(root), "box", "class: form; flex-direction: column; align-items: flex-start").unwrap();
    let input = ui.add(Some(form), "input", "placeholder: Name").unwrap();
    let btn = ui.add(Some(root), "box", "class: btn; focusable: true").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(width(&ui, form), 300.0);
    assert_eq!(ui.layout(input).unwrap().rect.height, 40.0, "empty: the placeholder shows");
    assert_eq!(ui.layout(input).unwrap().style.layout.min_size.height, L::Dimension::Px(9.0));
    ui.focus(Some(input));
    ui.update(400.0, 300.0);
    assert_eq!((width(&ui, form), width(&ui, input)), (300.0, 120.0));
    ui.set(input, "text", "Ada").unwrap();
    ui.update(400.0, 300.0);
    assert_ne!(ui.layout(input).unwrap().rect.height, 40.0);
    ui.set(input, "disabled", true).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(input).unwrap().style.layout.min_size.height, L::Dimension::Px(3.0));
    // a pointer press gives :focus but not :focus-visible; Tab gives both
    let r = ui.layout(btn).unwrap().rect;
    ui.input(Input::PointerDown { x: r.x + 5.0, y: r.y + 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerUp { x: r.x + 5.0, y: r.y + 5.0, button: PointerButton::Primary });
    ui.update(400.0, 300.0);
    assert_ne!(width(&ui, form), 300.0, "the focus left the form");
    assert_eq!((ui.layout(btn).unwrap().rect.height, width(&ui, btn)), (22.0, 50.0));
    // focus from code after a press does not show it either; after a key it does
    ui.focus(None);
    ui.focus(Some(btn));
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, btn), 50.0);
    ui.input(Input::Key { key: Key::Char('x'), pressed: true, mods: Modifiers::default() });
    ui.focus(None);
    ui.focus(Some(btn));
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, btn), 77.0);
}

/// The fill colors of the display list's rectangles, in paint order.
fn fills(ui: &mut Ui) -> Vec<u32> {
    ui.display_list()
        .flatten()
        .cmds
        .iter()
        .filter_map(|c| match c {
            rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(color), .. } => Some(*color),
            _ => None,
        })
        .collect()
}

#[test]
fn z_index_orders_paint_and_hits() {
    // three boxes on the same spot: red, green, blue in tree order
    let (mut ui, _, k) = page(
        "box { position: absolute; left: 0; top: 0; width: 50px; height: 50px }
         .r { background-color: #ff0000 } .g { background-color: #00ff00 } .b { background-color: #0000ff }",
        "width: 200px; height: 200px",
        &[("box", "class: r"), ("box", "class: g"), ("box", "class: b")],
    );
    ui.update(200.0, 200.0);
    assert_eq!(fills(&mut ui), [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF], "tree order without z-index");
    assert_eq!(ui.hit_test(10.0, 10.0), Some(k[2]));
    ui.set_style(k[0], "z-index: 2").unwrap();
    ui.set_style(k[2], "z-index: -1").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(fills(&mut ui), [0xFF00_00FF, 0xFF00_FF00, 0xFFFF_0000], "negative first, positive last");
    assert_eq!(ui.hit_test(10.0, 10.0), Some(k[0]), "the hit test takes the one drawn last");
    // equal numbers keep the tree order; 0 is above nodes without a z-index
    ui.set_style(k[0], "z-index: 0").unwrap();
    ui.set_style(k[2], "z-index: auto").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(fills(&mut ui), [0xFF00_FF00, 0xFF00_00FF, 0xFFFF_0000]);
    ui.set_style(k[0], "z-index: auto").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(fills(&mut ui), [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF], "back to tree order");
}

#[test]
fn z_index_lifts_out_of_the_parent_but_not_out_of_a_stacking_context() {
    // a menu inside the header must show above the main area that comes later
    let (mut ui, _, k) = page(
        ".header { height: 20px } .main { height: 100px; background-color: #00ff00 }
         .menu { position: absolute; left: 0; top: 10px; width: 50px; height: 50px; z-index: 10; background-color: #ff0000 }",
        "display: block; width: 200px",
        &[("box", "class: header"), ("box", "class: main")],
    );
    let menu = ui.add(Some(k[0]), "box", "class: menu").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(fills(&mut ui), [0xFF00_FF00, 0xFFFF_0000]);
    assert_eq!(ui.hit_test(10.0, 40.0), Some(menu));
    // the header clips: the menu is cut at the header, also for hit tests
    ui.set_style(k[0], "overflow: hidden").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.hit_test(10.0, 40.0), Some(k[1]));
    assert_eq!(ui.hit_test(10.0, 15.0), Some(menu));
    ui.set_style(k[0], "overflow: visible").unwrap();
    // a header that is a stacking context (opacity) keeps the menu inside its own layer
    ui.set_style(k[0], "opacity: 0.5").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.hit_test(10.0, 40.0), Some(k[1]), "the main area is drawn after the header and all in it");
    // a z-index on the header lifts the whole header
    ui.set_style(k[0], "z-index: 1").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.hit_test(10.0, 40.0), Some(menu));
}

#[test]
fn fixed_stays_in_the_window() {
    let (mut ui, _, k) = page(
        ".scroller { overflow: scroll; width: 100px; height: 100px; margin: 20px }
         .tall { height: 500px }
         .bar { position: fixed; left: 0; right: 0; bottom: 0; height: 10%; background-color: #ff0000 }
         .corner { position: fixed; top: 5px; right: 5px; width: 10px; height: 10px }",
        "display: block",
        &[("box", "class: scroller")],
    );
    let tall = ui.add(Some(k[0]), "box", "class: tall").unwrap();
    let bar = ui.add(Some(tall), "box", "class: bar").unwrap();
    let corner = ui.add(Some(tall), "box", "class: corner").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, bar), (0.0, 270.0, 400.0, 30.0), "against the window, not the parent");
    assert_eq!(rect(&ui, corner), (385.0, 5.0, 10.0, 10.0));
    assert_eq!(ui.layout(k[0]).unwrap().content_size.1, 500.0, "it adds nothing to what its parent scrolls over");
    // not scrolled, not clipped by the scroller
    ui.set_scroll_offset(k[0], 0.0, 200.0);
    ui.update(400.0, 300.0);
    let r = ui.screen_rect(bar).unwrap();
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 270.0, 400.0, 30.0));
    assert_eq!(ui.hit_test(390.0, 280.0), Some(bar));
    assert!(fills(&mut ui).contains(&0xFFFF_0000));
    // a new window size moves it
    ui.update(200.0, 100.0);
    assert_eq!(rect(&ui, bar), (0.0, 90.0, 200.0, 10.0));
    assert_eq!(rect(&ui, corner), (185.0, 5.0, 10.0, 10.0));
    // a parent that fades takes it along; a parent that is not shown too
    ui.set_style(tall, "display: none").unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.hit_test(150.0, 95.0), ui.context().root());
}

/// A fixed node (and a node in the top layer) with no insets on an axis
/// sits at its static position on that axis, as in CSS: where its parent
/// would put it. With an inset the axis counts from the window.
#[test]
fn fixed_without_insets_sits_at_its_static_position() {
    let (mut ui, _, k) = page(
        ".anchor { margin: 40px 0 0 60px; padding: 5px; width: 100px; height: 30px }
         .pop { position: fixed; margin-top: 30px; width: 50px; height: 20px }
         .left { position: fixed; left: 7px; width: 10px; height: 10px }
         .top { top-layer: true; position: absolute; width: 20px; height: 20px }",
        "display: flex; flex-direction: column",
        &[("box", "class: anchor")],
    );
    let pop = ui.add(Some(k[0]), "box", "class: pop").unwrap();
    let left = ui.add(Some(k[0]), "box", "class: left").unwrap();
    let top = ui.add(Some(k[0]), "box", "class: top").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, pop), (65.0, 75.0, 50.0, 20.0), "the parent's content start, then its margin");
    assert_eq!(rect(&ui, left), (7.0, 45.0, 10.0, 10.0), "x from the window, y at its static place");
    assert_eq!(rect(&ui, top), (65.0, 45.0, 20.0, 20.0), "the top layer too");
    assert_eq!(ui.hit_test(70.0, 80.0), Some(pop));
}

#[test]
fn sticky_stays_in_view() {
    let (mut ui, _, k) = page(
        ".scroller { display: block; overflow: scroll; width: 100px; height: 100px }
         .head { position: sticky; top: 0; height: 20px; background-color: #ff0000 }
         .item { height: 60px } .foot { position: sticky; bottom: 5px; height: 10px }",
        "display: block",
        &[("box", "class: scroller")],
    );
    let first = ui.add(Some(k[0]), "box", "class: item").unwrap();
    let section = ui.add(Some(k[0]), "box", "display: block").unwrap();
    let head = ui.add(Some(section), "box", "class: head").unwrap();
    for _ in 0..3 {
        ui.add(Some(section), "box", "class: item").unwrap();
    }
    let foot = ui.add(Some(k[0]), "box", "class: foot").unwrap();
    for _ in 0..3 {
        ui.add(Some(k[0]), "box", "class: item").unwrap();
    }
    ui.update(300.0, 300.0);
    let y = |ui: &Ui, n| ui.screen_rect(n).unwrap().y;
    assert_eq!(rect(&ui, head).1, 60.0, "in the flow");
    assert_eq!(y(&ui, head), 60.0);
    assert_eq!(y(&ui, foot), 85.0, "a bottom distance holds it up into the view (it is at 260 in the flow)");
    ui.set_scroll_offset(k[0], 0.0, 30.0);
    assert_eq!(y(&ui, head), 30.0, "it scrolls until it is at its top distance");
    ui.set_scroll_offset(k[0], 0.0, 100.0);
    assert_eq!(y(&ui, head), 0.0, "then it stays");
    assert_eq!(ui.hit_test(10.0, 5.0), Some(head));
    assert_eq!(y(&ui, first), -100.0);
    assert!(!ui.update(300.0, 300.0).relayout, "scrolling lays out nothing");
    // it leaves with its parent (the section ends at 260)
    ui.set_scroll_offset(k[0], 0.0, 250.0);
    assert_eq!(y(&ui, head), -10.0);
    assert_eq!(y(&ui, foot), 10.0, "below the view's bottom distance it scrolls as usual");
}

#[test]
fn visibility_keeps_the_box() {
    let (mut ui, _, k) = page(
        ".a { visibility: hidden; height: 30px; background-color: #ff0000 } .b { visibility: visible; width: 20px; height: 10px; background-color: #00ff00 } .c { height: 30px; background-color: #0000ff }",
        "display: block",
        &[("box", "class: a; on-click: x"), ("box", "class: c")],
    );
    let inner = ui.add(Some(k[0]), "box", "").unwrap();
    let shown = ui.add(Some(k[0]), "box", "class: b").unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(rect(&ui, k[1]).1, 30.0, "the hidden node keeps its place");
    assert!(ui.layout(inner).unwrap().style.text.hidden, "inherited");
    assert_eq!(fills(&mut ui), [0xFF00_FF00, 0xFF00_00FF], "not drawn; a visible child is");
    assert_eq!(ui.hit_test(5.0, 25.0), ui.context().root(), "not hit");
    assert_eq!(ui.hit_test(5.0, 5.0), Some(shown));
    ui.set_style(k[0], "visibility: collapse").unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(fills(&mut ui), [0xFF00_FF00, 0xFF00_00FF]);
    ui.set_style(k[0], "visibility: visible").unwrap();
    ui.update(100.0, 100.0);
    assert_eq!(fills(&mut ui), [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF]);
}

#[test]
fn overflow_auto_and_clip() {
    let (mut ui, _, k) = page(
        ".a { overflow: auto; height: 50px } .b { overflow: clip; height: 50px } .c { overflow-y: auto; overflow-x: hidden; height: 50px } .tall { height: 200px }",
        "display: block",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c")],
    );
    for &n in &k {
        ui.add(Some(n), "box", "class: tall").unwrap();
    }
    ui.update(100.0, 300.0);
    let overflow = |n| ui.layout(n).unwrap().style.layout.overflow;
    assert_eq!((overflow(k[0]), overflow(k[1]), overflow(k[2])), (L::Overflow::Scroll, L::Overflow::Hidden, L::Overflow::Scroll));
    assert!(ui.layout(k[1]).unwrap().style.paint.clip);
    // auto scrolls; clip does not
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 40.0 });
    ui.update(100.0, 300.0);
    assert!(ui.scroll_offset(k[0]).1 > 0.0);
    ui.input(Input::PointerMove { x: 10.0, y: 60.0 });
    ui.input(Input::Wheel { dx: 0.0, dy: 40.0 });
    ui.update(100.0, 300.0);
    assert_eq!(ui.scroll_offset(k[1]), (0.0, 0.0));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn baseline_alignment_follows_the_text() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "main",
        ".row { flex-direction: row; align-items: baseline; width: 400px; height: 100px }
         .big { font-size: 30px } .small { font-size: 10px }
         .card { width: 80px; height: 60px; padding-top: 12px; flex-direction: column }
         .end { align-self: flex-end }",
    )
    .unwrap();
    let root = ui.add(None, "box", "class: row").unwrap();
    let big = ui.add_text(root, "Big", "class: big").unwrap();
    let small = ui.add_text(root, "small", "class: small").unwrap();
    let card = ui.add(Some(root), "box", "class: card").unwrap();
    let inside = ui.add_text(card, "in a card", "class: small").unwrap();
    let end = ui.add_text(root, "end", "class: small end").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0);
    // the first baselines are on one line (the card's is that of its text)
    let baseline = |ui: &Ui, n: NodeId| {
        let l = ui.layout(n).unwrap();
        l.content.y + l.text.as_ref().unwrap().lines[0].baseline
    };
    let line = baseline(&ui, big);
    assert_eq!(ui.layout(big).unwrap().rect.y, 0.0, "the tallest text is at the top");
    assert!((baseline(&ui, small) - line).abs() < 0.01 && (baseline(&ui, inside) - line).abs() < 0.01, "{line} {} {}", baseline(&ui, small), baseline(&ui, inside));
    assert!(ui.layout(small).unwrap().rect.y > 5.0);
    let r = ui.layout(end).unwrap().rect;
    assert_eq!(r.y + r.height, 100.0, "align-self wins");
    // the text inside the card of a fixed size gets bigger: the card moves up
    let before = ui.layout(card).unwrap().rect.y;
    ui.set_style(inside, "font-size: 40px").unwrap();
    ui.update(400.0, 100.0);
    assert!(ui.layout(card).unwrap().rect.y < before, "a new baseline inside a fixed box reaches the row");
    assert!((baseline(&ui, small) - baseline(&ui, inside)).abs() < 0.01);
    assert_eq!(ui.layout(card).unwrap().rect.y, 0.0);
}

#[test]
fn order_wrap_reverse_aspect_ratio_and_box_sizing() {
    let (mut ui, _, k) = page(
        ".a { width: 50px; height: 10px; order: 2 } .b { width: 60px; height: 10px } .c { width: 70px; height: 10px; order: -1 }
         .ratio { width: 80px; aspect-ratio: 16 / 9; align-self: flex-start }
         .cb { box-sizing: content-box; width: 100px; height: 20px; padding: 10px; border-width: 1; align-self: flex-start }",
        "width: 500px; height: 200px; align-items: flex-start",
        &[("box", "class: a"), ("box", "class: b"), ("box", "class: c"), ("box", "class: ratio"), ("box", "class: cb")],
    );
    ui.update(500.0, 200.0);
    assert_eq!((rect(&ui, k[2]).0, rect(&ui, k[1]).0, rect(&ui, k[0]).0), (0.0, 70.0, 332.0), "c (-1), b, the two others (0), a (2)");
    assert_eq!(rect(&ui, k[3]), (130.0, 0.0, 80.0, 45.0));
    assert_eq!(rect(&ui, k[4]), (210.0, 0.0, 122.0, 42.0));
    // the hit test and the tree stay in tree order; wrap-reverse puts the first line at the bottom
    let root = ui.context().root().unwrap();
    ui.set_style(root, "flex-wrap: wrap-reverse; width: 150px; align-content: flex-start").unwrap();
    ui.update(500.0, 200.0);
    assert_eq!(rect(&ui, k[2]).1, 190.0, "{:?}", rect(&ui, k[2]));
    assert!(rect(&ui, k[0]).1 < 100.0);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn sizes_from_the_content() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".min { width: min-content } .max { width: max-content } .fit { width: fit-content; padding: 0 5px } .col { flex-direction: column; width: 100px }").unwrap();
    let root = ui.add(None, "box", "class: col").unwrap();
    let text = "several words in a narrow column";
    let min = ui.add_text(root, text, "class: min").unwrap();
    let max = ui.add_text(root, text, "class: max").unwrap();
    let fit = ui.add(Some(root), "box", "class: fit").unwrap();
    let short = ui.add_text(fit, "hi", "").unwrap();
    let plain = ui.add_text(root, text, "").unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 400.0);
    let w = |ui: &Ui, n| ui.layout(n).unwrap().rect.width;
    assert_eq!(w(&ui, plain), 100.0, "an auto width is stretched");
    assert!(w(&ui, min) < 60.0 && w(&ui, min) > 20.0, "the longest word: {}", w(&ui, min));
    assert!(w(&ui, max) > 150.0, "one line: {}", w(&ui, max));
    assert_eq!(w(&ui, fit), w(&ui, short) + 10.0, "as wide as its content");
    // more text: the box with a content width grows (it is no relayout boundary)
    ui.set(short, "text", "hi there").unwrap();
    ui.update(100.0, 400.0);
    assert_eq!(w(&ui, fit), w(&ui, short) + 10.0);
    assert!(w(&ui, fit) > 40.0);
    assert_eq!(rf_core::Length::parse("Fit-Content").unwrap().to_string(), "fit-content");
    let warnings = ui.take_warnings();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The solid rects of `color` in the display list.
fn rects_of(ui: &mut Ui, color: u32) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for cmd in &ui.display_list().flatten().cmds {
        if let rf_render::Cmd::Rect { rect, fill: rf_render::Fill::Solid(c), .. } = cmd
            && *c == color
        {
            out.push((rect.x, rect.y, rect.width, rect.height));
        }
    }
    out
}

#[test]
fn columns_from_count_and_width() {
    let (mut ui, root, _) = page(
        ".cols { display: block; columns: 3; column-gap: 10px } .cols box { height: 10px }
         .wide { display: block; column-width: 100px; column-gap: 10px } .wide box { height: 10px }",
        "display: block",
        &[("box", "class: cols"), ("box", "class: wide")],
    );
    let kids = ui.context().node(root).unwrap().children.clone();
    let mut cells = Vec::new();
    for &k in &kids {
        cells.push((0..6).map(|_| ui.add(Some(k), "box", "").unwrap()).collect::<Vec<_>>());
    }
    ui.update(320.0, 300.0);
    // three balanced columns of 100, two children each
    for (i, &c) in cells[0].iter().enumerate() {
        assert_eq!(rect(&ui, c), ((i / 2) as f32 * 110.0, (i % 2) as f32 * 10.0, 100.0, 10.0));
    }
    assert_eq!(ui.layout(kids[0]).unwrap().rect.height, 20.0);
    // as many columns of at least 100 as fit: three at 320, two at 300, one at 150
    assert_eq!(rect(&ui, cells[1][2]), (110.0, 20.0, 100.0, 10.0));
    ui.update(300.0, 300.0);
    assert_eq!(rect(&ui, cells[1][3]), (155.0, 20.0, 145.0, 10.0));
    ui.update(150.0, 300.0);
    assert_eq!(rect(&ui, cells[1][5]), (0.0, ui.layout(kids[1]).unwrap().rect.y + 50.0, 150.0, 10.0));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn paragraphs_flow_from_column_to_column() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".cols { display: block; column-count: 2; font-size: 10px } text { margin: 6px 0 } .title { column-span: all }").unwrap();
    let root = ui.add(None, "box", "class: cols").unwrap();
    let words = "a line of words that wraps in a narrow column of text";
    let p: Vec<NodeId> = (0..4).map(|_| ui.add_text(root, words, "").unwrap()).collect();
    let title = ui.add_text(root, "Title", "class: title").unwrap();
    let after = ui.add_text(root, words, "").unwrap();
    ui.set_root(root).unwrap();
    ui.update(210.0, 400.0);
    // `column-gap: normal` is 1em between columns: two columns of 100
    let r = |n| ui.layout(n).unwrap().rect;
    let h = r(p[0]).height;
    assert!(h > 20.0, "the text wraps to its column ({h})");
    assert_eq!((r(p[0]).x, r(p[0]).y, r(p[0]).width), (0.0, 0.0, 100.0));
    assert_eq!((r(p[1]).x, r(p[1]).y), (0.0, h + 6.0), "margins collapse inside a column");
    assert_eq!((r(p[2]).x, r(p[2]).y), (110.0, 0.0), "the third paragraph starts the second column");
    assert_eq!((r(p[3]).x, r(p[3]).y), (110.0, h + 6.0));
    // the title takes the whole width, and the columns start again below it
    let row = 2.0 * h + 6.0;
    assert_eq!((r(title).x, r(title).y, r(title).width), (0.0, row + 6.0, 210.0));
    assert_eq!((r(after).x, r(after).y), (0.0, row + 6.0 + r(title).height + 6.0));
    // a change in one paragraph balances the row again: three short
    // paragraphs fit beside the long one
    for &n in &p[..3] {
        ui.set(n, "text", "short").unwrap();
    }
    ui.update(210.0, 400.0);
    let short = ui.layout(p[0]).unwrap().rect.height;
    assert!(short < h);
    assert_eq!(ui.layout(p[1]).unwrap().rect.y, short + 6.0);
    assert_eq!((ui.layout(p[2]).unwrap().rect.x, ui.layout(p[2]).unwrap().rect.y), (0.0, 2.0 * (short + 6.0)), "the third paragraph moved to the first column");
    assert_eq!((ui.layout(p[3]).unwrap().rect.x, ui.layout(p[3]).unwrap().rect.y), (110.0, 0.0));
}

#[test]
fn one_long_text_flows_across_columns() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".cols { display: block; column-count: 3; column-gap: 10px; font-size: 10px } .whole { break-inside: avoid }").unwrap();
    let top = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let root = ui.add(Some(top), "box", "class: cols; width: 320px").unwrap();
    let words = "a line of words that wraps in a narrow column of text, ".repeat(6);
    let text = ui.add_text(root, &words, "").unwrap();
    ui.set_root(top).unwrap();
    ui.update(320.0, 400.0);
    let l = ui.layout(text).unwrap();
    let tl = l.text.clone().unwrap();
    assert_eq!((l.rect.x, l.rect.y, l.rect.width), (0.0, 0.0, 100.0));
    assert_eq!(tl.pieces.len(), 2, "three columns: two pieces after the first");
    let line_h = tl.lines[0].height;
    let first = tl.pieces[0].line;
    // the box is the first piece; the others start at the top of their column
    assert!((l.rect.height - first as f32 * line_h).abs() < 1.0, "{} for {first} lines", l.rect.height);
    assert_eq!(tl.lines[first].top, 0.0);
    assert!(tl.lines[first].x >= 110.0 && tl.lines[tl.pieces[1].line].x >= 220.0);
    let g = &tl.glyphs[tl.lines[first].glyph_start];
    assert!(g.x >= 110.0 && g.y < line_h, "the glyphs move with their line");
    // the box with columns is as tall as the tallest column
    let col_h = ui.layout(root).unwrap().rect.height;
    assert!(col_h < tl.height / 2.5, "{col_h} for a text of {}", tl.height);
    // a click in the second column hits the text, at the right place
    assert_eq!(ui.hit_test(150.0, 5.0), Some(text));
    let at = tl.hit_test(112.0, 2.0);
    assert_eq!(at, tl.lines[first].start, "the first character of the second column");
    assert_eq!(tl.caret(at).0, tl.lines[first].x);
    // break-inside: avoid keeps it whole, in the first column
    ui.set(text, "class", "whole").unwrap();
    ui.update(320.0, 400.0);
    let l = ui.layout(text).unwrap();
    assert!(l.text.as_ref().unwrap().pieces.is_empty());
    assert!(l.rect.height > col_h * 2.0);
    assert_eq!(ui.hit_test(150.0, 5.0), Some(root));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn a_set_height_makes_more_columns_to_the_side() {
    let (mut ui, root, k) = page(
        ".cols { display: block; columns: 2; column-gap: 0; width: 200px; height: 25px; overflow: auto } .cols box { height: 10px }",
        "display: block",
        &[("box", "class: cols")],
    );
    let _ = root;
    let cells: Vec<NodeId> = (0..7).map(|_| ui.add(Some(k[0]), "box", "").unwrap()).collect();
    ui.update(400.0, 300.0);
    // two children per column: four columns, two of them past the right edge
    assert_eq!(rect(&ui, cells[3]), (100.0, 10.0, 100.0, 10.0));
    assert_eq!(rect(&ui, cells[6]), (300.0, 0.0, 100.0, 10.0));
    assert_eq!(ui.frame.max_scroll(k[0]).0, 200.0, "the columns that do not fit can be scrolled to");
}

/// `break-before: column` and `break-after: column` start a new column;
/// `break-before: avoid` keeps a child with the one before it. Dashed,
/// dotted and double rules are drawn as such.
#[test]
fn column_breaks_and_rule_styles() {
    const RED: u32 = 0xFFFF_0000;
    let (mut ui, _, k) = page(
        ".cols { display: block; columns: 3; column-gap: 20px; column-rule: 2px dashed red; width: 340px } .cols box { height: 30px }
         .new { break-before: column } .end { break-after: column }
         .fill { display: block; columns: 2; column-fill: auto; height: 60px; width: 200px; column-gap: 0; column-rule: 6px double blue } .fill box { height: 30px } .keep { break-before: avoid }",
        "display: block",
        &[("box", "class: cols"), ("box", "class: fill")],
    );
    let a: Vec<NodeId> = ["", "class: new", "", "class: end", "", ""].iter().map(|s| ui.add(Some(k[0]), "box", s).unwrap()).collect();
    ui.update(400.0, 300.0);
    let at = |ui: &Ui, n: NodeId| (rect(ui, n).0, rect(ui, n).1);
    assert_eq!(a.iter().map(|&n| at(&ui, n)).collect::<Vec<_>>(), [(0.0, 0.0), (120.0, 0.0), (120.0, 30.0), (120.0, 60.0), (240.0, 0.0), (240.0, 30.0)]);
    // dashes 6 long with gaps of about 4, down the 90 px of the row
    let dashes = rects_of(&mut ui, RED);
    assert!(dashes.len() >= 2 * 8 && dashes.iter().all(|d| d.2 == 2.0 && d.3 == 6.0), "{dashes:?}");
    // column-fill: auto with 60 px: a, b | c; with `break-before: avoid` on c: a | b, c
    let b: Vec<NodeId> = ["", "", "class: keep"].iter().map(|s| ui.add(Some(k[1]), "box", s).unwrap()).collect();
    ui.update(400.0, 300.0);
    let x0 = rect(&ui, k[1]).0;
    assert_eq!(b.iter().map(|&n| at(&ui, n)).collect::<Vec<_>>(), [(x0, 0.0), (x0 + 100.0, 0.0), (x0 + 100.0, 30.0)].map(|(x, y)| (x, y + rect(&ui, k[1]).1)));
    // a double rule: two lines of 2 px
    let blue = rects_of(&mut ui, 0xFF00_00FF);
    assert_eq!(blue.iter().map(|r| r.2).collect::<Vec<_>>(), [2.0, 2.0]);
}

#[test]
fn column_rules_are_drawn_between_columns_with_content() {
    const RED: u32 = 0xFFFF_0000;
    let (mut ui, _, k) = page(
        ".cols { display: block; columns: 3; column-gap: 20px; column-rule: 2px solid red; width: 340px } .cols box { height: 10px } .span { column-span: all }
         .plain { display: block; columns: 2; column-rule: 4px none red } .plain box { height: 10px }
         .bare { display: block; column-width: 50px }",
        "display: block",
        &[("box", "class: cols"), ("box", "class: plain"), ("box", "class: bare")],
    );
    let cells: Vec<NodeId> = (0..4).map(|_| ui.add(Some(k[0]), "box", "").unwrap()).collect();
    ui.add(Some(k[1]), "box", "").unwrap();
    ui.add(Some(k[1]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    // 5 children in 3 columns of 100: 2 + 2 + 1; a line in the middle of each gap, as tall as the row
    let last = ui.add(Some(k[0]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, last), (240.0, 0.0, 100.0, 10.0));
    assert_eq!(rects_of(&mut ui, RED), vec![(109.0, 0.0, 2.0, 20.0), (229.0, 0.0, 2.0, 20.0)]);
    // with two children only two columns have content: one line
    for n in [last, cells[3], cells[2]] {
        ui.destroy(n).unwrap();
    }
    ui.update(400.0, 300.0);
    assert_eq!(rects_of(&mut ui, RED), vec![(109.0, 0.0, 2.0, 10.0)]);
    // a spanning child ends the lines above it and starts them again below
    let span = ui.add(Some(k[0]), "box", "class: span").unwrap();
    ui.add(Some(k[0]), "box", "").unwrap();
    ui.add(Some(k[0]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, span), (0.0, 10.0, 340.0, 10.0));
    assert_eq!(rects_of(&mut ui, RED), vec![(109.0, 0.0, 2.0, 10.0), (109.0, 20.0, 2.0, 10.0)]);
    let rule = ui.layout(k[0]).unwrap().style.column_rule.as_deref().copied();
    assert_eq!(rule, Some(rf_core::style::ColumnRule { width: 2.0, color: RED, line: rf_core::deco::Line::Solid }));
    assert_eq!(ui.layout(k[1]).unwrap().style.column_rule, None, "style none: no line");
    assert_eq!(ui.layout(k[2]).unwrap().style.column_rule, None, "no column-rule-style: no line (the default is none)");
}

// ---- text ------------------------------------------------------------------------

/// A UI with `css` and one text node per entry of `texts` (text, style) in a
/// block root that is `width` wide.
fn texts(css: &str, width: f32, texts: &[(&str, &str)]) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", css).unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
    let nodes = texts.iter().map(|(text, style)| ui.add_text(root, text, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(width, 400.0);
    (ui, nodes)
}

fn glyph_ids(ui: &Ui, n: NodeId) -> Vec<u16> {
    ui.layout(n).unwrap().text.as_ref().unwrap().glyphs.iter().map(|g| g.glyph.0).collect()
}

fn line_count(ui: &Ui, n: NodeId) -> usize {
    ui.layout(n).unwrap().text.as_ref().unwrap().lines.len()
}

#[test]
fn text_decoration_lines() {
    let (mut ui, t) = texts(
        // (whole lines: the gaps of text-decoration-skip-ink are tested in skip_ink_tests.rs)
        "text { text-decoration-skip-ink: none } .u { text-decoration: underline } .all { text-decoration: underline overline line-through dotted #ff0000 3px } .off { text-decoration: none }",
        400.0,
        &[("plain", ""), ("under", "class: u"), ("every line", "class: all"), ("two lines of text that wrap", "class: u; width: 120px")],
    );
    let lines = |ui: &Ui, n| ui.layout(n).unwrap().decorations.clone().map_or(Vec::new(), Vec::from);
    assert!(lines(&ui, t[0]).is_empty());
    let under = lines(&ui, t[1]);
    assert_eq!(under.len(), 1);
    let tl = ui.layout(t[1]).unwrap().text.clone().unwrap();
    assert!(under[0].rect.y > tl.lines[0].baseline && under[0].rect.y < tl.lines[0].top + tl.lines[0].height, "the underline is below the baseline, in the line");
    assert!((under[0].rect.width - tl.lines[0].width).abs() < 0.5 && under[0].rect.height >= 1.0);
    let all = lines(&ui, t[2]);
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|d| d.rect.height == 3.0 && d.style == 2));
    let (mut ys, baseline) = (all.iter().map(|d| d.rect.y).collect::<Vec<_>>(), ui.layout(t[2]).unwrap().text.as_ref().unwrap().lines[0].baseline);
    ys.sort_by(f32::total_cmp);
    assert!(ys[0] < ys[1] && ys[1] < baseline && ys[2] >= baseline, "over, through, under: {ys:?} around {baseline}");
    assert_eq!(ui.layout(t[2]).unwrap().style.text.rare().decoration_color, 0xFFFF_0000);
    assert_eq!(lines(&ui, t[3]).len(), line_count(&ui, t[3]), "one underline per text line");
    // the lines are drawn: more rectangles than without them
    let rects = |ui: &mut Ui| ui.display_list().flatten().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Rect { .. })).count();
    let with = rects(&mut ui);
    // a class change takes them away and brings them back
    ui.set(t[1], "class", "u off").unwrap();
    ui.update(400.0, 400.0);
    assert!(lines(&ui, t[1]).is_empty());
    assert_eq!(rects(&mut ui), with - 1);
    ui.set(t[1], "class", "u").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(lines(&ui, t[1]).len(), 1);
    // children take the decoration over; a span can have its own
    let span = ui.add(Some(t[0]), "span", "text: struck; text-decoration: line-through").unwrap();
    let inherits = ui.add(Some(t[1]), "span", "text: too").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(lines(&ui, t[0]).iter().map(|d| d.node).collect::<Vec<_>>(), [span]);
    assert_eq!(lines(&ui, t[1]).iter().map(|d| d.node).collect::<Vec<_>>(), [inherits]);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn wavy_dotted_and_dashed_decorations() {
    let (mut ui, t) = texts(
        "text { text-decoration-skip-ink: none } .w { text-decoration: underline wavy 2px } .d { text-decoration: underline dotted 2px } .s { text-decoration: underline dashed 2px }",
        400.0,
        &[("wavy line", "class: w"), ("dotted line", "class: d"), ("dashed line", "class: s")],
    );
    let deco = |ui: &Ui, n| ui.layout(n).unwrap().decorations.as_ref().unwrap()[0].clone();
    // the wave is a band made with the layout: inside the piece, around the line
    let w = deco(&ui, t[0]);
    let wave = w.wave.clone().expect("a wavy line has its shape");
    let pts: Vec<(f32, f32)> = wave.verbs.iter().filter_map(|v| match *v {
        rf_render::PathVerb::MoveTo(x, y) | rf_render::PathVerb::LineTo(x, y) => Some((x, y)),
        _ => None,
    }).collect();
    let (x0, x1) = (w.rect.x, w.rect.x + w.rect.width);
    assert!(pts.iter().all(|p| p.0 >= x0 && p.0 <= x1), "cut at the ends of the piece");
    let mid = w.rect.y + w.rect.height * 0.5;
    let (lo, hi) = pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    assert!(lo < mid - 2.0 && hi > mid + 2.0 && hi - lo <= 3.0 * w.rect.height + 0.01, "a wave as high as 3 times its thickness: {lo}..{hi}");
    assert!(deco(&ui, t[1]).wave.is_none() && deco(&ui, t[2]).wave.is_none());
    // drawn: the wave as one path; dots as round rects, dashes as square ones
    let dl = ui.display_list();
    assert_eq!(dl.cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Path { path, .. } if std::sync::Arc::ptr_eq(path, &wave))).count(), 1);
    let rects = |radius: f32, height: f32| dl.cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Rect { rect, radius: r, .. } if *r == radius && rect.height == height)).count();
    assert!(rects(1.0, 2.0) > 5, "round dots of the line's thickness");
    assert!(rects(0.0, 2.0) > 2, "dashes");
    // the same wave stays from frame to frame (backends keep it by its id)
    ui.update(400.0, 400.0);
    assert!(std::sync::Arc::ptr_eq(&deco(&ui, t[0]).wave.unwrap(), &wave));
}

/// A wavy line on a text with a huge letter spacing is as long as the
/// text, but its shape has a limited number of points (it took 4 GB).
#[test]
fn a_huge_wavy_line_has_a_limited_shape() {
    let (ui, t) = texts(".w { text-decoration: underline wavy; letter-spacing: -99999999 }", 400.0, &[("\u{5d0}\u{5d1} abc", "class: w")]);
    let decorations = ui.layout(t[0]).unwrap().decorations.clone().unwrap_or_default();
    let longest = decorations.iter().filter_map(|d| d.wave.as_ref()).map(|w| w.verbs.len()).max().unwrap_or(0);
    assert!(longest > 0 && longest < 600_000, "{longest} verbs");
}

/// The window point at `frac` of the width of a text node's first line.
fn text_at(ui: &Ui, n: NodeId, frac: f32) -> (f32, f32) {
    let c = ui.layout(n).unwrap().content;
    let line = ui.layout(n).unwrap().text.as_ref().unwrap().lines[0];
    // (inside the box: its right edge is not in it, and text keeps its
    // fractional width, so the box ends where the text ends)
    (c.x + (line.width * frac).min(line.width - 0.05), c.y + line.top + line.height * 0.5)
}

/// Press at `from`, drag to `to` and let go.
fn drag_select(ui: &mut Ui, from: (f32, f32), to: (f32, f32), shift: bool) {
    let mods = Modifiers { shift, ..Modifiers::default() };
    ui.input(Input::PointerDown { x: from.0, y: from.1, button: PointerButton::Primary, mods });
    ui.input(Input::PointerMove { x: (from.0 + to.0) * 0.5, y: (from.1 + to.1) * 0.5 });
    ui.input(Input::PointerMove { x: to.0, y: to.1 });
    ui.input(Input::PointerUp { x: to.0, y: to.1, button: PointerButton::Primary });
}

/// `drag_select` between two places in text: (node, share of its first line).
fn drag_text(ui: &mut Ui, from: (NodeId, f32), to: (NodeId, f32), shift: bool) {
    let (a, b) = (text_at(ui, from.0, from.1), text_at(ui, to.0, to.1));
    drag_select(ui, a, b, shift);
}

#[test]
fn user_select_text_none_and_auto() {
    // nothing set anywhere: selection is opt-in, a drag selects nothing
    let (mut ui, t) = texts("", 400.0, &[("alpha beta", ""), ("gamma", "")]);
    drag_text(&mut ui, (t[0], 0.0), (t[1], 1.0), false);
    assert!(ui.text_selection().is_empty(), "auto at the top is none");
    assert_eq!(ui.selectable_text_at(text_at(&ui, t[0], 0.5).0, text_at(&ui, t[0], 0.5).1), None);
    // text on :root (what the HTML preset sets): a drag selects from the
    // press to the pointer, over the nodes between
    let (mut ui, t) = texts(":root { user-select: text } .off { user-select: none }", 400.0, &[("alpha beta", ""), ("gamma", ""), ("delta epsilon", "")]);
    drag_text(&mut ui, (t[0], 0.6), (t[2], 0.0), false);
    let sel = ui.text_selection();
    assert_eq!(sel.iter().map(|s| s.0).collect::<Vec<_>>(), [t[0], t[1]], "{sel:?}");
    assert_eq!((sel[1].1, sel[1].2), (0, 5));
    let first = &"alpha beta"[sel[0].1..sel[0].2];
    assert!(first.ends_with("beta") && first.len() < 10, "{first}");
    assert_eq!(ui.selected_text().unwrap(), format!("{first}\ngamma"));
    // painted: a rectangle behind each selected part
    let rects = |ui: &mut Ui| ui.display_list().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Rect { .. })).count();
    let with = rects(&mut ui);
    // backwards, into the third node; Shift extends from the same start
    drag_text(&mut ui, (t[2], 0.5), (t[1], 0.4), false);
    assert_eq!(ui.text_selection().iter().map(|s| s.0).collect::<Vec<_>>(), [t[1], t[2]]);
    drag_text(&mut ui, (t[0], 0.0), (t[0], 0.0), true);
    assert_eq!(ui.text_selection().len(), 3, "Shift: from the first press to the new point");
    // none: left out of the selection and of the copy
    ui.set_style(t[1], "class: off").unwrap();
    ui.update(400.0, 400.0);
    drag_text(&mut ui, (t[0], 0.0), (t[2], 1.0), false);
    assert_eq!(ui.selected_text().unwrap(), "alpha beta\ndelta epsilon");
    // a press on text that cannot be selected starts nothing and drops the selection
    drag_text(&mut ui, (t[1], 0.2), (t[2], 0.5), false);
    assert!(ui.text_selection().is_empty());
    assert!(rects(&mut ui) < with);
    // a double click selects a word, a third click the whole node
    let p = text_at(&ui, t[2], 0.9);
    let none = Modifiers::default();
    for clicks in 1..=3 {
        ui.input(Input::PointerDown { x: p.0, y: p.1, button: PointerButton::Primary, mods: none });
        ui.input(Input::PointerUp { x: p.0, y: p.1, button: PointerButton::Primary });
        let want = ["", "epsilon", "delta epsilon"][clicks - 1];
        assert_eq!(ui.selected_text().unwrap_or_default(), want, "{clicks} clicks");
    }
}

#[test]
fn user_select_none_above_and_text_below() {
    let (mut ui, _, k) = page(":root { user-select: text } .chrome { user-select: none } .again { user-select: text }", "display: block; font-size: 20px; color: #ffffff", &[("box", "class: chrome"), ("box", "")]);
    let off = ui.add_text(k[0], "no select", "").unwrap();
    let back = ui.add_text(k[0], "back on", "class: again").unwrap();
    let plain = ui.add_text(k[1], "plain text", "").unwrap();
    ui.update(400.0, 400.0);
    // a press under none starts nothing
    drag_text(&mut ui, (off, 0.1), (off, 0.9), false);
    assert!(ui.text_selection().is_empty());
    // a child sets text again; a drag over the none text leaves it out
    drag_text(&mut ui, (back, 0.0), (plain, 1.0), false);
    assert_eq!(ui.selected_text().unwrap(), "back on\nplain text");
    drag_text(&mut ui, (plain, 1.0), (back, 0.0), false);
    assert_eq!(ui.selected_text().unwrap(), "back on\nplain text", "backwards too");
}

#[test]
fn cursor_auto_is_the_text_cursor_over_selectable_text() {
    let (mut ui, _, k) = page(":root { user-select: text } .off { user-select: none } .hand { cursor: pointer } .arrow { cursor: default }", "display: block; font-size: 20px", &[("box", ""), ("box", "class: off"), ("box", "class: hand"), ("box", "class: arrow"), ("input", "width: 100px; height: 24px"), ("box", "height: 30px")]);
    let texts: Vec<NodeId> = k[..4].iter().map(|&b| ui.add_text(b, "words here", "").unwrap()).collect();
    ui.update(400.0, 400.0);
    let pts: Vec<(f32, f32)> = texts.iter().map(|&n| text_at(&ui, n, 0.5)).collect();
    let cursor_at = |ui: &mut Ui, (x, y): (f32, f32)| {
        ui.input(Input::PointerMove { x, y });
        ui.context().atom_name(ui.cursor()).unwrap().to_string()
    };
    assert_eq!(cursor_at(&mut ui, pts[0]), "text", "selectable text: the I-beam");
    assert_eq!(cursor_at(&mut ui, pts[1]), "default", "user-select: none: the arrow");
    assert_eq!(cursor_at(&mut ui, pts[2]), "pointer", "a cursor that is set wins");
    assert_eq!(cursor_at(&mut ui, pts[3]), "default", "cursor: default wins too");
    let f = ui.layout(k[4]).unwrap().rect;
    assert_eq!(cursor_at(&mut ui, (f.x + 5.0, f.y + 5.0)), "text", "a text field");
    let gap = ui.layout(k[5]).unwrap().rect;
    assert_eq!(cursor_at(&mut ui, (gap.x + 5.0, gap.y + 5.0)), "default", "a box without text: the arrow");
    // a press on a draggable node drags: no I-beam, no selection
    ui.set(k[0], "draggable", true).unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(cursor_at(&mut ui, pts[0]), "default");
    drag_text(&mut ui, (texts[0], 0.0), (texts[0], 1.0), false);
    assert!(ui.text_selection().is_empty(), "draggable: no selection");
    ui.set(k[0], "draggable", false).unwrap();
    ui.set(k[0], "on-drag", "move").unwrap();
    ui.update(400.0, 400.0);
    drag_text(&mut ui, (texts[0], 0.0), (texts[0], 1.0), false);
    assert!(ui.text_selection().is_empty(), "on-drag: no selection");
}

#[test]
fn select_all_text_and_copy_menu_command() {
    let (mut ui, _, k) = page(":root { user-select: text } .off { user-select: none } .card { user-select: contain }", "display: block; font-size: 20px", &[("box", ""), ("box", "class: off"), ("box", "class: card")]);
    let a = ui.add_text(k[0], "one", "").unwrap();
    ui.add_text(k[1], "chrome", "").unwrap();
    let c = ui.add_text(k[2], "inside", "").unwrap();
    ui.add_text(k[2], "card", "").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(ui.selectable_text_at(text_at(&ui, a, 0.5).0, text_at(&ui, a, 0.5).1), Some(a));
    // the whole UI, without the none text
    ui.select_all_text(Some(a));
    assert_eq!(ui.selected_text().unwrap(), "one\ninside\ncard");
    // inside a contain box: only the box
    ui.select_all_text(Some(c));
    assert_eq!(ui.selected_text().unwrap(), "inside\ncard");
    // Copy of the edit menu copies it (the headless clipboard: a request)
    ui.edit_command(crate::EditCommand::Copy);
    assert_eq!(ui.take_clipboard_requests(), [crate::ClipboardRequest::Set { primary: false, clip: crate::Clip { text: "inside\ncard".into(), html: None } }]);
    // Select All of the edit menu: the same as select_all_text
    ui.clear_text_selection();
    ui.edit_command(crate::EditCommand::SelectAll);
    assert_eq!(ui.selected_text().unwrap(), "one\ninside\ncard");
}

#[test]
fn readonly_selects_and_copies_disabled_does_not() {
    let (mut ui, _, k) = page(
        "input { width: 120px; height: 24px; font-size: 14px } input:read-only { color: #ff0000 } input:read-write { color: #00ff00 }",
        "flex-direction: column",
        &[("input", ""), ("input", ""), ("input", "")],
    );
    for (i, &f) in k.iter().enumerate() {
        ui.set(f, "text", "one two").unwrap();
        match i {
            1 => ui.set(f, "readonly", true).unwrap(),
            2 => ui.set(f, "disabled", true).unwrap(),
            _ => {}
        }
    }
    ui.update(400.0, 300.0);
    // :read-write is a field the user can change; the others are :read-only
    let color = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.text.color;
    assert_eq!([color(&ui, k[0]), color(&ui, k[1]), color(&ui, k[2])], [0xFF00_FF00, 0xFFFF_0000, 0xFFFF_0000]);
    // readonly: a double click selects a word, Ctrl+C copies it, typing changes nothing
    ui.set_edit_keys(crate::EditKeys::Pc);
    let r = ui.layout(k[1]).unwrap().content;
    let at = (r.x + 4.0, r.y + r.height * 0.5);
    for _ in 0..2 {
        ui.input(Input::PointerDown { x: at.0, y: at.1, button: PointerButton::Primary, mods: Modifiers::default() });
        ui.input(Input::PointerUp { x: at.0, y: at.1, button: PointerButton::Primary });
    }
    assert_eq!(ui.selected_text().as_deref(), Some("one"));
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    ui.input(Input::Key { key: crate::Key::Char('c'), pressed: true, mods: ctrl });
    assert_eq!(ui.take_clipboard_requests(), [crate::ClipboardRequest::Set { primary: false, clip: crate::Clip { text: "one".into(), html: None } }]);
    ui.input(Input::Text("x".into()));
    ui.input(Input::Key { key: crate::Key::Char('x'), pressed: true, mods: ctrl });
    assert!(ui.take_clipboard_requests().is_empty(), "Cut does nothing in a readonly field");
    assert_eq!(ui.get(k[1], "text"), Ok(Value::from("one two")));
    assert_eq!(ui.focused(), Some(k[1]), "a readonly field takes the focus");
    // no caret is drawn in it (its selection is)
    ui.select_text(k[1], 3, 3);
    ui.update(400.0, 300.0);
    let carets = ui.display_list().cmds.iter().filter(|c| matches!(c, rf_render::Cmd::Rect { rect, .. } if rect.width == 1.5)).count();
    assert_eq!(carets, 0);
    // disabled: no focus, no selection
    let r = ui.layout(k[2]).unwrap().content;
    drag_select(&mut ui, (r.x + 2.0, r.y + r.height * 0.5), (r.x + r.width - 2.0, r.y + r.height * 0.5), false);
    assert_ne!(ui.focused(), Some(k[2]));
    assert!(ui.selection().is_none_or(|s| s.0 != k[2]));
}

#[test]
#[cfg(feature = "contenteditable")]
fn contenteditable_makes_a_node_editable() {
    // (rich_tests.rs has the rest)
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box contenteditable><text>x</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    assert!(ui.is_contenteditable(root));
    assert_eq!(ui.editable_text(root).as_deref(), Some("x"));
}

#[test]
fn selection_color_and_caret_color() {
    let (mut ui, t) = texts(":root { user-select: text } ::selection { color: #ff0000; background-color: #0000ff }", 400.0, &[("alpha", "")]);
    let glyph_colors = |ui: &mut Ui| ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::Glyphs { color, .. } = c { Some(*color) } else { None }).collect::<Vec<_>>();
    assert_eq!(glyph_colors(&mut ui), [0xFFFF_FFFF]);
    drag_text(&mut ui, (t[0], 0.0), (t[0], 0.5), false);
    assert!(ui.selected_text().is_some_and(|t| !t.is_empty() && t.len() < 5), "{:?}", ui.selected_text());
    // the selected part is drawn again in the ::selection color, clipped to it
    assert_eq!(glyph_colors(&mut ui), [0xFFFF_FFFF, 0xFFFF_0000]);
    let rect_colors: Vec<_> = ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(c), .. } = c { Some(*c) } else { None }).collect();
    assert!(rect_colors.contains(&0xFF00_00FF), "{rect_colors:x?}");

    // caret-color: auto is the text color, a color of its own, transparent hides it
    let (mut ui, _, k) = page("", "", &[("input", "width: 100px; height: 24px; color: #00ff00")]);
    ui.set(k[0], "text", "typed").unwrap();
    ui.update(400.0, 300.0);
    ui.focus(Some(k[0]));
    let carets = |ui: &mut Ui| {
        ui.update(400.0, 300.0);
        ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::Rect { rect, fill: rf_render::Fill::Solid(c), .. } = c { (rect.width == 1.5).then_some(*c) } else { None }).collect::<Vec<_>>()
    };
    assert_eq!(carets(&mut ui), [0xFF00_FF00]);
    for (value, want) in [("#ff00ff", vec![0xFFFF_00FF]), ("transparent", vec![]), ("auto", vec![0xFF00_FF00])] {
        ui.set_style(k[0], &format!("caret-color: {value}")).unwrap();
        assert_eq!(carets(&mut ui), want, "caret-color: {value}");
    }
}

#[test]
fn user_select_all_and_contain() {
    let (mut ui, _, k) = page(
        ".all { user-select: all } .box { user-select: contain } .page { user-select: text }",
        "display: block; font-size: 20px; color: #ffffff; class: page",
        &[("box", "class: all"), ("box", "class: box"), ("box", "")],
    );
    let all = [ui.add_text(k[0], "one two", "").unwrap(), ui.add_text(k[0], "three", "").unwrap()];
    let inside = [ui.add_text(k[1], "four five", "").unwrap(), ui.add_text(k[1], "six", "").unwrap()];
    let outside = ui.add_text(k[2], "seven eight", "").unwrap();
    ui.update(400.0, 400.0);
    // all: a click selects the whole box
    let p = text_at(&ui, all[1], 0.5);
    drag_select(&mut ui, p, p, false);
    assert_eq!(ui.selected_text().unwrap(), "one two\nthree");
    // a drag that reaches into it takes all of it
    drag_text(&mut ui, (outside, 0.5), (all[0], 0.9), false);
    assert_eq!(ui.text_selection().first().map(|s| (s.0, s.1)), Some((all[0], 0)), "the box whole: {:?}", ui.text_selection());
    // contain: a selection that starts inside stays inside
    drag_text(&mut ui, (inside[0], 0.0), (outside, 0.5), false);
    assert!(ui.text_selection().iter().all(|s| s.0 == inside[0]), "{:?}", ui.text_selection());
    drag_text(&mut ui, (inside[0], 0.0), (inside[1], 1.0), false);
    assert_eq!(ui.selected_text().unwrap(), "four five\nsix");
    // a field keeps its own selection: a press there drops the text's
    let field = ui.add(Some(k[2]), "input", "user-select: none").unwrap();
    ui.set(field, "text", "typed").unwrap();
    ui.update(400.0, 400.0);
    let f = ui.layout(field).unwrap().content;
    drag_select(&mut ui, (f.x + 1.0, f.y + 5.0), (f.x + f.width - 1.0, f.y + 5.0), false);
    assert!(ui.text_selection().is_empty());
    assert_eq!(ui.selected_text().as_deref(), Some("typed"));
}

#[test]
fn text_overflow_ellipsis() {
    let long = "a long line of text that does not fit";
    let (mut ui, t) = texts(
        ".cut { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; width: 120px } .clip { white-space: nowrap; overflow: hidden; width: 120px }",
        400.0,
        &[(long, "class: cut"), (long, "class: clip"), ("short", "class: cut"), ("\u{2026}", "")],
    );
    let dots = glyph_ids(&ui, t[3])[0];
    let cut = ui.layout(t[0]).unwrap().text.clone().unwrap();
    let whole = ui.layout(t[1]).unwrap().text.clone().unwrap();
    assert!(cut.width <= 120.0 && cut.width > 80.0, "{}", cut.width);
    assert!(cut.glyphs.len() < whole.glyphs.len());
    // the kept glyphs are the first ones, then the dots, then the end mark
    let n = cut.glyphs.len();
    assert_eq!(cut.glyphs[n - 2].glyph.0, dots);
    assert_eq!(&cut.glyphs[..n - 2], &whole.glyphs[..n - 2]);
    assert!(whole.width > 200.0);
    assert!(!glyph_ids(&ui, t[2]).contains(&dots), "text that fits is not cut");
    // a wider box shows more
    ui.set_style(t[0], "width: 200px").unwrap();
    ui.update(400.0, 400.0);
    let wider = ui.layout(t[0]).unwrap().text.clone().unwrap();
    assert!(wider.glyphs.len() > n && wider.width <= 200.0);
}

#[test]
fn text_transform() {
    let (mut ui, t) = texts(
        ".up { text-transform: uppercase } .low { text-transform: lowercase } .cap { text-transform: capitalize }",
        400.0,
        &[("Hello there", "class: up"), ("HELLO THERE", ""), ("Hello There", "class: low"), ("hello there", ""), ("hello there", "class: cap"), ("Hello There", "")],
    );
    assert_eq!(glyph_ids(&ui, t[0]), glyph_ids(&ui, t[1]));
    assert_eq!(glyph_ids(&ui, t[2]), glyph_ids(&ui, t[3]));
    assert_eq!(glyph_ids(&ui, t[4]), glyph_ids(&ui, t[5]));
    // the property keeps the text as written; spans take the transform over
    assert_eq!(ui.get(t[0], "text").unwrap(), Value::from("Hello there"));
    let span = ui.add(Some(t[3]), "span", "text: abc").unwrap();
    ui.set_style(t[3], "text-transform: uppercase").unwrap();
    ui.update(400.0, 400.0);
    let upper = glyph_ids(&ui, t[3]);
    ui.set_style(t[3], "text-transform: none").unwrap();
    ui.set(span, "text", "ABC").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(glyph_ids(&ui, t[3]), upper);
    // a text field shows what was typed transformed, as in browsers; its
    // text keeps its length (the caret's byte offsets): `ß` stays
    let root = ui.context().root().unwrap();
    let field = ui.add(Some(root), "input", "text: abcß; text-transform: uppercase").unwrap();
    let plain = ui.add(Some(root), "input", "text: ABCß").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(glyph_ids(&ui, field), glyph_ids(&ui, plain));
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("abcß"));
}

#[test]
fn word_breaking() {
    let word = "Pneumonoultramicroscopicsilicovolcanoconiosis";
    let (ui, t) = texts(
        ".n { width: 100px } .keep { overflow-wrap: break-word } .any { overflow-wrap: anywhere } .all { word-break: break-all } .old { word-wrap: break-word }",
        400.0,
        &[(word, "class: n"), (word, "class: n keep"), (word, "class: n any"), ("aaaa bbbbbbbb cc", "class: n"), ("aaaa bbbbbbbb cc", "class: n all"), (word, "class: n old"), ("a b c d e f g h i j k l m n o p", "class: n; white-space: pre-wrap")],
    );
    assert_eq!(line_count(&ui, t[0]), 1, "a long word stays whole by default (overflow-wrap: normal, as on the web)");
    assert!(ui.layout(t[0]).unwrap().text.as_ref().unwrap().width > 100.0);
    assert!(line_count(&ui, t[1]) > 1, "overflow-wrap: break-word cuts it");
    assert_eq!(line_count(&ui, t[2]), line_count(&ui, t[1]));
    assert_eq!(line_count(&ui, t[5]), line_count(&ui, t[1]), "word-wrap is the old name of overflow-wrap");
    // break-all fills each line; normal breaks at the spaces
    let starts = |n| ui.layout(n).unwrap().text.as_ref().unwrap().lines.iter().map(|l| l.start).collect::<Vec<_>>();
    assert_eq!(starts(t[3]), [0, 5, 14]);
    assert!(starts(t[4])[1] > 5, "{:?}", starts(t[4]));
    assert!(line_count(&ui, t[6]) > 1, "pre-wrap wraps");
}

#[test]
fn text_indent_and_break_spaces() {
    let (ui, t) = texts(
        ".i { text-indent: 30px } .p { text-indent: 10%; width: 200px } .bs { white-space: break-spaces; width: 60px }",
        400.0,
        &[("indented text that goes on to a second line for sure, yes it does, it really does", "class: i; width: 200px"), ("percent", "class: p"), ("plain", ""), ("ab                    cd", "class: bs"), ("ab                    cd", "width: 60px")],
    );
    let tl = |n| ui.layout(n).unwrap().text.clone().unwrap();
    let first = tl(t[0]);
    assert_eq!(first.glyphs[0].x, 30.0);
    assert!(first.lines.len() > 1);
    assert_eq!(first.glyphs[first.lines[1].glyph_start].x, 0.0, "only the first line");
    assert_eq!(tl(t[1]).glyphs[0].x, 20.0);
    assert_eq!(tl(t[2]).glyphs[0].x, 0.0);
    // spaces that do not fit hang out of the line; with break-spaces they wrap
    assert!(tl(t[3]).lines.len() > tl(t[4]).lines.len(), "{} {}", tl(t[3]).lines.len(), tl(t[4]).lines.len());
}

#[test]
fn vertical_align_and_tabular_numbers() {
    let (mut ui, t) = texts(".tab { font-variant-numeric: tabular-nums }", 400.0, &[("x", ""), ("x", ""), ("x", ""), ("1111", "class: tab"), ("0000", "class: tab"), ("1111", ""), ("0000", "")]);
    // (a text node with spans shows the spans, not its own text)
    for n in &t[..3] {
        ui.add(Some(*n), "span", "text: x").unwrap();
    }
    let sup = ui.add(Some(t[0]), "span", "text: 2; vertical-align: super").unwrap();
    let sub = ui.add(Some(t[1]), "span", "text: 2; vertical-align: sub").unwrap();
    let up = ui.add(Some(t[2]), "span", "text: 2; vertical-align: 5px").unwrap();
    ui.update(400.0, 400.0);
    let ys = |n: NodeId| {
        let tl = ui.layout(n).unwrap().text.clone().unwrap();
        (tl.glyphs[0].y, tl.glyphs[1].y)
    };
    let ((base, raised), (_, lowered), (_, by5)) = (ys(t[0]), ys(t[1]), ys(t[2]));
    assert!((base - raised - 20.0 / 3.0).abs() < 0.01, "super: {base} {raised}");
    assert!((lowered - ys(t[1]).0 - 4.0).abs() < 0.01, "sub: {lowered}");
    assert!((ys(t[2]).0 - by5 - 5.0).abs() < 0.01);
    assert_eq!(ui.layout(sup).unwrap().style.vertical_align, rf_core::style::VerticalAlign::Super);
    assert!(ui.layout(sub).is_some() && ui.layout(up).is_some());
    // a raised span makes its line taller
    assert!(ui.layout(t[0]).unwrap().rect.height > ui.layout(t[3]).unwrap().rect.height);
    // digits of one width
    let w = |n| ui.layout(n).unwrap().text.as_ref().unwrap().width;
    assert_eq!(w(t[3]), w(t[4]));
    assert!(w(t[5]) <= w(t[6]));
    // a box in text can be raised too
    let boxed = ui.add(Some(t[5]), "box", "width: 10px; height: 10px; vertical-align: super").unwrap();
    let flat = ui.add(Some(t[6]), "box", "width: 10px; height: 10px").unwrap();
    ui.update(400.0, 400.0);
    let bottom = |b: NodeId, t: NodeId| ui.layout(b).unwrap().rect.y + 10.0 - ui.layout(t).unwrap().rect.y - ui.layout(t).unwrap().text.as_ref().unwrap().lines[0].baseline;
    // (boxes sit on whole pixels)
    assert!(bottom(flat, t[6]).abs() < 1.0, "{}", bottom(flat, t[6]));
    assert!((bottom(boxed, t[5]) + 20.0 / 3.0).abs() < 1.0, "{}", bottom(boxed, t[5]));
}

#[test]
fn layers_order_the_cascade() {
    let (mut ui, _, k) = page(
        "@layer reset, theme;
         @layer theme { .a { color: #00ff00; width: 30px !important } #x { height: 7px } }
         @layer reset { #x.a { color: #ff0000; width: 10px !important } .a { height: 5px } }
         @layer { .a { min-width: 3px } }
         .a { min-height: 9px }
         @layer theme { .a { min-height: 1px; min-width: 1px } }",
        "",
        &[("box", "class: a; id: x")],
    );
    ui.update(400.0, 300.0);
    let s = ui.layout(k[0]).unwrap().style.clone();
    assert_eq!(s.text.color, 0xFF00_FF00, "the later layer wins over the earlier one, whatever the specificity");
    assert_eq!(s.layout.size.height, L::Dimension::Px(7.0));
    assert_eq!(s.layout.size.width, L::Dimension::Px(10.0), "with !important the earlier layer wins");
    assert_eq!(s.layout.min_size.height, L::Dimension::Px(9.0), "rules in no layer win over every layer");
    assert_eq!(s.layout.min_size.width, L::Dimension::Px(3.0), "a layer without a name is a later layer of its own");
}

#[test]
fn supports_asks_the_engine() {
    let (mut ui, _, k) = page(
        "@supports (display: grid) { .a { width: 10px } }
         @supports (float: left) { .a { width: 20px } }
         @supports not (float: left) { .a { height: 30px } }
         @supports (display: grid) and (gap: 4px 8px) { .a { min-width: 3px } }
         @supports (display: table) or (flex: 1) { .a { min-height: 4px } }
         @supports (width: 2wibbles) { .a { max-width: 5px } }
         @supports selector(a:has(> b)) { .a { max-height: 6px } }
         @supports selector(a:nope) { .a { max-height: 7px } }",
        "",
        &[("box", "class: a")],
    );
    ui.update(400.0, 300.0);
    let s = ui.layout(k[0]).unwrap().style.layout.clone();
    assert_eq!((s.size.width, s.size.height), (L::Dimension::Px(10.0), L::Dimension::Px(30.0)));
    assert_eq!((s.min_size.width, s.min_size.height), (L::Dimension::Px(3.0), L::Dimension::Px(4.0)));
    assert_eq!((s.max_size.width, s.max_size.height), (L::Dimension::Auto, L::Dimension::Px(6.0)));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn inherit_initial_unset_revert() {
    let mut ui = Ui::with_threads(1);
    ui.context_mut().add_type("link", "box", "", &[("color", Value::from("#0000ff")), ("font-size", Value::from(20)), ("width", Value::from("50px")), ("cursor", Value::from("pointer"))], Vec::new()).unwrap();
    ui.set_stylesheet(
        "main",
        ".p { color: #ff0000; font-size: 30px; width: 200px; padding-left: 12px; cursor: text }
         link { color: #00ff00; width: 70px }
         .inherit { color: inherit; font-size: inherit; width: inherit; padding-left: inherit; cursor: inherit }
         .initial { color: initial; width: initial; font-size: initial }
         .unset { color: unset; width: unset }
         .revert { color: revert; width: revert }",
    )
    .unwrap();
    let root = ui.add(None, "box", "class: p; display: block").unwrap();
    let kids: Vec<NodeId> = ["inherit", "initial", "unset", "revert", ""].iter().map(|c| ui.add(Some(root), "link", &format!("class: {c}")).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let get = |ui: &Ui, n: NodeId| {
        let l = ui.layout(n).unwrap();
        (l.style.text.color, l.style.text.font_size, l.style.layout.size.width)
    };
    assert_eq!(get(&ui, kids[4]), (0xFF00_FF00, 20.0, L::Dimension::Px(70.0)), "no keyword: the rule and the type");
    assert_eq!(get(&ui, kids[0]), (0xFFFF_0000, 30.0, L::Dimension::Px(200.0)), "inherit: the parent's values");
    assert_eq!(ui.layout(kids[0]).unwrap().style.layout.padding.left, L::Dimension::Px(12.0));
    assert_eq!(ui.context().atom_name(ui.layout(kids[0]).unwrap().cursor).as_deref(), Some("text"));
    assert_eq!(get(&ui, kids[1]), (0xFFE6_E6E6, 13.0, L::Dimension::Auto), "initial: the defaults of the base type");
    assert_eq!(get(&ui, kids[2]), (0xFFFF_0000, 20.0, L::Dimension::Auto), "unset: inherit for color, initial for width");
    assert_eq!(get(&ui, kids[3]), (0xFF00_00FF, 20.0, L::Dimension::Px(50.0)), "revert: the type's own defaults");
    // the parent changes: what was inherited follows, with no change at the child
    ui.set_style(root, "width: 120px; color: #123456").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(get(&ui, kids[0]), (0xFF12_3456, 30.0, L::Dimension::Px(120.0)));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn container_queries_follow_the_container() {
    let (mut ui, root, k) = page(
        ".card { container-type: inline-size; container-name: card; height: 50px }
         .item { width: 10px; height: 10px }
         @container (min-width: 300px) { .item { width: 20px } }
         @container card (width < 150px) { .item { height: 5px } }
         @container other (min-width: 1px) { .item { height: 99px } }
         @container (min-height: 1px) { .item { min-width: 7px } }",
        "display: block",
        &[("box", "class: card; width: 50%")],
    );
    let item = ui.add(Some(k[0]), "box", "class: item").unwrap();
    let size = |ui: &Ui| {
        let r = ui.layout(item).unwrap().rect;
        (r.width, r.height)
    };
    ui.update(800.0, 300.0);
    assert_eq!(size(&ui), (20.0, 10.0), "a 400 px container");
    assert_eq!(ui.layout(item).unwrap().style.layout.min_size.width, L::Dimension::Auto, "the height of an inline-size container cannot be asked");
    ui.update(500.0, 300.0);
    assert_eq!(size(&ui), (10.0, 10.0), "250 px");
    // a resize that crosses no threshold styles only the root
    assert_eq!(ui.update(520.0, 300.0).styled, 1);
    ui.update(200.0, 300.0);
    assert_eq!(size(&ui), (10.0, 5.0), "100 px");
    // the container is sized from outside: its content has no say
    ui.set_style(k[0], "width: auto").unwrap();
    ui.set_style(root, "display: flex; align-items: flex-start").unwrap();
    ui.update(800.0, 300.0);
    assert_eq!(ui.layout(k[0]).unwrap().rect.width, 0.0, "as wide as an empty box");
    // not a container any more: the rules stop
    ui.set_style(k[0], "width: 400px; container-type: normal").unwrap();
    ui.update(800.0, 300.0);
    assert_eq!(size(&ui), (10.0, 10.0));
    // `size` containers answer for the height too
    ui.set_style(k[0], "container: card / size").unwrap();
    ui.update(800.0, 300.0);
    assert_eq!(size(&ui), (20.0, 10.0));
    assert_eq!(ui.layout(item).unwrap().style.layout.min_size.width, L::Dimension::Px(7.0));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn pointer_events_auto_takes_the_pointer_back() {
    let (mut ui, _, k) = page(".off { pointer-events: none; width: 100px; height: 100px } .on { pointer-events: auto; width: 50px; height: 50px }", "", &[("box", "class: off")]);
    let on = ui.add(Some(k[0]), "box", "class: on").unwrap();
    let plain = ui.add(Some(k[0]), "box", "width: 20px; height: 20px").unwrap();
    let dead = ui.add(Some(k[0]), "box", "class: on; disabled: true").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(10.0, 10.0), Some(on));
    assert!(ui.layout(plain).unwrap().ignores_pointer && ui.layout(k[0]).unwrap().ignores_pointer);
    assert!(ui.layout(dead).unwrap().ignores_pointer, "disabled stays off");
    for name in ["col-resize", "zoom-in", "nwse-resize", "wait", "auto"] {
        ui.set_style(on, &format!("cursor: {name}")).unwrap();
    }
    ui.set_style(on, "user-select: none").unwrap();
}

#[test]
fn registered_custom_properties() {
    let (mut ui, _, k) = page(
        "@property --gap { syntax: '<length>'; inherits: false; initial-value: 4px }
         @property --ink { syntax: '<color>'; inherits: true; initial-value: #ff0000 }
         .a { --gap: 20px; --ink: #00ff00; width: var(--gap) }
         .b { width: var(--gap); color: var(--ink) }",
        "",
        &[("box", "class: a"), ("box", "class: b")],
    );
    let inner = ui.add(Some(k[0]), "box", "class: b").unwrap();
    let deep = ui.add(Some(inner), "box", "class: b").unwrap();
    ui.update(400.0, 300.0);
    let get = |ui: &Ui, n: NodeId| (ui.layout(n).unwrap().style.layout.size.width, ui.layout(n).unwrap().style.text.color);
    assert_eq!(get(&ui, k[0]).0, L::Dimension::Px(20.0));
    assert_eq!(get(&ui, k[1]), (L::Dimension::Px(4.0), 0xFFFF_0000), "the initial values, with nothing set");
    assert_eq!(get(&ui, inner), (L::Dimension::Px(4.0), 0xFF00_FF00), "inherits: false stops at the node; inherits: true goes on");
    assert_eq!(get(&ui, deep), (L::Dimension::Px(4.0), 0xFF00_FF00));
    assert_eq!(ui.css_var(k[0], "--gap"), Some("20px"));
    assert_eq!(ui.css_var(inner, "--gap"), Some("4px"));
    // a change at the node that sets it reaches below only for the inheriting one
    ui.remove_class(k[0], "a").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(get(&ui, deep), (L::Dimension::Px(4.0), 0xFFFF_0000));
    let bad = ui.set_stylesheet("bad", "@property --x { syntax: '<length>'; inherits: false }").unwrap_err();
    assert!(bad[0].message.contains("initial-value"), "{bad:?}");
    let bad = ui.set_stylesheet("bad", "@property x { syntax: '*'; inherits: true }").unwrap_err();
    assert!(bad[0].message.contains("custom property name"), "{bad:?}");
}

#[test]
fn registered_properties_check_their_syntax() {
    let (mut ui, _, k) = page(
        "@property --gap { syntax: '<length>'; inherits: false; initial-value: 4px }
         @property --ink { syntax: '<color> | <length>+'; inherits: true; initial-value: #ff0000 }
         .bad { --gap: red; --ink: 12deg; width: var(--gap); color: var(--ink) }
         .good { --gap: 2em; --ink: 1px 2px; width: var(--gap) }
         .child { color: var(--ink) }",
        "font-size: 10px",
        &[("box", "class: bad"), ("box", "class: good")],
    );
    let child = ui.add(Some(k[0]), "box", "class: child").unwrap();
    ui.update(400.0, 300.0);
    let s = |ui: &Ui, n: NodeId| (ui.layout(n).unwrap().style.layout.size.width, ui.layout(n).unwrap().style.text.color);
    assert_eq!(s(&ui, k[0]), (L::Dimension::Px(4.0), 0xFFFF_0000), "a value that does not fit is dropped: the initial value");
    assert_eq!(ui.css_var(k[0], "--gap"), Some("4px"));
    assert_eq!(s(&ui, child).1, 0xFFFF_0000);
    assert_eq!(s(&ui, k[1]).0, L::Dimension::Px(20.0));
    assert_eq!(ui.css_var(k[1], "--ink"), Some("1px 2px"), "a list of lengths fits the second type");
    let bad = ui.set_stylesheet("bad", "@property --x { syntax: '<length>'; inherits: false; initial-value: red }").unwrap_err();
    assert!(bad[0].message.contains("does not fit the syntax"), "{bad:?}");
    let bad = ui.set_stylesheet("bad", "@property --x { syntax: '<image>'; inherits: false; initial-value: red }").unwrap_err();
    assert!(bad[0].message.contains("not supported"), "{bad:?}");
}

#[test]
fn registered_properties_move() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet(
        "main",
        "@property --angle { syntax: '<angle>'; inherits: true; initial-value: 0deg }
         @property --w { syntax: '<length>'; inherits: false; initial-value: 10px }
         @property --tint { syntax: '<color>'; inherits: true; initial-value: #000000 }
         @keyframes grow { from { --w: 10px } to { --w: 110px } }
         .turn { transition: --angle 1s linear; transform: rotate(var(--angle)) }
         .turn.on { --angle: 90deg }
         .kid { width: var(--w); background-color: var(--tint) }
         .grow { animation: grow 2s linear; width: var(--w) }
         .fade { transition: all 1s linear; --tint: #000000 }
         .fade.on { --tint: #ffffff }",
    )
    .unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let turn = ui.add(Some(root), "box", "class: turn").unwrap();
    let grow = ui.add(Some(root), "box", "class: grow").unwrap();
    let fade = ui.add(Some(root), "box", "class: fade").unwrap();
    let kid = ui.add(Some(fade), "box", "class: kid").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let rotation = |ui: &Ui| ui.layout(turn).unwrap().style.paint.transform_list();
    let start = rotation(&ui);
    ui.add_class(turn, "on").unwrap();
    ui.add_class(fade, "on").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rotation(&ui), start, "a transition starts where the value was");
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    assert!(ui.is_animating());
    assert_eq!(ui.css_var(turn, "--angle"), Some("45deg"));
    assert_eq!(rotation(&ui), rf_core::style::TransformList::parse("rotate(45deg)").unwrap(), "the property that uses it follows each frame");
    assert_eq!(ui.layout(grow).unwrap().style.layout.size.width, L::Dimension::Px(35.0), "keyframes move it");
    assert_eq!(ui.layout(kid).unwrap().style.paint.background, 0xFF80_8080, "`all` moves it, and the children see it");
    assert_eq!(ui.layout(kid).unwrap().style.layout.size.width, L::Dimension::Px(10.0), "inherits: false: the children have the initial value");
    // reversed half way: back from where it is, in half the time (as in CSS)
    ui.remove_class(turn, "on").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.css_var(turn, "--angle"), Some("45deg"));
    ui.set_time(0.75);
    ui.update(400.0, 300.0);
    assert_eq!(ui.css_var(turn, "--angle"), Some("22.5deg"));
    ui.set_time(1.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.css_var(turn, "--angle"), Some("0deg"));
    ui.set_time(3.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.css_var(turn, "--angle"), Some("0deg"));
    assert_eq!(ui.layout(grow).unwrap().style.layout.size.width, L::Dimension::Px(10.0), "the animation is over");
    assert_eq!(ui.layout(kid).unwrap().style.paint.background, 0xFFFF_FFFF);
    ui.update(400.0, 300.0);
    assert!(!ui.is_animating());
}

#[test]
fn motion_longhands() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet(
        "main",
        "@keyframes grow { from { width: 0px } to { width: 100px } }
         .t { opacity: 1; width: 0px; transition: opacity 1s linear, width 1s linear }
         .t.slow { transition-duration: 2s }
         .t.off { opacity: 0; width: 50px }
         .a { animation: grow 1s linear }
         .a.paused { animation-play-state: paused }
         .r { animation: grow 1s linear; animation-direction: reverse }
         .b { animation: grow 1s linear 1s both }",
    )
    .unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let t = ui.add(Some(root), "box", "class: t slow").unwrap();
    let a = ui.add(Some(root), "box", "class: a").unwrap();
    let r = ui.add(Some(root), "box", "class: r").unwrap();
    let b = ui.add(Some(root), "box", "class: b").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let w = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.layout.size.width;
    assert_eq!(w(&ui, b), L::Dimension::Px(0.0), "backwards: the first keyframe during the delay");
    ui.add_class(t, "off").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    let s = ui.layout(t).unwrap().style.clone();
    assert_eq!(s.paint.opacity, 0.75, "the longhand wins over the duration of the shorthand, for every item (the list repeats)");
    assert_eq!(s.layout.size.width, L::Dimension::Px(12.5));
    assert_eq!(w(&ui, a), L::Dimension::Px(50.0));
    assert_eq!(w(&ui, r), L::Dimension::Px(50.0));
    ui.add_class(a, "paused").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.75);
    ui.update(400.0, 300.0);
    assert_eq!(w(&ui, a), L::Dimension::Px(50.0), "paused: it keeps its place");
    assert_eq!(w(&ui, r), L::Dimension::Px(25.0), "reverse: from the end to the start");
    ui.remove_class(a, "paused").unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.85);
    ui.update(400.0, 300.0);
    assert!(matches!(w(&ui, a), L::Dimension::Px(v) if (v - 60.0).abs() < 1e-3), "it goes on from where it was paused");
    ui.set_time(1.5);
    ui.update(400.0, 300.0);
    assert_eq!(w(&ui, b), L::Dimension::Px(50.0));
    ui.set_time(3.0);
    ui.update(400.0, 300.0);
    assert_eq!(w(&ui, b), L::Dimension::Px(100.0), "forwards: the last keyframe stays");
    // set on the node, a longhand changes its part of the shorthand
    ui.set(t, "transition-property", "width").unwrap();
    ui.set(t, "transition-delay", "1s").unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn grid_line_longhands() {
    let (mut ui, _, k) = page(
        ".i { grid-column: 1 / 2; grid-row: 1 } .i.moved { grid-column-start: 2; grid-column-end: span 2 } .j { grid-area: 2 / 1 / 3 / 4; grid-row-start: 1 }",
        "display: grid; grid-template-columns: 50px 50px 50px; grid-auto-rows: 20px; width: 150px",
        &[("box", "class: i moved"), ("box", "class: j")],
    );
    ui.update(400.0, 300.0);
    let r = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().rect;
    assert_eq!((r(&ui, k[0]).x, r(&ui, k[0]).width), (50.0, 100.0), "the longhands win for their side");
    assert_eq!((r(&ui, k[1]).y, r(&ui, k[1]).height, r(&ui, k[1]).width), (0.0, 40.0, 150.0), "grid-area splits into the four lines");
    ui.set(k[0], "grid-column-start", "1").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!((r(&ui, k[0]).x, r(&ui, k[0]).width), (0.0, 100.0));
}

#[test]
fn content_sizes_in_min_and_max() {
    let (mut ui, _, k) = page(
        ".m { width: 10px; min-width: max-content } .n { width: 400px; max-width: min-content } .f { width: 1px; min-width: fit-content }
         .h { height: 2px; min-height: max-content } .w { width: max-content } .c { width: min-content }",
        "flex-direction: column; align-items: flex-start; width: 300px",
        &[("text", "class: m; text: two words"), ("text", "class: n; text: two words"), ("text", "class: f; text: two words"), ("text", "class: h; text: two words"), ("text", "class: w; text: two words"), ("text", "class: c; text: two words")],
    );
    ui.update(400.0, 300.0);
    let r = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().rect;
    let (max, min) = (r(&ui, k[4]).width, r(&ui, k[5]).width);
    assert!(max > min && min > 10.0, "{max} {min}");
    assert_eq!(r(&ui, k[0]).width, max, "min-width: max-content");
    assert_eq!(r(&ui, k[1]).width, min, "max-width: min-content");
    assert_eq!(r(&ui, k[2]).width, max, "min-width: fit-content (it fits)");
    assert!(r(&ui, k[3]).height > 2.0, "min-height: max-content");
}

#[test]
fn em_in_keyframes_is_the_font_size_of_the_node() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet(
        "main",
        ":root { font-size: 20px } @keyframes k { from { width: 2em } to { width: 4rem } } @keyframes f { from { font-size: 2em } to { font-size: 2em } }
         .a { font-size: 10px; animation: k 1s linear } .b { font-size: 10px; animation: f 1s linear }",
    )
    .unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let a = ui.add(Some(root), "box", "class: a").unwrap();
    let b = ui.add(Some(root), "box", "class: b").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    ui.set_time(0.5);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(b).unwrap().style.text.font_size, 40.0, "font-size: 2em is twice the parent's font size");
    assert_eq!(ui.layout(a).unwrap().style.layout.size.width, L::Dimension::Px(50.0), "half way from 2em (20px at a 10px font) to 4rem (80px)");
}

/// The generated children of `n`: (type name, text).
fn generated_of(ui: &Ui, n: NodeId) -> Vec<(String, String)> {
    let ctx = ui.context();
    let children = &ctx.node(n).unwrap().children;
    children
        .iter()
        .filter(|&&c| ui.is_generated(c))
        .map(|&c| {
            let ty = ctx.atom_name(ctx.registry().get(ctx.node(c).unwrap().ty).unwrap().name).unwrap().to_string();
            (ty, ui.get(c, "text").unwrap().as_str().unwrap_or("").to_string())
        })
        .collect()
}

#[test]
fn before_and_after_make_generated_nodes() {
    let (mut ui, _, k) = page(
        ".q::before { content: \"\\201C\"; color: #ff0000 } .q::after { content: '\" ' attr(id) ' !'; font-size: 20px }
         .tag:before { content: \"\" ; width: 8px; height: 8px; background-color: navy }
         .off::before { content: none } .norm::after { content: normal }",
        "flex-direction: column",
        &[("box", "class: q; id: one"), ("box", "class: tag"), ("box", "class: off norm"), ("box", "")],
    );
    ui.update(400.0, 300.0);
    assert_eq!(generated_of(&ui, k[0]), [("pseudo-before".to_string(), "\u{201C}".to_string()), ("pseudo-after".to_string(), "\" one !".to_string())]);
    assert_eq!(generated_of(&ui, k[1]), [("pseudo-before".to_string(), String::new())], "an empty string still makes the node");
    assert!(generated_of(&ui, k[2]).is_empty() && generated_of(&ui, k[3]).is_empty());
    // the rule styles the generated node
    let children = ui.context().node(k[0]).unwrap().children.clone();
    assert_eq!(ui.layout(children[0]).unwrap().style.text.color, 0xFFFF_0000);
    assert_eq!(ui.layout(children[1]).unwrap().style.text.font_size, 20.0);
    let dot = ui.context().node(k[1]).unwrap().children[0];
    let l = ui.layout(dot).unwrap();
    assert_eq!((l.rect.width, l.rect.height, l.style.paint.background), (8.0, 8.0, 0xFF00_0080));
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn generated_nodes_follow_classes_attributes_and_states() {
    let (mut ui, _, k) = page(
        ".on::after { content: attr(id) } box:hover::before { content: \"hover\" } .a:empty { height: 30px } .a > :first-child { height: 7px }",
        "flex-direction: column; align-items: flex-start",
        &[("box", "class: a; id: x; width: 100px; min-height: 10px")],
    );
    let a = k[0];
    ui.update(400.0, 300.0);
    assert!(generated_of(&ui, a).is_empty());
    ui.add_class(a, "on").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(generated_of(&ui, a), [("pseudo-after".to_string(), "x".to_string())]);
    // selectors do not count the generated node: the box is still :empty,
    // and the node is nobody's :first-child
    assert_eq!(ui.layout(a).unwrap().style.layout.size.height, L::Dimension::Px(30.0));
    let g = ui.context().node(a).unwrap().children[0];
    assert_eq!(ui.layout(g).unwrap().style.layout.size.height, L::Dimension::Auto);
    // the text follows the attribute
    ui.set(a, "id", "y").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(generated_of(&ui, a), [("pseudo-after".to_string(), "y".to_string())]);
    // a state can bring one, before the others
    ui.input(Input::PointerMove { x: 5.0, y: 5.0 });
    ui.update(400.0, 300.0);
    assert_eq!(generated_of(&ui, a).len(), 2);
    assert_eq!(generated_of(&ui, a)[0], ("pseudo-before".to_string(), "hover".to_string()));
    ui.input(Input::PointerLeave);
    ui.remove_class(a, "on").unwrap();
    ui.update(400.0, 300.0);
    assert!(generated_of(&ui, a).is_empty());
    // a child the app adds goes between the generated nodes
    ui.add_class(a, "on").unwrap();
    ui.update(400.0, 300.0);
    let child = ui.add(Some(a), "box", "").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.context().node(a).unwrap().children.first(), Some(&child));
    assert_eq!(generated_of(&ui, a).len(), 1);
    assert_eq!(ui.layout(child).unwrap().style.layout.size.height, L::Dimension::Px(7.0), "the app's child is the :first-child");
    // without the sheet the nodes go
    ui.set_stylesheet("main", ".a { width: 5px }").unwrap();
    ui.update(400.0, 300.0);
    assert!(generated_of(&ui, a).is_empty());
}

#[test]
fn generated_nodes_in_a_text_node_stand_around_its_text() {
    let (mut ui, _, k) = page(".t::before { content: \"[\" } .t::after { content: \"]\" }", "flex-direction: column; align-items: flex-start", &[("text", "class: t; text: mid")]);
    ui.update(400.0, 300.0);
    let children = ui.context().node(k[0]).unwrap().children.clone();
    assert_eq!(children.len(), 2);
    let x = |n| ui.layout(n).unwrap().rect.x;
    let host = ui.layout(k[0]).unwrap();
    let first_glyph = host.text.as_ref().unwrap().glyphs.first().unwrap().x + host.content.x;
    assert!(x(children[0]) < first_glyph, "::before stands before the text ({} and {first_glyph})", x(children[0]));
    assert!(x(children[1]) > first_glyph, "::after stands after it");
}

#[test]
fn sheets_without_before_or_after_make_no_generated_work() {
    let (mut ui, _, k) = page(".a { width: 10px }", "", &[("box", "class: a")]);
    ui.update(400.0, 300.0);
    assert!(!ui.frame.keep_styled && ui.frame.generated == 0 && ui.frame.styled_nodes.is_empty());
    assert!(ui.context().registry().find(ui.context().intern("pseudo-before")).is_none(), "the types are not even made");
    assert_eq!(ui.context().node(k[0]).unwrap().children.len(), 0);
}

#[test]
fn a_transform_holds_its_fixed_nodes() {
    let (mut ui, _, k) = page(
        ".panel { margin: 30px; width: 100px; height: 80px } .moved { transform: translate(10px, 0) }
         .pin { position: fixed; right: 0; bottom: 0; width: 10px; height: 10px }",
        "display: block",
        &[("box", "class: panel moved")],
    );
    let pin = ui.add(Some(k[0]), "box", "class: pin").unwrap();
    ui.update(400.0, 300.0);
    // CSS: the transformed box is the containing block, as for an absolute node
    assert_eq!(rect(&ui, pin), (120.0, 100.0, 10.0, 10.0));
    let r = ui.screen_rect(pin).unwrap();
    assert_eq!((r.x, r.y), (130.0, 100.0), "drawn with the transform");
    // without the transform it is against the window again, in the same update
    ui.set(k[0], "class", "panel").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, pin), (390.0, 290.0, 10.0, 10.0));
    ui.set(k[0], "class", "panel moved").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(rect(&ui, pin), (120.0, 100.0, 10.0, 10.0));
}

#[test]
fn justify_word_spacing_and_hyphens() {
    let long = "one two three four five six seven eight nine ten eleven twelve";
    let (mut ui, t) = texts(
        ".j { text-align: justify; width: 200px } .w { word-spacing: 10px } .h { width: 120px } .n { width: 120px; hyphens: none }",
        400.0,
        &[(long, "class: j"), ("a b", ""), ("a b", "class: w"), ("extra\u{AD}ordinarily", "class: h"), ("extra\u{AD}ordinarily", "class: n")],
    );
    let tl = |n| ui.layout(n).unwrap().text.clone().unwrap();
    let j = tl(t[0]);
    assert!(j.lines.len() > 2);
    // a wrapped line fills the width; the last line does not
    let line = j.lines[0];
    let last = j.glyphs[line.glyph_start..line.glyph_end].iter().rev().find(|g| g.x < line.x + line.width).unwrap();
    assert!((line.x + line.width - 200.5).abs() < 1.0, "{line:?} {last:?}");
    let end = j.lines[j.lines.len() - 1];
    assert!(end.width < 190.0);
    // word-spacing widens the space
    assert!(tl(t[2]).width - tl(t[1]).width > 9.9);
    // a soft hyphen breaks the word and shows a hyphen; with hyphens: none it does not break there
    let h = tl(t[3]);
    assert_eq!(h.lines.len(), 2);
    let g = h.glyphs[h.lines[0].glyph_end - 1];
    let (_, hyphen) = ui.fonts().glyph_for('-', g.font.face());
    assert_eq!(g.glyph, hyphen);
    assert_ne!(tl(t[4]).lines[0].end, h.lines[0].end);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn line_clamp_and_balance() {
    let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen";
    let (mut ui, t) = texts(
        ".c { width: 150px; line-clamp: 2 } .wk { width: 150px; display: block; -webkit-line-clamp: 2 } .b { width: 300px; text-wrap: balance } .u { width: 300px }",
        400.0,
        &[(long, "class: c"), (long, "class: wk"), ("a heading of some words that wraps once", "class: b"), ("a heading of some words that wraps once", "class: u")],
    );
    let tl = |n| ui.layout(n).unwrap().text.clone().unwrap();
    let c = tl(t[0]);
    assert_eq!(c.lines.len(), 2);
    let g = c.glyphs[c.lines[1].glyph_end - 2];
    let (_, dots) = ui.fonts().glyph_for('\u{2026}', g.font.face());
    assert_eq!(g.glyph, dots, "the last line ends with an ellipsis");
    assert_eq!(ui.layout(t[0]).unwrap().rect.height, c.height, "the box is two lines high");
    assert_eq!(tl(t[1]).lines.len(), 2);
    // balanced lines are about as long as each other
    let (b, u) = (tl(t[2]), tl(t[3]));
    assert_eq!(b.lines.len(), 2);
    let diff = |l: &rf_text::TextLayout| (l.lines[0].width - l.lines[1].width).abs();
    assert!(diff(&b) < diff(&u), "{} {}", diff(&b), diff(&u));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn font_feature_settings_and_ligatures() {
    let (mut ui, t) = texts(".off { font-feature-settings: \"liga\" 0 } .none { font-variant-ligatures: none } .tab { font-feature-settings: \"tnum\" }", 400.0, &[("office", ""), ("office", "class: off"), ("office", "class: none"), ("1111", "class: tab"), ("0000", "class: tab")]);
    let n = |i: usize| ui.layout(t[i]).unwrap().text.as_ref().unwrap().glyphs.len();
    assert!(n(1) >= n(0) && n(2) == n(1));
    let w = |i: usize| ui.layout(t[i]).unwrap().text.as_ref().unwrap().width;
    assert_eq!(w(3), w(4), "tabular digits");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn pseudo_elements_and_classes_of_the_web() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><div lang="de"><style>
            li::marker { color: #ff0000 }
            input::placeholder { color: #00ff00 }
            ::selection { background-color: #0000ff }
            p:lang(de) { width: 111px }
            p:dir(rtl) { height: 22px }
            a:any-link { width: 77px }
            p:target { width: 99px }
            </style><ul><li>one</li></ul><input placeholder="type"/><p id="p">x</p><p id="q" dir="rtl">y</p><a id="a" href="#p">go</a></div>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert!(ui.take_warnings().is_empty());
    let marker = ui.select("li-marker").unwrap()[0];
    assert_eq!(ui.layout(marker).unwrap().style.text.color, 0xFFFF_0000);
    let input = ui.select("input").unwrap()[0];
    assert_eq!(ui.layout(input).unwrap().placeholder_look().unwrap().text.color, 0xFF00_FF00);
    assert_eq!(ui.layout(input).unwrap().style.text.rare().selection_background, 0xFF00_00FF, "::selection reaches every node");
    let (p, q, a) = (ui.find("p").unwrap(), ui.find("q").unwrap(), ui.find("a").unwrap());
    assert_eq!(width(&ui, p), 111.0);
    assert_eq!(ui.layout(q).unwrap().rect.height, 22.0);
    assert_eq!(width(&ui, a), 77.0);
    ui.set_target(Some(q));
    ui.update(600.0, 400.0);
    assert_eq!((width(&ui, p), width(&ui, q)), (111.0, 99.0));
    assert_eq!(ui.target(), Some(q));
    ui.set_target(None);
    ui.update(600.0, 400.0);
    assert_eq!(width(&ui, q), 111.0);
}

#[test]
fn container_units_follow_the_container() {
    let (mut ui, _, k) = page(".c { container-type: inline-size; width: 200px; height: 50px } .c > box { width: 50cqw; height: 10px } .v { width: 10cqw; height: 10px }", "flex-direction: column; align-items: flex-start", &[("box", "class: c"), ("box", "class: v")]);
    let q = ui.add(Some(k[0]), "box", "").unwrap();
    ui.update(400.0, 300.0);
    let first = width(&ui, q);
    ui.update(400.0, 300.0);
    assert_eq!((first, width(&ui, q)), (100.0, 100.0), "half of the container's 200px");
    assert_eq!(width(&ui, k[1]), 40.0, "without a container: of the window");
    ui.set(k[0], "width", 300).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(width(&ui, q), 150.0, "the container grew");
}

#[test]
fn standard_forms_of_renderfi_properties() {
    // grid-auto-flow: the web's forms and renderfi's one-word forms
    for (v, want) in [
        ("dense", L::GridAutoFlow::RowDense),
        ("row dense", L::GridAutoFlow::RowDense),
        ("column dense", L::GridAutoFlow::ColumnDense),
        ("dense column", L::GridAutoFlow::ColumnDense),
        ("row-dense", L::GridAutoFlow::RowDense),
        ("column-dense", L::GridAutoFlow::ColumnDense),
        ("column", L::GridAutoFlow::Column),
        ("row", L::GridAutoFlow::Row),
    ] {
        let (mut ui, root, _) = page("", &format!("display: grid; grid-auto-flow: {v}"), &[("box", "")]);
        ui.update(200.0, 200.0);
        assert!(ui.take_warnings().is_empty(), "{v}");
        assert_eq!(ui.layout(root).unwrap().style.layout.grid().auto_flow, want, "{v}");
    }

    // font-smoothing and -webkit-font-smoothing set font-smooth
    use rf_core::style::FontSmooth;
    for (name, v, want) in [
        ("font-smoothing", "antialiased", FontSmooth::Grayscale),
        ("-webkit-font-smoothing", "antialiased", FontSmooth::Grayscale),
        ("-webkit-font-smoothing", "subpixel-antialiased", FontSmooth::Subpixel),
        ("-webkit-font-smoothing", "none", FontSmooth::None),
        ("-webkit-font-smoothing", "auto", FontSmooth::Auto),
    ] {
        let (mut ui, root, _) = page("", &format!("{name}: {v}"), &[]);
        ui.update(200.0, 200.0);
        assert!(ui.take_warnings().is_empty(), "{name}: {v}");
        assert_eq!(ui.layout(root).unwrap().style.text.smooth, want, "{name}: {v}");
    }

    // ::placeholder and ::selection, also with the `background` shorthand
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(r##"<link rel="preset" href="html"><div><style>input::placeholder { color: #00ff00 } input::selection { color: #ff0000; background: #0000ff }</style><input placeholder="type"/></div>"##)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().is_empty());
    let input = ui.select("input").unwrap()[0];
    assert_eq!(ui.layout(input).unwrap().placeholder_look().unwrap().text.color, 0xFF00_FF00);
    let rare = ui.layout(input).unwrap().style.text.rare();
    assert_eq!(rare.selection_color, 0xFFFF_0000);
    assert_eq!(rare.selection_background, 0xFF00_00FF);
}

/// Fit-content widths (CSS: min(max-content, max(min-content, room))):
/// text that wraps makes its box as wide as the room, not as its longest
/// line. The port's numbers (Chromium): the paragraph in a 340 px column
/// with 20 px padding is 300 px; a title with `max-width: 272.84px` and
/// `margin: 0 auto` is 272.84 px.
#[test]
fn wrapped_text_is_as_wide_as_the_room() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><body style="margin: 0"><style>
            .col { width: 340px; display: flex; flex-direction: column; align-items: center; padding: 0 20px; box-sizing: border-box }
            .col p { margin: 0; font-size: 15px; line-height: 1.35; text-align: center }
            .si-title { max-width: 272.84px; margin: 0 auto; font-size: 30px }
            .abs { position: relative; width: 200px; height: 100px }
            .abs p { position: absolute; left: 0; top: 0; margin: 0 }
            </style>
            <div class="col"><p id="p">Guess what's going to happen next on all your favourite shows.</p><p id="short">Short</p></div>
            <div class="col"><div id="title" class="si-title">Pick your shows and play along</div></div>
            <div class="abs"><p id="abs">Guess what's going to happen next on all your favourite shows.</p></div>
            </body>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    assert!(ui.take_warnings().is_empty());
    let rect = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    let p = rect("p");
    assert_eq!((p.x, p.width), (20.0, 300.0), "{p:?}");
    assert!(p.height > 30.0, "it wraps: {p:?}");
    let short = rect("short");
    assert!(short.width < 100.0 && (short.x - (170.0 - short.width / 2.0)).abs() < 0.01, "{short:?}");
    let title = rect("title");
    assert!((title.width - 272.84).abs() < 0.01 && title.height > 40.0, "{title:?}");
    let abs = rect("abs");
    assert_eq!(abs.width, 200.0, "{abs:?}");
}

/// Fit-content with forced breaks: a heading with a block child in a
/// centered flex column is as wide as its widest line, not as the room
/// (Chromium: the probe's h1 is 352.5 px of 380 px, at x 13.75 + 10).
#[test]
fn a_forced_break_keeps_the_box_as_wide_as_its_widest_line() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><body style="margin: 0; font: 14px sans-serif"><style>
            .hero { display: flex; flex-direction: column; align-items: center; width: 380px }
            .hero h1 { margin: 0; font: 900 28px/.95 sans-serif; text-transform: uppercase }
            .hero em { display: block; font-style: normal }
            </style>
            <div class="hero"><h1 id="h">Call tonight's drama. <em>Who knew?</em></h1></div>
            <div class="hero"><h1 id="one">Call tonight's drama.</h1></div>
            <div class="hero"><h1 id="br">Call tonight's drama.<br>Who knew?</h1></div>
            <div class="hero"><h1 id="mid">Who <em>Call tonight's drama.</em> knew?</h1></div>
            <div class="hero"><h1 id="wrap">Who knew? <em>Call tonight's drama, all of it, again</em></h1></div>
            </body>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 420.0);
    assert!(ui.take_warnings().is_empty());
    let rect = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    // the widest line is the first: the h1 is as wide as that line alone
    let (h, one) = (rect("h"), rect("one"));
    assert!(one.width < 380.0 && one.height < 30.0, "{one:?}");
    assert_eq!(h.width, one.width, "{h:?}");
    assert!((h.height - 2.0 * 28.0 * 0.95).abs() < 1.0, "two lines: {h:?}");
    assert!((h.x - (380.0 - h.width) / 2.0).abs() < 0.01, "centered: {h:?}");
    // a <br> is a forced break too
    assert_eq!((rect("br").width, rect("br").height), (one.width, h.height));
    // a block in the middle has a line of its own: three lines
    let mid = rect("mid");
    assert!(mid.width == one.width && (mid.height - 3.0 * 28.0 * 0.95).abs() < 1.0, "{mid:?}");
    // a block whose text wraps makes the box as wide as the room
    let wrap = rect("wrap");
    assert_eq!(wrap.width, 380.0, "{wrap:?}");
    assert!(wrap.height > 3.0 * 28.0 * 0.95 - 1.0, "three lines or more: {wrap:?}");
}

/// Text widths keep their fractions, as in browsers: a box as wide as its
/// text is not rounded up to a whole pixel. The port's numbers (Chromium,
/// its own font): the title 'Lit' is 59.47 px (renderfi was 60), and a
/// tab bar of four items was 2 px too wide (219.6 vs 222). Each tab is
/// its text plus its padding, and each starts where the one before ends
/// plus the gap. Widths are in 1/64 px, rounded up, as in Chromium
/// (`LayoutUnit`).
#[test]
fn text_widths_keep_their_fractions() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><body style="margin: 0; font: 15px sans-serif"><style>
            .title { position: absolute; left: 0; top: 0; margin: 0; font-size: 37px; font-weight: 800 }
            .tabs { display: flex; gap: 6px; position: absolute; left: 3px; top: 60px }
            .tabs button { padding: 6px 10.5px; border: 0; font: inherit }
            </style>
            <p id="lit" class="title">Lit</p>
            <div class="tabs"><button id="t0">Tonight</button><button id="t1">Picks</button><button id="t2">Leaderboard</button><button id="t3">You</button></div>
            </body>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.take_warnings().is_empty());
    let lay = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().clone();
    let lit = lay("lit");
    let text = lit.text.as_ref().unwrap().width;
    assert!(text.fract() != 0.0, "the test needs a fractional width: {text}");
    let unit = |w: f32| (w * 64.0).ceil() / 64.0;
    assert_eq!(lit.rect.width, unit(text), "{lit:?}");
    assert!(lit.rect.width.fract() != 0.0 && lit.rect.width - text < 1.0 / 64.0);
    assert_eq!(lit.text.as_ref().unwrap().lines.len(), 1);
    let mut x = 3.0;
    let mut fractional = 0;
    for i in 0..4 {
        let t = lay(&format!("t{i}"));
        // (a button is a box that holds its text)
        let label = ui.context().node(t.id).unwrap().children[0];
        let w = ui.layout(label).unwrap().text.as_ref().unwrap().width;
        fractional += (w.fract() != 0.0) as usize;
        assert_eq!(t.rect.width, unit(w) + 21.0, "tab {i}: {:?} for text {w}", t.rect);
        assert_eq!(t.rect.x, x, "tab {i}: {:?}", t.rect);
        assert_eq!(ui.layout(label).unwrap().text.as_ref().unwrap().lines.len(), 1, "tab {i} keeps one line");
        x += t.rect.width + 6.0;
    }
    assert!(fractional >= 3, "{fractional}");
}

/// Spans in a text that become blocks and inlines again, gain and lose
/// text, in a centered column: an update after each equals a full one.
#[test]
fn random_block_spans_in_text_equal_full_layouts() {
    const PAGE: &str = r#"<link rel="preset" href="html"><body style="margin: 0">
      <div style="display: flex; flex-direction: column; align-items: center; width: 200px">
        <p id="t">One two <em id="s0">three</em> four <span id="s1">five six</span><b id="s2"></b> seven</p>
      </div></body>"#;
    let load = || {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(PAGE).unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 300.0);
        ui
    };
    let displays = ["block", "inline", "flow-root", "list-item", "inline-block", "none"];
    let texts = ["", " ", "x", "a few more words here", "a\nb"];
    for seed in [1u64, 2, 3] {
        let mut rng = rf_util::Rng::new(seed);
        let (mut inc, mut full) = (load(), load());
        for k in 0..40 {
            let id = format!("s{}", rng.below(3));
            let (d, t, op) = (displays[rng.below(displays.len())], texts[rng.below(texts.len())], rng.below(3));
            for ui in [&mut inc, &mut full] {
                let node = ui.find(&id).unwrap();
                match op {
                    0 => ui.set_style(node, &format!("display: {d}")).unwrap(),
                    1 => ui.set(node, "text", t).unwrap(),
                    // (a width, or auto: fit-content in the column)
                    _ => ui.set_style(ui.find("t").unwrap(), &if k % 2 == 0 { "width: auto".into() } else { format!("width: {}px", 40 + k * 4) }).unwrap(),
                }
            }
            inc.update(300.0, 300.0);
            full.frame.invalidate();
            full.update(300.0, 300.0);
            crate::incremental_tests::assert_same(&mut inc, &mut full, &format!("seed {seed} step {k}"));
        }
    }
}

/// A name that the engine knows for another reason (an event like
/// `pinch`, a keyword like `stretch`) is still an unknown property:
/// it gives a warning, not silence.
#[test]
fn a_name_that_is_no_property_warns() {
    let (mut ui, _, _) = page(".a { pinch: 10deg; stretch: red; width: 4px }", "", &[("box", "class: a")]);
    ui.update(100.0, 100.0);
    let w = ui.take_warnings();
    for name in ["pinch", "stretch"] {
        assert!(w.iter().any(|x| x.contains(&format!("unknown property '{name}'"))), "{name}: {w:?}");
    }
    assert_eq!(w.len(), 2, "{w:?}");
}

/// The `-webkit-` names that web CSS still writes give the same style as
/// the standard properties.
#[test]
fn webkit_names_are_read_as_the_standard_properties() {
    let text = "one two three four five six seven eight nine ten eleven twelve thirteen";
    let style_of = |css: &str| {
        let (mut ui, _, k) = page(css, "width: 60px", &[("text", "class: a")]);
        ui.set(k[0], "text", text).unwrap();
        ui.update(200.0, 200.0);
        assert!(ui.take_warnings().is_empty(), "{css}");
        let l = ui.layout(k[0]).unwrap();
        (l.style.clone(), l.text.as_ref().map_or(0, |t| t.lines.len()))
    };
    let webkit = style_of(
        ".a { display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden; \
         background-image: linear-gradient(red, blue); -webkit-background-clip: text; -webkit-text-fill-color: transparent; \
         -webkit-backdrop-filter: blur(4px); -webkit-mask: linear-gradient(black, transparent); -webkit-user-select: none }",
    );
    let standard = style_of(
        ".a { display: block; line-clamp: 2; overflow: hidden; \
         background-image: linear-gradient(red, blue); background-clip: text; color: transparent; \
         backdrop-filter: blur(4px); mask-image: linear-gradient(black, transparent); user-select: none }",
    );
    assert_eq!(webkit.1, 2, "two lines");
    assert_eq!(webkit, standard);
}

/// `:required`, `:optional`, `:in-range`, `:out-of-range`,
/// `:indeterminate`, `:user-valid`, `:modal`, `:popover-open` and
/// `:read-write` follow the properties, also when they change after the
/// first frame (only the changed node is restyled).
#[test]
fn form_and_top_layer_pseudo_classes_follow_the_properties() {
    let (mut ui, _, k) = page(
        "input, box { width: 10px; height: 10px } \
         :required { width: 21px } :optional { width: 22px } :user-valid { width: 51px } \
         :in-range { opacity: 0.25 } :out-of-range { opacity: 0.5 } \
         :indeterminate { width: 41px } :modal { width: 61px } :popover-open { width: 62px } \
         :read-write { color: #00ff00 } :read-only { color: #ff0000 }",
        "flex-direction: column; align-items: flex-start",
        &[("input", ""), ("input", ""), ("input", ""), ("input", ""), ("box", ""), ("box", ""), ("box", ""), ("box", "")],
    );
    ui.set(k[0], "required", true).unwrap();
    for (n, text) in [(k[2], "5"), (k[3], "50")] {
        ui.set(n, "min", "1").unwrap();
        ui.set(n, "max", "10").unwrap();
        ui.set(n, "text", text).unwrap();
    }
    ui.set(k[4], "indeterminate", true).unwrap();
    ui.set(k[5], "modal", true).unwrap();
    ui.set(k[6], "top-layer", true).unwrap();
    ui.set(k[7], "contenteditable", "true").unwrap();
    ui.update(400.0, 400.0);
    // the width, and the opacity that says in range (0.25) or out (0.5)
    let size = |ui: &Ui, n: NodeId| {
        let l = ui.layout(n).unwrap();
        (l.rect.width, l.style.paint.opacity)
    };
    let color = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.text.color;
    assert_eq!(size(&ui, k[0]), (21.0, 1.0), ":required");
    assert_eq!(size(&ui, k[1]), (22.0, 1.0), ":optional; no min or max: no range");
    assert_eq!(size(&ui, k[2]), (22.0, 0.25), ":in-range");
    assert_eq!(size(&ui, k[3]), (22.0, 0.5), ":out-of-range");
    assert_eq!(size(&ui, k[4]), (41.0, 1.0), ":indeterminate; a box is not a control");
    assert_eq!(size(&ui, k[5]), (61.0, 1.0), ":modal");
    assert_eq!(size(&ui, k[6]), (62.0, 1.0), ":popover-open");
    assert_eq!((color(&ui, k[1]), color(&ui, k[4]), color(&ui, k[7])), (0xFF00_FF00, 0xFFFF_0000, 0xFF00_FF00), ":read-write: a field, editable content");
    // changes after the first frame
    ui.set(k[0], "required", false).unwrap();
    ui.set(k[1], "readonly", true).unwrap();
    ui.set(k[2], "validity", Value::Atom(atoms::USER_VALID)).unwrap();
    ui.set(k[3], "text", "").unwrap();
    ui.set(k[4], "indeterminate", false).unwrap();
    ui.set(k[5], "modal", false).unwrap();
    ui.set(k[6], "top-layer", false).unwrap();
    ui.set(k[7], "contenteditable", "false").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(size(&ui, k[0]), (22.0, 1.0), "not required any more");
    assert_eq!(color(&ui, k[1]), 0xFFFF_0000, "readonly now: :read-only");
    assert_eq!(size(&ui, k[2]), (51.0, 0.25), ":user-valid");
    assert_eq!(size(&ui, k[3]), (22.0, 0.25), "an empty value is in range");
    assert_eq!((size(&ui, k[4]), size(&ui, k[5]), size(&ui, k[6])), ((10.0, 1.0), (10.0, 1.0), (10.0, 1.0)));
    assert_eq!(color(&ui, k[7]), 0xFFFF_0000, "not editable any more");
    // a value out of range again
    ui.set(k[3], "text", "0.5").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(size(&ui, k[3]).1, 0.5);
    // :fullscreen never matches yet
    let (mut ui, root, _) = page(":fullscreen { width: 5px }", "width: 50px", &[]);
    ui.update(100.0, 100.0);
    assert_eq!(width(&ui, root), 50.0);
}

/// `x::backdrop` styles the `backdrop` node whose first child matches
/// `x`, and a change of that child restyles the backdrop.
#[test]
fn backdrop_is_styled_from_the_node_inside() {
    let (mut ui, root, _) = page(
        ".dlg::backdrop { background-color: #0000ff } .dlg.closing::backdrop { background-color: #ff0000 }",
        "width: 200px; height: 200px",
        &[],
    );
    let back = ui.add(Some(root), "backdrop", "").unwrap();
    let dlg = ui.add(Some(back), "box", "width: 50px; height: 40px").unwrap();
    ui.set(dlg, atoms::CLASS, "dlg").unwrap();
    ui.update(400.0, 300.0);
    let l = ui.layout(back).unwrap();
    assert_eq!(l.style.paint.background, 0xFF00_00FF);
    // it covers the window and centers the node, in the top layer
    assert_eq!((l.rect.width, l.rect.height), (400.0, 300.0));
    assert!(ui.in_top_layer(back));
    let d = ui.layout(dlg).unwrap().rect;
    assert_eq!((d.x, d.y), (175.0, 130.0));
    ui.add_class(dlg, "closing").unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(back).unwrap().style.paint.background, 0xFFFF_0000, "the class of the node inside restyles the backdrop");
}

/// An absolute box whose insets leave it no room (`left: calc(100% + 6px)`
/// of its parent) is still as wide as its min-content width, as in CSS:
/// the label "68%" after a bar stays on one line (it was broken into one
/// character per line).
#[test]
fn an_absolute_label_past_its_parent_keeps_its_min_content_width() {
    let (mut ui, _, k) = page(
        ".track { width: 200px; height: 18px } .fill { width: 68%; height: 100% }
         .fill::after { content: \"68%\"; position: absolute; left: calc(100% + 6px); top: 0; font-size: 12px }
         .tag { position: absolute; left: 100%; top: 30px; font-size: 12px }",
        "display: block",
        &[("box", "class: track")],
    );
    let fill = ui.add(Some(k[0]), "box", "class: fill").unwrap();
    let tag = ui.add_text(k[0], "two words", "class: tag").unwrap();
    ui.update(400.0, 300.0);
    let label = ui.context().node(fill).unwrap().children.last().copied().unwrap();
    assert!(ui.is_generated(label));
    let lines = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().text.as_ref().map(|t| t.lines.len());
    assert_eq!(lines(&ui, label), Some(1), "68% on one line: {:?}", rect(&ui, label));
    // a text of two words breaks between them, never inside a word
    assert_eq!(lines(&ui, tag), Some(2), "{:?}", rect(&ui, tag));
}

/// `::placeholder` takes the text properties: the placeholder is laid out
/// and drawn in its own style, and inherits the rest from the field. A
/// field takes the rules of the nearest node at or above it (the field
/// inside a widget that is an `<input>`). Without a color of its own it is
/// the text color, faded.
#[test]
fn placeholder_has_its_own_text_style() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<link rel="preset" href="html"><div><style>
            input { font: 16px serif; letter-spacing: 3px; text-transform: uppercase; color: #000000 }
            #a::placeholder { letter-spacing: normal; text-transform: none; color: #ff0000; opacity: 0.5; background-color: #0000ff; text-decoration: underline; text-shadow: 1px 1px #00ff00 }
            .w::placeholder { font-size: 20px }
            #c:focus::placeholder { color: #00ff00 }
            </style><input id="a" placeholder="abc"/><div class="w"><input id="b" placeholder="abc"/></div><input id="c" placeholder="abc"/><input id="d" value="abc"/></div>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 400.0);
    assert!(ui.take_warnings().is_empty());
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|id| ui.find(id).unwrap());
    let la = ui.layout(a).unwrap();
    let look = la.placeholder_look().unwrap();
    assert_eq!((look.text.color, look.text.letter_spacing, look.text.bits & rf_core::style::TextStyle::TRANSFORM), (0xFFFF_0000, 0.0, 0));
    assert_eq!((look.faded, look.opacity, look.background), (false, 0.5, 0xFF00_00FF));
    assert!(!look.text.shadows.is_none() && look.text.bits & rf_core::style::TextStyle::UNDERLINE != 0);
    assert!(la.decorations.as_ref().is_some_and(|d| d.iter().any(|d| d.color == 0xFFFF_0000)), "the underline is in the placeholder's color");
    // (the input's own style is the typed text's: spaced and upper case)
    assert_eq!(la.style.text.letter_spacing, 3.0);
    let typed = |n| ui.layout(n).unwrap().text.as_ref().unwrap().width;
    let lb = ui.layout(b).unwrap().placeholder_look().unwrap();
    assert_eq!((lb.text.font_size, lb.text.letter_spacing, lb.faded), (20.0, 3.0, true), "from the node above, the rest from the input");
    // the text of a field is transformed and keeps its length
    assert_eq!(ui.layout(d).unwrap().text.as_ref().unwrap().text_len, 3);
    assert!(typed(d) > typed(a), "ABC spaced is wider than abc");
    // a rule with a state of the field
    assert!(ui.layout(c).unwrap().placeholder_look().unwrap().faded);
    ui.focus(Some(c));
    ui.update(600.0, 400.0);
    assert_eq!(ui.layout(c).unwrap().placeholder_look().unwrap().text.color, 0xFF00_FF00);
    // a typed text shows no placeholder
    assert!(ui.layout(d).unwrap().placeholder_look().is_none());
}
