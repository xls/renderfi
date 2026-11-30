//! `order`, baseline alignment, `wrap-reverse`, `content-box` and the
//! sizes taken from the content (`min-content`, `max-content`, `fit-content`).

use super::*;

#[test]
fn order_moves_items_in_the_layout_only() {
    let mut t = Tree::default();
    let a = t.leaf(sized(10.0, 10.0));
    let b = t.leaf(Style { order: -1, ..sized(20.0, 10.0) });
    let c = t.leaf(Style { order: 1, ..sized(30.0, 10.0) });
    let d = t.leaf(sized(40.0, 10.0));
    let root = t.node(s(), &[c, a, b, d]);
    t.run(root, Definite(200.0), W);
    // b (-1), then a and d (0, tree order), then c (1)
    assert_rect(&t, b, 0.0, 0.0, 20.0, 10.0);
    assert_rect(&t, a, 20.0, 0.0, 10.0, 10.0);
    assert_rect(&t, d, 30.0, 0.0, 40.0, 10.0);
    assert_rect(&t, c, 70.0, 0.0, 30.0, 10.0);
}

#[test]
fn order_places_grid_items() {
    let mut t = Tree::default();
    let a = t.leaf(height(10.0));
    let b = t.leaf(Style { order: -1, ..height(10.0) });
    let grid = Style { display: Display::Grid, grid: Some(Box::new(GridTemplate { columns: vec![TrackSize::Px(50.0), TrackSize::Px(50.0)], ..GridTemplate::DEFAULT })), ..s() };
    let root = t.node(grid, &[a, b]);
    t.run(root, Definite(100.0), W);
    assert_eq!((t.layout(b).rect.x, t.layout(a).rect.x), (0.0, 50.0));
}

#[test]
fn baseline_lines_up_the_first_lines() {
    let mut t = Tree::default();
    // text: 16 high, baseline 12 below its top
    let small = t.text(s(), 4, 4);
    let padded = t.text(Style { padding: Edges { top: Px(20.0), ..Edges::all(Px(0.0)) }, ..s() }, 4, 4);
    let plain = t.leaf(sized(10.0, 30.0)); // no baseline: its bottom edge
    let margin = t.text(Style { margin: Edges { top: Px(5.0), ..Edges::all(Px(0.0)) }, ..s() }, 4, 4);
    let root = t.node(Style { align_items: AlignItems::Baseline, ..s() }, &[small, padded, plain, margin]);
    t.run(root, Definite(400.0), W);
    // the baseline is 32 below the top of the line (the padded text: 20 + 12)
    assert_rect(&t, padded, 32.0, 0.0, 32.0, 36.0);
    assert_rect(&t, small, 0.0, 20.0, 32.0, 16.0);
    assert_rect(&t, plain, 64.0, 2.0, 10.0, 30.0);
    assert_rect(&t, margin, 74.0, 20.0, 32.0, 16.0);
    assert_eq!(t.layout(root).rect.height, 36.0);
}

#[test]
fn baseline_of_a_container_is_that_of_its_first_item() {
    let mut t = Tree::default();
    let label = t.text(s(), 4, 4);
    let inner = t.text(s(), 4, 4);
    let pad = Edges { top: Px(7.0), left: Px(3.0), ..Edges::all(Px(0.0)) };
    let column = t.node(Style { padding: pad, ..col() }, &[inner]);
    let block_text = t.text(Style { margin: Edges { top: Px(4.0), ..Edges::all(Px(0.0)) }, ..s() }, 4, 4);
    let block = t.node(Style { display: Display::Block, border: Edges::all(1.0), ..s() }, &[block_text]);
    let own = t.text(Style { align_self: AlignSelf::FlexEnd, ..s() }, 4, 4);
    let root = t.node(Style { align_items: AlignItems::Baseline, ..s() }, &[label, column, block, own]);
    t.run(root, Definite(400.0), W);
    // column: baseline at 7 + 12 = 19; block: at 1 + 4 + 12 = 17; label: at 12
    assert_eq!((t.layout(label).rect.y, t.layout(column).rect.y, t.layout(block).rect.y), (7.0, 0.0, 2.0));
    // the tallest part below the baseline is the block's: 19 + (22 - 17) = 24
    assert_eq!(t.layout(root).rect.height, 24.0);
    assert_eq!(t.layout(own).rect.y, 8.0, "align-self wins for one item");
}

#[test]
fn baseline_in_a_column_or_a_grid_is_the_start() {
    let mut t = Tree::default();
    let a = t.text(s(), 4, 4);
    let b = t.text(s(), 4, 4);
    let column = t.node(Style { align_items: AlignItems::Baseline, ..col() }, &[a, b]);
    t.run(column, Definite(100.0), W);
    assert_rect(&t, a, 0.0, 0.0, 32.0, 16.0);
    assert_rect(&t, b, 0.0, 16.0, 32.0, 16.0);
    let c = t.text(s(), 4, 4);
    let grid = Style { display: Display::Grid, grid: Some(Box::new(GridTemplate { rows: vec![TrackSize::Px(50.0)], ..GridTemplate::DEFAULT })), align_items: AlignItems::Baseline, ..s() };
    let g = t.node(grid, &[c]);
    t.run(g, Definite(100.0), W);
    assert_eq!((t.layout(c).rect.y, t.layout(c).rect.height), (0.0, 16.0));
}

#[test]
fn wrap_reverse_stacks_lines_from_the_end() {
    let mut t = Tree::default();
    let a = t.leaf(sized(60.0, 10.0));
    let b = t.leaf(sized(60.0, 20.0));
    let c = t.leaf(sized(60.0, 30.0));
    let style = Style { flex_wrap: FlexWrap::WrapReverse, align_content: AlignContent::FlexStart, align_items: AlignItems::FlexStart, ..sized(100.0, 100.0) };
    let root = t.node(style, &[a, b, c]);
    t.run(root, Definite(100.0), Definite(100.0));
    // three lines, the first at the bottom
    assert_rect(&t, a, 0.0, 90.0, 60.0, 10.0);
    assert_rect(&t, b, 0.0, 70.0, 60.0, 20.0);
    assert_rect(&t, c, 0.0, 40.0, 60.0, 30.0);

    // two items on a line: flex-start is the bottom of the line
    let a = t.leaf(sized(40.0, 10.0));
    let b = t.leaf(sized(40.0, 30.0));
    let c = t.leaf(sized(90.0, 5.0));
    let root = t.node(Style { flex_wrap: FlexWrap::WrapReverse, align_items: AlignItems::FlexStart, ..width(100.0) }, &[a, b, c]);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, c, 0.0, 0.0, 90.0, 5.0);
    assert_rect(&t, a, 0.0, 25.0, 40.0, 10.0);
    assert_rect(&t, b, 40.0, 5.0, 40.0, 30.0);
}

#[test]
fn content_box_adds_padding_and_border() {
    let mut t = Tree::default();
    let pad = Edges::all(Px(10.0));
    let a = t.leaf(Style { content_box: true, padding: pad, border: Edges::all(2.0), ..sized(100.0, 50.0) });
    let b = t.leaf(Style { padding: pad, border: Edges::all(2.0), ..sized(100.0, 50.0) });
    let c = t.leaf(Style { content_box: true, padding: pad, min_size: Size { width: Px(200.0), height: Auto }, max_size: Size { width: Auto, height: Px(20.0) }, ..sized(100.0, 50.0) });
    let d = t.leaf(Style { content_box: true, padding: pad, flex_basis: Px(30.0), ..height(10.0) });
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..s() }, &[a, b, c, d]);
    t.run(root, Definite(1000.0), W);
    assert_rect(&t, a, 0.0, 0.0, 124.0, 74.0);
    assert_rect(&t, b, 124.0, 0.0, 100.0, 50.0);
    assert_rect(&t, c, 224.0, 0.0, 220.0, 40.0);
    assert_rect(&t, d, 444.0, 0.0, 50.0, 30.0);
}

#[test]
fn sizes_from_the_content() {
    let size = |w: Dimension| Style { size: Size { width: w, height: Auto }, ..s() };
    let mut t = Tree::default();
    // 20 chars in words of 5: 160 wide on one line, 40 at the least
    let min = t.text(size(Dimension::MinContent), 20, 5);
    let max = t.text(size(Dimension::MaxContent), 20, 5);
    let fit = t.text(size(Dimension::FitContent), 20, 5);
    let auto = t.text(s(), 20, 5);
    // a column stretches auto widths, not the ones the content gives
    let column = t.node(Style { ..col() }, &[min, max, fit, auto]);
    t.run(column, Definite(100.0), W);
    assert_rect(&t, min, 0.0, 0.0, 40.0, 64.0);
    assert_rect(&t, max, 0.0, 64.0, 160.0, 16.0);
    assert_rect(&t, fit, 0.0, 80.0, 100.0, 32.0);
    assert_rect(&t, auto, 0.0, 112.0, 100.0, 32.0);

    // a block child with a content width does not fill its parent
    let min = t.text(Style { display: Display::Block, ..size(Dimension::MinContent) }, 20, 5);
    let fit = t.text(Style { display: Display::Block, ..size(Dimension::FitContent) }, 4, 4);
    let block = t.node(Style { display: Display::Block, ..s() }, &[min, fit]);
    t.run(block, Definite(300.0), W);
    assert_eq!((t.layout(min).rect.width, t.layout(fit).rect.width), (40.0, 32.0));

    // a row item: no stretching to the row's height, and min-content as the basis
    let tall = t.leaf(sized(10.0, 80.0));
    let h = t.text(Style { size: Size { width: Auto, height: Dimension::MaxContent }, ..s() }, 4, 4);
    let basis = t.text(Style { flex_basis: Dimension::MinContent, flex_shrink: 0.0, ..s() }, 20, 5);
    let row = t.node(s(), &[tall, h, basis]);
    t.run(row, Definite(300.0), W);
    assert_eq!(t.layout(h).rect.height, 16.0);
    assert_eq!(t.layout(basis).rect.width, 40.0);

    // an absolute box with both insets keeps its content width; the root too
    let abs = t.text(Style { position: Position::Absolute, inset: Edges { left: Px(0.0), right: Px(0.0), ..Edges::all(Auto) }, ..size(Dimension::MaxContent) }, 4, 4);
    let root = t.node(Style { ..size(Dimension::FitContent) }, &[abs, tall]);
    t.run(root, Definite(300.0), W);
    assert_eq!((t.layout(abs).rect.width, t.layout(root).rect.width), (32.0, 10.0));
}

#[test]
fn aspect_ratio_in_block_and_grid() {
    let mut t = Tree::default();
    let a = t.leaf(Style { display: Display::Block, aspect_ratio: Some(2.0), ..width(100.0) });
    let b = t.leaf(Style { display: Display::Block, aspect_ratio: Some(4.0), ..s() });
    let block = t.node(Style { display: Display::Block, ..s() }, &[a, b]);
    t.run(block, Definite(200.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 50.0);
    assert_rect(&t, b, 0.0, 50.0, 200.0, 50.0);
}

/// `<header style="display: flex; justify-content: space-between; width:
/// 380px"><a style="display: block; flex: 0 1 40%"><svg style="width:
/// 100%"/></a><p>text</p></header>`, the svg 319 x 52 by nature (from a
/// ported web app). Chromium: the link is 152 px (40 %), the svg 152 x 24.77.
fn header_with_picture(picture: Style) -> (Tree, usize, usize, usize) {
    let mut t = Tree::default();
    let svg = t.image(picture, 319.0, 52.0);
    let a = t.node(Style { display: Display::Block, flex_grow: 0.0, flex_shrink: 1.0, flex_basis: Percent(40.0), ..s() }, &[svg]);
    let p = t.text(s(), 20, 5);
    let header = t.node(Style { justify_content: JustifyContent::SpaceBetween, ..width(380.0) }, &[a, p]);
    t.run(header, W, W);
    (t, svg, a, p)
}

#[test]
fn a_picture_with_a_percent_width_adds_nothing_to_the_min_content() {
    // the link's automatic minimum is its min-content width: the svg adds 0
    let (t, svg, a, p) = header_with_picture(Style { size: Size { width: Percent(100.0), height: Auto }, ..s() });
    assert_rect(&t, a, 0.0, 0.0, 152.0, 24.777);
    assert_rect(&t, svg, 0.0, 0.0, 152.0, 152.0 * 52.0 / 319.0);
    assert_eq!((t.layout(p).rect.x, t.layout(p).rect.width), (220.0, 160.0));
    // `max-width: 100%` is a percentage too (the usual `img { max-width: 100% }`)
    let (t, svg, a, _) = header_with_picture(Style { max_size: Size { width: Percent(100.0), height: Auto }, ..s() });
    assert_eq!(t.layout(a).rect.width, 152.0);
    assert_rect(&t, svg, 0.0, 0.0, 152.0, 152.0 * 52.0 / 319.0);
    // a picture of a fixed width keeps its min-content width: 200 > 152
    let (t, svg, a, _) = header_with_picture(width(200.0));
    assert_eq!((t.layout(a).rect.width, t.layout(svg).rect.width), (200.0, 200.0));
    // and so does one without a width: its natural 319
    let (t, _, a, _) = header_with_picture(s());
    assert_eq!(t.layout(a).rect.width, 319.0);
}

/// A card `flex: 0 0 120px` (and a grid track of `min-content`) with a
/// picture of 960 x 640 that is `position: absolute; inset: 0; width:
/// 100%; height: 100%`: the picture is out of the flow, it adds nothing to
/// the card, and it is as large as the card (Chromium: 120 x 150).
#[test]
fn an_absolute_picture_adds_nothing_and_fills_its_box() {
    let abs = || Style {
        position: Position::Absolute,
        inset: Edges::all(Px(0.0)),
        size: Size { width: Percent(100.0), height: Percent(100.0) },
        ..s()
    };
    let mut t = Tree::default();
    let pic = t.image(abs(), 960.0, 640.0);
    let card = t.node(Style { flex_grow: 0.0, flex_shrink: 0.0, flex_basis: Px(120.0), size: Size { width: Auto, height: Px(150.0) }, ..s() }, &[pic]);
    let other = t.leaf(Style { flex_grow: 0.0, flex_shrink: 0.0, flex_basis: Px(120.0), ..height(150.0) });
    let row = t.node(Style { gap: Size { width: 8.0, height: 0.0 }, ..width(380.0) }, &[card, other]);
    t.run(row, W, W);
    assert_rect(&t, card, 0.0, 0.0, 120.0, 150.0);
    assert_rect(&t, pic, 0.0, 0.0, 120.0, 150.0);
    assert_rect(&t, other, 128.0, 0.0, 120.0, 150.0);
    // a min-content grid track: the picture adds nothing (the track is 0)
    let mut t = Tree::default();
    let pic = t.image(abs(), 960.0, 640.0);
    let cell = t.node(height(150.0), &[pic]);
    let grid = Style { display: Display::Grid, grid: Some(Box::new(GridTemplate { columns: vec![TrackSize::MinContent], ..GridTemplate::DEFAULT })), ..width(380.0) };
    let root = t.node(grid, &[cell]);
    t.run(root, W, W);
    assert_eq!(t.layout(cell).rect.width, 0.0);
    assert_rect(&t, pic, 0.0, 0.0, 0.0, 150.0);
}

// ---- fit-content (shrink-to-fit) widths ------------------------------------
// CSS: min(max-content, max(min-content, room)). Text that wraps in the
// room makes the box as wide as the room, not as its longest line.

/// The port's case: a 340 px column with 20 px padding and
/// `align-items: center`; a paragraph of 12 words of 32 px wraps in 300 px
/// (9 words, 288 px, on the first line). Chromium: 300 px.
#[test]
fn wrapped_text_in_a_centered_column_is_as_wide_as_the_room() {
    let mut t = Tree::default();
    let p = t.words(s(), 12, 4);
    let short = t.words(s(), 3, 4);
    let pad = Edges { left: Px(20.0), right: Px(20.0), ..Edges::all(Px(0.0)) };
    let column = Style { align_items: AlignItems::Center, padding: pad, ..width(340.0) };
    let root = t.node(Style { flex_direction: FlexDirection::Column, ..column }, &[p, short]);
    t.run(root, W, W);
    assert_rect(&t, p, 20.0, 0.0, 300.0, 32.0);
    // text that fits keeps its own width, centered
    assert_rect(&t, short, 122.0, 32.0, 96.0, 16.0);
    // the same at a smaller room: flex-start and stretch-less items too
    let mut t = Tree::default();
    let p = t.words(Style { align_self: AlignSelf::FlexStart, ..s() }, 12, 4);
    let root = t.node(col(), &[p]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, p, 0.0, 0.0, 200.0, 32.0);
}

/// `.si-title`: `max-width` and `margin: 0 auto` in a column. The text
/// wraps at the max width, so the box is as wide as that (Chromium:
/// 272.84 px).
#[test]
fn wrapped_text_with_a_max_width_and_auto_margins_takes_the_max_width() {
    let mut t = Tree::default();
    let auto = Edges { left: Auto, right: Auto, top: Px(0.0), bottom: Px(0.0) };
    let title = t.words(Style { margin: auto, max_size: Size { width: Px(272.84), height: Auto }, ..s() }, 12, 4);
    let root = t.node(Style { flex_direction: FlexDirection::Column, ..width(400.0) }, &[title]);
    t.run(root, W, W);
    let r = t.layout(title).rect;
    assert!((r.width - 272.84).abs() < 0.01 && (r.x - (400.0 - 272.84) / 2.0).abs() < 0.01, "{r:?}");
}

/// An absolutely positioned box and a grid item that is not stretched are
/// fit-content too; `width: fit-content` gives the same.
#[test]
fn wrapped_text_fits_the_room_when_absolute_in_a_grid_and_with_fit_content() {
    let mut t = Tree::default();
    let abs = t.words(Style { position: Position::Absolute, inset: Edges { left: Px(0.0), top: Px(0.0), right: Auto, bottom: Auto }, ..s() }, 12, 4);
    let root = t.node(sized(300.0, 200.0), &[abs]);
    t.run(root, W, W);
    assert_rect(&t, abs, 0.0, 0.0, 300.0, 32.0);

    let mut t = Tree::default();
    let item = t.words(Style { justify_self: AlignSelf::Center, ..s() }, 12, 4);
    let small = t.words(Style { justify_self: AlignSelf::Center, ..s() }, 3, 4);
    let grid = Style { display: Display::Grid, grid: Some(Box::new(GridTemplate { columns: vec![TrackSize::Px(300.0)], ..GridTemplate::DEFAULT })), ..s() };
    let root = t.node(grid, &[item, small]);
    t.run(root, W, W);
    assert_eq!(t.layout(item).rect.width, 300.0);
    assert_eq!((t.layout(small).rect.x, t.layout(small).rect.width), (102.0, 96.0));

    let mut t = Tree::default();
    let fit = t.words(Style { size: Size { width: Dimension::FitContent, height: Auto }, ..s() }, 12, 4);
    let root = t.node(Style { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, ..width(300.0) }, &[fit]);
    t.run(root, W, W);
    assert_eq!(t.layout(fit).rect.width, 300.0);
}
