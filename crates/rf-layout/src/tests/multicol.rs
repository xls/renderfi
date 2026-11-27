//! Multi-column layout: `column-count`, `column-width`, `column-span`,
//! `column-fill`.

use super::*;

fn columns(count: u16, width: f32) -> Style {
    Style { display: Display::Block, columns: Columns { count, width, fill_auto: false }, ..s() }
}

fn margin_v(top: f32, bottom: f32) -> Edges<Dimension> {
    Edges { top: Px(top), bottom: Px(bottom), ..Edges::all(Px(0.0)) }
}

#[test]
fn the_count_and_the_width_give_the_columns() {
    assert_eq!(columns(3, 0.0).columns.resolve(320.0, 10.0), (3, 100.0));
    // as many columns of at least 100 as fit
    assert_eq!(columns(0, 100.0).columns.resolve(300.0, 10.0), (2, 145.0));
    assert_eq!(columns(0, 100.0).columns.resolve(50.0, 10.0), (1, 50.0));
    // the count is the most
    assert_eq!(columns(2, 50.0).columns.resolve(320.0, 10.0), (2, 155.0));
    assert_eq!(columns(4, 150.0).columns.resolve(320.0, 10.0), (2, 155.0));
}

#[test]
fn children_are_balanced_over_the_columns() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..6).map(|_| t.leaf(height(10.0))).collect();
    let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..columns(3, 0.0) }, &kids);
    t.run(root, Definite(320.0), W);
    for (i, &k) in kids.iter().enumerate() {
        assert_rect(&t, k, (i / 2) as f32 * 110.0, (i % 2) as f32 * 10.0, 100.0, 10.0);
    }
    assert_eq!(t.layout(root).rect.height, 20.0);
}

#[test]
fn a_tall_child_sets_the_height_and_the_rest_fills_up() {
    let mut t = Tree::default();
    let a = t.leaf(height(30.0));
    let b = t.leaf(height(10.0));
    let c = t.leaf(height(10.0));
    let d = t.leaf(height(10.0));
    let root = t.node(columns(2, 0.0), &[a, b, c, d]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 30.0);
    assert_rect(&t, b, 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, c, 100.0, 10.0, 100.0, 10.0);
    assert_rect(&t, d, 100.0, 20.0, 100.0, 10.0);
    assert_eq!(t.layout(root).rect.height, 30.0);
}

#[test]
fn margins_collapse_inside_a_column_and_are_left_out_at_its_ends() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..4).map(|_| t.leaf(Style { margin: margin_v(6.0, 4.0), ..height(10.0) })).collect();
    let root = t.node(columns(2, 0.0), &kids);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[0], 0.0, 0.0, 100.0, 10.0);
    assert_rect(&t, kids[1], 0.0, 16.0, 100.0, 10.0);
    assert_rect(&t, kids[2], 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, kids[3], 100.0, 16.0, 100.0, 10.0);
    assert_eq!(t.layout(root).rect.height, 26.0);
}

#[test]
fn a_spanning_child_starts_the_columns_again() {
    let mut t = Tree::default();
    let a = t.leaf(height(10.0));
    let b = t.leaf(height(10.0));
    let title = t.leaf(Style { column_span: true, margin: margin_v(5.0, 5.0), ..height(20.0) });
    let c = t.leaf(height(10.0));
    let d = t.leaf(height(10.0));
    let e = t.leaf(height(10.0));
    let root = t.node(columns(2, 0.0), &[a, b, title, c, d, e]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 10.0);
    assert_rect(&t, b, 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, title, 0.0, 15.0, 200.0, 20.0);
    assert_rect(&t, c, 0.0, 40.0, 100.0, 10.0);
    assert_rect(&t, d, 0.0, 50.0, 100.0, 10.0);
    assert_rect(&t, e, 100.0, 40.0, 100.0, 10.0);
    assert_eq!(t.layout(root).rect.height, 60.0);
}

#[test]
fn a_set_height_limits_the_columns_and_the_rest_overflows_sideways() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..6).map(|_| t.leaf(height(10.0))).collect();
    let style = Style { size: Size { width: Px(200.0), height: Px(15.0) }, ..columns(2, 0.0) };
    let root = t.node(style, &kids);
    t.run(root, Definite(200.0), W);
    // one child per column: six columns, four of them outside the box
    for (i, &k) in kids.iter().enumerate() {
        assert_rect(&t, k, i as f32 * 100.0, 0.0, 100.0, 10.0);
    }
    assert_eq!(t.layout(root).rect.height, 15.0);
    assert_eq!(t.layout(root).content_size.width, 600.0);
}

#[test]
fn fill_auto_fills_one_column_after_the_other() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..4).map(|_| t.leaf(height(10.0))).collect();
    let fill = Columns { count: 2, width: 0.0, fill_auto: true };
    let root = t.node(Style { size: Size { width: Px(200.0), height: Px(35.0) }, columns: fill, display: Display::Block, ..s() }, &kids);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[2], 0.0, 20.0, 100.0, 10.0);
    assert_rect(&t, kids[3], 100.0, 0.0, 100.0, 10.0);
    // without a height: everything in the first column
    let mut t = Tree::default();
    let kids: Vec<_> = (0..4).map(|_| t.leaf(height(10.0))).collect();
    let root = t.node(Style { columns: fill, display: Display::Block, ..s() }, &kids);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[3], 0.0, 30.0, 100.0, 10.0);
}

#[test]
fn text_wraps_to_the_column_and_paragraphs_flow_on() {
    let mut t = Tree::default();
    // 8 chars of 8 px: 64 wide on one line, two lines in a 40 px column
    let paragraphs: Vec<_> = (0..4).map(|_| t.text(s(), 8, 4)).collect();
    let root = t.node(Style { gap: Size { width: 20.0, height: 0.0 }, ..columns(2, 0.0) }, &paragraphs);
    t.run(root, Definite(100.0), W);
    let first = t.layout(paragraphs[0]).rect;
    assert_eq!((first.x, first.y, first.width), (0.0, 0.0, 40.0));
    assert!(first.height > 16.0, "the text wraps in the narrow column ({})", first.height);
    assert_eq!(t.layout(paragraphs[1]).rect.y, first.height);
    assert_eq!((t.layout(paragraphs[2]).rect.x, t.layout(paragraphs[2]).rect.y), (60.0, 0.0));
    assert_eq!(t.layout(root).rect.height, 2.0 * first.height);
}

#[test]
fn right_to_left_starts_the_columns_at_the_right() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..2).map(|_| t.leaf(height(10.0))).collect();
    let root = t.node(Style { rtl: true, ..columns(2, 0.0) }, &kids);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[0], 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, kids[1], 0.0, 0.0, 100.0, 10.0);
}

#[test]
fn a_taller_child_moves_the_others() {
    let mut t = Tree::default();
    let kids: Vec<_> = (0..4).map(|_| t.leaf(height(10.0))).collect();
    let cols = t.node(columns(2, 0.0), &kids);
    // (the fixed box around it is a relayout boundary)
    let root = t.node(Style { flex_direction: FlexDirection::Column, ..sized(200.0, 200.0) }, &[cols]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[2], 100.0, 0.0, 100.0, 10.0);
    t.nodes[kids[0]].style = height(30.0);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, kids[1], 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, kids[3], 100.0, 20.0, 100.0, 10.0);
}

/// `(line, dx, dy, height)` of each piece after the first.
fn frags(t: &Tree, n: usize) -> Vec<(u32, f32, f32, f32)> {
    t.nodes[n].frags.iter().map(|f| (f.line, f.dx, f.dy, f.height)).collect()
}

#[test]
fn a_long_text_flows_from_column_to_column() {
    let mut t = Tree::default();
    // 6 lines of 16 at 100 px: balanced over 3 columns, two lines each
    let text = t.text(s(), 75, 3);
    let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..columns(3, 0.0) }, &[text]);
    t.run(root, Definite(320.0), W);
    assert_rect(&t, text, 0.0, 0.0, 100.0, 32.0);
    assert_eq!(frags(&t, text), vec![(2, 110.0, -32.0, 32.0), (4, 220.0, -64.0, 32.0)]);
    assert_eq!(t.layout(root).rect.height, 32.0);
    assert_eq!(t.layout(root).content_size.width, 320.0);
}

#[test]
fn a_broken_text_keeps_two_lines_on_each_side() {
    let mut t = Tree::default();
    // a box of 40 first, then 3 lines: one line would fit beside it, but
    // a break needs two on each side, so the text moves on whole
    let a = t.leaf(height(40.0));
    let text = t.text(s(), 30, 3);
    let root = t.node(Style { size: Size { width: Px(200.0), height: Px(56.0) }, columns: Columns { count: 2, width: 0.0, fill_auto: true }, ..columns(2, 0.0) }, &[a, text]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, text, 100.0, 0.0, 100.0, 48.0);
    assert!(frags(&t, text).is_empty());
    // after a box of 20, two of four lines stay and two go on
    let mut t = Tree::default();
    let a = t.leaf(height(20.0));
    let text = t.text(s(), 50, 3);
    let root = t.node(Style { size: Size { width: Px(200.0), height: Px(56.0) }, columns: Columns { count: 2, width: 0.0, fill_auto: true }, ..columns(2, 0.0) }, &[a, text]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, text, 0.0, 20.0, 100.0, 32.0);
    assert_eq!(frags(&t, text), vec![(2, 100.0, -52.0, 32.0)]);
}

#[test]
fn break_inside_avoid_keeps_a_text_whole() {
    let mut t = Tree::default();
    let text = t.text(Style { break_avoid: true, ..s() }, 75, 3);
    let root = t.node(columns(3, 0.0), &[text]);
    t.run(root, Definite(300.0), W);
    assert_rect(&t, text, 0.0, 0.0, 100.0, 96.0);
    assert!(frags(&t, text).is_empty());
}

#[test]
fn a_spanning_child_ends_the_flow_of_a_text() {
    let mut t = Tree::default();
    let text = t.text(s(), 50, 3); // 4 lines
    let title = t.leaf(Style { column_span: true, ..height(20.0) });
    let after = t.text(s(), 50, 3);
    let root = t.node(columns(2, 0.0), &[text, title, after]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, text, 0.0, 0.0, 100.0, 32.0);
    assert_eq!(frags(&t, text), vec![(2, 100.0, -32.0, 32.0)]);
    assert_rect(&t, title, 0.0, 32.0, 200.0, 20.0);
    assert_rect(&t, after, 0.0, 52.0, 100.0, 32.0);
    assert_eq!(frags(&t, after), vec![(2, 100.0, -32.0, 32.0)]);
    assert_eq!(t.layout(root).rect.height, 84.0);
}

#[test]
fn padding_stays_with_the_first_and_the_last_piece() {
    let mut t = Tree::default();
    let pad = Edges { top: Px(4.0), bottom: Px(6.0), ..Edges::all(Px(0.0)) };
    let text = t.text(Style { padding: pad, ..s() }, 50, 3); // 4 lines: 4 + 64 + 6 = 74
    let root = t.node(columns(2, 0.0), &[text]);
    t.run(root, Definite(200.0), W);
    // first piece: the top padding and two lines; second: two lines and the bottom padding
    assert_rect(&t, text, 0.0, 0.0, 100.0, 36.0);
    assert_eq!(frags(&t, text), vec![(2, 100.0, -36.0, 38.0)]);
    assert_eq!(t.layout(root).rect.height, 38.0);
}
