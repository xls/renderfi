//! CSS as the web writes it: units, colors, math, shorthands.

use crate::*;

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
