//! Block layout tests. Expected values follow CSS 2.1 normal flow (with
//! border-box sizing); the reasoning is in the comments.

use super::*;

fn blk() -> Style {
    Style { display: Display::Block, ..s() }
}
fn margin(t: f32, r: f32, b: f32, l: f32) -> Edges<Dimension> {
    Edges { top: Px(t), right: Px(r), bottom: Px(b), left: Px(l) }
}

#[test]
fn block_children_stack_and_fill_width() {
    // Auto width = 300 - margins; auto heights come from content.
    let mut t = Tree::default();
    let a = t.leaf(height(50.0));
    let b = t.leaf(Style { margin: margin(0.0, 20.0, 0.0, 10.0), ..height(30.0) });
    let root = t.node(blk(), &[a, b]);
    t.run(root, Definite(300.0), Definite(500.0));
    assert_rect(&t, root, 0.0, 0.0, 300.0, 80.0);
    assert_rect(&t, a, 0.0, 0.0, 300.0, 50.0);
    assert_rect(&t, b, 10.0, 50.0, 270.0, 30.0);
}

#[test]
fn block_auto_margins_center_or_push() {
    // width 100 in 300: both auto -> (300-100)/2 = 100; left auto -> 200;
    // no auto margins (over-constrained) -> the left margin wins (LTR).
    let mut t = Tree::default();
    let auto = Edges { top: Px(0.0), right: Auto, bottom: Px(0.0), left: Auto };
    let a = t.leaf(Style { margin: auto, ..sized(100.0, 10.0) });
    let b = t.leaf(Style { margin: Edges { right: Px(0.0), ..auto }, ..sized(100.0, 10.0) });
    let c = t.leaf(Style { margin: margin(0.0, 10.0, 0.0, 10.0), ..sized(100.0, 10.0) });
    let root = t.node(blk(), &[a, b, c]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, a, 100.0, 0.0, 100.0, 10.0);
    assert_rect(&t, b, 200.0, 10.0, 100.0, 10.0);
    assert_rect(&t, c, 10.0, 20.0, 100.0, 10.0);
}

#[test]
fn block_sibling_margins_collapse() {
    // 30 and 10 -> 30; 30 and -10 -> 20; -5 and -10 -> -10.
    for (mb, mt, gap) in [(30.0, 10.0, 30.0), (30.0, -10.0, 20.0), (-5.0, -10.0, -10.0)] {
        let mut t = Tree::default();
        let a = t.leaf(Style { margin: margin(0.0, 0.0, mb, 0.0), ..height(20.0) });
        let b = t.leaf(Style { margin: margin(mt, 0.0, 0.0, 0.0), ..height(20.0) });
        let root = t.node(blk(), &[a, b]);
        t.run(root, Definite(100.0), MaxContent);
        assert_rect(&t, b, 0.0, 20.0 + gap, 100.0, 20.0);
        assert_rect(&t, root, 0.0, 0.0, 100.0, 40.0 + gap);
    }
}

#[test]
fn block_first_child_margin_collapses_with_parent() {
    // P (margin-top 10) has no top border/padding, so its first child's
    // margin-top 20 collapses with it: P sits at max(10, 20) = 20 and C at the
    // top of P. The root never collapses with its children.
    let mut t = Tree::default();
    let c = t.leaf(Style { margin: margin(20.0, 0.0, 0.0, 0.0), ..height(30.0) });
    let p = t.node(Style { margin: margin(10.0, 0.0, 0.0, 0.0), ..blk() }, &[c]);
    let root = t.node(blk(), &[p]);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, p, 0.0, 20.0, 200.0, 30.0);
    assert_rect(&t, c, 0.0, 0.0, 200.0, 30.0);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 50.0);

    // Padding-top 5 separates them: P at 10, C at 5 + 20 inside P,
    // P height = 5 + 20 + 30 = 55.
    let mut t = Tree::default();
    let c = t.leaf(Style { margin: margin(20.0, 0.0, 0.0, 0.0), ..height(30.0) });
    let pad = Edges { top: Px(5.0), right: Px(0.0), bottom: Px(0.0), left: Px(0.0) };
    let p = t.node(Style { margin: margin(10.0, 0.0, 0.0, 0.0), padding: pad, ..blk() }, &[c]);
    let root = t.node(blk(), &[p]);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, p, 0.0, 10.0, 200.0, 55.0);
    assert_rect(&t, c, 0.0, 25.0, 200.0, 30.0);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 65.0);
}

#[test]
fn block_last_child_margin_collapses_through_auto_height_parent() {
    // C's margin-bottom 25 leaves P (auto height) and collapses with S's
    // margin-top 10: S at 30 + max(25, 10) = 55.
    let mut t = Tree::default();
    let c = t.leaf(Style { margin: margin(0.0, 0.0, 25.0, 0.0), ..height(30.0) });
    let p = t.node(blk(), &[c]);
    let sib = t.leaf(Style { margin: margin(10.0, 0.0, 0.0, 0.0), ..height(10.0) });
    let root = t.node(blk(), &[p, sib]);
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, p, 0.0, 0.0, 100.0, 30.0);
    assert_rect(&t, sib, 0.0, 55.0, 100.0, 10.0);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 65.0);

    // A set height keeps the margin inside: S at 100 + 10.
    let mut t = Tree::default();
    let c = t.leaf(Style { margin: margin(0.0, 0.0, 25.0, 0.0), ..height(30.0) });
    let p = t.node(Style { size: Size { width: Auto, height: Px(100.0) }, ..blk() }, &[c]);
    let sib = t.leaf(Style { margin: margin(10.0, 0.0, 0.0, 0.0), ..height(10.0) });
    let root = t.node(blk(), &[p, sib]);
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, sib, 0.0, 110.0, 100.0, 10.0);
}

#[test]
fn empty_block_margins_collapse_through() {
    // E is empty, so 10 (A bottom), 30 and 5 (E) and 15 (B top) all collapse
    // into one 30px margin: B at 20 + 30.
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: margin(0.0, 0.0, 10.0, 0.0), ..height(20.0) });
    let e = t.leaf(Style { margin: margin(30.0, 0.0, 5.0, 0.0), ..blk() });
    let b = t.leaf(Style { margin: margin(15.0, 0.0, 0.0, 0.0), ..height(20.0) });
    let root = t.node(blk(), &[a, e, b]);
    t.run(root, Definite(200.0), MaxContent);
    assert_rect(&t, b, 0.0, 50.0, 200.0, 20.0);
    assert_eq!(t.layout(e).rect.height, 0.0);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 70.0);
}

#[test]
fn block_percent_sizes_and_max_width() {
    // Content box 400 - 2*10 = 380: 50% = 190, margin-left 10% = 38.
    // max-width 100 with auto margins: width 100, centered in 380 -> 10 + 140.
    // Percent height of a definite 200px parent (border-box, no vertical padding).
    let mut t = Tree::default();
    let a = t.leaf(Style {
        size: Size { width: Percent(50.0), height: Percent(50.0) },
        margin: Edges { left: Percent(10.0), ..Edges::all(Px(0.0)) },
        ..s()
    });
    let auto_lr = Edges { left: Auto, right: Auto, ..Edges::all(Px(0.0)) };
    let b = t.leaf(Style { max_size: Size { width: Px(100.0), height: Auto }, margin: auto_lr, ..height(10.0) });
    let pad = Edges { left: Px(10.0), right: Px(10.0), ..Edges::all(Px(0.0)) };
    let root = t
        .node(Style { padding: pad, ..Style { size: Size { width: Px(400.0), height: Px(200.0) }, ..blk() } }, &[a, b]);
    t.run(root, Definite(1000.0), MaxContent);
    assert_rect(&t, a, 48.0, 0.0, 190.0, 100.0);
    assert_rect(&t, b, 150.0, 100.0, 100.0, 10.0);

    // In an auto-height block a percent height behaves as auto (0 here).
    let mut t = Tree::default();
    let a = t.leaf(Style { size: Size { width: Auto, height: Percent(50.0) }, ..s() });
    let root = t.node(blk(), &[a]);
    t.run(root, Definite(100.0), Definite(400.0));
    assert_rect(&t, a, 0.0, 0.0, 100.0, 0.0);
}

#[test]
fn block_min_and_max_height() {
    // Content 30 -> min-height 50 wins; content 300 -> max-height 100 wins.
    let mut t = Tree::default();
    let a = t.leaf(height(30.0));
    let p = t.node(Style { min_size: Size { width: Auto, height: Px(50.0) }, ..blk() }, &[a]);
    let b = t.leaf(height(300.0));
    let q = t.node(Style { max_size: Size { width: Auto, height: Px(100.0) }, ..blk() }, &[b]);
    let root = t.node(blk(), &[p, q]);
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, p, 0.0, 0.0, 100.0, 50.0);
    assert_rect(&t, q, 0.0, 50.0, 100.0, 100.0);
}

#[test]
fn block_text_wraps_to_the_width() {
    // Text 240px wide at max-content in 100px: ceil(240/100) = 3 lines of 16.
    let mut t = Tree::default();
    let a = t.text(s(), 30, 5);
    let root = t.node(blk(), &[a]);
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 48.0);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 48.0);
}

#[test]
fn block_inside_flex_row() {
    // B's basis is its max-content width (text 10 chars = 80), then it grows
    // to 400 - 100 = 300. Inside a flex item margins do not escape: B height
    // = 5 + 10 + one 16px text line = 31, and the row is that tall.
    let mut t = Tree::default();
    let fixed = t.leaf(width(100.0));
    let first = t.leaf(Style { margin: margin(5.0, 0.0, 0.0, 0.0), ..height(10.0) });
    let text = t.text(s(), 10, 3);
    let b = t.node(Style { flex_grow: 1.0, ..blk() }, &[first, text]);
    let root = t.node(width(400.0), &[fixed, b]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, root, 0.0, 0.0, 400.0, 31.0);
    assert_rect(&t, b, 100.0, 0.0, 300.0, 31.0);
    assert_rect(&t, first, 0.0, 5.0, 300.0, 10.0);
    assert_rect(&t, text, 0.0, 15.0, 300.0, 16.0);
}

#[test]
fn block_in_centered_flex_column_is_fit_content() {
    // Not stretched, so the block takes fit-content = min(80, max(24, 300)) = 80.
    let mut t = Tree::default();
    let text = t.text(s(), 10, 3);
    let b = t.node(blk(), &[text]);
    let root = t.node(Style { align_items: AlignItems::Center, ..col() }, &[b]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, b, 110.0, 0.0, 80.0, 16.0);
}

#[test]
fn flex_inside_block() {
    // F fills 300 - 2*10 = 280; two grow-1 items get 140 each. The root does
    // not collapse margins, so its height is 10 + 20 + 10.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_grow: 1.0, ..height(20.0) });
    let b = t.leaf(Style { flex_grow: 1.0, ..height(20.0) });
    let f = t.node(Style { margin: Edges::all(Px(10.0)), ..s() }, &[a, b]);
    let root = t.node(blk(), &[f]);
    t.run(root, Definite(300.0), MaxContent);
    assert_rect(&t, f, 10.0, 10.0, 280.0, 20.0);
    assert_rect(&t, a, 0.0, 0.0, 140.0, 20.0);
    assert_rect(&t, b, 140.0, 0.0, 140.0, 20.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 40.0);
}

#[test]
fn block_absolute_hidden_and_scroll_content() {
    // Absolute child: right/bottom 0 against the 200x100 padding box -> (180, 80).
    // It and the display:none child take no space in the flow.
    // content_size: 3 x 50 = 150 (taller than the 100px box).
    let mut t = Tree::default();
    let abs = t.leaf(Style {
        position: Position::Absolute,
        inset: Edges { right: Px(0.0), bottom: Px(0.0), top: Auto, left: Auto },
        ..sized(20.0, 20.0)
    });
    let hidden_child = t.leaf(sized(10.0, 10.0));
    let hidden = t.node(Style { display: Display::None, ..blk() }, &[hidden_child]);
    let items: Vec<usize> = (0..3).map(|_| t.leaf(height(50.0))).collect();
    let mut kids = vec![abs, hidden];
    kids.extend(&items);
    let root = t.node(
        Style { overflow: Overflow::Scroll, ..Style { size: Size { width: Px(200.0), height: Px(100.0) }, ..blk() } },
        &kids,
    );
    t.run(root, Definite(500.0), MaxContent);
    assert_rect(&t, abs, 180.0, 80.0, 20.0, 20.0);
    assert_rect(&t, hidden, 0.0, 0.0, 0.0, 0.0);
    assert_rect(&t, hidden_child, 0.0, 0.0, 0.0, 0.0);
    assert_rect(&t, items[0], 0.0, 0.0, 200.0, 50.0);
    assert_rect(&t, items[2], 0.0, 100.0, 200.0, 50.0);
    assert_eq!(t.layout(root).content_size, Size { width: 200.0, height: 150.0 });
}

fn block_doc() -> (Tree, usize) {
    // A document: root block -> 100 sections -> 100 text paragraphs each,
    // with collapsing margins: 10,101 nodes.
    let mut t = Tree::default();
    let mut sections = Vec::new();
    for r in 0..100 {
        let mut ps = Vec::new();
        for i in 0..100 {
            let st = Style { margin: margin(8.0, 0.0, 8.0, 0.0), padding: Edges::all(Px(2.0)), ..blk() };
            ps.push(t.text(st, 20 + (i * 7 + r) % 200, 6));
        }
        sections.push(t.node(Style { margin: margin(16.0, 0.0, 16.0, 0.0), ..blk() }, &ps));
    }
    let root = t.node(Style { padding: Edges::all(Px(8.0)), ..blk() }, &sections);
    (t, root)
}

#[test]
fn block_doc_measures_each_leaf_once() {
    let (mut t, root) = block_doc();
    t.run(root, Definite(1280.0), MaxContent);
    assert_eq!(t.measure_calls.get(), 10_000);
    // Paragraph 0 of section 0: section margin 16 collapses with the
    // paragraph's 8 -> section at 8 + 16, paragraph at its top.
    let s0 = t.nodes[root].children[0];
    let p0 = t.nodes[s0].children[0];
    assert_eq!(t.layout(s0).rect.y, 24.0);
    assert_eq!(t.layout(p0).rect.y, 0.0);
}

#[test]
#[ignore]
fn bench_block_10k_nodes() {
    let (mut t, root) = block_doc();
    let iters = 50;
    let mut best = f64::MAX;
    let mut total = 0.0;
    for _ in 0..iters {
        let start = rf_util::time::Instant::now();
        compute_layout(&mut t, root, Size { width: Definite(1280.0), height: MaxContent });
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        best = best.min(ms);
        total += ms;
    }
    println!("10,101-node block document: best {best:.3} ms, mean {:.3} ms", total / iters as f64);
}

#[test]
fn a_flow_root_holds_the_margins_of_its_children() {
    // A block P lets the margins of its first and last child through: P
    // sits at 20 and is 30 tall. A flow root F (same content) keeps them:
    // it is 20 + 30 + 20 = 70 tall. An empty flow root keeps its own
    // margins apart (they do not collapse through it).
    let mut t = Tree::default();
    let child = |t: &mut Tree| t.leaf(Style { margin: margin(20.0, 0.0, 20.0, 0.0), ..height(30.0) });
    let (c1, c2) = (child(&mut t), child(&mut t));
    let p = t.node(blk(), &[c1]);
    let f = t.node(Style { flow_root: true, ..blk() }, &[c2]);
    let empty = t.leaf(Style { flow_root: true, margin: margin(10.0, 0.0, 10.0, 0.0), ..blk() });
    let last = t.leaf(height(5.0));
    let root = t.node(blk(), &[p, f, empty, last]);
    t.run(root, Definite(100.0), MaxContent);
    assert_rect(&t, p, 0.0, 20.0, 100.0, 30.0);
    assert_rect(&t, c2, 0.0, 20.0, 100.0, 30.0);
    // (P's bottom margin 20 and F's top margin 0 collapse to 20)
    assert_rect(&t, f, 0.0, 70.0, 100.0, 70.0);
    // the empty flow root: 10 above it, 10 below it
    assert_rect(&t, empty, 0.0, 150.0, 100.0, 0.0);
    assert_rect(&t, last, 0.0, 160.0, 100.0, 5.0);
}

#[test]
fn an_inline_level_box_in_a_block_is_fit_content() {
    // An inline-flex (or inline-block, inline-grid) box with an auto width
    // in a 300 wide block is as wide as its content: a 48 wide block and
    // 16 padding on each side, 80 (Chromium). A set width wins (50% of
    // 300), auto margins are 0, and in a flex row it is an item as any.
    let pad = Edges { left: Px(16.0), right: Px(16.0), ..Edges::all(Px(0.0)) };
    let inline = |s: Style| Style { inline_level: true, padding: pad, ..s };
    let mut t = Tree::default();
    let w = t.leaf(Style { display: Display::Block, ..sized(48.0, 10.0) });
    let a = t.node(inline(s()), &[w]);
    let w2 = t.leaf(Style { display: Display::Block, ..sized(48.0, 10.0) });
    let b = t.node(inline(blk()), &[w2]);
    let pct = t.leaf(Style { inline_level: true, size: Size { width: Percent(50.0), height: Px(5.0) }, ..s() });
    let auto = Edges { top: Px(0.0), right: Auto, bottom: Px(0.0), left: Auto };
    let centered = t.leaf(Style { inline_level: true, margin: auto, ..sized(100.0, 5.0) });
    let root = t.node(blk(), &[a, b, pct, centered]);
    t.run(root, Definite(300.0), MaxContent);
    // (side by side in lines: the 150 wide one does not fit after 160)
    assert_rect(&t, a, 0.0, 0.0, 80.0, 10.0);
    assert_rect(&t, w, 16.0, 0.0, 48.0, 10.0);
    assert_rect(&t, b, 80.0, 0.0, 80.0, 10.0);
    assert_rect(&t, pct, 0.0, 10.0, 150.0, 5.0);
    assert_rect(&t, centered, 150.0, 10.0, 100.0, 5.0);

    // in a flex column it stretches as an item
    let mut t = Tree::default();
    let w = t.leaf(sized(48.0, 10.0));
    let a = t.node(inline(s()), &[w]);
    let root = t.node(Style { size: Size { width: Px(300.0), height: Auto }, ..col() }, &[a]);
    t.run(root, MaxContent, MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 300.0, 10.0);
}

#[test]
fn inline_level_siblings_share_lines() {
    // Three 50 x 50 inline boxes in a 120 wide block: two on the first
    // line, the third on the next (CSS line boxes; WPT inline-flex.html).
    // A block after them starts under the lines; the margins of the boxes
    // do not collapse. With rtl the lines start at the right. A box of a
    // different height sits on the same baseline (an empty box: its
    // bottom edge).
    let ib = |w: f32, h: f32| Style { inline_level: true, ..sized(w, h) };
    let mut t = Tree::default();
    let a = t.leaf(ib(50.0, 50.0));
    let b = t.leaf(Style { margin: margin(5.0, 0.0, 5.0, 0.0), ..ib(50.0, 20.0) });
    let c = t.leaf(ib(50.0, 50.0));
    let after = t.leaf(height(10.0));
    let root = t.node(blk(), &[a, b, c, after]);
    t.run(root, Definite(120.0), MaxContent);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 50.0);
    // (bottom margin edge on the baseline at 50)
    assert_rect(&t, b, 50.0, 25.0, 50.0, 20.0);
    assert_rect(&t, c, 0.0, 50.0, 50.0, 50.0);
    assert_rect(&t, after, 0.0, 100.0, 120.0, 10.0);

    let mut t = Tree::default();
    let a = t.leaf(ib(50.0, 50.0));
    let b = t.leaf(ib(50.0, 50.0));
    let root = t.node(Style { rtl: true, ..blk() }, &[a, b]);
    t.run(root, Definite(120.0), MaxContent);
    assert_rect(&t, a, 70.0, 0.0, 50.0, 50.0);
    assert_rect(&t, b, 20.0, 0.0, 50.0, 50.0);

    // the max-content width of the block: side by side
    let mut t = Tree::default();
    let a = t.leaf(ib(50.0, 50.0));
    let b = t.leaf(ib(30.0, 50.0));
    let inner = t.node(blk(), &[a, b]);
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..s() }, &[inner]);
    t.run(root, Definite(400.0), MaxContent);
    assert_rect(&t, inner, 0.0, 0.0, 80.0, 50.0);
}

#[test]
fn justify_self_aligns_a_block_in_a_block() {
    // CSS Align 3 (WPT css-align/blocks): a block with an auto width and
    // justify-self is as wide as its content (20) and placed across the
    // 100 wide parent: center 40, end 80, in rtl start 80, left 0. Auto
    // margins win over it. A box wider than the parent starts at the
    // start; `unsafe` keeps it where it is aligned.
    let x_w = |align: AlignSelf, rtl: bool, w: f32, safety: u8, auto: bool| {
        let mut t = Tree::default();
        let inner = t.leaf(sized(w, 10.0));
        let margin = if auto { Edges { left: Auto, right: Px(0.0), top: Px(0.0), bottom: Px(0.0) } } else { Edges::all(Px(0.0)) };
        let b = t.node(Style { display: Display::Block, justify_self: align, self_safety: safety, margin, ..s() }, &[inner]);
        let root = t.node(Style { display: Display::Block, rtl, ..sized(100.0, 100.0) }, &[b]);
        t.run(root, MaxContent, MaxContent);
        let r = t.layout(b).rect;
        (r.x, r.width)
    };
    assert_eq!(x_w(AlignSelf::Center, false, 20.0, 0, false), (40.0, 20.0));
    assert_eq!(x_w(AlignSelf::FlexEnd, false, 20.0, 0, false), (80.0, 20.0));
    assert_eq!(x_w(AlignSelf::FlexStart, true, 20.0, 0, false), (80.0, 20.0));
    assert_eq!(x_w(AlignSelf::Left, true, 20.0, 0, false), (0.0, 20.0));
    assert_eq!(x_w(AlignSelf::Stretch, false, 20.0, 0, false), (0.0, 100.0));
    assert_eq!(x_w(AlignSelf::Center, false, 20.0, 0, true), (80.0, 20.0));
    assert_eq!(x_w(AlignSelf::FlexEnd, false, 120.0, 0, false), (0.0, 120.0));
    assert_eq!(x_w(AlignSelf::FlexEnd, false, 120.0, Style::UNSAFE, false), (-20.0, 120.0));
}
