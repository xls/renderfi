//! A wrapping row in a row, in a scroll container: where the lines break,
//! and what the scroll container sees of what sticks out of its children.

use super::*;

/// A scroll container (a row unless `column`) with a row box in it, with
/// a wrapping row of 100 tiles of 120 x 50 in that: (view, holder, cards).
fn tiles_in_a_scroll_box(t: &mut Tree, column: bool, holder: Style) -> (usize, usize, usize) {
    let tiles: Vec<_> = (0..100).map(|_| t.leaf(sized(120.0, 50.0))).collect();
    let gap = Size { width: 8.0, height: 8.0 };
    let cards = t.node(Style { flex_wrap: FlexWrap::Wrap, gap, ..s() }, &tiles);
    let holder = t.node(holder, &[cards]);
    let dir = if column { FlexDirection::Column } else { FlexDirection::Row };
    let view = t.node(Style { flex_direction: dir, overflow: Overflow::Scroll, padding: Edges::all(Px(12.0)), ..sized(800.0, 600.0) }, &[holder]);
    (view, holder, cards)
}

#[test]
fn a_wrapping_row_in_a_row_breaks_its_lines_at_the_width_it_gets() {
    // CSS: the wrapping row's flex base size is its max-content width (all
    // tiles on one line), but it shrinks to the row around it (its
    // automatic minimum is its min-content width: one tile) and breaks its
    // lines at that width: 6 tiles a line (6 * 120 + 5 * 8 = 760 <= 776),
    // 17 lines: 17 * 50 + 16 * 8 = 978
    for column in [false, true] {
        let mut t = Tree::default();
        let (view, holder, cards) = tiles_in_a_scroll_box(&mut t, column, s());
        t.run(view, Definite(1000.0), Definite(800.0));
        // in a row the boxes are stretched to its height; in a column they get their content height
        let h = if column { 978.0 } else { 576.0 };
        assert_rect(&t, holder, 12.0, 12.0, 776.0, h);
        assert_rect(&t, cards, 0.0, 0.0, 776.0, h);
        assert_eq!(t.layout(cards).content_size, Size { width: 760.0, height: 978.0 });
        // the scroll container sees the tiles that stick out of the boxes;
        // as in Chromium its end padding goes after the in-flow boxes, not
        // after what sticks out of them (gap 531)
        let end = if column { 12.0 } else { 0.0 };
        assert_eq!(t.layout(view).content_size, Size { width: 800.0, height: 12.0 + 978.0 + end }, "column: {column}");
    }
}

#[test]
fn what_sticks_out_of_a_clipping_box_is_not_content_further_up() {
    let mut t = Tree::default();
    let (view, holder, _) = tiles_in_a_scroll_box(&mut t, false, Style { overflow: Overflow::Hidden, ..s() });
    t.run(view, Definite(1000.0), Definite(800.0));
    assert_eq!(t.layout(holder).content_size, Size { width: 776.0, height: 978.0 });
    assert_eq!(t.layout(view).content_size, Size { width: 800.0, height: 600.0 });
}

#[test]
fn what_sticks_out_follows_a_change_below_a_relayout_boundary() {
    // the box has a fixed size: a change in the tiles stops at it, but the
    // content of the scroll container must still follow
    let holder = || Style { padding: Edges::all(Px(3.0)), border: Edges::all(2.0), ..sized(500.0, 100.0) };
    let avail = Size { width: Definite(1000.0), height: Definite(800.0) };
    let mut t = Tree::default();
    let (view, _, cards) = tiles_in_a_scroll_box(&mut t, false, holder());
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, view, avail, &mut cache);
    let mut changes = Vec::new();
    for (k, w, h) in [(30, 400.0, 20.0), (60, 700.0, 90.0), (99, 900.0, 10.0), (99, 10.0, 10.0)] {
        changes.push((k, w, h));
        let tile = t.nodes[cards].children[k];
        t.nodes[tile].style.size = Size { width: Px(w), height: Px(h) };
        cache.mark(tile);
        cache.propagate(&t, tile);
        compute_layout_cached(&mut t, view, avail, &mut cache);
        // the same from nothing
        let mut f = Tree::default();
        let (fview, _, fcards) = tiles_in_a_scroll_box(&mut f, false, holder());
        for &(k, w, h) in &changes {
            let tile = f.nodes[fcards].children[k];
            f.nodes[tile].style.size = Size { width: Px(w), height: Px(h) };
        }
        f.run(fview, avail.width, avail.height);
        for n in 0..t.nodes.len() {
            assert_eq!(t.layout(n), f.layout(n), "node {n} after tile {k}");
        }
    }
}

#[test]
fn the_end_padding_goes_after_the_in_flow_content_only() {
    // CSS Overflow 3, as Chromium (gap 531): a scroll container 200 x 100
    // with a padding of 10. An absolute child at 250, 150 (from the padding
    // box), 50 x 50, with end margins of 40: its border box ends at 300 and
    // 200; no padding after it, its margins do not count.
    let abs = Style {
        position: Position::Absolute,
        inset: Edges { left: Px(250.0), top: Px(150.0), right: Auto, bottom: Auto },
        margin: Edges { left: Px(0.0), top: Px(0.0), right: Px(40.0), bottom: Px(40.0) },
        ..sized(50.0, 50.0)
    };
    let view = |t: &mut Tree, kids: &[usize]| t.node(Style { overflow: Overflow::Scroll, padding: Edges::all(Px(10.0)), ..sized(200.0, 100.0) }, kids);
    let mut t = Tree::default();
    let a = t.leaf(abs.clone());
    let v = view(&mut t, &[a]);
    t.run(v, Definite(400.0), Definite(400.0));
    assert_eq!(t.layout(v).content_size, Size { width: 300.0, height: 200.0 });
    // an in-flow child: the padding goes after its margin box
    let mut t = Tree::default();
    let c = t.leaf(Style { margin: Edges { left: Px(0.0), top: Px(0.0), right: Px(5.0), bottom: Px(5.0) }, flex_shrink: 0.0, ..sized(300.0, 200.0) });
    let v = view(&mut t, &[c]);
    t.run(v, Definite(400.0), Definite(400.0));
    assert_eq!(t.layout(v).content_size, Size { width: 325.0, height: 225.0 });
    // an absolute child in a box that does not clip: what sticks out of
    // the box keeps its whole extent (the box's own padding is not lost),
    // with no padding after it
    let mut t = Tree::default();
    let a = t.leaf(Style { inset: Edges { left: Px(280.0), top: Px(0.0), right: Auto, bottom: Auto }, ..abs });
    let holder = t.node(Style { position: Position::Relative, padding: Edges::all(Px(7.0)), ..sized(100.0, 20.0) }, &[a]);
    let v = view(&mut t, &[holder]);
    t.run(v, Definite(400.0), Definite(400.0));
    // 10 + 280 + 50
    assert_eq!(t.layout(v).content_size.width, 340.0);
    // an in-flow child wider than the room through negative margins (the
    // gutter of the padding): its border box counts with no padding after
    // it, its margin box ends inside, and the padding goes after that
    let mut t = Tree::default();
    let neg = Edges { left: Px(-10.0), top: Px(0.0), right: Px(-10.0), bottom: Px(0.0) };
    let card = t.leaf(Style { margin: neg, size: Size { width: Auto, height: Px(20.0) }, ..s() });
    let inner = t.node(Style { flex_direction: FlexDirection::Column, align_items: AlignItems::Stretch, flex_grow: 1.0, ..s() }, &[card]);
    let v = view(&mut t, &[inner]);
    t.run(v, Definite(400.0), Definite(400.0));
    assert_rect(&t, card, -10.0, 0.0, 200.0, 20.0);
    assert_eq!(t.layout(v).content_size.width, 200.0);
}
