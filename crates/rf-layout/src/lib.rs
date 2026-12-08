//! rf-layout: CSS layout for renderfi. Three layout modes, picked by
//! [`Style::display`]:
//! - [`Display::Flex`] (the default): a subset of CSS Flexible Box Layout Level 1.
//! - [`Display::Block`]: CSS 2.1 normal flow for block-level boxes, with
//!   vertical margin collapsing.
//! - [`Display::Grid`]: a subset of CSS Grid Layout Level 1, with subgrids
//!   from Level 2.
//!
//! Zero dependencies. The tree is supplied by the caller through [`LayoutTree`];
//! this crate never owns nodes. Results are written back with
//! [`LayoutTree::set_layout`].
//!
//! Conventions:
//! - All lengths are logical pixels (f32).
//! - A node's rect is its border box, relative to the parent's border-box origin.
//! - `Dimension::Percent(p)` uses CSS percentages: `Percent(50.0)` is 50 %.
//! - Defaults follow CSS (`flex-direction: row`, `flex-shrink: 1`,
//!   `align-items: stretch`, ...), because that is what people and AI expect.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Size<T> {
    pub width: T,
    pub height: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edges<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl<T: Copy> Edges<T> {
    pub const fn all(v: T) -> Self {
        Edges { top: v, right: v, bottom: v, left: v }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Dimension {
    #[default]
    Auto,
    Px(f32),
    /// CSS percentage, `Percent(50.0)` == 50 %.
    Percent(f32),
    /// `calc()` reduced to percent + px: `Calc(100.0, -24.0)` == `calc(100% - 24px)`.
    Calc(f32, f32),
    /// `min()`, `max()` or `clamp()` with a percentage inside: the number of
    /// a [`DimExpr`] in the shared table (made by [`DimExpr::dimension`]).
    Expr(u32),
    /// The smallest size the content can take (for a width: the longest
    /// word). For a height: the height of the content.
    MinContent,
    /// The size of the content without wrapping. For a height: the height
    /// of the content.
    MaxContent,
    /// The content's size, but no more than the space offered and no less
    /// than `MinContent`. For a height: the height of the content.
    FitContent,
}

impl Dimension {
    /// Percent and px parts (`None` for auto). Used to mix units, e.g. in animations.
    pub fn linear(self) -> Option<(f32, f32)> {
        match self {
            Dimension::Auto | Dimension::Expr(_) | Dimension::MinContent | Dimension::MaxContent | Dimension::FitContent => None,
            Dimension::Px(v) => Some((0.0, v)),
            Dimension::Percent(p) => Some((p, 0.0)),
            Dimension::Calc(p, v) => Some((p, v)),
        }
    }
    /// `MinContent`, `MaxContent` or `FitContent`: a size taken from the
    /// content. `size`, `flex_basis`, `min_size` and `max_size` read these;
    /// in margins, padding and insets they count as `Auto`.
    pub fn is_intrinsic(self) -> bool {
        matches!(self, Dimension::MinContent | Dimension::MaxContent | Dimension::FitContent)
    }
    /// A percentage, a `calc()` with one, or a `min()`, `max()` or
    /// `clamp()` with one: the length depends on the percentage base.
    pub fn has_percent(self) -> bool {
        matches!(self, Dimension::Percent(_) | Dimension::Calc(..) | Dimension::Expr(_))
    }
    /// The simplest dimension for percent + px.
    pub fn from_linear(percent: f32, px: f32) -> Dimension {
        match (percent == 0.0, px == 0.0) {
            (true, _) => Dimension::Px(px),
            (false, true) => Dimension::Percent(percent),
            _ => Dimension::Calc(percent, px),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Flex,
    /// Node and its subtree take no space and get a zero rect.
    None,
    /// Normal flow: children stack vertically and fill the width (CSS 2.1).
    Block,
    /// CSS grid container.
    Grid,
    /// Its children take part in its parent's layout as if they were the
    /// parent's children (CSS `display: contents`). It gets the rect around
    /// its in-flow children (empty at its parent's corner when it has
    /// none), and their rects count from its corner as usual; its own
    /// size, padding, border and margin do nothing then. A leaf with it takes
    /// no space when it has no content of its own
    /// ([`LayoutTree::has_content`]); one with content (a text) is laid
    /// out as a block.
    Contents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Relative,
    /// Out of flow, placed by `inset` against the parent's padding box.
    Absolute,
    /// Out of flow, placed by `inset` against the space the root was given
    /// (the window). Its rect is relative to that space's corner, not to
    /// its parent, and it adds nothing to its parent's content size. With
    /// such a node in the tree, a new root space lays out everything again.
    Fixed,
}

impl Position {
    /// Absolute or fixed: the node takes no part in its parent's flow.
    pub fn out_of_flow(self) -> bool {
        self != Position::Relative
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
    #[default]
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    /// Like `Wrap`, with the lines stacked from the cross end (the bottom
    /// of a row container) and cross start and end swapped for the items.
    WrapReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JustifyContent {
    /// CSS `normal` (and `stretch`): in a flex box the same as `FlexStart`;
    /// in a grid it stretches the `auto` columns to fill the grid.
    #[default]
    Normal,
    /// `flex-start`, `start`, `left`: packed at the start, no stretching.
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignItems {
    FlexStart,
    FlexEnd,
    Center,
    #[default]
    Stretch,
    /// Flex rows: the items of a line sit with their first baselines on one
    /// line ([`LayoutTree::baseline`]). In a flex column and in a grid it
    /// is `FlexStart`.
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignSelf {
    #[default]
    Auto,
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
    /// See [`AlignItems::Baseline`].
    Baseline,
    /// The start and the end of the node's own direction (`rtl`): for an
    /// absolutely positioned node between its insets. A flex or grid item
    /// takes them as `FlexStart` and `FlexEnd`.
    SelfStart,
    SelfEnd,
    /// The left and the right side (`justify-self` of an absolutely
    /// positioned node; a grid item takes them as `FlexStart` and `FlexEnd`).
    Left,
    Right,
    /// CSS `last baseline`: the end for an absolutely positioned node
    /// between its insets. A flex or grid item takes it as `Auto`.
    LastBaseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignContent {
    FlexStart,
    FlexEnd,
    Center,
    #[default]
    Stretch,
    SpaceBetween,
    SpaceAround,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Overflow {
    #[default]
    Visible,
    /// Clips; automatic minimum size becomes 0 (CSS `min-width: auto` rule).
    Hidden,
    /// Like Hidden for layout; content_size reports the scrollable extent.
    Scroll,
}

/// Size of one grid track (one value of `grid-template-columns` / `-rows`).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum TrackSize {
    Px(f32),
    /// Percentage of the grid container's content box. Treated as `Auto` when
    /// that size is not definite (CSS rule).
    Percent(f32),
    /// Share of the leftover space (`1fr`). Like CSS, its minimum is `auto`
    /// (the items' min-content size).
    Fr(f32),
    #[default]
    Auto,
    MinContent,
    MaxContent,
    /// `minmax(min, max)`. A `Fr` minimum or a nested `MinMax` counts as `Auto`.
    MinMax(Box<TrackSize>, Box<TrackSize>),
    /// `fit-content(limit)` (`Px` or `Percent`): like `auto`, but the
    /// track grows no wider than the limit (unless its content's minimum
    /// needs more).
    FitContent(Box<TrackSize>),
    /// A length that is math or has a unit the parser did not read itself
    /// (`calc(var(--w) * 2)`, `min(20%, 200px)`, `10em` as px): a
    /// `Dimension::Px`, `Calc` or `Expr`, with percentages of the grid's
    /// content box (`auto` while that is not definite).
    Len(Dimension),
}

impl TrackSize {
    /// `minmax(min, max)`.
    pub fn minmax(min: TrackSize, max: TrackSize) -> TrackSize {
        TrackSize::MinMax(Box::new(min), Box::new(max))
    }
}

/// One side of a grid item placement (`grid-column-start` and friends).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridLine {
    #[default]
    Auto,
    /// Line number: 1 is the first line, -1 the last line of the explicit
    /// grid. 0 is invalid and counts as `Auto`.
    Line(i32),
    /// `span n` (n >= 1).
    Span(u32),
    /// A named line (`grid-row-start: main`), the `nth` one with that name
    /// (negative: counted from the end). The names are kept as hashes
    /// ([`name_hash`]): `name`, and `name-start` and `name-end`, which
    /// an area of `grid-template-areas` gives its edges. `main` as a start
    /// line is the line `main-start` when there is one, else `main`.
    Named { name: u32, start: u32, end: u32, nth: i16 },
}

/// The hash a line or area name is kept as (FNV-1a of the name).
pub fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// `repeat(auto-fill | auto-fit, tracks)` in a track list.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoRepeat {
    /// Where the repeated tracks go in the list (an index of `tracks`).
    pub at: usize,
    /// `auto-fit`: repeated tracks that no item is in are dropped.
    pub fit: bool,
    pub tracks: Vec<TrackSize>,
}

/// A track list as written: the tracks, the names of the lines
/// (`[main-start] 1fr [main-end]`), and an automatic repeat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackList {
    pub tracks: Vec<TrackSize>,
    /// (name hash, line index from 0). Names inside an automatic repeat
    /// are left out.
    pub names: Vec<(u32, usize)>,
    pub auto: Option<AutoRepeat>,
    /// `subgrid` (`subgrid [a] [b c]`): the tracks are the parent's (see
    /// [`GridExtra::subgrid`]). `tracks` is empty, `names` are the names
    /// of the subgrid's own lines.
    pub subgrid: bool,
    /// The values the parser could not read, one text each. Each such
    /// track is `auto` (the other tracks stay as written).
    pub problems: Vec<String>,
}

/// One named area: hashes of `name`, `name-start`, `name-end`; column
/// lines start..end; row lines start..end.
pub type GridArea = ([u32; 3], (usize, usize), (usize, usize));

/// `grid-template-areas`: the named areas, as line indices from 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridAreas {
    pub rows: usize,
    pub columns: usize,
    pub areas: Vec<GridArea>,
}

/// The rarer parts of a grid container: line names, areas and automatic
/// repeats ([`GridTemplate::extra`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridExtra {
    /// Line names per axis ([columns, rows]): (name hash, line index from 0).
    pub names: [Vec<(u32, usize)>; 2],
    pub areas: GridAreas,
    /// `repeat(auto-fill | auto-fit, ...)` per axis.
    pub auto: [Option<AutoRepeat>; 2],
    /// `grid-template-columns: subgrid` (bit 1) and `grid-template-rows:
    /// subgrid` (bit 2), as in CSS Grid Level 2. A grid item with this
    /// uses the tracks of its parent grid that it spans in that axis: its
    /// items size the parent's tracks (with the subgrid's margin, border
    /// and padding at the edges), it is stretched over its area, it has no
    /// implicit tracks there (items past its lines are put on the last
    /// ones), and it sees the parent's line names and areas. The own
    /// tracks of that axis are not used. A grid whose parent is no grid
    /// is no subgrid: the axis acts as `none`.
    pub subgrid: u8,
    /// The subgrid has its own gap in this axis (bit 1: column gap, bit
    /// 2: row gap). Else it uses the parent's gap there (CSS `normal`).
    pub own_gap: u8,
}

/// `grid-column` / `grid-row`: start and end line of a grid item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GridPlacement {
    pub start: GridLine,
    pub end: GridLine,
}

impl GridPlacement {
    pub const AUTO: GridPlacement = GridPlacement { start: GridLine::Auto, end: GridLine::Auto };

    /// `start / end` as line numbers.
    pub const fn lines(start: i32, end: i32) -> GridPlacement {
        GridPlacement { start: GridLine::Line(start), end: GridLine::Line(end) }
    }

    /// `span n` with an automatic position.
    pub const fn span(n: u32) -> GridPlacement {
        GridPlacement { start: GridLine::Span(n), end: GridLine::Auto }
    }
}

/// `grid-auto-flow`: which way auto-placed items fill the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    /// Fill each row, then add rows.
    #[default]
    Row,
    /// Fill each column, then add columns.
    Column,
    /// Like `Row`, but each item takes the first free hole from the start.
    RowDense,
    /// Like `Column`, but each item takes the first free hole from the start.
    ColumnDense,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub display: Display,
    pub position: Position,
    pub inset: Edges<Dimension>,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub align_self: AlignSelf,
    pub align_content: AlignContent,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dimension,
    pub size: Size<Dimension>,
    pub min_size: Size<Dimension>,
    pub max_size: Size<Dimension>,
    /// `Auto` margins absorb free space (CSS auto margins).
    pub margin: Edges<Dimension>,
    pub padding: Edges<Dimension>,
    pub border: Edges<f32>,
    /// width = column gap (between items along a row), height = row gap.
    pub gap: Size<f32>,
    pub overflow: Overflow,
    /// CSS `direction: rtl`: the inline axis runs from right to left. Flex
    /// rows and grid columns start at the right, and so do the cross axis
    /// of a flex column, blocks that do not fill their parent, and
    /// absolute boxes without `left` and `right`.
    pub rtl: bool,
    /// width / height
    pub aspect_ratio: Option<f32>,
    /// CSS `order` of a flex or grid item: items are laid out by rising
    /// order, then in tree order. Only the layout follows it.
    pub order: i32,
    /// CSS `box-sizing: content-box`: `size`, `min_size`, `max_size` and
    /// `flex_basis` are sizes of the content box (padding and border come
    /// on top). The default is the border box.
    pub content_box: bool,
    /// `column-count`, `column-width` and `column-fill` of a block
    /// container: with a count or a width its children go into columns
    /// (`gap.width` is the space between two columns).
    pub columns: Columns,
    /// `column-span: all` on a child of a multi-column box: it takes the
    /// whole width, and the columns start again below it.
    pub column_span: bool,
    /// `break-inside: avoid` on a child of a multi-column box: it is never
    /// broken across two columns (only text leaves break; see
    /// [`LayoutTree::line_bottoms`]).
    pub break_avoid: bool,
    /// CSS `display: flow-root` (with `display` [`Display::Block`]): the
    /// box is a block formatting context of its own. No margin of a child
    /// collapses through its top or bottom edge, and its own margins do
    /// not collapse through it when it is empty.
    pub flow_root: bool,
    /// `break-before` and `break-after` of a child of a multi-column box.
    pub break_before: Break,
    pub break_after: Break,
    /// Containment (CSS `contain`, `container-type`), as bits:
    /// [`Style::CONTAIN_WIDTH`], [`Style::CONTAIN_HEIGHT`] and
    /// [`Style::CONTAIN_LAYOUT`]. The other bits are the caller's.
    pub contain: u8,
    /// The size the content of a box with size containment counts as (CSS
    /// `contain-intrinsic-size`), for the axes that are contained. Default: 0, 0
    /// (the box is sized as if it were empty).
    pub contain_size: Size<f32>,
    /// The caller places this absolutely positioned node after the layout
    /// (CSS anchor positioning): like a fixed node, it adds nothing to its
    /// parent's content size, so that size does not depend on where the
    /// caller puts it.
    pub placed_later: bool,
    /// An inline-level box (CSS `inline-block`, `inline-flex`,
    /// `inline-grid`): in a block it sits in a line, so with an `auto`
    /// width it is as wide as its content (fit-content), not as wide as
    /// the block, and auto margins are 0. A flex or grid parent makes it
    /// an item like any other (CSS blockification).
    pub inline_level: bool,
    /// A block-level box whose `auto` width in a block is fit-content,
    /// not the width of the block (an HTML button, whatever its display;
    /// CSS `display: table`, the box of a table with one cell).
    /// A flex or grid parent sizes it as any item.
    pub fit_in_block: bool,
    /// Its absolutely positioned children are placed against its content
    /// box, not its padding box: a widget whose parts stay inside its
    /// padding, as a browser's range input keeps its thumb (a slider).
    pub abs_in_content: bool,
    /// An HTML button whose display is its own (a flex row here): CSS
    /// lays out its content as one block, centred down. An absolute child
    /// with no insets sits where that block's first line starts (its
    /// static position): at this part of the room across that the in-flow
    /// content leaves (0 the left, 0.5 the middle, 1 the right: the
    /// button's `text-align`), and at the top of the centred content.
    /// None: as the only item of a flex row.
    pub line_start: Option<f32>,
    /// CSS `safe` and `unsafe` of `justify-self` (bits 0 and 1:
    /// [`Style::SAFE`], [`Style::UNSAFE`]) and of `align-self` (the same
    /// bits shifted by 2): what an absolutely positioned box larger than
    /// the room between its insets does. 0: the default (it stays in its
    /// containing block when it can).
    pub self_safety: u8,

    // --- Grid ----------------------------------------------------------------
    /// The grid container's properties (used when `display` is `Grid`).
    /// `None` (most nodes): all of them at their defaults, see
    /// [`Style::grid`]. Kept apart so that every other style stays small.
    pub grid: Option<Box<GridTemplate>>,
    /// Placement of this node when it is a grid item (`grid-column`).
    pub grid_column: GridPlacement,
    /// Placement of this node when it is a grid item (`grid-row`).
    pub grid_row: GridPlacement,
    /// Grid item: overrides the parent's `justify_items`.
    pub justify_self: AlignSelf,
    /// CSS `writing-mode`. Set it with the physical values in the other
    /// fields, then call [`Style::orient`].
    pub writing: Writing,
    /// The style the layout works with when this box or its parent is in a
    /// vertical writing mode (made by [`Style::orient`]; `None` for
    /// horizontal boxes in horizontal parents, nearly all of them).
    pub oriented: Option<Box<Oriented>>,
}

/// CSS `writing-mode` as the layout sees it (`sideways-rl` lays out as
/// `vertical-rl`, `sideways-lr` as `vertical-lr`).
///
/// A box in a vertical mode is laid out with its axes turned: the layout
/// works in a frame where x runs along the lines of text (down the
/// screen) and y across them, so flex rows, grid columns and the inline
/// sides follow the text. The rects that come out are turned back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Writing {
    #[default]
    HorizontalTb,
    /// Lines run from top to bottom; the next line is to the left.
    VerticalRl,
    /// Lines run from top to bottom; the next line is to the right.
    VerticalLr,
}

impl Writing {
    /// Lines run from top to bottom.
    pub fn vertical(self) -> bool {
        self != Writing::HorizontalTb
    }

    /// The physical edges as the edges of the turned frame: top is the
    /// side where lines start, left the side where text starts (before
    /// `direction: rtl`).
    pub fn edges<T: Copy>(self, e: Edges<T>) -> Edges<T> {
        match self {
            Writing::HorizontalTb => e,
            Writing::VerticalRl => Edges { top: e.right, right: e.bottom, bottom: e.left, left: e.top },
            Writing::VerticalLr => Edges { top: e.left, right: e.bottom, bottom: e.right, left: e.top },
        }
    }
}

/// The styles of a box in or next to a vertical writing mode, in the
/// frames the layout uses (see [`Writing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Oriented {
    /// The style in the frame of the parent: what the parent reads (size,
    /// margins, insets) and what sizes the box.
    pub outer: Style,
    /// For a box whose writing mode turns the axes against its parent's
    /// (CSS: an orthogonal flow root): its style in its own frame, which
    /// lays out its children. The box starts a formatting context of its
    /// own.
    pub inner: Option<Style>,
    /// The parent is vertical: the rect and the content size the layout
    /// works out are in the turned frame and are turned back before
    /// [`LayoutTree::set_layout`].
    pub placed: bool,
    /// The writing mode of the parent it was made for.
    pub parent: Writing,
}

/// The properties of a grid container ([`Style::grid`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GridTemplate {
    /// Explicit column tracks (`grid-template-columns`), see [`parse_tracks`].
    pub columns: Vec<TrackSize>,
    /// Explicit row tracks (`grid-template-rows`), see [`parse_tracks`].
    pub rows: Vec<TrackSize>,
    /// Size of implicit columns (`grid-auto-columns`).
    pub auto_columns: TrackSize,
    /// Size of implicit rows (`grid-auto-rows`).
    pub auto_rows: TrackSize,
    pub auto_flow: GridAutoFlow,
    /// Default inline-axis alignment of the items in their areas.
    pub justify_items: AlignItems,
    /// Line names, areas, automatic repeats (`None`: none of them).
    pub extra: Option<Box<GridExtra>>,
}

impl GridTemplate {
    pub const DEFAULT: GridTemplate = GridTemplate {
        columns: Vec::new(),
        rows: Vec::new(),
        auto_columns: TrackSize::Auto,
        auto_rows: TrackSize::Auto,
        auto_flow: GridAutoFlow::Row,
        justify_items: AlignItems::Stretch,
        extra: None,
    };
}

impl GridTemplate {
    /// The rarer parts, to change them.
    pub fn extra_mut(&mut self) -> &mut GridExtra {
        self.extra.get_or_insert_default()
    }
}

impl Default for GridTemplate {
    fn default() -> Self {
        GridTemplate::DEFAULT
    }
}

impl Style {
    /// Size containment of the width: the width never comes from the
    /// content. Where the content would give it, the box is as wide as if
    /// its content were [`Style::contain_size`] wide (empty by default).
    /// Two bits, so that two CSS properties can each set one; either counts.
    pub const CONTAIN_WIDTH: u8 = 0x11;
    /// `safe` in [`Style::self_safety`].
    pub const SAFE: u8 = 1;
    /// `unsafe` in [`Style::self_safety`].
    pub const UNSAFE: u8 = 2;
    /// Size containment of the height, like [`Style::CONTAIN_WIDTH`]. With
    /// both, the size of the box does not depend on anything inside it.
    pub const CONTAIN_HEIGHT: u8 = 0x22;
    /// Layout containment: the box is a formatting context of its own (no
    /// margin of a child collapses through its edges), it has no baseline
    /// (the bottom of its box is used), and what sticks out of it is not
    /// part of the content size of the boxes above it.
    pub const CONTAIN_LAYOUT: u8 = 0x04;

    /// The axes (x, y) on which a fixed node has no inset (`left` and
    /// `right`, or `top` and `bottom`, are both `auto`). On such an axis
    /// it sits at its static position, as in CSS: where it would be in
    /// its parent. Its place on that axis is then measured from the
    /// parent's corner, on the other axes from the window's corner.
    pub fn fixed_static(&self) -> (bool, bool) {
        let auto = |d: Dimension| matches!(d, Dimension::Auto);
        (auto(self.inset.left) && auto(self.inset.right), auto(self.inset.top) && auto(self.inset.bottom))
    }

    /// The grid container's properties (the defaults when none is set).
    pub fn grid(&self) -> &GridTemplate {
        static DEFAULT: GridTemplate = GridTemplate::DEFAULT;
        self.grid.as_deref().unwrap_or(&DEFAULT)
    }

    /// The grid container's properties, to change them.
    pub fn grid_mut(&mut self) -> &mut GridTemplate {
        self.grid.get_or_insert_default()
    }
}

/// `break-before` or `break-after` in a multi-column box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Break {
    #[default]
    Auto,
    /// No column break here when the child before can move with the one after.
    Avoid,
    /// A new column starts here.
    Column,
}

/// The multi-column properties of a block container.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Columns {
    /// `column-count`; 0 is `auto`.
    pub count: u16,
    /// `column-width` in px: the smallest width a column should have; 0 is `auto`.
    pub width: f32,
    /// `column-fill: auto`: fill the columns one after the other (to the
    /// height of the box) and do not balance them.
    pub fill_auto: bool,
}

impl Columns {
    /// True when the box lays its children out in columns.
    pub fn any(&self) -> bool {
        self.count > 0 || self.width > 0.0
    }

    /// The number of columns and the width of one, for a content box
    /// `inner` px wide with `gap` px between two columns (as CSS: as many
    /// columns of at least `width` as fit, at most `count`).
    pub fn resolve(&self, inner: f32, gap: f32) -> (usize, f32) {
        let n = if self.width > 0.0 {
            let fit = (((inner + gap) / (self.width + gap)).floor() as usize).max(1);
            if self.count > 0 { fit.min(self.count as usize) } else { fit }
        } else {
            self.count.max(1) as usize
        };
        (n, ((inner - gap * (n - 1) as f32) / n as f32).max(0.0))
    }
}

impl Default for Style {
    fn default() -> Self {
        Style {
            display: Display::Flex,
            position: Position::Relative,
            inset: Edges::all(Dimension::Auto),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::Normal,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            align_content: AlignContent::Stretch,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            size: Size { width: Dimension::Auto, height: Dimension::Auto },
            min_size: Size { width: Dimension::Auto, height: Dimension::Auto },
            max_size: Size { width: Dimension::Auto, height: Dimension::Auto },
            margin: Edges::all(Dimension::Px(0.0)),
            padding: Edges::all(Dimension::Px(0.0)),
            border: Edges::all(0.0),
            gap: Size { width: 0.0, height: 0.0 },
            overflow: Overflow::Visible,
            rtl: false,
            aspect_ratio: None,
            order: 0,
            content_box: false,
            columns: Columns::default(),
            column_span: false,
            break_avoid: false,
            flow_root: false,
            break_before: Break::Auto,
            break_after: Break::Auto,
            contain: 0,
            contain_size: Size { width: 0.0, height: 0.0 },
            placed_later: false,
            inline_level: false,
            fit_in_block: false,
            abs_in_content: false,
            line_start: None,
            self_safety: 0,
            grid: None,
            grid_column: GridPlacement::AUTO,
            grid_row: GridPlacement::AUTO,
            justify_self: AlignSelf::Auto,
            writing: Writing::HorizontalTb,
            oriented: None,
        }
    }
}

impl Style {
    /// Make [`Style::oriented`] from the physical values, for a box whose
    /// parent has writing mode `parent`. Call it after every change of the
    /// style. Horizontal boxes in horizontal parents get none: nothing
    /// changes for them.
    pub fn orient(&mut self, parent: Writing) {
        self.oriented = None;
        let own = self.writing;
        if !own.vertical() && !parent.vertical() {
            return;
        }
        let o = if own.vertical() == parent.vertical() {
            // the same axes: one frame; the margins and insets are the
            // parent's to place (vertical-lr in vertical-rl)
            let mut outer = self.turned(own);
            if parent != own {
                outer.margin = parent.edges(self.margin);
                outer.inset = parent.edges(self.inset);
            }
            Oriented { outer, inner: None, placed: true, parent }
        } else {
            Oriented { outer: self.turned(parent), inner: Some(self.turned(own)), placed: parent.vertical(), parent }
        };
        self.oriented = Some(Box::new(o));
    }

    /// Make [`Style::oriented`] again after a change of the physical
    /// values (an animation, say), for the parent it was made for. Does
    /// nothing for a box that has none.
    pub fn reorient(&mut self) {
        if let Some(o) = &self.oriented {
            let parent = o.parent;
            self.orient(parent);
        }
    }

    /// A copy in the frame of writing mode `w` (no [`Style::oriented`]).
    fn turned(&self, w: Writing) -> Style {
        let mut s = Style { oriented: None, grid: self.grid.clone(), ..*self };
        if !w.vertical() {
            return s;
        }
        let swap = |z: Size<Dimension>| Size { width: z.height, height: z.width };
        (s.size, s.min_size, s.max_size) = (swap(self.size), swap(self.min_size), swap(self.max_size));
        s.aspect_ratio = self.aspect_ratio.map(|r| 1.0 / r);
        (s.margin, s.padding, s.inset, s.border) = (w.edges(self.margin), w.edges(self.padding), w.edges(self.inset), w.edges(self.border));
        s.contain_size = Size { width: self.contain_size.height, height: self.contain_size.width };
        // (the bits of the width and the height trade places)
        let c = self.contain;
        s.contain = c & !(Style::CONTAIN_WIDTH | Style::CONTAIN_HEIGHT) | (c & Style::CONTAIN_WIDTH) << 1 | (c & Style::CONTAIN_HEIGHT) >> 1;
        s
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AvailableSpace {
    Definite(f32),
    MinContent,
    MaxContent,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Layout {
    /// Border box relative to the parent's border-box origin.
    pub rect: Rect,
    /// Size of the content (children's margin boxes + padding, and what
    /// sticks out of children that do not clip), for scrolling.
    pub content_size: Size<f32>,
}

/// A piece of a leaf that a multi-column box broke across columns (see
/// [`LayoutTree::set_fragments`]): the lines from `line` on (up to the
/// next piece) are drawn moved by (`dx`, `dy`) from where they are in the
/// unbroken leaf. The leaf's rect is its first piece; a piece after the
/// first has no padding or border at its top (CSS `box-decoration-break:
/// slice`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fragment {
    /// The first line of the piece (0 is the first line of the leaf).
    pub line: u32,
    pub dx: f32,
    pub dy: f32,
    /// The height of the piece (px).
    pub height: f32,
}

/// The caller's tree. Implemented by rf-core's node store.
pub trait LayoutTree {
    type NodeId: Copy + Eq + std::hash::Hash + std::fmt::Debug;

    fn child_count(&self, node: Self::NodeId) -> usize;
    fn child(&self, node: Self::NodeId, index: usize) -> Self::NodeId;
    /// The parent, for [`LayoutCache::propagate`] (`None` for a root).
    fn parent(&self, node: Self::NodeId) -> Option<Self::NodeId>;
    /// A small number that is unique among the live nodes: the node's place
    /// in the dense tables of the [`LayoutCache`].
    fn index(&self, node: Self::NodeId) -> usize;
    fn style(&self, node: Self::NodeId) -> &Style;

    /// Intrinsic content size of a leaf (text, image, custom widget).
    /// `known` holds dimensions already fixed by the algorithm; `available`
    /// is the space offered. Return `None` when the node has no intrinsic
    /// content of its own (its size then comes from its children).
    fn measure(
        &self,
        node: Self::NodeId,
        known: Size<Option<f32>>,
        available: Size<AvailableSpace>,
    ) -> Option<Size<f32>>;

    /// False when [`LayoutTree::measure`] always returns `None` for this
    /// node (a plain box: no text, image or widget of its own). Its size as
    /// a leaf then comes from its style and the constraints alone: it is
    /// worked out at once, without asking `measure` and without keeping it
    /// in the [`LayoutCache`] (that costs less than the cache entry).
    /// Default: true.
    fn has_content(&self, node: Self::NodeId) -> bool {
        let _ = node;
        true
    }

    /// True when `node` is a container whose children are left out of the
    /// layout for now: `child_count` gives 0 for it, and `measure` gives
    /// the size its content counts as (CSS `content-visibility`). It is
    /// laid out as a leaf, but asked with the constraints a container
    /// gets, not with the simpler ones of a leaf. Its sizes can then be
    /// compared when its children are back or left out again
    /// ([`LayoutCache::mark_content`]): a node that keeps its size ends
    /// the change. Default: false.
    fn left_out(&self, node: Self::NodeId) -> bool {
        let _ = node;
        false
    }

    /// True when `node` makes no box now, though its `display` gives it
    /// one: an empty piece of text (a value that is "", or only spaces that
    /// collapse) is no flex or grid item and no line (CSS makes no box for
    /// white space alone). It is laid out as a node with `display: none`.
    /// Default: false.
    fn no_box(&self, node: Self::NodeId) -> bool {
        let _ = node;
        false
    }

    /// The CSS transform of `node` as a 4x4 matrix (16 numbers, column by
    /// column, as CSS `matrix3d()`), for its border box `rect` in its
    /// parent's coordinates. The layout asks it for each child it places:
    /// a child with a transform counts where it is drawn in the content
    /// size of its parent (CSS scrollable overflow: its border box and what
    /// sticks out of it, through the matrix; the bounds of the corners).
    /// Default: `None` (no transform).
    fn transform(&self, node: Self::NodeId, rect: Rect) -> Option<[f32; 16]> {
        let _ = (node, rect);
        None
    }

    /// True when `node` is a replaced element (an image, an svg, a canvas):
    /// its content has a natural size of its own. An `auto` width does not
    /// fill a block, the insets of an absolute box or a grid area (unless
    /// it is `stretch`): it comes from `measure` (CSS 2 10.3.2), and min
    /// and max sizes keep its ratio (CSS 2 10.4). Default: false.
    fn is_replaced(&self, node: Self::NodeId) -> bool {
        let _ = node;
        false
    }

    /// True when `node` is compressible (CSS Sizing 3, 5.2.2): with a
    /// percentage width or max-width, where the base of the percentage is
    /// not known yet, it adds nothing to the min-content size of its
    /// container, as in browsers. Default: [`LayoutTree::is_replaced`]
    /// (a form control may say so too).
    fn is_compressible(&self, node: Self::NodeId) -> bool {
        self.is_replaced(node)
    }

    /// True when [`LayoutTree::measure`] of this leaf, asked with a known
    /// width that is the width it gave for max-content (with no known
    /// height and the same available height), gives the same height again:
    /// text that keeps its lines when it gets the width of its longest
    /// line, say. The layout then takes the answer it has (a flex item is
    /// measured for its base size and then for its height at that width).
    /// Default: false.
    fn keeps_height_at_max_width(&self, node: Self::NodeId) -> bool {
        let _ = node;
        false
    }
    /// The first baseline of a leaf whose content box is `size`: the
    /// distance from the top of the content box to the baseline of its
    /// first line of text. `None` (the default): it has none, and the
    /// bottom of its border box is used. Asked only for nodes under
    /// `AlignItems::Baseline`.
    fn baseline(&self, _node: Self::NodeId, _size: Size<f32>) -> Option<f32> {
        None
    }

    /// For a leaf made of lines (text): the bottom of each line, from the
    /// top of its content box, when the content box is `width` px wide. A
    /// multi-column box may then break the leaf between two lines and put
    /// the rest in the next column ([`LayoutTree::set_fragments`]).
    /// `None` (the default): the leaf is never broken.
    fn line_bottoms(&self, _node: Self::NodeId, _width: f32) -> Option<Vec<f32>> {
        None
    }

    /// The pieces of a leaf that a multi-column box broke across columns,
    /// after the first one (empty: it is whole). The rect given to
    /// `set_layout` is the first piece. Called for every in-flow child of
    /// a multi-column box each time that box is laid out (so an empty
    /// list clears an old one); the pieces of a node whose parent has no
    /// columns any more are stale and should be ignored. The default does
    /// nothing.
    fn set_fragments(&mut self, _node: Self::NodeId, _fragments: &[Fragment]) {}

    fn set_layout(&mut self, node: Self::NodeId, layout: Layout);
    /// The layout last given to `set_layout` (`None`: never laid out).
    fn layout(&self, node: Self::NodeId) -> Option<Layout>;
}

/// Lay out the subtree under `root` within `available` space. The root's
/// rect is placed at (0, 0).
///
/// Behaviour notes:
/// - Box sizing is **border-box** in every mode: `size`, `min_size`, `max_size` and
///   `flex_basis` include padding and border (as in Yoga / Taffy / React Native),
///   unless the node has [`Style::content_box`]. The aspect ratio is always
///   that of the border box.
/// - `Dimension::MinContent`, `MaxContent` and `FitContent` in `size` take
///   the size from the content (such a box is not stretched or filled); as a
///   `flex_basis` they are the content size (`FitContent` as `MaxContent`).
/// - A baseline ([`AlignItems::Baseline`]) of a container is that of its
///   first item (flex, block) or the bottom of its box (grid, no items).
/// - Root: an `Auto` width fills a `Definite` available width (like a CSS
///   block; not a replaced element, [`LayoutTree::is_replaced`]); an `Auto` height is the content height. A specified size (Px, or
///   Percent of a `Definite` available size) always wins. Root margins and
///   insets are ignored; the root rect is always at (0, 0).
/// - `measure` receives **content-box** `known` sizes and available space
///   (padding and border already removed).
/// - `content_size` is measured from the padding-box origin: the furthest
///   extent of the children's margin boxes plus trailing padding, and of
///   what sticks out of a child with `overflow: visible` (its content, as
///   CSS scrollable overflow). In a box that clips (a scroll container),
///   the trailing padding goes only after the margin boxes of the in-flow
///   children where the layout put them; their border boxes, what sticks
///   out of them, the border boxes of absolute children (not their
///   margins) and children with a transform ([`LayoutTree::transform`],
///   where they are drawn) count with no padding after them, as in
///   Chromium. For leaves it is the padding-box size.
/// - Percentages resolve only against definite sizes: a container size that
///   came from its own content (auto height of a row, flexed size inside an
///   auto-sized container) makes child percentages behave as `Auto`.
/// - Absolutely positioned children with neither inset set on an axis are
///   placed at their static position: the parent's content-box start, or
///   in a flex container where it would put the child as its only item
///   (`justify-content`, `align-self`/`align-items`, as in CSS).
/// - Measurements are cached, so each node is measured a bounded number of
///   times regardless of nesting depth. [`compute_layout_cached`] keeps the
///   cache between calls and lays out only what changed.
/// - The layout mode of a container comes from its `display`; any child can
///   use any mode. A child with no children is a leaf and is sized through
///   `measure`, except a grid, whose explicit tracks give it a size.
/// - Block (`Display::Block`): every child is block-level (inline
///   formatting is not done here: renderfi lays out boxes in text itself).
///   Auto widths fill the parent (a replaced element's does not: it is its
///   natural width, or the width its height and ratio give; min and max
///   keep its ratio, CSS 2 10.4); when nothing fills them
///   (root of a flex item, grid item) they are fit-content. Vertical margins
///   collapse between siblings, through a block's top/bottom edge (no
///   border/padding there; for the bottom also auto height and no min-height)
///   and through empty blocks. Flex, grid, scroll containers and the root
///   do not let child margins through. No floats or clearance.
/// - Grid (`Display::Grid`): see [`TrackSize`], [`GridPlacement`] and
///   [`GridAutoFlow`]. `justify_content: FlexStart` (the default) acts as CSS
///   `normal` and stretches `auto` columns, like `align_content: Stretch`
///   does for rows. Named lines and areas, `auto-fill`/`auto-fit`,
///   `fit-content()` and subgrids ([`GridExtra::subgrid`]) are in; no
///   baseline alignment, no masonry. Absolute children are placed against
///   the grid's padding box, ignoring grid placement.
pub fn compute_layout<T: LayoutTree>(tree: &mut T, root: T::NodeId, available: Size<AvailableSpace>) {
    compute_layout_cached(tree, root, available, &mut LayoutCache::new())
}

/// [`compute_layout`] with a cache that is kept between calls: an
/// incremental layout. It gives exactly the numbers of a full layout, but
/// only visits what changed.
///
/// Before each call, report every node that changed since the last one (its
/// style, what `measure` answers for it, its list of children; new nodes
/// too): first [`LayoutCache::mark`] for each, then
/// [`LayoutCache::propagate`] for each. Then:
/// - nodes that kept their results and get the same constraints again are
///   skipped with their whole subtree: `set_layout` is not called for them
///   and they keep the layout they have;
/// - going up from a changed node stops at a relayout boundary, a node
///   whose size cannot come from its content (see [`LayoutCache`]).
pub fn compute_layout_cached<T: LayoutTree>(
    tree: &mut T,
    root: T::NodeId,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) {
    let viewport = |a: AvailableSpace| match a {
        AvailableSpace::Definite(v) => v,
        _ => 0.0,
    };
    let fixed = Size { width: viewport(available.width), height: viewport(available.height) };
    algo::compute_root(tree, root, available, fixed, cache)
}

/// [`compute_layout_cached`] for a subtree that is laid out on its own
/// (a box in a line of text): `Position::Fixed` nodes below are placed
/// against `fixed`, the space of the window, not against `available`.
pub fn compute_layout_in_window<T: LayoutTree>(
    tree: &mut T,
    root: T::NodeId,
    available: Size<AvailableSpace>,
    fixed: Size<f32>,
    cache: &mut LayoutCache<T::NodeId>,
) {
    algo::compute_root(tree, root, available, fixed, cache)
}

pub use algo::{LayoutCache, LayoutCounters, transformed_bounds};

/// The border-box size `node` wants in `available` space, without laying it
/// out: its CSS size where it has one, else the size of its content.
/// Percentages resolve against definite available sizes. Margins are not
/// included. For a parent that places its children itself (a custom layout).
/// `cache` may hold results of earlier calls for the same, unchanged tree.
pub fn measure_node<T: LayoutTree>(
    tree: &T,
    node: T::NodeId,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) -> Size<f32> {
    algo::measure_node(tree, node, available, cache)
}

/// [`measure_node`] with border-box sizes that are fixed already (`known`)
/// and the percentage base `parent`: the size of an absolutely positioned
/// box that is placed by its caller (CSS anchor positioning), with its
/// `auto` sizes from the content and no larger than `available` allows
/// (when the content can wrap).
pub fn measure_node_known<T: LayoutTree>(
    tree: &T,
    node: T::NodeId,
    known: Size<Option<f32>>,
    parent: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    cache: &mut LayoutCache<T::NodeId>,
) -> Size<f32> {
    algo::measure_known(tree, node, known, parent, available, cache)
}

/// Lay out the subtree under `root` with the root's border box exactly
/// `size` (CSS sizes of the root do not change it), placed at (0, 0).
/// `Position::Fixed` nodes below are placed against `fixed`, the space of
/// the window (as CSS: the viewport, not the box). `parent` is the
/// percentage base for the root's own padding and margins. `cache` as for
/// [`compute_layout_cached`].
pub fn compute_layout_sized<T: LayoutTree>(
    tree: &mut T,
    root: T::NodeId,
    size: Size<f32>,
    parent: Size<Option<f32>>,
    fixed: Size<f32>,
    cache: &mut LayoutCache<T::NodeId>,
) {
    algo::compute_sized(tree, root, size, parent, fixed, cache)
}

pub use parse::{LenReader, parse_areas, parse_placement, parse_track, parse_track_list, parse_track_list_with, parse_track_with, parse_tracks};

/// Most grid tracks per axis that line numbers, spans and `repeat()` can
/// reach, so bad input cannot allocate huge grids.
const MAX_TRACKS: usize = 1000;

mod algo;
mod expr;
mod parse;
pub use expr::{DimExpr, MATH_MAX, MathFn, RoundMode, eval as eval_expr, expr_of, finish as finish_math};
#[cfg(test)]
mod tests;
