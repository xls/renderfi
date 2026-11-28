//! Incremental layout ([`compute_layout_cached`]) against a full layout:
//! random trees, random edits, and the results must be the same bit for bit.

use std::cell::Cell;

use crate::*;
use rf_util::Rng;
use AvailableSpace::{Definite, MaxContent, MinContent};
use Dimension::{Auto, Calc, Percent, Px};

/// The lines of `maxc` px of text in `width` (a width a rounding error
/// short of a line still holds it: as with real text, which gets half a
/// pixel more to wrap in).
fn lines(maxc: f32, width: f32) -> usize {
    ((maxc / width) - 1e-4).ceil().max(1.0) as usize
}

#[derive(Clone)]
struct Node {
    style: Style,
    parent: Option<usize>,
    children: Vec<usize>,
    /// Text-like content (see `measure`); 0 = no content of its own.
    chars: usize,
    layout: Option<Layout>,
    /// Pieces after the first, when a multi-column box broke it.
    frags: Vec<Fragment>,
}

#[derive(Clone, Default)]
struct Tree {
    nodes: Vec<Node>,
    measured: Cell<usize>,
    /// `set_layout` calls.
    set: usize,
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
        self.nodes[node].parent
    }
    fn index(&self, node: usize) -> usize {
        node
    }
    fn style(&self, node: usize) -> &Style {
        &self.nodes[node].style
    }
    fn measure(&self, node: usize, known: Size<Option<f32>>, avail: Size<AvailableSpace>) -> Option<Size<f32>> {
        self.measured.set(self.measured.get() + 1);
        let chars = self.nodes[node].chars;
        if chars == 0 {
            return None;
        }
        // words of 3 characters, 7.3 px each (not whole numbers on purpose)
        let (maxc, minc) = (chars as f32 * 7.3, 3.0f32.min(chars as f32) * 7.3);
        let w = known.width.unwrap_or(match avail.width {
            Definite(a) => a.clamp(minc, maxc),
            MinContent => minc,
            MaxContent => maxc,
        });
        let lines = if w > 0.0 { lines(maxc, w) as f32 } else { 1.0 };
        Some(Size { width: w, height: known.height.unwrap_or(lines * 15.5) })
    }
    /// Text keeps its one line at the width of that line.
    fn keeps_height_at_max_width(&self, node: usize) -> bool {
        self.nodes[node].chars > 0
    }
    /// The baseline follows the content, also in a box of a fixed size.
    fn baseline(&self, node: usize, _size: Size<f32>) -> Option<f32> {
        let chars = self.nodes[node].chars;
        (chars > 0).then_some(3.5 + (chars % 7) as f32 * 1.25)
    }
    /// Lines of 15.5 px (see `measure`).
    fn line_bottoms(&self, node: usize, width: f32) -> Option<Vec<f32>> {
        let chars = self.nodes[node].chars;
        if chars == 0 {
            return None;
        }
        let lines = if width > 0.0 { lines(chars as f32 * 7.3, width) } else { 1 };
        Some((1..=lines).map(|i| i as f32 * 15.5).collect())
    }
    fn set_fragments(&mut self, node: usize, fragments: &[Fragment]) {
        self.nodes[node].frags = fragments.to_vec();
    }
    fn set_layout(&mut self, node: usize, layout: Layout) {
        self.set += 1;
        self.nodes[node].layout = Some(layout);
    }
    fn layout(&self, node: usize) -> Option<Layout> {
        self.nodes[node].layout
    }
}

fn dim(r: &mut Rng) -> Dimension {
    match r.below(11) {
        10 => *r.pick(&[Dimension::MinContent, Dimension::MaxContent, Dimension::FitContent]),
        0..=4 => Auto,
        5..=7 => Px(r.below(200) as f32 + *r.pick(&[0.0, 0.5, 0.25])),
        8 => Percent(*r.pick(&[10.0, 33.3, 50.0, 100.0, 120.0])),
        _ => Calc(*r.pick(&[50.0, 100.0]), -(r.below(30) as f32)),
    }
}

fn edge(r: &mut Rng, auto: bool, negative: bool) -> Dimension {
    match r.below(12) {
        0..=7 => Px(0.0),
        8 | 9 => Px(r.below(20) as f32),
        10 if auto => Auto,
        10 if negative => Px(-(r.below(10) as f32)),
        _ => Percent(*r.pick(&[5.0, 10.0])),
    }
}

fn edges(r: &mut Rng, auto: bool, negative: bool) -> Edges<Dimension> {
    if r.one_in(2) {
        return Edges::all(Px(0.0));
    }
    Edges { top: edge(r, auto, negative), right: edge(r, auto, negative), bottom: edge(r, auto, negative), left: edge(r, auto, negative) }
}

fn track(r: &mut Rng) -> TrackSize {
    match r.below(7) {
        0 => TrackSize::Px(r.below(120) as f32),
        1 => TrackSize::Percent(*r.pick(&[25.0, 50.0])),
        2 | 3 => TrackSize::Fr(*r.pick(&[1.0, 2.0])),
        4 => TrackSize::MinContent,
        5 => TrackSize::minmax(TrackSize::Px(20.0), TrackSize::Fr(1.0)),
        _ => TrackSize::Auto,
    }
}

fn placement(r: &mut Rng) -> GridPlacement {
    match r.below(6) {
        0 => GridPlacement::span(1 + r.below(2) as u32),
        1 => GridPlacement::lines(1 + r.below(3) as i32, 2 + r.below(3) as i32),
        _ => GridPlacement::AUTO,
    }
}

fn style(r: &mut Rng) -> Style {
    let mut s = Style {
        display: *r.pick(&[Display::Flex, Display::Flex, Display::Flex, Display::Block, Display::Block, Display::Grid, Display::None, Display::Contents]),
        position: *r.pick(&[Position::Relative, Position::Relative, Position::Relative, Position::Relative, Position::Relative, Position::Relative, Position::Relative, Position::Absolute, Position::Absolute, Position::Fixed]),
        flex_direction: *r.pick(&[FlexDirection::Row, FlexDirection::Column, FlexDirection::Row, FlexDirection::Column, FlexDirection::RowReverse, FlexDirection::ColumnReverse]),
        flex_wrap: *r.pick(&[FlexWrap::NoWrap, FlexWrap::NoWrap, FlexWrap::NoWrap, FlexWrap::NoWrap, FlexWrap::NoWrap, FlexWrap::NoWrap, FlexWrap::Wrap, FlexWrap::Wrap, FlexWrap::WrapReverse]),
        justify_content: *r.pick(&[JustifyContent::FlexStart, JustifyContent::FlexStart, JustifyContent::Center, JustifyContent::FlexEnd, JustifyContent::SpaceBetween, JustifyContent::SpaceAround, JustifyContent::SpaceEvenly]),
        align_items: *r.pick(&[AlignItems::Stretch, AlignItems::Stretch, AlignItems::FlexStart, AlignItems::Center, AlignItems::FlexEnd, AlignItems::Baseline, AlignItems::Baseline]),
        align_self: *r.pick(&[AlignSelf::Auto, AlignSelf::Auto, AlignSelf::Auto, AlignSelf::Center, AlignSelf::Stretch, AlignSelf::FlexEnd, AlignSelf::Baseline]),
        align_content: *r.pick(&[AlignContent::Stretch, AlignContent::FlexStart, AlignContent::Center, AlignContent::SpaceBetween]),
        flex_grow: *r.pick(&[0.0, 0.0, 1.0, 2.0, 0.5]),
        flex_shrink: *r.pick(&[1.0, 1.0, 0.0, 3.0]),
        flex_basis: if r.one_in(4) { dim(r) } else { Auto },
        size: Size { width: dim(r), height: dim(r) },
        margin: edges(r, true, true),
        padding: edges(r, false, false),
        overflow: *r.pick(&[Overflow::Visible, Overflow::Visible, Overflow::Hidden, Overflow::Scroll]),
        ..Style::default()
    };
    if r.one_in(4) {
        s.min_size = Size { width: dim(r), height: dim(r) };
    }
    if r.one_in(4) {
        s.max_size = Size { width: dim(r), height: dim(r) };
    }
    if r.one_in(3) {
        s.border = Edges::all(r.below(3) as f32);
    }
    if r.one_in(3) {
        s.gap = Size { width: r.below(12) as f32, height: r.below(12) as f32 };
    }
    if r.one_in(10) {
        s.aspect_ratio = Some(*r.pick(&[1.0, 1.5, 0.5]));
    }
    if r.one_in(8) {
        s.order = *r.pick(&[-1, 1, 2]);
    }
    s.content_box = r.one_in(6);
    if s.display == Display::Block && r.one_in(3) {
        s.columns = Columns { count: *r.pick(&[0, 2, 3]), width: *r.pick(&[0.0, 0.0, 30.0, 70.0]), fill_auto: r.one_in(4) };
    }
    s.column_span = r.one_in(8);
    s.break_avoid = r.one_in(6);
    if r.one_in(10) {
        s.contain = *r.pick(&[1, 3]);
    }
    if s.position.out_of_flow() {
        s.inset = Edges { top: dim(r), right: dim(r), bottom: dim(r), left: dim(r) };
    }
    if s.display == Display::Grid {
        let g = s.grid_mut();
        g.columns = (0..r.below(4)).map(|_| track(r)).collect();
        g.rows = (0..r.below(3)).map(|_| track(r)).collect();
        g.auto_rows = track(r);
        g.auto_columns = track(r);
        g.auto_flow = *r.pick(&[GridAutoFlow::Row, GridAutoFlow::Column, GridAutoFlow::RowDense]);
        g.justify_items = *r.pick(&[AlignItems::Stretch, AlignItems::Center, AlignItems::FlexStart]);
    }
    if r.one_in(3) {
        s.grid_column = placement(r);
        s.grid_row = placement(r);
        s.justify_self = *r.pick(&[AlignSelf::Auto, AlignSelf::Center, AlignSelf::FlexEnd]);
    }
    s
}

impl Tree {
    /// A new last child of `parent`.
    fn push(&mut self, style: Style, parent: Option<usize>, chars: usize) -> usize {
        self.nodes.push(Node { style, parent, children: Vec::new(), chars, layout: None, frags: Vec::new() });
        let id = self.nodes.len() - 1;
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
        }
        id
    }

    fn add(&mut self, r: &mut Rng, parent: Option<usize>) -> usize {
        let id = self.nodes.len();
        let chars = if r.one_in(2) { 1 + r.below(40) } else { 0 };
        self.nodes.push(Node { style: style(r), parent, children: Vec::new(), chars, layout: None, frags: Vec::new() });
        if let Some(p) = parent {
            let at = r.below(self.nodes[p].children.len() + 1);
            self.nodes[p].children.insert(at, id);
        }
        id
    }

    fn reachable(&self, root: usize) -> Vec<usize> {
        let mut out = vec![root];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.nodes[out[i]].children.iter().copied());
            i += 1;
        }
        out
    }

    fn is_under(&self, mut node: usize, ancestor: usize) -> bool {
        loop {
            if node == ancestor {
                return true;
            }
            match self.nodes[node].parent {
                Some(p) => node = p,
                None => return false,
            }
        }
    }

    /// One random change. Returns the nodes to report as changed.
    fn edit(&mut self, r: &mut Rng, root: usize) -> Vec<usize> {
        let live = self.reachable(root);
        let n = *r.pick(&live);
        match r.below(10) {
            // a whole new style
            0 | 1 => {
                self.nodes[n].style = style(r);
                vec![n]
            }
            // one field (the common kinds of change)
            2 | 3 => {
                let s = &mut self.nodes[n].style;
                match r.below(6) {
                    0 => s.size.width = dim(r),
                    1 => s.size.height = dim(r),
                    2 => s.margin = edges(r, true, true),
                    3 => s.inset.left = dim(r),
                    4 => s.display = *r.pick(&[Display::Flex, Display::None, Display::Contents]),
                    _ => s.flex_grow = *r.pick(&[0.0, 1.0]),
                }
                vec![n]
            }
            // new content
            4 | 5 => {
                self.nodes[n].chars = r.below(60);
                vec![n]
            }
            // a new child, sometimes with children of its own
            6 | 7 => {
                let c = self.add(r, Some(n));
                let mut out = vec![n, c];
                for _ in 0..r.below(3) {
                    out.push(self.add(r, Some(c)));
                }
                out
            }
            // remove a node
            8 => {
                let Some(p) = self.nodes[n].parent else { return Vec::new() };
                self.nodes[p].children.retain(|&c| c != n);
                self.nodes[n].parent = None;
                vec![p]
            }
            // move a node: only the two parents are reported
            _ => {
                let to = *r.pick(&live);
                let Some(p) = self.nodes[n].parent else { return Vec::new() };
                if self.is_under(to, n) {
                    return Vec::new();
                }
                self.nodes[p].children.retain(|&c| c != n);
                let at = r.below(self.nodes[to].children.len() + 1);
                self.nodes[to].children.insert(at, n);
                self.nodes[n].parent = Some(to);
                vec![p, to]
            }
        }
    }
}

fn bits(l: Layout) -> [u32; 6] {
    let r = l.rect;
    [r.x, r.y, r.width, r.height, l.content_size.width, l.content_size.height].map(f32::to_bits)
}

/// The incremental layout in `t` must be the layout a new cache gives.
#[track_caller]
fn assert_same_as_full(t: &Tree, root: usize, avail: Size<AvailableSpace>, what: &str) {
    let mut full = t.clone();
    for n in &mut full.nodes {
        n.layout = None;
        n.frags.clear();
    }
    compute_layout(&mut full, root, avail);
    for n in t.reachable(root) {
        let (a, b) = (t.nodes[n].layout, full.nodes[n].layout);
        assert_eq!(a.map(bits), b.map(bits), "{what}: node {n}: incremental {a:?}, full {b:?}");
        // the pieces of a child of a box with columns (others are stale)
        let in_columns = t.nodes[n].parent.is_some_and(|p| t.nodes[p].style.display == Display::Block && t.nodes[p].style.columns.any() && t.nodes[p].layout.is_some());
        let shown = std::iter::successors(Some(n), |&c| t.nodes[c].parent).all(|c| t.nodes[c].style.display != Display::None);
        if in_columns && shown {
            let piece = |f: &Fragment| (f.line, f.dx.to_bits(), f.dy.to_bits(), f.height.to_bits());
            let (a, b): (Vec<_>, Vec<_>) = (t.nodes[n].frags.iter().map(piece).collect(), full.nodes[n].frags.iter().map(piece).collect());
            assert_eq!(a, b, "{what}: pieces of node {n}");
        }
    }
}

fn avail(r: &mut Rng) -> Size<AvailableSpace> {
    let one = |r: &mut Rng| match r.below(6) {
        0 => MaxContent,
        1 => MinContent,
        _ => Definite(100.0 + r.below(700) as f32),
    };
    Size { width: one(r), height: one(r) }
}

/// A number from the environment (`RF_SEED`, `RF_CASES`: other cases of
/// the random test), or `default`.
fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
fn random_edits_match_a_full_layout() {
    let mut r = Rng::new(env_number("RF_SEED", 0x2545_F491_4F6C_DD1D));
    // (text broken across columns: the test must see some)
    let mut broken = 0;
    for case in 0..env_number("RF_CASES", 400) {
        let mut t = Tree::default();
        let root = t.add(&mut r, None);
        // the root is a box that shows something
        t.nodes[root].style.display = Display::Flex;
        for _ in 0..3 + r.below(50) {
            let parent = r.below(t.nodes.len());
            t.add(&mut r, Some(parent));
        }
        let mut space = avail(&mut r);
        let mut cache = LayoutCache::new();
        compute_layout_cached(&mut t, root, space, &mut cache);
        assert_same_as_full(&t, root, space, &format!("case {case}, first layout"));
        for round in 0..40 {
            let mut changed = Vec::new();
            for _ in 0..1 + r.below(3) {
                changed.extend(t.edit(&mut r, root));
            }
            if r.one_in(8) {
                space = avail(&mut r);
            }
            for &n in &changed {
                cache.mark(n);
            }
            for &n in &changed {
                cache.propagate(&t, n);
            }
            compute_layout_cached(&mut t, root, space, &mut cache);
            assert_same_as_full(&t, root, space, &format!("case {case}, round {round}"));
            broken += t.nodes.iter().filter(|n| !n.frags.is_empty()).count();
        }
    }
    assert!(broken > 100, "only {broken} broken texts");
}

/// A fixed-size box is a relayout boundary: a change inside it costs the
/// box, not the tree.
#[test]
fn a_change_under_a_boundary_stays_there() {
    let mut t = Tree::default();
    let px = |w: f32, h: f32| Style { size: Size { width: Px(w), height: Px(h) }, ..Style::default() };
    let add = Tree::push;
    let column = Style { flex_direction: FlexDirection::Column, ..Style::default() };
    let root = add(&mut t, column.clone(), None, 0);
    let mut cells = Vec::new();
    for _ in 0..100 {
        // a row of fixed height that hides what does not fit
        let row = add(&mut t, Style { overflow: Overflow::Hidden, ..px(800.0, 20.0) }, Some(root), 0);
        for _ in 0..20 {
            cells.push(add(&mut t, Style::default(), Some(row), 5));
        }
    }
    let space = Size { width: Definite(800.0), height: Definite(600.0) };
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    let (set, measured) = (t.set, t.measured.get());
    assert!(set >= 2000);

    // nothing changed: nothing is done
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_eq!((t.set - set, t.measured.get() - measured), (1, 0), "only the root is written again");

    // one cell changes: its row is laid out again, the 99 others are not looked at
    let set = t.set;
    t.nodes[cells[130]].chars = 9;
    cache.mark(cells[130]);
    cache.propagate(&t, cells[130]);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "one cell");
    assert!(t.set - set <= 22, "{} layouts written for one changed cell", t.set - set);
    assert!(t.measured.get() - measured <= 4, "{} leaves measured", t.measured.get() - measured);

    // an auto-height row is no boundary: the rows after it move, but their
    // insides are not laid out again
    let set = t.set;
    let row = t.nodes[cells[130]].parent.unwrap();
    t.nodes[row].style.size.height = Auto;
    t.nodes[row].style.flex_wrap = FlexWrap::Wrap;
    cache.mark(row);
    cache.propagate(&t, row);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "auto row");
    assert!(t.set - set <= 125, "{} layouts written", t.set - set);
}

/// A box of a fixed size is no boundary when a row lines it up by its
/// baseline, or when its size comes from its content: a change inside
/// must reach the row.
#[test]
fn baselines_and_content_sizes_reach_through_fixed_boxes() {
    let mut t = Tree::default();
    let px = |w: f32, h: f32| Style { size: Size { width: Px(w), height: Px(h) }, ..Style::default() };
    let add = Tree::push;
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    let row = add(&mut t, Style { align_items: AlignItems::Baseline, ..px(600.0, 100.0) }, Some(root), 0);
    let label = add(&mut t, Style::default(), Some(row), 4);
    // a fixed box, with a fixed box inside, with the text inside
    let outer = add(&mut t, Style { padding: Edges::all(Px(3.0)), ..px(100.0, 60.0) }, Some(row), 0);
    let inner = add(&mut t, Style { display: Display::Block, ..px(80.0, 40.0) }, Some(outer), 0);
    let text = add(&mut t, px(50.0, 20.0), Some(inner), 5);
    add(&mut t, Style::default(), Some(inner), 5);
    // a box as wide as its content, in a parent of a fixed size
    let holder = add(&mut t, Style { flex_direction: FlexDirection::Column, ..px(300.0, 50.0) }, Some(root), 0);
    let fit = add(&mut t, Style { size: Size { width: Dimension::MaxContent, height: Px(20.0) }, ..Style::default() }, Some(holder), 0);
    let word = add(&mut t, Style::default(), Some(fit), 4);
    let after = add(&mut t, px(10.0, 10.0), Some(fit), 0);

    let space = Size { width: Definite(800.0), height: Definite(600.0) };
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "first");
    let before = (t.nodes[label].layout.unwrap().rect.y, t.nodes[after].layout.unwrap().rect.x);
    for (node, chars) in [(text, 6), (word, 9), (text, 2), (word, 1)] {
        t.nodes[node].chars = chars;
        cache.mark(node);
        cache.propagate(&t, node);
        compute_layout_cached(&mut t, root, space, &mut cache);
        assert_same_as_full(&t, root, space, "a text changed");
    }
    let now = (t.nodes[label].layout.unwrap().rect.y, t.nodes[after].layout.unwrap().rect.x);
    assert!(before.0 != now.0 && before.1 != now.1, "the changes moved the label and the box after the word: {before:?} {now:?}");
}

/// An absolutely positioned node that moves makes its parent place it
/// again; nothing above is laid out.
#[test]
fn moving_an_absolute_node_stays_in_its_parent() {
    let mut t = Tree::default();
    let add = Tree::push;
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    // auto-sized panels (no boundaries), each with a few leaves
    let mut panels = Vec::new();
    for _ in 0..30 {
        let p = add(&mut t, Style::default(), Some(root), 0);
        for _ in 0..10 {
            add(&mut t, Style::default(), Some(p), 4);
        }
        panels.push(p);
    }
    let head = add(
        &mut t,
        Style { position: Position::Absolute, inset: Edges { left: Px(10.0), ..Edges::all(Auto) }, ..Style::default() },
        Some(panels[7]),
        3,
    );
    let space = Size { width: Definite(800.0), height: Definite(600.0) };
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    for step in 0..5 {
        let set = t.set;
        t.nodes[head].style.inset.left = Px(20.0 + step as f32 * 7.0);
        cache.mark(head);
        cache.propagate(&t, head);
        compute_layout_cached(&mut t, root, space, &mut cache);
        assert_same_as_full(&t, root, space, "playhead");
        assert_eq!(t.nodes[head].layout.unwrap().rect.x, 20.0 + step as f32 * 7.0);
        // the root, the panel, its 10 leaves and the node itself
        assert!(t.set - set <= 13, "{} layouts written for a moved absolute node", t.set - set);
    }
}
