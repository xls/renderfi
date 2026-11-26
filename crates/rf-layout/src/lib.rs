//! rf-layout: CSS flexbox layout (a subset of CSS Flexible Box Layout Level 1).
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Flex,
    /// Node and its subtree take no space and get a zero rect.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Relative,
    /// Out of flow, placed by `inset` against the parent's padding box.
    Absolute,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum JustifyContent {
    #[default]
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignSelf {
    #[default]
    Auto,
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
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
    /// width / height
    pub aspect_ratio: Option<f32>,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            display: Display::Flex,
            position: Position::Relative,
            inset: Edges::all(Dimension::Auto),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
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
            aspect_ratio: None,
        }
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
    /// Size of the content (children's margin boxes + padding), for scrolling.
    pub content_size: Size<f32>,
}

/// The caller's tree. Implemented by rf-core's node store.
pub trait LayoutTree {
    type NodeId: Copy + Eq + std::hash::Hash + std::fmt::Debug;

    fn child_count(&self, node: Self::NodeId) -> usize;
    fn child(&self, node: Self::NodeId, index: usize) -> Self::NodeId;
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

    fn set_layout(&mut self, node: Self::NodeId, layout: Layout);
}

/// Lay out the subtree under `root` within `available` space. The root's
/// rect is placed at (0, 0).
///
/// Behaviour notes:
/// - Box sizing is **border-box**: `size`, `min_size`, `max_size` and
///   `flex_basis` include padding and border (as in Yoga / Taffy / React Native).
/// - Root: an `Auto` width fills a `Definite` available width (like a CSS
///   block); an `Auto` height is the content height. A specified size (Px, or
///   Percent of a `Definite` available size) always wins. Root margins and
///   insets are ignored; the root rect is always at (0, 0).
/// - `measure` receives **content-box** `known` sizes and available space
///   (padding and border already removed).
/// - `content_size` is measured from the padding-box origin: the furthest
///   extent of the children's margin boxes plus trailing padding. For leaves it
///   is the padding-box size.
/// - Percentages resolve only against definite sizes: a container size that
///   came from its own content (auto height of a row, flexed size inside an
///   auto-sized container) makes child percentages behave as `Auto`.
/// - Absolutely positioned children with neither inset set on an axis are
///   placed at the parent's content-box start.
/// - Measurements are cached for the duration of one call, so each node is
///   measured a bounded number of times regardless of nesting depth.
pub fn compute_layout<T: LayoutTree>(tree: &mut T, root: T::NodeId, available: Size<AvailableSpace>) {
    algo::compute_root(tree, root, available)
}

mod algo;
#[cfg(test)]
mod tests;
