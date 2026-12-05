//! Unit tests. Expected values are derived by hand from CSS flexbox semantics
//! (with border-box sizing); the reasoning is in the comments.

use std::cell::Cell;

use crate::*;
use AvailableSpace::{Definite, MaxContent};
use Dimension::{Auto, Percent, Px};

mod block;
mod grid;
mod incremental;
mod multicol;
mod overflow;
mod rtl;
mod web;
mod writing;

#[derive(Clone, Copy)]
enum Measure {
    None,
    Fixed(f32, f32),
    /// Text-like: max-content width = chars*8, min-content width = word*8,
    /// height = ceil(chars*8 / width) * 16.
    Text {
        chars: usize,
        word: usize,
    },
    /// Words of `word` characters of 8 px (no spaces), wrapped as real
    /// text is: as wide as its longest line, which can be narrower than
    /// the room.
    Words {
        words: usize,
        word: usize,
    },
    /// A picture (a replaced element) of this natural size: a known width
    /// or height gives the other one by its ratio.
    Image(f32, f32),
}

struct Node {
    style: Style,
    children: Vec<usize>,
    measure: Measure,
    layout: Option<Layout>,
    /// The pieces after the first, when a multi-column box broke it.
    frags: Vec<Fragment>,
}

#[derive(Default)]
struct Tree {
    nodes: Vec<Node>,
    measure_calls: Cell<usize>,
}

impl Tree {
    fn add(&mut self, style: Style, children: &[usize], measure: Measure) -> usize {
        self.nodes.push(Node { style, children: children.to_vec(), measure, layout: None, frags: Vec::new() });
        self.nodes.len() - 1
    }
    fn node(&mut self, style: Style, children: &[usize]) -> usize {
        self.add(style, children, Measure::None)
    }
    fn leaf(&mut self, style: Style) -> usize {
        self.add(style, &[], Measure::None)
    }
    fn fixed(&mut self, style: Style, w: f32, h: f32) -> usize {
        self.add(style, &[], Measure::Fixed(w, h))
    }
    fn image(&mut self, style: Style, w: f32, h: f32) -> usize {
        self.add(style, &[], Measure::Image(w, h))
    }
    fn text(&mut self, style: Style, chars: usize, word: usize) -> usize {
        self.add(style, &[], Measure::Text { chars, word })
    }
    fn words(&mut self, style: Style, words: usize, word: usize) -> usize {
        self.add(style, &[], Measure::Words { words, word })
    }
    fn layout(&self, id: usize) -> Layout {
        self.nodes[id].layout.unwrap_or_else(|| panic!("set_layout never called for node {id}"))
    }
    fn run(&mut self, root: usize, w: AvailableSpace, h: AvailableSpace) {
        compute_layout(self, root, Size { width: w, height: h });
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(l) = n.layout {
                let r = l.rect;
                for v in [r.x, r.y, r.width, r.height, l.content_size.width, l.content_size.height] {
                    assert!(v.is_finite(), "non-finite output for node {i}: {l:?}");
                }
            }
        }
    }
}

impl LayoutTree for Tree {
    type NodeId = usize;
    fn child_count(&self, node: usize) -> usize {
        self.nodes[node].children.len()
    }
    fn child(&self, node: usize, index: usize) -> usize {
        self.nodes[node].children[index]
    }
    fn parent(&self, node: usize) -> Option<usize> {
        self.nodes.iter().position(|n| n.children.contains(&node))
    }
    fn index(&self, node: usize) -> usize {
        node
    }
    fn layout(&self, node: usize) -> Option<Layout> {
        self.nodes[node].layout
    }
    fn style(&self, node: usize) -> &Style {
        &self.nodes[node].style
    }
    fn measure(&self, node: usize, known: Size<Option<f32>>, avail: Size<AvailableSpace>) -> Option<Size<f32>> {
        self.measure_calls.set(self.measure_calls.get() + 1);
        match self.nodes[node].measure {
            Measure::None => None,
            Measure::Fixed(w, h) => Some(Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }),
            Measure::Image(w, h) => Some(match (known.width, known.height) {
                (Some(kw), None) => Size { width: kw, height: kw * h / w },
                (None, Some(kh)) => Size { width: kh * w / h, height: kh },
                (kw, kh) => Size { width: kw.unwrap_or(w), height: kh.unwrap_or(h) },
            }),
            Measure::Text { chars, word } => {
                let maxc = chars as f32 * 8.0;
                let minc = word as f32 * 8.0;
                let w = known.width.unwrap_or(match avail.width {
                    Definite(a) => a.clamp(minc, maxc),
                    AvailableSpace::MinContent => minc,
                    MaxContent => maxc,
                });
                let lines = if w > 0.0 { (maxc / w).ceil().max(1.0) } else { 1.0 };
                Some(Size { width: w, height: known.height.unwrap_or(lines * 16.0) })
            }
            Measure::Words { words, word } => {
                let ww = word as f32 * 8.0;
                let per = |w: f32| ((w / ww).floor() as usize).clamp(1, words.max(1));
                let k = match (known.width, avail.width) {
                    (Some(w), _) | (None, Definite(w)) => per(w),
                    (None, AvailableSpace::MinContent) => 1,
                    (None, MaxContent) => words.max(1),
                };
                let w = known.width.unwrap_or(k as f32 * ww);
                Some(Size { width: w, height: known.height.unwrap_or(words.div_ceil(k) as f32 * 16.0) })
            }
        }
    }
    fn is_replaced(&self, node: usize) -> bool {
        matches!(self.nodes[node].measure, Measure::Image(..))
    }
    /// Text has its baseline 12 below the top of its first line.
    fn baseline(&self, node: usize, _size: Size<f32>) -> Option<f32> {
        matches!(self.nodes[node].measure, Measure::Text { .. }).then_some(12.0)
    }
    /// Text has lines of 16 px.
    fn line_bottoms(&self, node: usize, width: f32) -> Option<Vec<f32>> {
        let Measure::Text { chars, .. } = self.nodes[node].measure else { return None };
        let lines = if width > 0.0 { (chars as f32 * 8.0 / width).ceil().max(1.0) as usize } else { 1 };
        Some((1..=lines).map(|i| i as f32 * 16.0).collect())
    }
    fn set_fragments(&mut self, node: usize, fragments: &[Fragment]) {
        self.nodes[node].frags = fragments.to_vec();
    }
    fn set_layout(&mut self, node: usize, layout: Layout) {
        self.nodes[node].layout = Some(layout);
    }
}

// ---- style helpers ---------------------------------------------------------

fn s() -> Style {
    Style::default()
}
fn sized(w: f32, h: f32) -> Style {
    Style { size: Size { width: Px(w), height: Px(h) }, ..s() }
}
fn width(w: f32) -> Style {
    Style { size: Size { width: Px(w), height: Auto }, ..s() }
}
fn height(h: f32) -> Style {
    Style { size: Size { width: Auto, height: Px(h) }, ..s() }
}
fn col() -> Style {
    Style { flex_direction: FlexDirection::Column, ..s() }
}

#[track_caller]
fn assert_rect(t: &Tree, id: usize, x: f32, y: f32, w: f32, h: f32) {
    let r = t.layout(id).rect;
    let ok =
        (r.x - x).abs() < 0.01 && (r.y - y).abs() < 0.01 && (r.width - w).abs() < 0.01 && (r.height - h).abs() < 0.01;
    assert!(ok, "node {id}: got {r:?}, expected x={x} y={y} w={w} h={h}");
}

const W: AvailableSpace = MaxContent;

// ---- basic directions ------------------------------------------------------

#[test]
fn row_places_items_left_to_right() {
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 20.0));
    let b = t.leaf(sized(60.0, 30.0));
    let root = t.node(sized(300.0, 100.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 100.0);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 20.0);
    assert_rect(&t, b, 50.0, 0.0, 60.0, 30.0);
}

#[test]
fn column_stretches_width_and_root_height_is_content() {
    // Root fills the definite available width (200); auto height = 30 + 40.
    let mut t = Tree::default();
    let a = t.leaf(height(30.0));
    let b = t.leaf(height(40.0));
    let root = t.node(col(), &[a, b]);
    t.run(root, Definite(200.0), Definite(500.0));
    assert_rect(&t, root, 0.0, 0.0, 200.0, 70.0);
    assert_rect(&t, a, 0.0, 0.0, 200.0, 30.0);
    assert_rect(&t, b, 0.0, 30.0, 200.0, 40.0);
}

#[test]
fn root_auto_height_is_content_even_if_taller_than_available() {
    // Like a CSS block: 3 x 50 children in a 100px-high viewport -> root is 150
    // and the children do not shrink.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(height(50.0))).collect();
    let root = t.node(col(), &items);
    t.run(root, Definite(80.0), Definite(100.0));
    assert_rect(&t, root, 0.0, 0.0, 80.0, 150.0);
    assert_rect(&t, items[2], 0.0, 100.0, 80.0, 50.0);
}

#[test]
fn root_percent_size_and_max_clamp() {
    let mut t = Tree::default();
    let root = t.leaf(Style {
        size: Size { width: Auto, height: Percent(50.0) },
        max_size: Size { width: Px(300.0), height: Auto },
        ..s()
    });
    t.run(root, Definite(500.0), Definite(400.0));
    // width: fill 500 clamped to max 300; height 50% of 400.
    assert_rect(&t, root, 0.0, 0.0, 300.0, 200.0);
}

// ---- flexible lengths ------------------------------------------------------

#[test]
fn grow_distributes_free_space_by_factor() {
    // free = 400 - 150 = 250; A gets 1/4 = 62.5, B gets 3/4 = 187.5.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_grow: 1.0, ..width(100.0) });
    let b = t.leaf(Style { flex_grow: 3.0, ..width(50.0) });
    let root = t.node(sized(400.0, 50.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 162.5, 50.0);
    assert_rect(&t, b, 162.5, 0.0, 237.5, 50.0);
}

#[test]
fn a_large_basis_that_shrinks_to_fit_ends_exactly_at_the_room() {
    // A column 515 high: a bar 79 high (that does not shrink) and a body
    // that holds a list of 6000.13 px (min-height 0), with flex-grow 1. The
    // body shrinks to 436, exactly: `basis - share` in f32 left 436.00024
    // (the showcase's stage), and the boxes below it took that on.
    for content in [6000.13, 4321.7, 12345.67, 100.0] {
        let mut t = Tree::default();
        let bar = t.leaf(Style { flex_shrink: 0.0, ..height(79.0) });
        let list = t.leaf(height(content));
        let body = t.node(Style { flex_grow: 1.0, min_size: Size { width: Auto, height: Px(0.0) }, ..col() }, &[list]);
        let root = t.node(Style { size: Size { width: Px(300.0), height: Px(515.0) }, ..col() }, &[bar, body]);
        t.run(root, W, W);
        assert_eq!(t.layout(body).rect.height, 436.0, "content {content}");
        assert_eq!(t.layout(body).rect.y, 79.0);
    }
}

#[test]
fn grow_with_max_freezes_and_redistributes() {
    // basis 0 each, 200 each; A clamped to max 100 -> frozen; B gets 400-100 = 300.
    let mut t = Tree::default();
    let a =
        t.leaf(Style { flex_grow: 1.0, flex_basis: Px(0.0), max_size: Size { width: Px(100.0), height: Auto }, ..s() });
    let b = t.leaf(Style { flex_grow: 1.0, flex_basis: Px(0.0), ..s() });
    let root = t.node(sized(400.0, 50.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 50.0);
    assert_rect(&t, b, 100.0, 0.0, 300.0, 50.0);
}

#[test]
fn fractional_grow_sum_uses_only_part_of_free_space() {
    // sum of grow factors 0.5 < 1: only 0.5 * 200 = 100 is distributed.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_grow: 0.25, ..width(50.0) });
    let b = t.leaf(Style { flex_grow: 0.25, ..width(50.0) });
    let root = t.node(sized(300.0, 10.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 10.0);
    assert_rect(&t, b, 100.0, 0.0, 100.0, 10.0);
}

#[test]
fn shrink_with_min_clamp() {
    // 3 x 200 in 300: overflow 300, equal scaled factors -> 100 each.
    // C has min 180 -> frozen at 180; remaining A,B share 300-180 = 120 -> 60 each.
    let mut t = Tree::default();
    let a = t.leaf(width(200.0));
    let b = t.leaf(width(200.0));
    let c = t.leaf(Style { min_size: Size { width: Px(180.0), height: Auto }, ..width(200.0) });
    let root = t.node(sized(300.0, 10.0), &[a, b, c]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 60.0, 10.0);
    assert_rect(&t, b, 60.0, 0.0, 60.0, 10.0);
    assert_rect(&t, c, 120.0, 0.0, 180.0, 10.0);
}

#[test]
fn shrink_is_weighted_by_basis() {
    // overflow 100, scaled factors 100 : 200 -> A loses 33.33, B loses 66.67.
    let mut t = Tree::default();
    let a = t.leaf(width(100.0));
    let b = t.leaf(width(200.0));
    let root = t.node(sized(200.0, 10.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 66.666_67, 10.0);
    assert_rect(&t, b, 66.666_67, 0.0, 133.333_33, 10.0);
}

#[test]
fn shrink_zero_does_not_shrink() {
    // A can't shrink; B absorbs all 100 of overflow.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_shrink: 0.0, ..width(150.0) });
    let b = t.leaf(width(150.0));
    let root = t.node(sized(200.0, 10.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 150.0, 10.0);
    assert_rect(&t, b, 150.0, 0.0, 50.0, 10.0);
}

#[test]
fn basis_zero_grow_respects_auto_min_content() {
    // A: flex 1 1 0, text min-content 25*8 = 200. Hypothetical = max(0, 200).
    // Distribute 300 -> 150 each; A violates min -> 200, frozen; B gets 100.
    let mut t = Tree::default();
    let a = t.text(Style { flex_grow: 1.0, flex_basis: Px(0.0), ..s() }, 30, 25);
    let b = t.leaf(Style { flex_grow: 1.0, flex_basis: Px(0.0), ..s() });
    let root = t.node(width(300.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 200.0, 32.0); // 240/200 -> 2 lines
    assert_rect(&t, b, 200.0, 0.0, 100.0, 32.0);
}

/// A flex item with left and right padding `p` and border `b`, `flex: 1 1 0`.
fn padded(p: f32, b: f32) -> Style {
    let (z, zp) = (Edges::all(0.0), Edges::all(Px(0.0)));
    Style {
        flex_grow: 1.0,
        flex_basis: Px(0.0),
        padding: Edges { left: Px(p), right: Px(p), ..zp },
        border: Edges { left: b, right: b, ..z },
        ..s()
    }
}

#[test]
fn basis_zero_never_goes_below_padding_and_border() {
    // CSS (Flexbox 9.2 step 3 and box-sizing): a border-box size is never
    // below the padding and border, so the flex base size of `flex: 1`
    // is 40 and 46 and the free space 380 - 86 = 294 goes on top, 147
    // each. Chromium: 187 and 193 (litty's probe flex1-padding-floor).
    let mut t = Tree::default();
    let a = t.leaf(padded(20.0, 0.0));
    let b = t.leaf(padded(23.0, 0.0));
    let root = t.node(sized(380.0, 20.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 187.0, 20.0);
    assert_rect(&t, b, 187.0, 0.0, 193.0, 20.0);

    // with a border: 16 + 1 = 34 and 40 in 376 (litty /goodies
    // .gb-window-foot). Chromium: 185 and 191.
    let mut t = Tree::default();
    let a = t.leaf(padded(16.0, 1.0));
    let b = t.leaf(padded(20.0, 0.0));
    let root = t.node(sized(376.0, 40.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 185.0, 40.0);
    assert_rect(&t, b, 185.0, 0.0, 191.0, 40.0);

    // content-box: basis 0 is the content size, the padding comes on top:
    // the same 187 and 193
    let mut t = Tree::default();
    let a = t.leaf(Style { content_box: true, ..padded(20.0, 0.0) });
    let b = t.leaf(Style { content_box: true, ..padded(23.0, 0.0) });
    let root = t.node(sized(380.0, 20.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 187.0, 20.0);
    assert_rect(&t, b, 187.0, 0.0, 193.0, 20.0);

    // min-width: 0 and a text of min-content 200: the floor is the padding
    // (40), not the text
    let mut t = Tree::default();
    let a = t.text(Style { min_size: Size { width: Px(0.0), height: Auto }, ..padded(20.0, 0.0) }, 30, 25);
    let b = t.leaf(padded(23.0, 0.0));
    let root = t.node(width(380.0), &[a, b]);
    t.run(root, W, W);
    assert_eq!((t.layout(a).rect.width, t.layout(b).rect.x, t.layout(b).rect.width), (187.0, 187.0, 193.0));

    // a column: the same along y
    let mut t = Tree::default();
    let ver = |p: f32| Style { padding: Edges { top: Px(p), bottom: Px(p), ..Edges::all(Px(0.0)) }, ..padded(0.0, 0.0) };
    let a = t.leaf(ver(20.0));
    let b = t.leaf(ver(23.0));
    let root = t.node(Style { size: Size { width: Px(100.0), height: Px(380.0) }, ..col() }, &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 187.0);
    assert_rect(&t, b, 0.0, 187.0, 100.0, 193.0);
}

#[test]
fn flex_basis_percent() {
    // basis 25% of 400 = 100, grow 1 with B basis 100 grow 1: free 200 -> 200 each.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_basis: Percent(25.0), flex_grow: 1.0, ..s() });
    let b = t.leaf(Style { flex_basis: Px(100.0), flex_grow: 1.0, ..s() });
    let root = t.node(sized(400.0, 10.0), &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 200.0, 10.0);
    assert_rect(&t, b, 200.0, 0.0, 200.0, 10.0);
}

// ---- justify-content --------------------------------------------------------

fn justify(j: JustifyContent, container: f32) -> (f32, f32) {
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_shrink: 0.0, ..sized(50.0, 10.0) });
    let b = t.leaf(Style { flex_shrink: 0.0, ..sized(50.0, 10.0) });
    let root = t.node(Style { justify_content: j, ..sized(container, 10.0) }, &[a, b]);
    t.run(root, W, W);
    (t.layout(a).rect.x, t.layout(b).rect.x)
}

#[test]
fn justify_content_all_modes() {
    use JustifyContent::*;
    // two 50px items in 300: free = 200
    assert_eq!(justify(FlexStart, 300.0), (0.0, 50.0));
    assert_eq!(justify(FlexEnd, 300.0), (200.0, 250.0));
    assert_eq!(justify(Center, 300.0), (100.0, 150.0));
    assert_eq!(justify(SpaceBetween, 300.0), (0.0, 250.0));
    // around: 100 per item, 50 each side -> 50, 50+50+100
    assert_eq!(justify(SpaceAround, 300.0), (50.0, 200.0));
    // evenly: 200/3 per gap
    let (a, b) = justify(SpaceEvenly, 300.0);
    assert!((a - 66.666_67).abs() < 0.01 && (b - 183.333_33).abs() < 0.01, "{a} {b}");
}

#[test]
fn justify_content_negative_free_space() {
    use JustifyContent::*;
    // 100px of items in 60: free = -40.
    assert_eq!(justify(SpaceBetween, 60.0), (0.0, 50.0)); // -> flex-start
    assert_eq!(justify(SpaceAround, 60.0), (-20.0, 30.0)); // -> center
    assert_eq!(justify(Center, 60.0), (-20.0, 30.0));
    assert_eq!(justify(FlexEnd, 60.0), (-40.0, 10.0));
}

// ---- align-items / align-self -----------------------------------------------

#[test]
fn align_items_all_modes() {
    for (align, y, h) in [
        (AlignItems::FlexStart, 0.0, 20.0),
        (AlignItems::FlexEnd, 80.0, 20.0),
        (AlignItems::Center, 40.0, 20.0),
        (AlignItems::Stretch, 0.0, 100.0), // auto height -> line cross size
    ] {
        let mut t = Tree::default();
        // Fixed measure gives content height 20 for non-stretched items.
        let a = t.fixed(width(50.0), 50.0, 20.0);
        let root = t.node(Style { align_items: align, ..sized(300.0, 100.0) }, &[a]);
        t.run(root, W, W);
        assert_rect(&t, a, 0.0, y, 50.0, h);
    }
}

#[test]
fn stretch_respects_definite_size_max_and_margins() {
    let mut t = Tree::default();
    let fixed = t.leaf(sized(50.0, 20.0)); // definite height: not stretched
    let maxed = t.leaf(Style { max_size: Size { width: Auto, height: Px(60.0) }, ..width(50.0) });
    let margined =
        t.leaf(Style { margin: Edges { top: Px(10.0), bottom: Px(5.0), ..Edges::all(Px(0.0)) }, ..width(50.0) });
    let root = t.node(sized(300.0, 100.0), &[fixed, maxed, margined]);
    t.run(root, W, W);
    assert_rect(&t, fixed, 0.0, 0.0, 50.0, 20.0);
    assert_rect(&t, maxed, 50.0, 0.0, 50.0, 60.0);
    assert_rect(&t, margined, 100.0, 10.0, 50.0, 85.0); // 100 - 10 - 5
}

#[test]
fn align_self_overrides_align_items() {
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 20.0));
    let b = t.leaf(Style { align_self: AlignSelf::FlexEnd, ..sized(50.0, 20.0) });
    let c = t.leaf(Style { align_self: AlignSelf::Stretch, ..width(50.0) });
    let root = t.node(Style { align_items: AlignItems::Center, ..sized(300.0, 100.0) }, &[a, b, c]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 40.0, 50.0, 20.0);
    assert_rect(&t, b, 50.0, 80.0, 50.0, 20.0);
    assert_rect(&t, c, 100.0, 0.0, 50.0, 100.0);
}

#[test]
fn cross_size_of_auto_container_is_tallest_item() {
    // Root row width 300, auto height: tallest item 40; short item stretches to 40.
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 40.0));
    let b = t.leaf(width(50.0));
    let root = t.node(s(), &[a, b]);
    t.run(root, Definite(300.0), W);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 40.0);
    assert_rect(&t, b, 50.0, 0.0, 50.0, 40.0);
}

// ---- wrap + align-content ----------------------------------------------------

fn wrap_case(ac: AlignContent, gap: Size<f32>) -> Tree {
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(sized(40.0, 30.0))).collect();
    let root = t.node(Style { flex_wrap: FlexWrap::Wrap, align_content: ac, gap, ..sized(100.0, 200.0) }, &items);
    t.run(root, W, W);
    t
}

#[test]
fn wrap_breaks_lines_and_align_content_modes() {
    // Items 40 wide in 100: [0,1] fit (80), item 2 wraps. Lines 30 tall, free = 140.
    let nog = Size { width: 0.0, height: 0.0 };
    for (ac, y0, y1) in [
        (AlignContent::FlexStart, 0.0, 30.0),
        (AlignContent::FlexEnd, 140.0, 170.0),
        (AlignContent::Center, 70.0, 100.0),
        (AlignContent::SpaceBetween, 0.0, 170.0),
        (AlignContent::SpaceAround, 35.0, 135.0), // 70 per line: 35 + 30 + 70
        (AlignContent::Stretch, 0.0, 100.0),      // each line grows to 100
    ] {
        let t = wrap_case(ac, nog);
        assert_rect(&t, 0, 0.0, y0, 40.0, 30.0);
        assert_rect(&t, 1, 40.0, y0, 40.0, 30.0);
        assert_rect(&t, 2, 0.0, y1, 40.0, 30.0);
    }
}

#[test]
fn wrap_with_gaps() {
    // column gap 20: 40 + 20 + 40 = 100 fits exactly; third item wraps.
    // row gap 10: second line at 30 + 10.
    let t = wrap_case(AlignContent::FlexStart, Size { width: 20.0, height: 10.0 });
    assert_rect(&t, 1, 60.0, 0.0, 40.0, 30.0);
    assert_rect(&t, 2, 0.0, 40.0, 40.0, 30.0);
    // stretch: free = 200 - 60 - 10 = 130 -> lines 95 each, second at 95 + 10.
    let t = wrap_case(AlignContent::Stretch, Size { width: 20.0, height: 10.0 });
    assert_rect(&t, 2, 0.0, 105.0, 40.0, 30.0);
}

#[test]
fn wrap_stretched_items_fill_their_line() {
    // Line 1: A (fixed 40x30) and B (auto height, content 10) -> line cross 30.
    // Line 2: C (40x50). Container height auto -> 80. B stretches to 30.
    let mut t = Tree::default();
    let a = t.leaf(sized(40.0, 30.0));
    let b = t.fixed(width(40.0), 40.0, 10.0);
    let c = t.leaf(sized(40.0, 50.0));
    let root = t.node(Style { flex_wrap: FlexWrap::Wrap, ..width(100.0) }, &[a, b, c]);
    t.run(root, W, W);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 80.0);
    assert_rect(&t, b, 40.0, 0.0, 40.0, 30.0);
    assert_rect(&t, c, 0.0, 30.0, 40.0, 50.0);
}

// ---- gaps ------------------------------------------------------------------

#[test]
fn gaps_in_row_and_column() {
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(sized(50.0, 10.0))).collect();
    let root = t.node(Style { gap: Size { width: 10.0, height: 99.0 }, ..sized(300.0, 10.0) }, &items);
    t.run(root, W, W);
    assert_rect(&t, items[1], 60.0, 0.0, 50.0, 10.0);
    assert_rect(&t, items[2], 120.0, 0.0, 50.0, 10.0);

    // column: row gap (height) applies; root auto height = 3*10 + 2*5 = 40.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(height(10.0))).collect();
    let root = t.node(Style { gap: Size { width: 99.0, height: 5.0 }, ..col() }, &items);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, items[2], 0.0, 30.0, 100.0, 10.0);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 40.0);
}

#[test]
fn gap_with_grow() {
    // 300 - 2*10 gaps = 280, split between two growers = 140.
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_grow: 1.0, ..s() });
    let b = t.leaf(Style { flex_grow: 1.0, ..s() });
    let c = t.leaf(s());
    let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..sized(300.0, 10.0) }, &[a, b, c]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 140.0, 10.0);
    assert_rect(&t, b, 150.0, 0.0, 140.0, 10.0);
    assert_rect(&t, c, 300.0, 0.0, 0.0, 10.0);
}

// ---- padding / border --------------------------------------------------------

#[test]
fn padding_and_border_offset_children() {
    // Border-box 200x100, padding 10 + border 5 -> content box 170x70 at (15,15).
    let mut t = Tree::default();
    let a = t.leaf(Style { flex_grow: 1.0, ..s() });
    let root = t.node(Style { padding: Edges::all(Px(10.0)), border: Edges::all(5.0), ..sized(200.0, 100.0) }, &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 15.0, 15.0, 170.0, 70.0);
    // content_size: children extent from the padding box (10 + 170) + padding 10.
    assert_eq!(t.layout(root).content_size, Size { width: 190.0, height: 90.0 });
}

#[test]
fn auto_size_includes_padding_and_border() {
    // Leaf content 30x20 + padding 4 each side + border 1 -> 40x30.
    let mut t = Tree::default();
    let a = t.fixed(Style { padding: Edges::all(Px(4.0)), border: Edges::all(1.0), ..s() }, 30.0, 20.0);
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..s() }, &[a]);
    t.run(root, Definite(500.0), W);
    assert_rect(&t, a, 0.0, 0.0, 40.0, 30.0);
    assert_rect(&t, root, 0.0, 0.0, 500.0, 30.0);
}

// ---- percentages -------------------------------------------------------------

#[test]
fn percent_sizes_and_padding() {
    // Child: 50% x 25% of the 400x200 content box -> 200x50.
    // Child padding-left 10% of its containing block width (400) -> 40.
    let mut t = Tree::default();
    let g = t.leaf(sized(10.0, 10.0));
    let c = t.node(
        Style {
            size: Size { width: Percent(50.0), height: Percent(25.0) },
            padding: Edges { left: Percent(10.0), ..Edges::all(Px(0.0)) },
            ..s()
        },
        &[g],
    );
    let root = t.node(sized(400.0, 200.0), &[c]);
    t.run(root, W, W);
    assert_rect(&t, c, 0.0, 0.0, 200.0, 50.0);
    assert_rect(&t, g, 40.0, 0.0, 10.0, 10.0);
}

#[test]
fn percent_against_indefinite_is_auto() {
    // Root height is auto (content) -> child's 50% height behaves as auto -> content 10.
    let mut t = Tree::default();
    let a = t.fixed(Style { size: Size { width: Auto, height: Percent(50.0) }, ..s() }, 10.0, 10.0);
    let root = t.node(col(), &[a]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, a, 0.0, 0.0, 200.0, 10.0);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 10.0);
}

#[test]
fn percent_height_in_content_sized_row_is_auto() {
    // The row's height (40) comes from its content, so it is indefinite for
    // percentages: B's 50% height behaves as auto and B stretches to 40.
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 40.0));
    let b = t.leaf(Style { size: Size { width: Px(50.0), height: Percent(50.0) }, ..s() });
    let r = t.node(s(), &[a, b]);
    let root = t.node(col(), &[r]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, r, 0.0, 0.0, 200.0, 40.0);
    assert_rect(&t, b, 50.0, 0.0, 50.0, 40.0);
}

#[test]
fn percent_height_in_definite_row_resolves() {
    let mut t = Tree::default();
    let b = t.leaf(Style { size: Size { width: Px(50.0), height: Percent(50.0) }, ..s() });
    let r = t.node(height(80.0), &[b]);
    let root = t.node(col(), &[r]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, b, 0.0, 0.0, 50.0, 40.0);
}

#[test]
fn percent_margin_resolves_against_width() {
    // margin-top 10% of the container's content width (400) = 40, even vertically.
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: Edges { top: Percent(10.0), ..Edges::all(Px(0.0)) }, ..sized(10.0, 10.0) });
    let root = t.node(sized(400.0, 100.0), &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 40.0, 10.0, 10.0);
}

// ---- auto margins --------------------------------------------------------------

#[test]
fn auto_margins_center_on_both_axes() {
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: Edges::all(Auto), ..sized(50.0, 20.0) });
    let root = t.node(sized(300.0, 100.0), &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 125.0, 40.0, 50.0, 20.0);
}

#[test]
fn auto_margin_pushes_item_to_end_and_beats_justify() {
    // free 200 goes entirely to B's left auto margin; justify-content is ignored.
    let mut t = Tree::default();
    let a = t.leaf(sized(50.0, 20.0));
    let b = t.leaf(Style { margin: Edges { left: Auto, ..Edges::all(Px(0.0)) }, ..sized(50.0, 20.0) });
    let root = t.node(Style { justify_content: JustifyContent::Center, ..sized(300.0, 100.0) }, &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 50.0, 20.0);
    assert_rect(&t, b, 250.0, 0.0, 50.0, 20.0);
}

#[test]
fn auto_cross_margin_prevents_stretch() {
    // margin-top auto: no stretch (height from content 20), pushed to the bottom.
    let mut t = Tree::default();
    let a = t.fixed(Style { margin: Edges { top: Auto, ..Edges::all(Px(0.0)) }, ..width(50.0) }, 50.0, 20.0);
    let root = t.node(sized(300.0, 100.0), &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 80.0, 50.0, 20.0);
}

// ---- absolute positioning ------------------------------------------------------

#[test]
fn absolute_positioning_against_padding_box() {
    // Parent border-box 200x200, border 5, padding 10 -> padding box 190x190 at (5,5).
    let mut t = Tree::default();
    let inset =
        |l: Dimension, t_: Dimension, r: Dimension, b: Dimension| Edges { left: l, top: t_, right: r, bottom: b };
    let abs =
        |inset: Edges<Dimension>, size: Size<Dimension>| Style { position: Position::Absolute, inset, size, ..s() };
    let px = |w, h| Size { width: Px(w), height: Px(h) };
    let tl = t.leaf(abs(inset(Px(10.0), Px(20.0), Auto, Auto), px(50.0, 50.0)));
    let br = t.leaf(abs(inset(Auto, Auto, Px(10.0), Px(10.0)), px(30.0, 30.0)));
    let stretch = t.leaf(abs(inset(Px(10.0), Px(0.0), Px(10.0), Auto), Size { width: Auto, height: Px(30.0) }));
    let pct = t.leaf(abs(inset(Percent(50.0), Auto, Auto, Auto), px(10.0, 10.0)));
    let stat = t.fixed(abs(Edges::all(Auto), Size::default()), 40.0, 20.0);
    let flow = t.leaf(sized(20.0, 20.0));
    let root = t.node(
        Style { padding: Edges::all(Px(10.0)), border: Edges::all(5.0), ..sized(200.0, 200.0) },
        &[tl, br, stretch, pct, stat, flow],
    );
    t.run(root, W, W);
    assert_rect(&t, tl, 15.0, 25.0, 50.0, 50.0); // 5 + 10, 5 + 20
    assert_rect(&t, br, 155.0, 155.0, 30.0, 30.0); // 200 - 5 - 10 - 30
    assert_rect(&t, stretch, 15.0, 5.0, 170.0, 30.0); // 190 - 10 - 10
    assert_rect(&t, pct, 100.0, 15.0, 10.0, 10.0); // 5 + 50% of 190; top static = 5 + 10
    assert_rect(&t, stat, 15.0, 15.0, 40.0, 20.0); // static position, content size
    assert_rect(&t, flow, 15.0, 15.0, 20.0, 20.0); // absolutes take no space in flow
}

#[test]
fn absolute_static_position_follows_flex_alignment() {
    // CSS Flexbox 4.1: an absolute child with no insets sits where the flex
    // container would put it as its only item (the pulse demo's ring is
    // centred in its cell, as in browsers).
    let abs = |align_self| Style { position: Position::Absolute, align_self, size: Size { width: Px(40.0), height: Px(20.0) }, ..s() };
    let parent = |dir, justify, align| Style {
        flex_direction: dir,
        justify_content: justify,
        align_items: align,
        padding: Edges::all(Px(10.0)),
        ..sized(200.0, 100.0)
    };
    let cases = [
        (FlexDirection::Row, JustifyContent::Center, AlignItems::Center, AlignSelf::Auto, (80.0, 40.0)),
        (FlexDirection::Row, JustifyContent::FlexEnd, AlignItems::FlexEnd, AlignSelf::Auto, (150.0, 70.0)),
        (FlexDirection::Row, JustifyContent::FlexStart, AlignItems::Center, AlignSelf::FlexStart, (10.0, 10.0)),
        (FlexDirection::Column, JustifyContent::Center, AlignItems::FlexEnd, AlignSelf::Auto, (150.0, 40.0)),
        (FlexDirection::RowReverse, JustifyContent::FlexStart, AlignItems::Stretch, AlignSelf::Auto, (150.0, 10.0)),
    ];
    for (dir, justify, align, own, (x, y)) in cases {
        let mut t = Tree::default();
        let a = t.leaf(abs(own));
        let root = t.node(parent(dir, justify, align), &[a]);
        t.run(root, W, W);
        assert_rect(&t, a, x, y, 40.0, 20.0);
    }
}

#[test]
fn absolute_top_and_bottom_stretch_height() {
    let mut t = Tree::default();
    let a = t.leaf(Style {
        position: Position::Absolute,
        inset: Edges { top: Px(10.0), bottom: Px(20.0), left: Px(0.0), right: Auto },
        size: Size { width: Px(10.0), height: Auto },
        ..s()
    });
    let root = t.node(sized(100.0, 100.0), &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 10.0, 10.0, 70.0);
}

// ---- display none ----------------------------------------------------------------

#[test]
fn display_none_zeroes_subtree_and_takes_no_space() {
    let mut t = Tree::default();
    let inner = t.leaf(sized(10.0, 10.0));
    let hidden = t.node(Style { display: Display::None, ..sized(50.0, 50.0) }, &[inner]);
    let b = t.leaf(sized(50.0, 20.0));
    let root = t.node(Style { gap: Size { width: 10.0, height: 0.0 }, ..sized(300.0, 100.0) }, &[hidden, b]);
    t.run(root, W, W);
    assert_eq!(t.layout(hidden), Layout::default());
    assert_eq!(t.layout(inner), Layout::default());
    assert_rect(&t, b, 0.0, 0.0, 50.0, 20.0); // no gap for the hidden item
}

#[test]
fn display_none_root() {
    let mut t = Tree::default();
    let a = t.leaf(sized(10.0, 10.0));
    let root = t.node(Style { display: Display::None, ..s() }, &[a]);
    t.run(root, Definite(100.0), Definite(100.0));
    assert_eq!(t.layout(root), Layout::default());
    assert_eq!(t.layout(a), Layout::default());
}

// ---- text / nested -----------------------------------------------------------------

#[test]
fn text_items_shrink_in_row_and_wrap() {
    // Two texts of 240px max-content in 200: overflow 280, equal shares -> 100 each.
    // Height at width 100: ceil(240/100) = 3 lines * 16 = 48. Root height = 48.
    let mut t = Tree::default();
    let a = t.text(s(), 30, 5);
    let b = t.text(s(), 30, 5);
    let root = t.node(s(), &[a, b]);
    t.run(root, Definite(200.0), W);
    assert_rect(&t, root, 0.0, 0.0, 200.0, 48.0);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 48.0);
    assert_rect(&t, b, 100.0, 0.0, 100.0, 48.0);
}

#[test]
fn text_in_column_measures_height_for_stretched_width() {
    // Width is stretched to 100 before measuring: 240/100 -> 3 lines = 48; 40/100 -> 1 line = 16.
    let mut t = Tree::default();
    let a = t.text(s(), 30, 5);
    let b = t.text(s(), 5, 5);
    let root = t.node(col(), &[a, b]);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 48.0);
    assert_rect(&t, b, 0.0, 48.0, 100.0, 16.0);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 64.0);
}

#[test]
fn centered_text_in_column_is_fit_content() {
    // align-items center: text width = min(max-content 240, available 100) = 100.
    // Short text: 40 wide, centered at (100-40)/2 = 30.
    let mut t = Tree::default();
    let a = t.text(s(), 30, 5);
    let b = t.text(s(), 5, 5);
    let root = t.node(Style { align_items: AlignItems::Center, ..col() }, &[a, b]);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 48.0);
    assert_rect(&t, b, 30.0, 48.0, 40.0, 16.0);
}

#[test]
fn nested_row_in_column_with_text() {
    // Column root 300 -> row R stretched to 300, padding 10 -> inner 280.
    // R: text T (max 400, min 80) + fixed F 100x20 (no shrink).
    // T shrinks to 280 - 100 = 180 -> ceil(400/180) = 3 lines = 48.
    // R height = 48 + 20 padding = 68; F keeps its 20px height.
    let mut t = Tree::default();
    let tx = t.text(s(), 50, 10);
    let f = t.leaf(Style { flex_shrink: 0.0, ..sized(100.0, 20.0) });
    let r = t.node(Style { padding: Edges::all(Px(10.0)), ..s() }, &[tx, f]);
    let root = t.node(col(), &[r]);
    t.run(root, Definite(300.0), W);
    assert_rect(&t, r, 0.0, 0.0, 300.0, 68.0);
    assert_rect(&t, tx, 10.0, 10.0, 180.0, 48.0);
    assert_rect(&t, f, 190.0, 10.0, 100.0, 20.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 68.0);
}

#[test]
fn shrink_to_fit_container_uses_children_max_content() {
    // Column root, align-items flex-start: row R is not stretched, so its width
    // is its content: 50 + 70 = 120; height from the tallest child (30).
    let mut t = Tree::default();
    let a = t.fixed(s(), 50.0, 30.0);
    let b = t.fixed(s(), 70.0, 10.0);
    let r = t.node(s(), &[a, b]);
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..col() }, &[r]);
    t.run(root, Definite(500.0), W);
    assert_rect(&t, r, 0.0, 0.0, 120.0, 30.0);
    assert_rect(&t, b, 50.0, 0.0, 70.0, 30.0); // stretched to R's line
}

#[test]
fn shrink_to_fit_row_with_flex_one_children_uses_max_content() {
    // Row R (align center in parent) holds flex: 1 1 0 texts of 80 and 160 px.
    // Max-content contribution = 80 + 160 = 240 < 500 -> R is 240 wide.
    // Laying out at 240 with basis 0: 120 each, but the second has min-content 160
    // (word 20) -> frozen at 160; the first gets 80.
    let mut t = Tree::default();
    let flex1 = Style { flex_grow: 1.0, flex_basis: Px(0.0), ..s() };
    let a = t.text(flex1.clone(), 10, 5);
    let b = t.text(flex1, 20, 20);
    let r = t.node(s(), &[a, b]);
    let root = t.node(Style { align_items: AlignItems::Center, ..col() }, &[r]);
    t.run(root, Definite(500.0), W);
    assert_rect(&t, r, 130.0, 0.0, 240.0, 16.0);
    assert_rect(&t, a, 0.0, 0.0, 80.0, 16.0);
    assert_rect(&t, b, 80.0, 0.0, 160.0, 16.0);
}

// ---- reverse directions --------------------------------------------------------------

#[test]
fn row_reverse_and_column_reverse() {
    let mut t = Tree::default();
    let a = t.leaf(width(50.0));
    let b = t.leaf(width(100.0));
    let root = t.node(Style { flex_direction: FlexDirection::RowReverse, ..sized(300.0, 10.0) }, &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 250.0, 0.0, 50.0, 10.0);
    assert_rect(&t, b, 150.0, 0.0, 100.0, 10.0);

    let mut t = Tree::default();
    let a = t.leaf(height(50.0));
    let b = t.leaf(height(100.0));
    let root = t.node(Style { flex_direction: FlexDirection::ColumnReverse, ..sized(10.0, 300.0) }, &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 250.0, 10.0, 50.0);
    assert_rect(&t, b, 0.0, 150.0, 10.0, 100.0);
}

#[test]
fn row_reverse_justify_end_packs_left() {
    // main-end of row-reverse is the left edge: items occupy [0,150], B leftmost.
    let mut t = Tree::default();
    let a = t.leaf(width(50.0));
    let b = t.leaf(width(100.0));
    let root = t.node(
        Style {
            flex_direction: FlexDirection::RowReverse,
            justify_content: JustifyContent::FlexEnd,
            ..sized(300.0, 10.0)
        },
        &[a, b],
    );
    t.run(root, W, W);
    assert_rect(&t, a, 100.0, 0.0, 50.0, 10.0);
    assert_rect(&t, b, 0.0, 0.0, 100.0, 10.0);
}

#[test]
fn row_reverse_margins_are_physical() {
    // A: margin-right 5 (flow-start side in row-reverse) -> x = 300 - 5 - 50 = 245.
    // A's margin-left 10 -> B's right edge at 235 -> B x = 135.
    let mut t = Tree::default();
    let a = t.leaf(Style { margin: Edges { left: Px(10.0), right: Px(5.0), ..Edges::all(Px(0.0)) }, ..width(50.0) });
    let b = t.leaf(width(100.0));
    let root = t.node(Style { flex_direction: FlexDirection::RowReverse, ..sized(300.0, 10.0) }, &[a, b]);
    t.run(root, W, W);
    assert_rect(&t, a, 245.0, 0.0, 50.0, 10.0);
    assert_rect(&t, b, 135.0, 0.0, 100.0, 10.0);
}

// ---- automatic minimum size / overflow -------------------------------------------------

#[test]
fn overflow_visible_min_size_is_min_content() {
    // Text max 240, min-content 160 in a 100 row: can't shrink below 160 -> overflows.
    // Height at 160: ceil(240/160) = 2 lines = 32.
    let mut t = Tree::default();
    let a = t.text(s(), 30, 20);
    let root = t.node(s(), &[a]);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, a, 0.0, 0.0, 160.0, 32.0);
    assert_eq!(t.layout(root).content_size.width, 160.0);
}

#[test]
fn overflow_hidden_min_size_is_zero() {
    // Same text with overflow hidden shrinks to the container: 100 -> 3 lines = 48.
    let mut t = Tree::default();
    let a = t.text(Style { overflow: Overflow::Hidden, ..s() }, 30, 20);
    let root = t.node(s(), &[a]);
    t.run(root, Definite(100.0), W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 48.0);
}

#[test]
fn auto_min_is_capped_by_specified_size() {
    // Specified width 120 < min-content 160 -> automatic minimum = min(160, 120) = 120.
    // Container 100: target 100 is clamped back up to 120.
    let mut t = Tree::default();
    let a = t.text(width(120.0), 30, 20);
    let root = t.node(s(), &[a]);
    t.run(root, Definite(100.0), W);
    assert_eq!(t.layout(a).rect.width, 120.0);
    // explicit min-width 0 allows full shrink
    let mut t = Tree::default();
    let a = t.text(Style { min_size: Size { width: Px(0.0), height: Auto }, ..width(120.0) }, 30, 20);
    let root = t.node(s(), &[a]);
    t.run(root, Definite(100.0), W);
    assert_eq!(t.layout(a).rect.width, 100.0);
}

#[test]
fn scroll_view_content_size() {
    // Column 100x100 scroll with 3 x 50 non-shrinking children: content height 150.
    let mut t = Tree::default();
    let items: Vec<usize> = (0..3).map(|_| t.leaf(Style { flex_shrink: 0.0, ..height(50.0) })).collect();
    let root = t.node(
        Style { overflow: Overflow::Scroll, ..Style { size: Size { width: Px(100.0), height: Px(100.0) }, ..col() } },
        &items,
    );
    t.run(root, W, W);
    assert_rect(&t, root, 0.0, 0.0, 100.0, 100.0);
    assert_rect(&t, items[2], 0.0, 100.0, 100.0, 50.0);
    assert_eq!(t.layout(root).content_size, Size { width: 100.0, height: 150.0 });
}

// ---- aspect ratio ------------------------------------------------------------------------

#[test]
fn aspect_ratio_from_known_dimension() {
    // width 100, ratio 2 -> height 50 (align flex-start, so no stretch).
    let mut t = Tree::default();
    let a = t.leaf(Style { aspect_ratio: Some(2.0), ..width(100.0) });
    let root = t.node(Style { align_items: AlignItems::FlexStart, ..sized(300.0, 200.0) }, &[a]);
    t.run(root, W, W);
    assert_rect(&t, a, 0.0, 0.0, 100.0, 50.0);

    // Column: width stretched to 300, ratio 3 -> height 100.
    let mut t = Tree::default();
    let a = t.leaf(Style { aspect_ratio: Some(3.0), ..s() });
    let root = t.node(col(), &[a]);
    t.run(root, Definite(300.0), W);
    assert_rect(&t, a, 0.0, 0.0, 300.0, 100.0);
    assert_rect(&t, root, 0.0, 0.0, 300.0, 100.0);
}

// ---- robustness ------------------------------------------------------------------------

#[test]
fn degenerate_inputs_produce_no_nan() {
    let mut t = Tree::default();
    let a = t.leaf(Style { aspect_ratio: Some(0.0), flex_grow: f32::NAN, ..s() });
    let b =
        t.leaf(Style { size: Size { width: Px(f32::NAN), height: Percent(f32::INFINITY) }, flex_shrink: -1.0, ..s() });
    let c = t.text(Style { flex_basis: Px(-50.0), padding: Edges::all(Px(-3.0)), ..s() }, 0, 0);
    let root =
        t.node(Style { flex_wrap: FlexWrap::Wrap, gap: Size { width: f32::NAN, height: -1.0 }, ..s() }, &[a, b, c]);
    t.run(root, Definite(f32::NAN), Definite(0.0)); // run() asserts every output is finite
    let root2 = t.node(s(), &[]);
    t.run(root2, AvailableSpace::MinContent, MaxContent);
    assert_rect(&t, root2, 0.0, 0.0, 0.0, 0.0);
}

#[test]
fn every_node_gets_set_layout() {
    let mut t = Tree::default();
    let leaf = t.text(s(), 10, 3);
    let abs_child = t.leaf(sized(5.0, 5.0));
    let abs = t.node(Style { position: Position::Absolute, ..s() }, &[abs_child]);
    let mid = t.node(col(), &[leaf, abs]);
    let root = t.node(s(), &[mid]);
    t.run(root, Definite(100.0), Definite(100.0));
    for i in 0..t.nodes.len() {
        let _ = t.layout(i);
    }
}

// ---- performance -------------------------------------------------------------------------

/// Deep nesting must not explode: measure calls grow linearly with depth.
#[test]
fn deep_nesting_is_not_exponential() {
    for depth in [1usize, 2, 4, 10, 20, 40] {
        let mut t = Tree::default();
        let mut cur = t.text(s(), 40, 6);
        for d in 0..depth {
            let st = if d % 2 == 0 { col() } else { Style { padding: Edges::all(Px(1.0)), ..s() } };
            cur = t.node(st, &[cur]);
        }
        t.run(cur, Definite(150.0), W);
        let calls = t.measure_calls.get();
        // Constraints converge after a few levels; the count must not keep growing.
        assert!(calls <= 32, "depth {depth}: {calls} measure calls");
    }
}

fn big_tree() -> (Tree, usize) {
    // 1 root column -> 100 rows -> 100 text leaves each: 10,101 nodes.
    let mut t = Tree::default();
    let mut rows = Vec::new();
    for r in 0..100 {
        let mut items = Vec::new();
        for i in 0..100 {
            let st = Style { margin: Edges::all(Px(1.0)), padding: Edges::all(Px(2.0)), ..s() };
            items.push(t.text(st, 3 + (i + r) % 12, 3));
        }
        let row_style = Style {
            flex_wrap: if r % 2 == 0 { FlexWrap::Wrap } else { FlexWrap::NoWrap },
            gap: Size { width: 2.0, height: 2.0 },
            ..s()
        };
        rows.push(t.node(row_style, &items));
    }
    let root = t.node(Style { padding: Edges::all(Px(8.0)), ..col() }, &rows);
    (t, root)
}

#[test]
fn big_tree_measures_each_leaf_a_bounded_number_of_times() {
    let (mut t, root) = big_tree();
    t.run(root, Definite(1280.0), W);
    let per_leaf = t.measure_calls.get() as f32 / 10_000.0;
    // nowrap rows: max-content, min-content, height-for-width = 3; wrap rows: 2.
    assert!(per_leaf <= 2.5, "{per_leaf} measure calls per leaf");
}

#[test]
#[ignore]
fn bench_10k_nodes() {
    let (mut t, root) = big_tree();
    let iters = 50;
    let mut best = f64::MAX;
    let mut total = 0.0;
    for _ in 0..iters {
        t.measure_calls.set(0);
        let start = rf_util::time::Instant::now();
        compute_layout(&mut t, root, Size { width: Definite(1280.0), height: MaxContent });
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        best = best.min(ms);
        total += ms;
    }

    println!(
        "10,101-node layout: best {best:.3} ms, mean {:.3} ms, {} measure calls/run",
        total / iters as f64,
        t.measure_calls.get()
    );
}

#[test]
fn a_node_is_measured_and_laid_out_for_a_given_size() {
    // for parents that place their children themselves
    let mut t = Tree::default();
    let text = t.text(Style::default(), 20, 5); // 160 wide on one line
    let fixed = t.leaf(Style { size: Size { width: Px(30.0), height: Percent(50.0) }, ..Style::default() });
    let grow = t.leaf(Style { flex_grow: 1.0, ..Style::default() });
    let pad = Edges::all(Px(10.0));
    let card = t.node(Style { flex_direction: FlexDirection::Column, padding: pad, ..Style::default() }, &[text, fixed, grow]);
    // as much room as wanted: the text on one line, plus the padding
    let s = measure_node(&t, card, Size { width: MaxContent, height: MaxContent }, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (180.0, 36.0));
    // 100 wide: the text wraps into two lines of 16
    let s = measure_node(&t, card, Size { width: Definite(100.0), height: MaxContent }, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (100.0, 52.0));
    // a CSS size wins, and a percentage is of the room offered
    let s = measure_node(&t, fixed, Size { width: Definite(500.0), height: Definite(80.0) }, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (30.0, 40.0));
    assert!(t.nodes.iter().all(|n| n.layout.is_none()), "measuring writes no layouts");

    // laid out for a size given from outside: it wins over the content size
    compute_layout_sized(&mut t, card, Size { width: 120.0, height: 200.0 }, Size { width: None, height: None }, Size { width: 800.0, height: 600.0 }, &mut LayoutCache::new());
    let r = t.layout(card).rect;
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 0.0, 120.0, 200.0));
    assert_eq!(t.layout(text).rect, Rect { x: 10.0, y: 10.0, width: 100.0, height: 32.0 });
    // the percentage resolves against the given size; the last child takes the rest
    assert_eq!(t.layout(fixed).rect, Rect { x: 10.0, y: 42.0, width: 30.0, height: 90.0 });
    assert_eq!(t.layout(grow).rect, Rect { x: 10.0, y: 132.0, width: 100.0, height: 58.0 });
    // a CSS size on the root does not change the size given
    compute_layout_sized(&mut t, fixed, Size { width: 77.0, height: 9.0 }, Size { width: None, height: None }, Size { width: 800.0, height: 600.0 }, &mut LayoutCache::new());
    assert_eq!(t.layout(fixed).rect, Rect { x: 0.0, y: 0.0, width: 77.0, height: 9.0 });
}

#[test]
fn measure_node_known_keeps_the_known_sizes_and_fits_the_rest() {
    // (CSS anchor positioning: the engine gives the sizes it has worked out)
    let mut t = Tree::default();
    let text = t.text(Style::default(), 20, 5); // 160 wide on one line
    let pad = Edges::all(Px(10.0));
    let card = t.node(Style { flex_direction: FlexDirection::Column, padding: pad, ..Style::default() }, &[text]);
    let room = Size { width: Definite(500.0), height: Definite(500.0) };
    let none = Size { width: None, height: None };
    // nothing known: the size of the content in the room
    let s = measure_node_known(&t, card, none, none, room, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (180.0, 36.0));
    // a known width: the text wraps in it, the height follows
    let s = measure_node_known(&t, card, Size { width: Some(100.0), height: None }, none, room, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (100.0, 52.0));
    // a known height stays, whatever the content (not below the padding)
    let s = measure_node_known(&t, card, Size { width: None, height: Some(30.0) }, none, room, &mut LayoutCache::new());
    assert_eq!((s.width, s.height), (180.0, 30.0));
    // a small room: the width fits it
    let s = measure_node_known(&t, card, none, none, Size { width: Definite(60.0), height: Definite(500.0) }, &mut LayoutCache::new());
    assert_eq!(s.width, 60.0);
    assert!(t.nodes.iter().all(|n| n.layout.is_none()), "measuring writes no layouts");
}

#[test]
fn an_absolute_box_with_both_insets_is_aligned_between_them() {
    // CSS Align 3 (WPT css-align/abspos): a 100 x 100 containing block,
    // top 20 and bottom 10 leave 70; a box with align-self center and a
    // 20 high child is 20 high (not 70) at 20 + 25 = 45. A box larger
    // than the room stays in the containing block when it can: 95 high
    // at 5, 120 high at 0. `unsafe` does not move it (-5); `safe` starts
    // it at the start (0). justify-self: flex-start in an rtl parent is
    // the right; left and right are physical.
    let place = |align: AlignSelf, safety: u8, h: f32| {
        let mut t = Tree::default();
        let inner = t.leaf(sized(20.0, h));
        let inset = Edges { top: Px(20.0), bottom: Px(10.0), left: Auto, right: Auto };
        let abs = t.node(Style { position: Position::Absolute, inset, align_self: align, self_safety: safety << 2, ..s() }, &[inner]);
        let root = t.node(Style { display: Display::Block, ..sized(100.0, 100.0) }, &[abs]);
        t.run(root, MaxContent, MaxContent);
        let r = t.layout(abs).rect;
        (r.y, r.height)
    };
    assert_eq!(place(AlignSelf::Center, 0, 20.0), (45.0, 20.0));
    assert_eq!(place(AlignSelf::FlexEnd, 0, 20.0), (70.0, 20.0));
    assert_eq!(place(AlignSelf::Stretch, 0, 20.0), (20.0, 70.0));
    assert_eq!(place(AlignSelf::Center, 0, 95.0), (5.0, 95.0));
    assert_eq!(place(AlignSelf::Center, 0, 120.0), (0.0, 120.0));
    assert_eq!(place(AlignSelf::Center, Style::UNSAFE, 120.0), (-5.0, 120.0));
    assert_eq!(place(AlignSelf::Center, Style::SAFE, 120.0), (0.0, 120.0));

    let x_of = |align: AlignSelf, rtl: bool| {
        let mut t = Tree::default();
        let inset = Edges { left: Px(10.0), right: Px(10.0), top: Px(0.0), bottom: Auto };
        let abs = t.leaf(Style { position: Position::Absolute, inset, justify_self: align, ..sized(20.0, 10.0) });
        let root = t.node(Style { display: Display::Block, rtl, ..sized(100.0, 100.0) }, &[abs]);
        t.run(root, MaxContent, MaxContent);
        t.layout(abs).rect.x
    };
    assert_eq!(x_of(AlignSelf::FlexStart, false), 10.0);
    assert_eq!(x_of(AlignSelf::FlexStart, true), 70.0);
    assert_eq!(x_of(AlignSelf::Left, true), 10.0);
    assert_eq!(x_of(AlignSelf::Right, false), 70.0);
    assert_eq!(x_of(AlignSelf::Center, true), 40.0);
}
