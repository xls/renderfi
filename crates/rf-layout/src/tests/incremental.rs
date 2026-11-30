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
    /// Its children are left out of the layout (`LayoutTree::left_out`).
    left_out: bool,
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
        if self.nodes[node].left_out { 0 } else { self.nodes[node].children.len() }
    }
    fn left_out(&self, node: usize) -> bool {
        self.nodes[node].left_out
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
        // a node whose children are left out: the size they count as
        if self.nodes[node].left_out && chars == 0 {
            return Some(Size { width: known.width.unwrap_or(41.5), height: known.height.unwrap_or(18.25) });
        }
        if chars == 0 {
            return None;
        }
        // words of 3 characters, 7.3 px each (not whole numbers on purpose)
        let (maxc, minc) = (chars as f32 * 7.3, 3.0f32.min(chars as f32) * 7.3);
        // (text that wraps is as wide as its longest line: whole words, so
        // mostly a little narrower than the room)
        let word = 3.0 * 7.3;
        let w = known.width.unwrap_or(match avail.width {
            Definite(a) if a < maxc && chars.is_multiple_of(2) => ((a / word).floor() * word).clamp(minc, maxc),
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
    /// Lines of 15.5 px (see `measure`). The lines before the last are a
    /// little taller or shorter with the content (as lines with other
    /// letters are): text of the same height can break at other places.
    fn line_bottoms(&self, node: usize, width: f32) -> Option<Vec<f32>> {
        let chars = self.nodes[node].chars;
        if chars == 0 {
            return None;
        }
        let lines = if width > 0.0 { lines(chars as f32 * 7.3, width) } else { 1 };
        let uneven = (chars % 3) as f32 * 0.75;
        Some((1..=lines).map(|i| i as f32 * 15.5 + if i < lines { uneven } else { 0.0 }).collect())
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
    match r.below(7) {
        0 => GridPlacement::span(1 + r.below(2) as u32),
        1 => GridPlacement::lines(1 + r.below(3) as i32, 2 + r.below(3) as i32),
        2 => parse_placement(r.pick(&["a", "a / span 2", "span 2 / a"])).unwrap(),
        _ => GridPlacement::AUTO,
    }
}

/// Make `s` a subgrid in one axis or both, with a gap of its own or not,
/// and with line names.
fn subgrid(r: &mut Rng, s: &mut Style) {
    s.display = Display::Grid;
    let e = s.grid_mut().extra_mut();
    e.subgrid = 1 + r.below(3) as u8;
    e.own_gap = r.below(4) as u8;
    e.names[0] = if r.one_in(2) { vec![(name_hash("a"), r.below(3))] } else { Vec::new() };
    if r.one_in(3) {
        s.gap = Size { width: r.below(20) as f32, height: r.below(20) as f32 };
    }
    if r.one_in(3) {
        s.rtl = true;
    }
}

fn style(r: &mut Rng) -> Style {
    let mut s = Style {
        display: *r.pick(&[Display::Flex, Display::Flex, Display::Flex, Display::Block, Display::Block, Display::Grid, Display::Grid, Display::None, Display::Contents]),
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
    // a block that is a formatting context of its own (`display: flow-root`)
    s.flow_root = s.display == Display::Block && r.one_in(4);
    s.column_span = r.one_in(8);
    if r.one_in(5) {
        s.break_before = *r.pick(&[Break::Auto, Break::Avoid, Break::Column]);
        s.break_after = *r.pick(&[Break::Auto, Break::Avoid, Break::Column]);
    }
    s.break_avoid = r.one_in(6);
    if r.one_in(6) {
        // size containment of one axis or both, layout containment, and both
        s.contain = *r.pick(&[1, 3, 0x20, 0x30, Style::CONTAIN_LAYOUT, Style::CONTAIN_LAYOUT | 3, Style::CONTAIN_LAYOUT | 0x10]);
        if r.one_in(3) {
            s.contain_size = Size { width: r.below(90) as f32, height: r.below(60) as f32 };
        }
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
        if r.one_in(3) {
            g.extra_mut().names[1] = vec![(name_hash("a"), r.below(4))];
        }
        if r.one_in(2) {
            subgrid(r, &mut s);
        }
    }
    if r.one_in(3) {
        s.grid_column = placement(r);
        s.grid_row = placement(r);
        s.justify_self = *r.pick(&[AlignSelf::Auto, AlignSelf::Center, AlignSelf::FlexEnd]);
    }
    // (made by `Tree::orient`, as the parent's writing mode says)
    s.writing = writing(r);
    s.rtl = r.one_in(8);
    s
}

fn writing(r: &mut Rng) -> Writing {
    *r.pick(&[Writing::HorizontalTb, Writing::HorizontalTb, Writing::HorizontalTb, Writing::HorizontalTb, Writing::VerticalRl, Writing::VerticalLr])
}

impl Tree {
    /// A new last child of `parent`.
    fn push(&mut self, style: Style, parent: Option<usize>, chars: usize) -> usize {
        self.nodes.push(Node { style, parent, children: Vec::new(), chars, layout: None, frags: Vec::new(), left_out: false });
        let id = self.nodes.len() - 1;
        if let Some(p) = parent {
            self.nodes[p].children.push(id);
        }
        id
    }

    fn add(&mut self, r: &mut Rng, parent: Option<usize>) -> usize {
        let id = self.nodes.len();
        let chars = if r.one_in(2) { 1 + r.below(40) } else { 0 };
        self.nodes.push(Node { style: style(r), parent, children: Vec::new(), chars, layout: None, frags: Vec::new(), left_out: false });
        if let Some(p) = parent {
            let at = r.below(self.nodes[p].children.len() + 1);
            self.nodes[p].children.insert(at, id);
        }
        id
    }

    /// Give every node the styles of its writing mode in its parent's
    /// (see `Style::orient`); a node whose styles change goes on `changed`
    /// as a node with a new style.
    fn orient(&mut self, changed: &mut Vec<(usize, bool)>) {
        for i in 0..self.nodes.len() {
            let parent = self.nodes[i].parent.map_or(Writing::HorizontalTb, |p| self.nodes[p].style.writing);
            let before = self.nodes[i].style.oriented.clone();
            self.nodes[i].style.orient(parent);
            if self.nodes[i].style.oriented != before {
                changed.push((i, true));
            }
        }
    }

    fn reachable(&self, root: usize) -> Vec<usize> {
        let mut out = vec![root];
        let mut i = 0;
        while i < out.len() {
            // (what is inside a node whose children are left out is not in the layout)
            if !self.nodes[out[i]].left_out {
                out.extend(self.nodes[out[i]].children.iter().copied());
            }
            i += 1;
        }
        out
    }

    /// A grid with `subgrid` that is an in-flow item of a grid, shown.
    fn is_subgrid(&self, n: usize) -> bool {
        let s = &self.nodes[n].style;
        let mut p = self.nodes[n].parent;
        while let Some(q) = p
            && self.nodes[q].style.display == Display::Contents
        {
            p = self.nodes[q].parent;
        }
        let shown = std::iter::successors(Some(n), |&c| self.nodes[c].parent).all(|c| self.nodes[c].style.display != Display::None);
        shown && !s.position.out_of_flow() && s.display == Display::Grid && s.grid().extra.as_deref().is_some_and(|e| e.subgrid != 0) && p.is_some_and(|q| self.nodes[q].style.display == Display::Grid)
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

    /// One random change. Returns the nodes to report as changed, each
    /// with whether its style changed or it is new (else only what is
    /// inside it changed: its content, its list of children).
    fn edit(&mut self, r: &mut Rng, root: usize) -> Vec<(usize, bool)> {
        let live = self.reachable(root);
        let n = *r.pick(&live);
        // the children of a node are left out, or come back
        if r.one_in(8) && n != root && self.nodes[n].style.display != Display::Contents {
            self.nodes[n].left_out = !self.nodes[n].left_out;
            return vec![(n, false)];
        }
        match r.below(10) {
            // a whole new style
            0 | 1 => {
                self.nodes[n].style = style(r);
                vec![(n, true)]
            }
            // one field (the common kinds of change)
            2 | 3 => {
                let s = &mut self.nodes[n].style;
                match r.below(8) {
                    0 => s.size.width = dim(r),
                    1 => s.size.height = dim(r),
                    2 => s.margin = edges(r, true, true),
                    3 => s.inset.left = dim(r),
                    4 => s.display = *r.pick(&[Display::Flex, Display::None, Display::Contents]),
                    5 => subgrid(r, s),
                    6 => s.writing = writing(r),
                    _ => s.flex_grow = *r.pick(&[0.0, 1.0]),
                }
                vec![(n, true)]
            }
            // new content
            4 | 5 => {
                self.nodes[n].chars = r.below(60);
                vec![(n, false)]
            }
            // a new child, sometimes with children of its own
            6 | 7 => {
                let c = self.add(r, Some(n));
                let mut out = vec![(n, false), (c, true)];
                for _ in 0..r.below(3) {
                    out.push((self.add(r, Some(c)), true));
                }
                out
            }
            // remove a node
            8 => {
                let Some(p) = self.nodes[n].parent else { return Vec::new() };
                self.nodes[p].children.retain(|&c| c != n);
                self.nodes[n].parent = None;
                vec![(p, false)]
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
                vec![(p, false), (to, false)]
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
    rf_util::env::number(name).unwrap_or(default)
}

#[test]
fn random_edits_match_a_full_layout() {
    let mut r = Rng::new(env_number("RF_SEED", 0x2545_F491_4F6C_DD1D));
    // (text broken across columns: the test must see some)
    let mut broken = 0;
    // (checks that ended a change, and ones that did not)
    let (mut stopped, mut checked) = (0, 0);
    // (subgrids laid out: the test must see many)
    let mut subgrids = 0;
    for case in 0..env_number("RF_CASES", 400) {
        let mut t = Tree::default();
        let root = t.add(&mut r, None);
        // the root is a box that shows something
        t.nodes[root].style.display = Display::Flex;
        for _ in 0..3 + r.below(50) {
            let parent = r.below(t.nodes.len());
            t.add(&mut r, Some(parent));
        }
        t.orient(&mut Vec::new());
        let mut space = avail(&mut r);
        let mut cache = LayoutCache::new();
        compute_layout_cached(&mut t, root, space, &mut cache);
        assert_same_as_full(&t, root, space, &format!("case {case}, first layout"));
        for round in 0..40 {
            let mut changed = Vec::new();
            for _ in 0..1 + r.below(3) {
                changed.extend(t.edit(&mut r, root));
            }
            t.orient(&mut changed);
            if r.one_in(8) {
                space = avail(&mut r);
            }
            // (some cases report every change as a change of the style)
            let content = |styled: bool| !styled && case % 4 != 0;
            for &(n, styled) in &changed {
                if content(styled) {
                    cache.mark_content(n, n);
                } else {
                    cache.mark(n);
                }
            }
            // (a node listed with both kinds is one whose style changed)
            for &(n, styled) in &changed {
                if !content(styled) {
                    cache.mark(n);
                }
            }
            for &(n, _) in &changed {
                cache.propagate(&t, n);
            }
            compute_layout_cached(&mut t, root, space, &mut cache);
            assert_same_as_full(&t, root, space, &format!("case {case}, round {round}"));
            broken += t.nodes.iter().filter(|n| !n.frags.is_empty()).count();
            subgrids += t.reachable(root).into_iter().filter(|&n| t.is_subgrid(n)).count();
        }
        stopped += cache.counters().stopped;
        checked += cache.counters().checked;
    }
    assert!(broken > 100, "only {broken} broken texts");
    assert!(subgrids > 1000, "only {subgrids} subgrids");
    assert!(stopped > 500 && checked - stopped > 500, "{stopped} of {checked} checks ended a change");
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
    cache.mark_content(cells[130], cells[130]);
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
    for (k, (node, chars)) in [(text, 6), (word, 9), (text, 2), (word, 1), (text, 6), (word, 9), (text, 2), (word, 1)].into_iter().enumerate() {
        t.nodes[node].chars = chars;
        // (both ways to report it)
        if k < 4 {
            cache.mark(node);
        } else {
            cache.mark_content(node, node);
        }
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

/// A list of rows whose heights come from their labels (no row has a set
/// size). A label that changes and keeps its height ends the change at its
/// row; one that gets taller moves the rows after it.
#[test]
fn a_change_that_keeps_the_size_stops_at_its_row() {
    let mut t = Tree::default();
    let add = Tree::push;
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    let list = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, Some(root), 0);
    let mut labels = Vec::new();
    for _ in 0..200 {
        let row = add(&mut t, Style::default(), Some(list), 0);
        add(&mut t, Style { size: Size { width: Px(14.0), height: Px(14.0) }, ..Style::default() }, Some(row), 0);
        labels.push(add(&mut t, Style { flex_grow: 1.0, ..Style::default() }, Some(row), 8));
    }
    let space = Size { width: Definite(400.0), height: Definite(600.0) };
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);

    // a longer label on one line: the label and its row are laid out again
    let (set, before) = (t.set, cache.counters());
    t.nodes[labels[70]].chars = 11;
    cache.mark_content(labels[70], labels[70]);
    cache.propagate(&t, labels[70]);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "a label of the same height");
    let now = cache.counters();
    assert_eq!(now.laid_out - before.laid_out, 2, "the label and its row");
    assert_eq!((now.checked - before.checked, now.stopped - before.stopped), (2, 1), "the label's width is new, the row's size is not");
    // (the root, the row's two children, the row's content size)
    assert!(t.set - set <= 4, "{} layouts written", t.set - set);

    // the same without checks: every row is looked at
    let mut plain = LayoutCache::new();
    plain.set_checks(false);
    let mut u = t.clone();
    compute_layout_cached(&mut u, root, space, &mut plain);
    let before = plain.counters();
    u.nodes[labels[70]].chars = 12;
    plain.mark_content(labels[70], labels[70]);
    plain.propagate(&u, labels[70]);
    compute_layout_cached(&mut u, root, space, &mut plain);
    assert_same_as_full(&u, root, space, "without checks");
    assert!(plain.counters().laid_out - before.laid_out >= 4, "the list and the root are laid out too");
    assert_eq!(plain.counters().checked, 0);

    // a label so long that it wraps: its row gets taller, and the list
    // and the root are laid out again
    let (set, before) = (t.set, cache.counters());
    t.nodes[labels[70]].chars = 120;
    cache.mark_content(labels[70], labels[70]);
    cache.propagate(&t, labels[70]);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "a taller label");
    let now = cache.counters();
    assert_eq!((now.checked - before.checked, now.stopped - before.stopped), (3, 0), "the label, its row and the list have new sizes");
    // (the list gives each of its rows its place again; the insides of the rows stay)
    assert!((200..=206).contains(&(t.set - set)), "{} layouts written", t.set - set);
    assert_eq!(now.laid_out - before.laid_out, 5, "the label, the box before it (it shrinks), the row, the list and the root");

    // a style change inside a row ends at the row too (the row is checked)
    let (set, before) = (t.set, cache.counters());
    t.nodes[labels[20]].style.padding = Edges { left: Px(4.0), ..Edges::all(Px(0.0)) };
    cache.mark(labels[20]);
    cache.propagate(&t, labels[20]);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "padding in a label");
    let now = cache.counters();
    assert_eq!((now.checked - before.checked, now.stopped - before.stopped), (1, 1));
    assert!(t.set - set <= 4, "{} layouts written", t.set - set);
}

/// Cases where a node that keeps its size is still no place to stop: the
/// node above reads more of it than its size.
#[test]
fn unsafe_cases_get_no_boundary() {
    let add = Tree::push;
    let space = Size { width: Definite(400.0), height: Definite(600.0) };

    // A box with columns breaks the text of its children between two
    // lines. Text of the same height with other lines breaks elsewhere.
    let mut t = Tree::default();
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    let columns = add(&mut t, Style { display: Display::Block, columns: Columns { count: 2, width: 0.0, fill_auto: false }, size: Size { width: Px(100.0), height: Auto }, ..Style::default() }, Some(root), 0);
    let text = add(&mut t, Style { display: Display::Block, ..Style::default() }, Some(columns), 60);
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert!(!t.nodes[text].frags.is_empty(), "the text is broken across the columns");
    let (pieces, before) = (t.nodes[text].frags.clone(), cache.counters());
    t.nodes[text].chars = 61;
    cache.mark_content(text, text);
    cache.propagate(&t, text);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "text in columns");
    // (the text has as many lines as before)
    assert!(t.nodes[text].frags != pieces, "the text breaks at another place");
    assert_eq!(cache.counters().stopped, before.stopped, "the change did not end at the text");

    // The children of a box with `display: contents` are laid out by the
    // node above it: a new child there is a new item of that node.
    let mut t = Tree::default();
    let root = add(&mut t, Style { size: Size { width: Px(300.0), height: Px(100.0) }, ..Style::default() }, None, 0);
    let first = add(&mut t, Style::default(), Some(root), 4);
    let contents = add(&mut t, Style { display: Display::Contents, ..Style::default() }, Some(root), 0);
    add(&mut t, Style::default(), Some(contents), 4);
    let last = add(&mut t, Style::default(), Some(root), 4);
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    let x = t.nodes[last].layout.unwrap().rect.x;
    let new = add(&mut t, Style::default(), Some(contents), 6);
    cache.mark_content(contents, contents);
    cache.mark(new);
    cache.propagate(&t, contents);
    cache.propagate(&t, new);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "a new child in a box with display: contents");
    assert!(t.nodes[last].layout.unwrap().rect.x > x && t.nodes[first].layout.is_some(), "the item after it moved");

    // A leaf that gets its first child is asked in another way (as a
    // container): what it answered as a leaf is not compared.
    let mut t = Tree::default();
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    let holder = add(&mut t, Style { flex_direction: FlexDirection::Column, size: Size { width: Px(200.0), height: Auto }, ..Style::default() }, Some(root), 0);
    let leaf = add(&mut t, Style { size: Size { width: Auto, height: Percent(50.0) }, ..Style::default() }, Some(holder), 0);
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    let child = add(&mut t, Style { size: Size { width: Px(10.0), height: Percent(100.0) }, ..Style::default() }, Some(leaf), 3);
    cache.mark_content(leaf, leaf);
    cache.mark(child);
    cache.propagate(&t, leaf);
    cache.propagate(&t, child);
    let before = cache.counters();
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "a leaf with a new child");
    let now = cache.counters();
    assert!(now.checked - before.checked > now.stopped - before.stopped, "the leaf itself is not where the change ends: {now:?} after {before:?}");

    // A node measured in more ways than its slots hold is not checked.
    let mut t = Tree::default();
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, ..Style::default() }, None, 0);
    let row = add(&mut t, Style::default(), Some(root), 0);
    let text = add(&mut t, Style::default(), Some(row), 30);
    let mut cache = LayoutCache::new();
    for w in 0..12 {
        compute_layout_cached(&mut t, root, Size { width: Definite(100.0 + w as f32 * 10.0), height: Definite(600.0) }, &mut cache);
    }
    let before = cache.counters();
    t.nodes[text].chars = 31;
    cache.mark_content(text, text);
    cache.propagate(&t, text);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "a node with many measured sizes");
    assert_eq!(cache.counters().checked, before.checked, "no check: its old sizes are not all at hand");
}

/// Layout containment (`Style::CONTAIN_LAYOUT`): the margins of the
/// children stay inside the box, the box has no baseline of its own, and
/// what sticks out of it is not content of the boxes above. With size
/// containment too, the box is a relayout boundary whatever is in it.
#[test]
fn layout_containment_keeps_changes_inside() {
    let add = Tree::push;
    let space = Size { width: Definite(400.0), height: Definite(300.0) };
    let block = || Style { display: Display::Block, ..Style::default() };
    let build = |contain: u8| {
        let mut t = Tree::default();
        let root = add(&mut t, Style { overflow: Overflow::Scroll, size: Size { width: Px(400.0), height: Px(300.0) }, ..block() }, None, 0);
        let outer = add(&mut t, Style { contain, ..block() }, Some(root), 0);
        // a child with a top margin, and one that sticks out at the right
        let first = add(&mut t, Style { margin: Edges { top: Px(20.0), ..Edges::all(Px(0.0)) }, size: Size { width: Px(100.0), height: Px(30.0) }, ..block() }, Some(outer), 0);
        add(&mut t, Style { size: Size { width: Px(900.0), height: Px(10.0) }, ..block() }, Some(outer), 0);
        compute_layout(&mut t, root, space);
        (t.nodes[outer].layout.unwrap(), t.nodes[first].layout.unwrap(), t.nodes[root].layout.unwrap())
    };
    let (outer, first, root) = build(0);
    assert_eq!((outer.rect.y, first.rect.y, outer.rect.height), (20.0, 0.0, 40.0), "the margin of the child collapses through the box");
    assert_eq!(root.content_size.width, 900.0, "the root scrolls to what sticks out");
    let (outer, first, root) = build(Style::CONTAIN_LAYOUT);
    assert_eq!((outer.rect.y, first.rect.y, outer.rect.height), (0.0, 20.0, 60.0), "the margin stays inside");
    assert_eq!(root.content_size.width, 400.0, "what sticks out of the box is not content of the root");
    assert_eq!(outer.content_size.width, 900.0, "it is content of the box itself");

    // size containment: the size of an empty box, or of `contain_size`
    let mut t = Tree::default();
    let root = add(&mut t, Style { flex_direction: FlexDirection::Column, align_items: AlignItems::FlexStart, ..Style::default() }, None, 0);
    let empty = add(&mut t, Style { contain: Style::CONTAIN_WIDTH | Style::CONTAIN_HEIGHT, padding: Edges::all(Px(3.0)), ..Style::default() }, Some(root), 0);
    add(&mut t, Style::default(), Some(empty), 9);
    let sized = add(&mut t, Style { contain: Style::CONTAIN_WIDTH | Style::CONTAIN_HEIGHT | Style::CONTAIN_LAYOUT, contain_size: Size { width: 120.0, height: 40.0 }, padding: Edges::all(Px(3.0)), ..Style::default() }, Some(root), 0);
    let text = add(&mut t, Style::default(), Some(sized), 9);
    let wide = add(&mut t, Style { contain: 0x10, contain_size: Size { width: 70.0, height: 500.0 }, ..Style::default() }, Some(root), 0);
    add(&mut t, Style::default(), Some(wide), 4);
    let mut cache = LayoutCache::new();
    compute_layout_cached(&mut t, root, space, &mut cache);
    let size = |t: &Tree, n: usize| (t.nodes[n].layout.unwrap().rect.width, t.nodes[n].layout.unwrap().rect.height);
    assert_eq!(size(&t, empty), (6.0, 6.0), "as if it were empty");
    assert_eq!(size(&t, sized), (126.0, 46.0), "as if its content had the set size");
    assert_eq!(size(&t, wide), (70.0, 15.5), "only the width is contained: the height is the text's");

    // a change inside ends at the box, with no check of its size
    let (set, before) = (t.set, cache.counters());
    t.nodes[text].chars = 300;
    cache.mark_content(text, text);
    cache.propagate(&t, text);
    compute_layout_cached(&mut t, root, space, &mut cache);
    assert_same_as_full(&t, root, space, "text in a box with size containment");
    let now = cache.counters();
    assert!(now.laid_out - before.laid_out <= 2 && t.set - set <= 3, "{} nodes laid out, {} layouts written", now.laid_out - before.laid_out, t.set - set);
    assert_eq!(size(&t, sized), (126.0, 46.0));
}
