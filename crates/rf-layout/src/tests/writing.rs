//! Vertical writing modes (`Style::writing`, CSS `writing-mode`): a
//! vertical box is laid out with its axes turned, and its rects are
//! turned back. The styles hold physical values, as CSS computes them.

use super::*;

/// Give every node its [`Style::oriented`], for its parent's writing mode.
fn orient(t: &mut Tree) {
    for i in 0..t.nodes.len() {
        let parent = t.parent(i).map_or(Writing::HorizontalTb, |p| t.nodes[p].style.writing);
        t.nodes[i].style.orient(parent);
    }
}

fn run(t: &mut Tree, root: usize, w: AvailableSpace, h: AvailableSpace) {
    orient(t);
    t.run(root, w, h);
}

fn rl(style: Style) -> Style {
    Style { writing: Writing::VerticalRl, ..style }
}
fn lr(style: Style) -> Style {
    Style { writing: Writing::VerticalLr, ..style }
}
fn block(style: Style) -> Style {
    Style { display: Display::Block, ..style }
}
fn edges(t: f32, r: f32, b: f32, l: f32) -> Edges<Dimension> {
    Edges { top: Px(t), right: Px(r), bottom: Px(b), left: Px(l) }
}

#[test]
fn vertical_rl_stacks_blocks_from_the_right() {
    // the blocks fill the inline size (the height) and the first one is at the right
    let mut t = Tree::default();
    let a = t.leaf(block(rl(width(50.0))));
    let b = t.leaf(block(rl(width(30.0))));
    let v = t.node(block(rl(sized(300.0, 200.0))), &[a, b]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, v, 0.0, 0.0, 300.0, 200.0);
    assert_rect(&t, a, 250.0, 0.0, 50.0, 200.0);
    assert_rect(&t, b, 220.0, 0.0, 30.0, 200.0);
}

#[test]
fn vertical_lr_stacks_blocks_from_the_left() {
    let mut t = Tree::default();
    let a = t.leaf(block(lr(width(50.0))));
    let b = t.leaf(block(lr(width(30.0))));
    let v = t.node(block(lr(sized(300.0, 200.0))), &[a, b]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 200.0);
    assert_rect(&t, b, 50.0, 0.0, 30.0, 200.0);
}

#[test]
fn vertical_margins_and_padding_stay_on_their_physical_sides() {
    // block start is the right side: a sits inside 10 px of padding and 5 px of
    // its own right margin; its top margin moves it down
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: edges(8.0, 5.0, 0.0, 0.0), ..block(rl(width(50.0))) });
    let v = t.node(Style { padding: edges(0.0, 10.0, 0.0, 0.0), ..block(rl(sized(300.0, 200.0))) }, &[a]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, a, 300.0 - 10.0 - 5.0 - 50.0, 8.0, 50.0, 192.0);
}

#[test]
fn a_flex_row_runs_down_in_a_vertical_box() {
    // the main axis is the inline axis (down); cross start is the right side
    let mut t = Tree::default();
    let a = t.leaf(rl(sized(40.0, 20.0)));
    let b = t.leaf(rl(sized(30.0, 50.0)));
    let v = t.node(rl(sized(300.0, 200.0)), &[a, b]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, a, 260.0, 0.0, 40.0, 20.0);
    assert_rect(&t, b, 270.0, 20.0, 30.0, 50.0);
}

#[test]
fn rtl_in_a_vertical_box_starts_at_the_bottom() {
    let mut t = Tree::default();
    let a = t.leaf(rl(sized(40.0, 20.0)));
    let v = t.node(Style { rtl: true, ..rl(sized(300.0, 200.0)) }, &[a]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, a, 260.0, 180.0, 40.0, 20.0);
}

#[test]
fn absolute_insets_stay_physical() {
    let mut t = Tree::default();
    let a = t.leaf(Style { position: Position::Absolute, inset: Edges { top: Px(10.0), right: Px(20.0), bottom: Auto, left: Auto }, ..rl(sized(50.0, 30.0)) });
    let v = t.node(block(rl(sized(300.0, 200.0))), &[a]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, a, 230.0, 10.0, 50.0, 30.0);
}

#[test]
fn an_orthogonal_box_wraps_its_lines_at_the_height_of_its_containing_block() {
    // 40 characters of 8 px (320 px) wrap at the root's 100 px: 4 lines of
    // 16 px make the block size, which is the width; the block-level box
    // fills the width of its horizontal parent, and its text sits at the right
    let mut t = Tree::default();
    let text = t.text(block(rl(s())), 40, 5);
    let v = t.node(block(rl(s())), &[text]);
    let root = t.node(block(sized(300.0, 100.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, v, 0.0, 0.0, 300.0, 100.0);
    assert_rect(&t, text, 236.0, 0.0, 64.0, 100.0);
}

#[test]
fn an_orthogonal_box_wraps_at_the_window_without_a_definite_height() {
    // the root's height comes from its content: the window's 80 px is the room
    let mut t = Tree::default();
    let text = t.text(block(rl(s())), 40, 5);
    let v = t.node(block(rl(s())), &[text]);
    let root = t.node(block(width(300.0)), &[v]);
    run(&mut t, root, Definite(300.0), Definite(80.0));
    assert_rect(&t, v, 0.0, 0.0, 300.0, 80.0);
    assert_rect(&t, text, 236.0, 0.0, 64.0, 80.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 80.0);
}

#[test]
fn a_vertical_box_in_a_flex_row_is_as_wide_as_its_lines() {
    // a flex item: its width is the block size of its 4 lines
    let mut t = Tree::default();
    let text = t.text(rl(s()), 40, 5);
    let v = t.node(block(rl(s())), &[text]);
    let other = t.leaf(sized(20.0, 20.0));
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..sized(300.0, 100.0) }, &[v, other]);
    run(&mut t, root, W, W);
    assert_rect(&t, v, 0.0, 0.0, 64.0, 100.0);
    assert_rect(&t, other, 64.0, 0.0, 20.0, 20.0);
}

#[test]
fn a_horizontal_box_in_a_vertical_one_turns_back() {
    // h is 100 px wide (its block size in the vertical parent) and fills the
    // parent's height (the inline size); its text wraps at 100 px
    let mut t = Tree::default();
    let text = t.text(block(s()), 20, 5);
    let h = t.node(block(width(100.0)), &[text]);
    let v = t.node(block(rl(sized(300.0, 200.0))), &[h]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, h, 200.0, 0.0, 100.0, 200.0);
    assert_rect(&t, text, 0.0, 0.0, 100.0, 32.0);
}

#[test]
fn vertical_lr_inside_vertical_rl_places_by_the_parent() {
    // the inner box sits at the right (its parent's block start) and stacks
    // its own children from its left
    let mut t = Tree::default();
    let a = t.leaf(block(lr(width(20.0))));
    let b = t.leaf(block(lr(width(30.0))));
    let inner = t.node(Style { margin: edges(0.0, 5.0, 0.0, 0.0), ..block(lr(width(100.0))) }, &[a, b]);
    let v = t.node(block(rl(sized(300.0, 200.0))), &[inner]);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    assert_rect(&t, inner, 195.0, 0.0, 100.0, 200.0);
    assert_rect(&t, a, 0.0, 0.0, 20.0, 200.0);
    assert_rect(&t, b, 20.0, 0.0, 30.0, 200.0);
}

#[test]
fn a_vertical_grid_puts_columns_down_the_box() {
    // grid columns follow the inline axis: they run down; rows stack from the right
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(rl(s()))).collect();
    let mut g = rl(sized(300.0, 200.0));
    g.display = Display::Grid;
    g.grid_mut().columns = vec![TrackSize::Px(50.0), TrackSize::Px(70.0)];
    g.grid_mut().rows = vec![TrackSize::Px(40.0), TrackSize::Px(40.0)];
    let grid = t.node(g, &items);
    let root = t.node(block(sized(400.0, 300.0)), &[grid]);
    run(&mut t, root, W, W);
    assert_rect(&t, items[0], 260.0, 0.0, 40.0, 50.0);
    assert_rect(&t, items[1], 260.0, 50.0, 40.0, 70.0);
    assert_rect(&t, items[2], 220.0, 0.0, 40.0, 50.0);
}

#[test]
fn a_vertical_scroll_box_reports_its_content_size_turned() {
    // 3 blocks of 150 px (block size: width) in a 200 px wide box: the
    // content is 450 wide and as high as the box
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(block(rl(width(150.0))))).collect();
    let v = t.node(Style { overflow: Overflow::Scroll, ..block(rl(sized(200.0, 100.0))) }, &items);
    let root = t.node(block(sized(400.0, 300.0)), &[v]);
    run(&mut t, root, W, W);
    let l = t.layout(v);
    assert_eq!((l.content_size.width, l.content_size.height), (450.0, 100.0));
    // the first block is at the right edge, the others go out to the left
    assert_rect(&t, items[0], 50.0, 0.0, 150.0, 100.0);
    assert_rect(&t, items[2], -250.0, 0.0, 150.0, 100.0);
}

#[test]
fn styles_of_horizontal_boxes_get_no_oriented_copy() {
    let mut st = sized(10.0, 20.0);
    st.orient(Writing::HorizontalTb);
    assert!(st.oriented.is_none());
    st.writing = Writing::VerticalRl;
    st.orient(Writing::HorizontalTb);
    let o = st.oriented.as_deref().unwrap();
    // the parent reads the physical size; the box lays out with it turned
    assert_eq!(o.outer.size, Size { width: Px(10.0), height: Px(20.0) });
    assert_eq!(o.inner.as_ref().unwrap().size, Size { width: Px(20.0), height: Px(10.0) });
    assert!(!o.placed);
}
