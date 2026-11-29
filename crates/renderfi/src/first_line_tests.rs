//! `::first-line` and `::first-letter` (first_line.rs): the styles reach
//! the first line and letter, the line breaks where the style says, and an
//! update after a change of the text, the width, the class or the tree
//! gives what a full update gives.

use crate::Ui;
use crate::incremental_tests::assert_same;
use rf_core::NodeId;

const CSS: &str = "
    .p::first-line { color: #ff0000; font-size: 30px }
    .big.p::first-line { font-size: 40px }
    .l::first-letter { color: #0000ff; font-size: 44px; background-color: #00ff00 }
    .bg::first-line { background-color: #ffff00; text-decoration: underline }
    .art::first-line { color: #00ff00; letter-spacing: 3px }
    .shadow::first-line { text-shadow: 2px 2px #ff00ff }
    .up::first-line { text-transform: uppercase }
";

const TEXT: &str = "one two three four five six seven eight nine ten";

/// A root with text nodes of the inline styles `texts`, laid out.
fn texts(texts: &[(&str, &str)]) -> (Ui, Vec<NodeId>) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
    let nodes = texts.iter().map(|(text, style)| ui.add_text(root, text, style).unwrap()).collect();
    ui.set_root(root).unwrap();
    ui.update(600.0, 600.0);
    (ui, nodes)
}

fn layout(ui: &Ui, n: NodeId) -> std::sync::Arc<rf_text::TextLayout> {
    ui.layout(n).unwrap().text.clone().unwrap()
}

/// The glyph sizes of line `i`.
fn sizes(ui: &Ui, n: NodeId, i: usize) -> Vec<f32> {
    let tl = layout(ui, n);
    let l = tl.lines[i];
    tl.glyphs[l.glyph_start..l.glyph_end].iter().map(|g| g.size).collect()
}

/// The colors the glyphs of the picture are drawn in, in order.
fn glyph_colors(ui: &mut Ui) -> Vec<(u32, usize)> {
    ui.display_list().flatten().cmds.iter().filter_map(|c| match c {
        rf_render::Cmd::Glyphs { color, glyphs, .. } => Some((*color, glyphs.len())),
        _ => None,
    }).collect()
}

/// The same change in a UI that is updated and one that is made new:
/// they agree.
fn check_same(a: &mut Ui, b: &mut Ui, what: &str) {
    a.update(600.0, 600.0);
    b.frame.invalidate();
    b.update(600.0, 600.0);
    assert_same(a, b, what);
}

#[test]
fn the_first_line_takes_its_style() {
    let (mut ui, t) = texts(&[(TEXT, "class: p; width: 200px"), (TEXT, "width: 200px")]);
    let tl = layout(&ui, t[0]);
    assert!(tl.lines.len() >= 3, "{} lines", tl.lines.len());
    assert!(sizes(&ui, t[0], 0).iter().all(|&s| s == 30.0), "the first line: 30px");
    assert!(sizes(&ui, t[0], 1).iter().all(|&s| s == 20.0), "the next lines: 20px");
    // the first line breaks for its own size: it holds less than the plain text's
    let plain = layout(&ui, t[1]);
    assert!(tl.lines[0].end < plain.lines[0].end && tl.lines[0].height > tl.lines[1].height);
    let first = ui.layout(t[0]).unwrap().first().cloned().expect("a first line");
    assert_eq!(first.end, tl.lines[0].end);
    // drawn: the glyphs of the first line in red, the others in white
    let colors = glyph_colors(&mut ui);
    let first_line_glyphs = tl.lines[0].glyph_end - tl.lines[0].glyph_start;
    assert!(colors.contains(&(0xFFFF_0000, first_line_glyphs)), "{colors:?}");
    assert!(colors.iter().any(|c| c.0 == 0xFFFF_FFFF));
    // a node without a rule has nothing of it
    assert!(ui.layout(t[1]).unwrap().first().is_none());
    assert!(!ui.frame.first.targets.contains_key(&t[1]));
}

#[test]
fn the_first_line_follows_changes() {
    let make = || texts(&[(TEXT, "class: p; width: 300px"), ("short", "")]);
    let ((mut a, t), (mut b, _)) = (make(), make());
    let end = |ui: &Ui| ui.layout(t[0]).unwrap().first().map(|f| f.end);
    let before = end(&a);
    // a new width moves the line break
    for ui in [&mut a, &mut b] {
        ui.set_style(t[0], "width: 200px").unwrap();
    }
    check_same(&mut a, &mut b, "width");
    assert!(end(&a) < before);
    assert_eq!(end(&a), Some(layout(&a, t[0]).lines[0].end));
    // a new text
    for ui in [&mut a, &mut b] {
        ui.set(t[0], "text", "alpha beta gamma delta epsilon zeta eta theta").unwrap();
    }
    check_same(&mut a, &mut b, "text");
    assert_eq!(end(&a), Some(layout(&a, t[0]).lines[0].end));
    // another rule fits: a bigger first line
    for ui in [&mut a, &mut b] {
        ui.set_class(t[0], "big", true).unwrap();
    }
    check_same(&mut a, &mut b, "class");
    assert!(sizes(&a, t[0], 0).iter().all(|&s| s == 40.0));
    // no rule fits any more: the text is plain again
    for ui in [&mut a, &mut b] {
        ui.set(t[0], "class", "").unwrap();
    }
    check_same(&mut a, &mut b, "no class");
    assert!(sizes(&a, t[0], 0).iter().all(|&s| s == 20.0) && a.layout(t[0]).unwrap().first().is_none());
    assert!(a.frame.first.hosts.is_empty() && a.frame.first.targets.is_empty());
    // and back
    for ui in [&mut a, &mut b] {
        ui.set(t[0], "class", "p").unwrap();
    }
    check_same(&mut a, &mut b, "class again");
    assert!(sizes(&a, t[0], 0).iter().all(|&s| s == 30.0));
}

#[test]
fn a_block_styles_the_first_line_of_its_first_text() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("main", CSS).unwrap();
        let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
        let art = ui.add(Some(root), "box", "class: art; display: block").unwrap();
        // an empty block first: it has no line, so the text after it has the first one
        ui.add(Some(art), "box", "display: block").unwrap();
        let inner = ui.add(Some(art), "box", "display: block").unwrap();
        let a = ui.add_text(inner, "first text", "").unwrap();
        let b = ui.add_text(art, "second text", "").unwrap();
        ui.set_root(root).unwrap();
        ui.update(600.0, 600.0);
        (ui, [art, inner, a, b])
    };
    let ((mut ui, [art, inner, a, b]), (mut full, _)) = (make(), make());
    let color = |ui: &Ui, n| ui.layout(n).unwrap().first().map(|f| f.colors.clone());
    assert_eq!(color(&ui, a), Some(vec![(10, 0xFF00_FF00)]));
    assert_eq!(color(&ui, b), None);
    let spaced = layout(&ui, a);
    assert!(spaced.glyphs[1].x - spaced.glyphs[0].x > layout(&ui, b).glyphs[1].x - layout(&ui, b).glyphs[0].x, "the letter spacing");
    // a new first text takes the first line
    for u in [&mut ui, &mut full] {
        let t = u.add_text(inner, "new", "").unwrap();
        u.insert_child(inner, 0, t).unwrap();
    }
    check_same(&mut ui, &mut full, "new first text");
    let new = ui.context().node(inner).unwrap().children[0];
    assert!(color(&ui, new).is_some() && color(&ui, a).is_none());
    // a flex box has no first line (as in CSS)
    for u in [&mut ui, &mut full] {
        u.set_style(art, "display: flex").unwrap();
    }
    check_same(&mut ui, &mut full, "flex");
    assert!(color(&ui, new).is_none() && ui.frame.first.targets.is_empty());
}

#[test]
fn spans_keep_what_they_set() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", CSS).unwrap();
    let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
    let t = ui.add(Some(root), "text", "class: p").unwrap();
    let own = ui.add(Some(t), "span", "text: blue; color: #0000ff").unwrap();
    let plain = ui.add(Some(t), "span", "text: plain").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 600.0);
    let f = ui.layout(t).unwrap().first().cloned().unwrap();
    assert_eq!(f.colors, [(4, 0xFF00_00FF), (9, 0xFFFF_0000)], "the span with its own color keeps it");
    let _ = (own, plain);
}

#[test]
fn the_first_letter() {
    let (mut ui, t) = texts(&[("\u{201C}Hello,\u{201D} said the voice", "class: l"), ("  ab", "class: l"), ("x", "class: l p")]);
    let tl = layout(&ui, t[0]);
    let big: Vec<usize> = tl.glyphs.iter().filter(|g| g.size == 44.0).map(|g| g.cluster).collect();
    assert_eq!(big, [0, 3], "the quote and the H");
    let f = ui.layout(t[0]).unwrap().first().cloned().unwrap();
    assert_eq!((f.end, f.fills.clone()), (4, vec![(0, 4, 0xFF00_FF00)]));
    // spaces before it are not part of it
    assert_eq!(layout(&ui, t[1]).glyphs.iter().filter(|g| g.size == 44.0).map(|g| g.cluster).collect::<Vec<_>>(), [2]);
    // the letter is in the first line too: its style wins
    assert_eq!(layout(&ui, t[2]).glyphs[0].size, 44.0);
    // drawn: the background behind the letter, the letter in blue
    let dl = ui.display_list().flatten();
    assert!(dl.cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(0xFF00_FF00), .. })));
    assert!(glyph_colors(&mut ui).iter().any(|c| c.0 == 0xFF00_00FF));
}

#[test]
fn backgrounds_decorations_shadows_and_transforms() {
    let (mut ui, t) = texts(&[(TEXT, "class: bg; width: 300px"), (TEXT, "class: shadow; width: 300px"), ("abc def", "class: up")]);
    let tl = layout(&ui, t[0]);
    let l = ui.layout(t[0]).unwrap();
    // the underline of the first line only
    let lines = l.decorations.clone().unwrap();
    assert_eq!(lines.len(), 1);
    assert!((lines[0].rect.width - tl.lines[0].width).abs() < 1.0 && lines[0].color == 0xFFFF_FFFF);
    assert_eq!(l.first().unwrap().fills, [(0, tl.lines[0].end, 0xFFFF_FF00)]);
    assert!(l.first().unwrap().shadows.is_none());
    assert!(ui.layout(t[1]).unwrap().first().unwrap().shadows.is_some());
    // the shadow of the first line is drawn for its glyphs only
    let first_glyphs = {
        let tl = layout(&ui, t[1]);
        tl.lines[0].glyph_end - tl.lines[0].glyph_start
    };
    let shadows: Vec<_> = glyph_colors(&mut ui).into_iter().filter(|c| c.0 == 0xFFFF_00FF).collect();
    assert_eq!(shadows, [(0xFFFF_00FF, first_glyphs)]);
    // text-transform on the first line
    let up = layout(&ui, t[2]);
    let plain = texts(&[("ABC DEF", "")]);
    assert_eq!(up.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), layout(&plain.0, plain.1[0]).glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>());
}

#[test]
fn hover_on_a_box_above_changes_the_first_line() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("main", ".card:hover .title::first-line { color: #ff0000; font-size: 26px }").unwrap();
        let root = ui.add(None, "box", "display: block; font-size: 20px; color: #ffffff").unwrap();
        let card = ui.add(Some(root), "box", "class: card; display: block; height: 200px").unwrap();
        let title = ui.add_text(card, TEXT, "class: title; width: 300px").unwrap();
        ui.set_root(root).unwrap();
        ui.update(600.0, 600.0);
        (ui, title)
    };
    let ((mut ui, title), (mut full, _)) = (make(), make());
    assert!(ui.layout(title).unwrap().first().is_none());
    for u in [&mut ui, &mut full] {
        u.input(crate::Input::PointerMove { x: 5.0, y: 150.0 });
    }
    check_same(&mut ui, &mut full, "hover");
    assert!(sizes(&ui, title, 0).iter().all(|&s| s == 26.0));
    for u in [&mut ui, &mut full] {
        u.input(crate::Input::PointerLeave);
    }
    check_same(&mut ui, &mut full, "leave");
    assert!(ui.layout(title).unwrap().first().is_none() && sizes(&ui, title, 0).iter().all(|&s| s == 20.0));
}

/// A page of the HTML preset: `p` and the first paragraph of an
/// `article`, with a `b` that inherits the color and an `em` that sets its own.
#[test]
fn html_paragraphs() {
    let page = r#"<!DOCTYPE html>
<link rel="preset" href="html">
<html><body>
  <style>
    p::first-line { color: #ff0000 }
    article::first-letter { color: #00ff00 }
    em { color: #0000ff }
  </style>
  <p id="p">Some <b>bold</b> and <em>blue</em> words</p>
  <article id="a"><p id="first">First paragraph</p><p id="second">Second</p></article>
</body></html>"#;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(page).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(600.0, 900.0);
    let p = ui.find("p").unwrap();
    let f = ui.layout(p).unwrap().first().cloned().expect("p has a first line");
    let colors: Vec<u32> = f.colors.iter().map(|c| c.1).collect();
    assert!(colors.contains(&0xFFFF_0000) && colors.contains(&0xFF00_00FF), "{colors:?}");
    assert!(!colors.iter().any(|&c| c != 0xFFFF_0000 && c != 0xFF00_00FF), "b takes the first line's color: {colors:?}");
    let first = ui.layout(ui.find("first").unwrap()).unwrap().first().cloned().expect("the first paragraph");
    assert_eq!(first.colors[0], (1, 0xFF00_FF00), "the letter of the article");
    assert!(ui.layout(ui.find("second").unwrap()).unwrap().first().is_some_and(|f| f.colors.iter().all(|c| c.1 == 0xFFFF_0000)), "p::first-line of the second p, no letter");
}

#[test]
fn no_rule_costs_nothing() {
    let (ui, t) = texts(&[(TEXT, "width: 300px")]);
    assert!(ui.frame.first.hosts.is_empty() && ui.frame.first.targets.is_empty());
    let mut plain = Ui::with_threads(1);
    plain.set_stylesheet("main", ".x { color: red }").unwrap();
    let root = plain.add(None, "box", "").unwrap();
    plain.add_text(root, TEXT, "class: x").unwrap();
    plain.set_root(root).unwrap();
    plain.update(600.0, 600.0);
    assert!(plain.style_index.as_ref().is_some_and(|i| !i.has_text_pseudo()));
    assert!(plain.frame.first.hosts.is_empty());
    let _ = t;
}
