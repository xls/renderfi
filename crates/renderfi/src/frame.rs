//! Work done once per frame on the owner thread:
//! CSS cascade -> styles -> layout -> text -> display list.
//! Also hit testing, because it walks the same tree in the same order.

use crate::FontSet;
use crate::animate::Animator;
use crate::vectors::{Graphic, VectorStore, fit_rect};
use rf_core::style::{self, ComputedStyle, FontFamily, TextAlign, TextStyle, VerticalAlign};
use rf_core::{Atom, Context, NodeId, TypeId, Value, atoms};
use rf_layout as L;
use rf_markup::{Element, StyleIndex, Vars};
use rf_render::{DisplayList, Fill, GlyphInstance, Rect, Transform, with_opacity};
use rf_text::{FontCollection, FontId, InlineAlign, InlineBox, LayoutOptions, Span, TextLayout};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use rf_util::{FastMap, FastSet};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    pub nodes: usize,
    /// Whole update: cascade + styles + flexbox + text.
    pub layout_micros: u128,
    /// Parts of `layout_micros`.
    pub style_micros: u128,
    pub flex_micros: u128,
    pub text_micros: u128,
    pub display_list_micros: u128,
    pub render_micros: u128,
    pub commands: usize,
    pub glyphs: usize,
    /// False when nothing changed and the previous layout was reused.
    pub relayout: bool,
    /// Nodes that got a new style in the update (the others kept theirs).
    pub styled: usize,
}

/// Layout result of one node.
#[derive(Clone, Debug)]
pub struct NodeLayout {
    pub id: NodeId,
    /// Border box in viewport coordinates (scrolling not applied).
    pub rect: Rect,
    /// Content box (inside border and padding), viewport coordinates.
    pub content: Rect,
    /// Size of the children's area, for scrolling.
    pub content_size: (f32, f32),
    pub style: ComputedStyle,
    /// Laid-out text of text nodes; positions are relative to `content`.
    pub text: Option<Arc<TextLayout>>,
    /// The `cursor` property (inherited).
    pub cursor: Atom,
    /// `pointer-events: none`, `disabled` or `inert` (inherited down the tree).
    pub ignores_pointer: bool,
    /// `inert` here or above: no pointer, no keys, no focus, not in the
    /// accessibility tree.
    pub inert: bool,
    /// `modal`: the node is a focus scope (see `Ui::modal_scope`).
    pub modal: bool,
    /// The image of an `svg` node.
    pub image: Option<Graphic>,
    /// CSS `icon` of an `svg` node: shown in place of its `src`.
    pub(crate) icon: Option<Arc<str>>,
    /// The look of the scroll bar of a scroll container.
    pub(crate) bar: ScrollBar,
    /// An empty `input` showing its placeholder.
    pub placeholder: bool,
    /// Text fields (`input`, `textarea`): the text by paragraph, for
    /// editing and painting. A textarea has only this, not `text`.
    pub field: Option<Arc<rf_text::TextBlock>>,
    /// Rich text: (end byte, span node) per piece, for per-span colors.
    pub spans: Vec<(usize, NodeId)>,
    /// This node is a span inside a text node: it has no box of its own.
    pub is_span: bool,
    /// A transition or animation is changing the `transform` in this frame.
    pub transform_animating: bool,
    /// The node has a place in the layout. False for a node that only has
    /// a style so far (`FrameState::layout` does not show it).
    pub(crate) placed: bool,
    /// The boxes that flow in this node's text, in the order of `text.inlines`.
    pub(crate) inlines: Vec<NodeId>,
    /// A clip around the node and what is inside it, from its border box's
    /// top left corner: a native widget placed it with
    /// `Children::place_clipped` (an empty one: the widget did not place
    /// it). Paint and hit tests stop at its edges; a node cut away whole
    /// is not in the accessibility tree.
    pub clip: Option<Rect>,
    /// A native widget placed the node with `Children::place_with`: the
    /// transform and opacity it is drawn with (placing.rs).
    pub(crate) placing: Option<Box<crate::native::Placing>>,
    /// For a native widget that places its children: how they are drawn
    /// together (`native::ChildSpace`).
    pub(crate) child_space: Option<Box<crate::native::ChildSpace>>,
}

/// How a CSS `transform` places a node and its children.
pub(crate) enum Placement {
    /// Only moved: the new offset, used like a scroll offset. Boxes still
    /// snap to the pixel grid.
    Offset((f32, f32)),
    /// Turned or scaled: drawn and hit through this matrix.
    Matrix(Transform),
    /// A 3D transform (see space3d.rs): drawn and hit through this 4x4
    /// matrix. `flatten`: false for a child that stays in the 3D space of
    /// its `preserve-3d` parent.
    Space { matrix: rf_render::Matrix3d, flatten: bool, backface_hidden: bool },
}

/// What the display list does when it leaves a node (bits).
const POP_CLIP: u8 = 1;
const POP_TRANSFORM: u8 = 2;
/// Close the node's recording and add its layer (see layers.rs).
const POP_LAYER: u8 = 4;
/// Pop the rounded clip of a `clip-path: inset()` or `circle()`.
const POP_SHAPE: u8 = 8;

/// A layer node whose subtree is being recorded (see layers.rs).
struct OpenChunk {
    /// The list the layer goes into.
    parent: DisplayList,
    /// The node's corner in the coordinates of `parent`.
    at: (f32, f32),
    /// See `Chunk::phase`.
    phase: (f32, f32),
    /// The opacity of the layer.
    opacity: f32,
}
/// The clip a native widget gave a child it placed (`NodeLayout::clip`).
const POP_OWN_CLIP: u8 = 16;

/// What the display list needs to draw a text field being edited.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditView {
    pub node: NodeId,
    pub caret: usize,
    pub anchor: usize,
    /// Byte length of an IME composition shown at the caret (0 = none).
    pub preedit: usize,
    /// The caret is at the end of a wrapped line, not at the start of the next.
    pub upstream: bool,
}

/// What styling needs besides the tree.
pub(crate) struct StyleInputs<'a> {
    pub index: Option<&'a StyleIndex>,
    /// Interaction state bits per node (`rf_markup::state`).
    pub states: &'a HashMap<NodeId, u32>,
    /// Active language table.
    pub language: Option<&'a HashMap<String, String>>,
    pub vectors: &'a VectorStore,
    pub images: &'a HashMap<String, Arc<rf_render::Image>>,
    /// Seconds, for transitions and animations.
    pub now: f64,
    /// `@keyframes` by name.
    pub keyframes: &'a HashMap<String, rf_markup::Keyframes>,
    pub ime: Ime<'a>,
    /// Native widgets (native.rs); None when the UI has none.
    pub native: Option<&'a RefCell<crate::native::NativeStore>>,
    /// The focused node (native widgets ask for it).
    pub focused: Option<NodeId>,
}

#[derive(Default)]
pub(crate) struct FrameState {
    /// Style and place of every node, by node index. Kept between updates:
    /// an update only touches the nodes that changed.
    layouts: Vec<Option<NodeLayout>>,
    /// Each node's box relative to its parent, as rf-layout wrote it.
    local: RefCell<Local>,
    /// rf-layout's results, kept so the next layout only visits what changed.
    cache: L::LayoutCache<NodeId>,
    /// The boxes inside text nodes as they were last laid out.
    inline: FastMap<NodeId, InlineChild>,
    /// Text nodes with boxes inside.
    boxed: FastSet<NodeId>,
    /// Native widgets that place their children themselves.
    placing: FastSet<NodeId>,
    /// Caches for layouts on the side (see `Adapter::side`), emptied in
    /// every update but kept for their memory.
    scratch: RefCell<Vec<L::LayoutCache<NodeId>>>,
    /// The root the kept state belongs to.
    root: Option<NodeId>,
    /// Nodes to lay out again though nothing in the tree says so (a native
    /// widget wants another size).
    layout_dirty: Vec<NodeId>,
    /// Per node index: the update (`epoch`) that last styled the node.
    styled_at: Vec<u32>,
    epoch: u32,
    /// The cascade's result per node, for restyles that selectors cannot see.
    sheets: Vec<Option<Sheet>>,
    /// How many nodes got another box in the last layout (for tests).
    pub(crate) last_changed: usize,
    /// Which `@media` rules held in the last update (`StyleIndex::media_state`).
    media: u64,
    /// How many nodes are under the root (the ones with a style).
    count: usize,
    /// The nodes with `modal`, in tree order (see `Ui::modal_scope`).
    pub(crate) modals: Vec<NodeId>,
    /// The same nodes, kept between updates.
    modal_set: FastSet<NodeId>,
    layout_key: (u64, u32, u32),
    paint_key: (u64, u64, u64),
    display_list: DisplayList,
    /// Paint this node's subtree instead of the root's (see `subtree_list`).
    paint_root: Option<NodeId>,
    pub(crate) stats: FrameStats,
    force: bool,
    /// Bumped by scrolling and other paint-only changes.
    visual_version: u64,
    /// Counts the display lists built. With `content_at` and `content_all`
    /// it tells which kept layer pictures still hold (layers.rs).
    paint_clock: u64,
    /// By node index: the picture of the node's subtree changed after the
    /// paint with this number minus one. See `touch`.
    content_at: Vec<u64>,
    /// The same for every node at once (scrolling, a caret, new pixels).
    content_all: u64,
    /// The kept pictures of layer nodes.
    chunks: FastMap<NodeId, crate::layers::Chunk>,
    /// Numbers the recordings (`Chunk::version`).
    chunk_versions: u64,
    /// Some node was `transform-style: preserve-3d` (it stays set): a
    /// transformed node then looks at its parent (space3d.rs).
    pub(crate) spaces: bool,
    warnings: Vec<String>,
    warned: HashSet<String>,
    /// `svg` and `image` nodes laid out without their image: (node, src,
    /// is svg). The Ui takes them after each update (assets/mod.rs).
    pub(crate) missing: Vec<(NodeId, String, bool)>,
    animator: Animator,
    /// Transforms the app changes from code in frame after frame.
    code_moves: crate::animate::CodeMoves,
    /// A transition is running: the next update must restyle.
    animating: bool,
    /// Every style may have changed (stylesheets): restyle all nodes.
    restyle: bool,
    /// `Context::paint_version` when styles were last computed.
    styled_paint: u64,
    /// Nodes whose own state changed (hover, focus...): restyle them and
    /// their subtrees only.
    style_dirty: FastSet<NodeId>,
    /// CSS variables in effect at each node (by node index), for reuse.
    vars: Vec<Option<Arc<Vars>>>,
    /// CSS text -> typed value, per node type and property. The same few
    /// declarations repeat on many nodes and every frame; parse them once.
    converted: FastMap<(TypeId, Atom), FastMap<String, Option<Value>>>,
    /// CSS property name -> atom (None: unknown property).
    names: FastMap<String, Option<Atom>>,
    text_cache: RefCell<TextCache>,
    /// Containers of sandboxed documents (sandbox.rs): they always clip,
    /// and may show a badge. Empty in apps without such documents.
    contained: HashMap<NodeId, Option<Badge>>,
    pub(crate) fields: crate::textfield::FieldCache,
    /// Debug overlay: outline and label of one node.
    pub(crate) debug: Option<DebugOverlay>,
    /// The inspector's highlight (`Ui::set_highlight`): drawn the same way.
    pub(crate) highlight: Option<DebugOverlay>,
    /// Shapes a tool draws over the frame (`Ui::set_marks`), and the fonts
    /// for their labels.
    pub(crate) marks: Vec<Mark>,
    pub(crate) marks_fonts: Option<(FontSet, FontCollection)>,
    /// Device pixels per logical pixel, for snapping box edges when painting.
    pub(crate) pixel_scale: f32,
    /// The screen's color stripes (`None`: unknown or none) and the text
    /// contrast (`None`: the default): see `text_render`.
    pub(crate) subpixel_order: Option<rf_render::SubpixelOrder>,
    pub(crate) text_contrast: Option<f32>,
}

/// The local layouts and what the running layout changed in them.
#[derive(Default)]
struct Local {
    rects: Vec<Option<L::Layout>>,
    /// Nodes that got another layout: (node, its size changed too).
    changed: Vec<(NodeId, bool)>,
    /// Nodes laid out on the side: in a box in text (`lay_inline`), or as
    /// the child of a widget that places its children (`place_children`).
    side: Vec<NodeId>,
    /// Widgets that place their children, but could not when last asked
    /// (they are in a hidden subtree): the children have no boxes. They
    /// are asked again in every layout.
    unplaced: FastSet<NodeId>,
    /// The clips the widgets that placed children gave them in this
    /// layout, from each child's own top left corner (None: no clip),
    /// and how each child is drawn (`Children::place_with`).
    clips: Vec<(NodeId, Option<Rect>, Option<crate::native::Placing>)>,
    /// The `ChildSpace` each placing widget set in this layout.
    spaces: Vec<(NodeId, crate::native::ChildSpace)>,
    /// Nodes in this layout pass that hold a changed node inside a widget
    /// that places its children (the child itself too). A placed child not
    /// in it, at the size it had, keeps its layout and only moves.
    dirty: FastSet<NodeId>,
    /// The content size each placing widget had when it last placed.
    placer_sizes: FastMap<NodeId, (f32, f32)>,
    /// Nodes inside a child that its widget did not place (a hidden slide
    /// of a carousel): they have empty boxes and ask for no images.
    hidden: FastSet<NodeId>,
}

impl Local {
    /// Change the layout of `node` and note what changed.
    fn edit(&mut self, node: NodeId, f: impl FnOnce(&mut L::Layout)) {
        let Some(Some(l)) = self.rects.get_mut(node.index().unwrap()) else { return };
        let old = *l;
        f(l);
        if *l != old {
            self.changed.push((node, resized(Some(old), *l)));
        }
    }
}

/// Did the size of a box (or of its content) change, not just its place?
fn resized(old: Option<L::Layout>, new: L::Layout) -> bool {
    old.is_none_or(|o| (o.rect.width, o.rect.height, o.content_size) != (new.rect.width, new.rect.height, new.content_size))
}

/// What the stylesheets give one node: the cascade's values, converted.
/// Valid while the node matches the same rules under the same variables.
struct Sheet {
    values: Arc<[(Atom, Value)]>,
    /// The parent's variables the values were made with.
    parent_vars: Arc<Vars>,
    /// The node's own variables.
    vars: Arc<Vars>,
}

/// What a node hands down to its children when styles are computed.
#[derive(Clone)]
struct Inherited {
    text: TextStyle,
    vars: Arc<Vars>,
    cursor: Atom,
    /// Ignores the pointer.
    ignores: bool,
    inert: bool,
}

/// What one style pass shares between its nodes.
struct StylePass<'a, 'i> {
    inputs: &'a StyleInputs<'i>,
    type_names: Vec<Arc<str>>,
    atom_names: Vec<Arc<str>>,
    types: TextTypes,
    viewport: (f32, f32),
    root: NodeId,
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    /// Nodes whose state (hover, focus...) changed.
    states: FastSet<NodeId>,
    /// Scratch for the cascade.
    decls: Vec<(&'a str, Cow<'a, str>)>,
    warnings: Vec<String>,
    /// The styled nodes with the style each had before (None: a new node).
    restyled: Vec<(NodeId, Option<ComputedStyle>)>,
    any_running: bool,
}

/// What placing a node needs besides the frame's own state.
#[derive(Clone, Copy)]
struct PlaceEnv<'a> {
    ctx: &'a Context,
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    inputs: &'a StyleInputs<'a>,
    types: TextTypes,
    svg_type: Option<TypeId>,
}

/// How deep `node` is under `root` (0 for the root itself). None: it is
/// not in the root's tree.
fn depth_under(ctx: &Context, root: NodeId, node: NodeId) -> Option<u32> {
    let mut depth = 0;
    let mut n = ctx.node(node)?;
    while let Some(p) = n.parent {
        n = ctx.node(p)?;
        depth += 1;
    }
    (n.id == root).then_some(depth)
}

/// `nodes` in the order of the tree (a parent, then what is under it, then
/// the next sibling).
fn tree_order(ctx: &Context, nodes: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
    // the place of each node among its siblings, from the root down
    let path = |n: NodeId| {
        let mut path: Vec<usize> = Vec::new();
        let mut node = n;
        while let Some(p) = ctx.node(node).and_then(|n| n.parent) {
            path.push(ctx.node(p).map_or(0, |p| p.children.iter().position(|&c| c == node).unwrap_or(0)));
            node = p;
        }
        path.reverse();
        path
    };
    let mut list: Vec<(Vec<usize>, NodeId)> = nodes.map(|n| (path(n), n)).collect();
    list.sort_unstable();
    list.into_iter().map(|e| e.1).collect()
}

/// `nodes` sorted so that parents come before their children.
fn by_depth(ctx: &Context, nodes: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
    let depth = |n: NodeId| std::iter::successors(Some(n), |&n| ctx.node(n).and_then(|n| n.parent)).count();
    let mut list: Vec<(usize, NodeId)> = nodes.map(|n| (depth(n), n)).collect();
    list.sort_unstable();
    list.into_iter().map(|e| e.1).collect()
}

/// True if a layout made for style `old` is still right for `new`.
/// `whole_text`: any text property counts (native widgets may use them all).
fn same_layout(old: &ComputedStyle, new: &ComputedStyle, whole_text: bool) -> bool {
    let (a, b) = (&new.text, &old.text);
    new.layout == old.layout
        && a.font_size == b.font_size
        && a.weight == b.weight
        && a.italic == b.italic
        && a.family == b.family
        && a.line_height == b.line_height
        && a.letter_spacing == b.letter_spacing
        && a.align == b.align
        && a.rtl == b.rtl
        && a.bidi == b.bidi
        && a.nowrap == b.nowrap
        && new.vertical_align == old.vertical_align
        && (!whole_text || a == b)
}

/// Round a box's edges to the device pixel grid (painting only; layout keeps
/// exact values). Sharp edges instead of edges blurred over two pixels.
fn snap(r: Rect, scale: f32) -> Rect {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let (x0, y0) = ((r.x * s).round() / s, (r.y * s).round() / s);
    let (x1, y1) = (((r.x + r.width) * s).round() / s, ((r.y + r.height) * s).round() / s);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

#[derive(Clone, Default)]
/// The label of a sandboxed document's frame, shaped once.
pub(crate) struct Badge {
    glyphs: Vec<GlyphInstance>,
    size: (f32, f32),
}

pub(crate) struct DebugOverlay {
    pub node: Option<NodeId>,
    pub font_set: Option<FontSet>,
    pub fonts: Option<FontCollection>,
    /// How to draw it (`None`: an outline and a label).
    pub look: Option<Highlight>,
}

/// What [`crate::Ui::set_highlight`] draws over a node, like the highlight
/// of a browser's inspector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Highlight {
    pub node: NodeId,
    /// Fill the margin, border, padding and content areas in four colors.
    /// False: one outline around the border box.
    pub box_model: bool,
    /// A label with the type, id, classes and size.
    pub label: bool,
    /// For a flex or grid container: outline its items and tint the room
    /// between them (gaps and free space).
    pub layout: bool,
}

impl Highlight {
    /// The full highlight: box model, label and layout overlay.
    pub fn new(node: NodeId) -> Highlight {
        Highlight { node, box_model: true, label: true, layout: true }
    }
}

/// A shape that a tool draws over the frame ([`crate::Ui::set_marks`]):
/// the handles, guides and drop marks of the layout editor. Colors are
/// `0xAARRGGBB`; places are window points in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Fill { rect: Rect, color: u32, radius: f32 },
    Outline { rect: Rect, color: u32, width: f32 },
    /// A short text on a dark plate, its top left corner at `x`, `y`.
    Label { x: f32, y: f32, text: String },
}

/// The boxes of a node on screen (after scrolling and transforms), in
/// logical pixels: see [`crate::Ui::box_model`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxModel {
    pub margin: Rect,
    pub border: Rect,
    pub padding: Rect,
    pub content: Rect,
    /// The widths as top, right, bottom, left. An `auto` margin counts as 0.
    pub margin_widths: [f32; 4],
    pub border_widths: [f32; 4],
    pub padding_widths: [f32; 4],
}

/// The area of `outer` that is not in `inner`, as up to four rectangles.
fn ring(outer: Rect, inner: Rect) -> [Rect; 4] {
    let (ox1, oy1, ix1, iy1) = (outer.x + outer.width, outer.y + outer.height, inner.x + inner.width, inner.y + inner.height);
    [
        Rect::new(outer.x, outer.y, outer.width, (inner.y - outer.y).max(0.0)),
        Rect::new(outer.x, iy1, outer.width, (oy1 - iy1).max(0.0)),
        Rect::new(outer.x, inner.y, (inner.x - outer.x).max(0.0), inner.height),
        Rect::new(ix1, inner.y, (ox1 - ix1).max(0.0), inner.height),
    ]
}

/// The box of a node without decorations: its background and border.
#[inline]
fn plain_box(dl: &mut DisplayList, ps: &rf_core::style::PaintStyle, r: Rect, op: f32) {
    let fill = if ps.gradient_to >> 24 != 0 {
        Fill::VerticalGradient(with_opacity(ps.background, op), with_opacity(ps.gradient_to, op))
    } else {
        Fill::Solid(with_opacity(ps.background, op))
    };
    let border = with_opacity(ps.border_color, op);
    // Under an opaque border, end the background in the middle of
    // the border: else its soft (antialiased) edge shows through
    // the border's soft edge as a light rim around round shapes.
    let inset = if ps.border_width > 0.0 && border >> 24 == 0xFF { ps.border_width * 0.5 } else { 0.0 };
    let bg = Rect::new(r.x + inset, r.y + inset, r.width - 2.0 * inset, r.height - 2.0 * inset);
    dl.rect(bg, (ps.border_radius - inset).max(0.0), fill);
    dl.border(r, ps.border_radius, ps.border_width, border);
}

/// The font of a text style. Plain sans and mono text (nearly all text)
/// is answered right here; other faces and families are looked up once and
/// then remembered by the font collection.
#[inline]
pub(crate) fn font_for(fonts: &FontCollection, set: &FontSet, t: &TextStyle) -> FontId {
    match (t.family, t.weight, t.italic) {
        (FontFamily::SANS, 400, false) => set.sans,
        (FontFamily::SANS, 700, false) => set.sans_bold,
        (FontFamily::MONO, 400, false) => set.mono,
        _ => styled_font(fonts, set, t),
    }
}

fn styled_font(fonts: &FontCollection, set: &FontSet, t: &TextStyle) -> FontId {
    let bold = t.bold();
    // a weight that is not normal or bold: the nearest face of the family
    // (the CSS rule), from the set's regular or bold face
    let weighted = !matches!(t.weight, 400 | 700);
    match t.family {
        FontFamily::MONO if weighted => fonts.styled_weight(if bold && set.mono_bold != set.mono { set.mono_bold } else { set.mono }, t.weight, t.italic),
        FontFamily::MONO => {
            // a face the app put in the set, else one found or made from the regular face
            let face = match (bold, t.italic) {
                (true, true) => set.mono_bold_italic,
                (true, false) => set.mono_bold,
                _ => set.mono_italic,
            };
            if face != set.mono { face } else { fonts.styled(set.mono, bold, t.italic) }
        }
        FontFamily::SANS if weighted => fonts.styled_weight(if bold { set.sans_bold } else { set.sans }, t.weight, t.italic),
        FontFamily::SANS => fonts.styled(if bold { set.sans_bold } else { set.sans }, false, t.italic),
        // found when the node's style was computed (`remember_family`)
        FontFamily(list) => fonts.family(list.0, t.weight, t.italic, || None).unwrap_or(set.sans),
    }
}

/// Find the font of a `font-family` that is not one of the built-in two,
/// so that `font_for` knows it.
fn remember_family(ctx: &Context, fonts: &FontCollection, set: &FontSet, t: &TextStyle) {
    let FontFamily(list) = t.family;
    if t.family != FontFamily::SANS && t.family != FontFamily::MONO {
        fonts.family(list.0, t.weight, t.italic, || Some((ctx.atom_name(list)?.to_string(), set.sans, set.mono)));
    }
}

/// One piece of a text node's content: plain text, or one rich-text span.
pub(crate) struct Piece<'a> {
    pub text: Cow<'a, str>,
    pub style: TextStyle,
    /// The node it comes from (the text node itself, or a span child).
    pub node: NodeId,
}

/// What a text node shows.
struct Pieces<'a> {
    list: Vec<Piece<'a>>,
    /// An empty `input` showing its placeholder text.
    placeholder: bool,
    /// Children that flow in the text as boxes: (byte offset in the text, node).
    inlines: Vec<(usize, NodeId)>,
}

/// A child of a text node, laid out as a box that flows in the text.
#[derive(Clone, Copy)]
struct InlineChild {
    /// Its margin box and its place on the line (`offset` is set per use).
    bx: InlineBox,
    /// Left and top margin: where the border box starts in the margin box.
    margin: (f32, f32),
    /// Width of the border box when it has all the room it wants.
    natural: f32,
    /// Width limit of the layout that is in `Adapter::out` now.
    limit: Option<f32>,
}

/// The boxes of a text node for rf-text: each child's box at its offset.
fn boxes_at(inlines: &[(usize, NodeId)], get: impl Fn(NodeId) -> Option<InlineBox>) -> Vec<InlineBox> {
    inlines.iter().filter_map(|&(offset, c)| Some(InlineBox { offset, ..get(c)? })).collect()
}

/// A length in pixels (auto and percentages count as 0).
fn px(d: L::Dimension) -> f32 {
    if let L::Dimension::Px(v) = d { v } else { 0.0 }
}

/// The content box of a border box: inside border and padding.
fn content_box(rect: Rect, s: &L::Style) -> Rect {
    let (b, p) = (s.border, s.padding);
    Rect::new(
        rect.x + b.left + px(p.left),
        rect.y + b.top + px(p.top),
        (rect.width - b.left - b.right - px(p.left) - px(p.right)).max(0.0),
        (rect.height - b.top - b.bottom - px(p.top) - px(p.bottom)).max(0.0),
    )
}

/// The widths a paragraph is laid out for: `wrap` (None: one line) and
/// `align`, the width one-line text is aligned in (None: its own width).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Widths {
    pub wrap: Option<f32>,
    pub align: Option<f32>,
}

impl Widths {
    fn wrap(wrap: Option<f32>) -> Widths {
        Widths { wrap, align: None }
    }
}

/// Widths of a text node whose content box is `width` wide: inputs and
/// `nowrap` text are one line (`nowrap` text still aligned in its box);
/// other text (textareas too) wraps to its box.
fn final_widths(ctx: &Context, node: NodeId, types: TextTypes, text: &TextStyle, width: f32) -> Widths {
    if types.one_line(ctx, node) {
        // (right-to-left text starts at the right edge of the field)
        Widths { wrap: None, align: needs_width(text).then_some(width) }
    } else if text.nowrap {
        Widths { wrap: None, align: Some(width) }
    } else {
        Widths::wrap(Some(width + 0.5))
    }
}

/// Lay out pieces and boxes. `para` (the text node's style) gives the alignment.
pub(crate) fn text_layout(fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths) -> TextLayout {
    let spans: Vec<Span> = pieces
        .iter()
        .map(|p| Span {
            text: &p.text,
            style: rf_text::TextStyle {
                font: font_for(fonts, set, &p.style),
                size: p.style.font_size,
                line_height: p.style.line_height,
                letter_spacing: p.style.letter_spacing,
                color: p.style.color,
            },
        })
        .collect();
    let align = match para.align {
        TextAlign::Start => rf_text::TextAlign::Start,
        TextAlign::Center => rf_text::TextAlign::Center,
        TextAlign::End => rf_text::TextAlign::End,
        TextAlign::Left => rf_text::TextAlign::Left,
        TextAlign::Right => rf_text::TextAlign::Right,
    };
    let (direction, bidi_override) = text_direction(para);
    rf_text::layout_inline(fonts, &spans, boxes, &LayoutOptions { max_width: w.wrap, align, align_width: w.align, direction, bidi_override })
}

/// Whether one-line text of this style depends on the width it is aligned
/// in: not when it starts at the left.
fn needs_width(para: &TextStyle) -> bool {
    !matches!(para.align, TextAlign::Start | TextAlign::Left) || para.rtl || para.bidi == rf_core::style::UnicodeBidi::Plaintext
}

/// The paragraph direction of a text node and whether it overrides the
/// direction of its characters (CSS `direction` and `unicode-bidi`).
fn text_direction(para: &TextStyle) -> (rf_text::Direction, bool) {
    use rf_core::style::UnicodeBidi;
    match (para.bidi, para.rtl) {
        (UnicodeBidi::Plaintext, _) => (rf_text::Direction::Auto, false),
        (bidi, true) => (rf_text::Direction::Rtl, bidi == UnicodeBidi::Override),
        (bidi, false) => (rf_text::Direction::Ltr, bidi == UnicodeBidi::Override),
    }
}

/// Text layouts by content: the pieces' text and styles, the sizes of the
/// boxes in the text, the alignment and the wrap width. Text that did not
/// change is never laid out again, and nothing needs invalidating (a change
/// makes a different key).
#[derive(Default)]
pub(crate) struct TextCache {
    map: FastMap<u64, Vec<CachedText>>,
    entries: usize,
    /// The key being built (kept to reuse its allocation).
    key: Vec<u8>,
}

/// A text cache entry: its full key and the layout.
type CachedText = (Box<[u8]>, Arc<TextLayout>);

impl TextCache {
    fn layout(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths) -> Arc<TextLayout> {
        use std::hash::Hasher as _;
        // Start-aligned text does not depend on the width it is aligned
        // in: measuring and the final layout of `nowrap` text share one entry.
        let w = if needs_width(para) { w } else { Widths { align: None, ..w } };
        // The full key as bytes (numbers as raw bytes: no formatting, as
        // this runs for every text node in every layout); its hash finds
        // the bucket. Each piece has a fixed-size header with its length,
        // so text and numbers cannot be mistaken for each other.
        let mut sig = std::mem::take(&mut self.key);
        sig.clear();
        sig.push(para.align as u8);
        sig.push(para.rtl as u8 | (para.bidi as u8) << 1);
        sig.extend_from_slice(&w.wrap.map_or(u32::MAX, f32::to_bits).to_le_bytes());
        sig.extend_from_slice(&w.align.map_or(u32::MAX, f32::to_bits).to_le_bytes());
        for p in pieces {
            let st = &p.style;
            sig.extend_from_slice(&font_for(fonts, set, st).0.to_le_bytes());
            sig.extend_from_slice(&st.font_size.to_bits().to_le_bytes());
            sig.extend_from_slice(&st.line_height.to_bits().to_le_bytes());
            sig.extend_from_slice(&st.letter_spacing.to_bits().to_le_bytes());
            sig.extend_from_slice(&(p.text.len() as u32).to_le_bytes());
            sig.extend_from_slice(p.text.as_bytes());
        }
        // boxes after a marker no piece header can hold (a font id of u32::MAX)
        sig.extend_from_slice(&u32::MAX.to_le_bytes());
        for b in boxes {
            let (kind, up) = match b.align {
                InlineAlign::Baseline(up) => (0u8, up),
                InlineAlign::Top => (1, 0.0),
                InlineAlign::Bottom => (2, 0.0),
            };
            sig.extend_from_slice(&(b.offset as u64).to_le_bytes());
            sig.extend_from_slice(&b.width.to_bits().to_le_bytes());
            sig.extend_from_slice(&b.height.to_bits().to_le_bytes());
            sig.push(kind);
            sig.extend_from_slice(&up.to_bits().to_le_bytes());
        }
        let mut h = rf_util::FastHasher::default();
        h.write(&sig);
        let bucket = self.map.entry(h.finish()).or_default();
        if let Some((_, tl)) = bucket.iter().find(|(k, _)| **k == *sig) {
            let tl = tl.clone();
            self.key = sig;
            return tl;
        }
        let tl = Arc::new(text_layout(fonts, set, pieces, boxes, para, w));
        bucket.push((sig.as_slice().into(), tl.clone()));
        self.key = sig;
        self.entries += 1;
        if self.entries > 8192 {
            // simple bound: start over (the visible text is laid out again once)
            self.map.clear();
            self.entries = 0;
        }
        tl
    }
}

// Hook for native widgets (native.rs): plain text through the same cache.
impl TextCache {
    pub(crate) fn plain(&mut self, fonts: &FontCollection, set: &FontSet, text: &str, style: &TextStyle, wrap: Option<f32>) -> Arc<TextLayout> {
        let piece = [Piece { text: Cow::Borrowed(text), style: *style, node: NodeId::NULL }];
        self.layout(fonts, set, &piece, &[], style, Widths::wrap(wrap))
    }
}

/// Types the text code needs to know.
#[derive(Clone, Copy)]
struct TextTypes {
    text: Option<TypeId>,
    input: Option<TypeId>,
    textarea: Option<TypeId>,
    span: Option<TypeId>,
    svg: Option<TypeId>,
}

impl TextTypes {
    fn of(ctx: &Context) -> TextTypes {
        let r = ctx.registry();
        TextTypes { text: r.find(atoms::TEXT), input: r.find(atoms::INPUT), textarea: r.find(atoms::TEXTAREA), span: r.find(atoms::SPAN), svg: r.find(atoms::SVG) }
    }

    /// A one-line text field (an `input` that is not a textarea).
    fn one_line(&self, ctx: &Context, node: NodeId) -> bool {
        is_kind(ctx, node, self.input) && !is_kind(ctx, node, self.textarea)
    }
}

/// An IME composition shown inside a text field: (field, caret byte, text).
pub(crate) type Ime<'a> = Option<(NodeId, usize, &'a str)>;

/// What a text node shows: its span children if it has any (rich text), else
/// its own text (or an input's placeholder). Its other children are boxes
/// that flow in the text, each where it stands among the spans (after the
/// node's own text when there are no spans). Text fields have no boxes.
fn pieces<'a>(
    ctx: &'a Context,
    node: NodeId,
    ime: Ime<'_>,
    language: Option<&'a HashMap<String, String>>,
    types: TextTypes,
    styles: &dyn Fn(NodeId) -> Option<TextStyle>,
) -> Pieces<'a> {
    let children = ctx.node(node).map(|n| n.children.as_slice()).unwrap_or(&[]);
    let is_span = |c: NodeId| is_kind(ctx, c, types.span);
    let rich = children.iter().any(|&c| is_span(c));
    let boxes = !children.is_empty() && !is_kind(ctx, node, types.input);
    let mut out = Pieces { list: Vec::new(), placeholder: false, inlines: Vec::new() };
    if !rich {
        let own = styles(node).unwrap_or(TextStyle::ROOT);
        let (mut text, mut placeholder) = shown_text(ctx, node, language, types.input);
        let hidden = !placeholder && is_password(ctx, node);
        if hidden {
            text = Cow::Owned(mask_text(&text));
        }
        // a password field shows no composition (input methods are off there,
        // as in browsers); a textarea shows it in its own layout (textfield.rs)
        if let Some((_, caret, pre)) = ime.filter(|i| i.0 == node && !i.2.is_empty() && !hidden && !is_kind(ctx, node, types.textarea)) {
            // the composition sits at the caret until the IME commits it
            let base = if placeholder { "" } else { &text };
            let at = caret.min(base.len());
            text = Cow::Owned(format!("{}{pre}{}", &base[..at], &base[at..]));
            placeholder = false;
        }
        out.placeholder = placeholder;
        out.list = vec![Piece { text, style: own, node }];
    }
    if rich || boxes {
        let mut at = out.list.first().map_or(0, |p| p.text.len());
        for &c in children {
            if !is_span(c) {
                if boxes {
                    out.inlines.push((at, c));
                }
            } else if let Some(style) = styles(c) {
                let text = resolve_text(ctx, c, language);
                at += text.len();
                out.list.push(Piece { text, style, node: c });
            }
        }
    }
    out
}

/// The text a text node shows: the translation of `text-key` if there is one,
/// else `text`. `{name}` placeholders are filled from `text-args` (see `locale::fill`).
pub(crate) fn resolve_text<'a>(ctx: &'a Context, node: NodeId, language: Option<&'a HashMap<String, String>>) -> Cow<'a, str> {
    let Some(n) = ctx.node(node) else { return Cow::Borrowed("") };
    let plain = n.get_set(atoms::TEXT).and_then(Value::as_str).unwrap_or("");
    let key = n.get_set(atoms::TEXT_KEY).and_then(Value::as_str).unwrap_or("");
    let template = match (key.is_empty(), language) {
        (false, Some(table)) => table.get(key).map(|s| s.as_str()).unwrap_or(plain),
        _ => plain,
    };
    let args = n.get_set(atoms::TEXT_ARGS).and_then(Value::as_str).unwrap_or("");
    if args.is_empty() || !template.contains('{') {
        return Cow::Borrowed(template);
    }
    // `{n:number:2}` writes the value the language's way; plain `{n}` needs no locale
    let locale = match language {
        Some(table) if template.contains(':') => crate::locale::Locale::from_table(table),
        _ => crate::locale::Locale::ENGLISH,
    };
    crate::locale::fill(template, args, &locale)
}

/// The dot a `password` field shows for every character.
pub(crate) const MASK: char = '\u{2022}';

/// A text field with `password` set: it shows dots.
pub(crate) fn is_password(ctx: &Context, node: NodeId) -> bool {
    ctx.node(node).and_then(|n| n.get_set(atoms::PASSWORD)) == Some(&Value::Bool(true))
}

/// One dot per character of `text`.
pub(crate) fn mask_text(text: &str) -> String {
    let n = text.chars().count();
    let mut out = String::with_capacity(n * MASK.len_utf8());
    out.extend(std::iter::repeat_n(MASK, n));
    out
}

/// A byte offset in `text` as a byte offset in its dots.
pub(crate) fn mask_offset(text: &str, i: usize) -> usize {
    text[..i.min(text.len())].chars().count() * MASK.len_utf8()
}

/// A byte offset in the dots of `text` as a byte offset in `text`.
pub(crate) fn unmask_offset(text: &str, i: usize) -> usize {
    text.char_indices().nth(i / MASK.len_utf8()).map_or(text.len(), |(b, _)| b)
}

/// Text to lay out for a text or input node, and whether it is a placeholder.
fn shown_text<'a>(ctx: &'a Context, node: NodeId, language: Option<&'a HashMap<String, String>>, input_type: Option<TypeId>) -> (Cow<'a, str>, bool) {
    let t = resolve_text(ctx, node, language);
    if t.is_empty() && is_kind(ctx, node, input_type) {
        let n = ctx.node(node);
        let get = |p| n.and_then(|n| n.get_set(p)).and_then(Value::as_str).filter(|s| !s.is_empty());
        // placeholder-key (translated), else placeholder
        let shown = get(atoms::PLACEHOLDER_KEY).and_then(|k| language.and_then(|t| t.get(k)).map(|s| s.as_str())).or_else(|| get(atoms::PLACEHOLDER));
        if let Some(p) = shown {
            return (Cow::Owned(p.to_string()), true);
        }
    }
    (t, false)
}

/// Type names by type id, for selector matching.
pub(crate) fn type_names(ctx: &Context) -> Vec<Arc<str>> {
    std::iter::once(Arc::<str>::from(""))
        .chain(ctx.registry().ids().map(|t| ctx.registry().get(t).and_then(|i| ctx.atom_name(i.name)).unwrap_or_else(|| Arc::from(""))))
        .collect()
}

/// Of the nodes whose `bits` states changed, the ones some style rule can
/// react to (see `StyleIndex::reacts_to_state`). The others need no restyle.
pub(crate) fn state_sensitive(ctx: &Context, index: &rf_markup::StyleIndex, states: &HashMap<NodeId, u32>, nodes: &[NodeId], bits: u32) -> Vec<NodeId> {
    let (type_names, atom_names) = (type_names(ctx), ctx.atom_names());
    nodes
        .iter()
        .copied()
        .filter(|&id| ctx.node(id).is_some())
        .filter(|&id| index.reacts_to_state(El { ctx, id, type_names: &type_names, atom_names: &atom_names, states }, bits))
        .collect()
}

/// Adapts a node to `rf_markup::Element` for selector matching.
#[derive(Clone, Copy)]
pub(crate) struct El<'a> {
    pub ctx: &'a Context,
    pub id: NodeId,
    pub type_names: &'a [Arc<str>],
    pub atom_names: &'a [Arc<str>],
    pub states: &'a HashMap<NodeId, u32>,
}

impl<'a> El<'a> {
    fn node(&self) -> &'a rf_core::Node {
        self.ctx.node(self.id).expect("live node")
    }
}

impl Element for El<'_> {
    fn tag(&self) -> &str {
        self.type_names.get(self.node().ty.0 as usize).map(|s| &**s).unwrap_or("")
    }
    fn id(&self) -> Option<&str> {
        self.node().get_set(atoms::ID).and_then(Value::as_str)
    }
    fn has_class(&self, class: &str) -> bool {
        self.node()
            .get_set(atoms::CLASS)
            .and_then(Value::as_str)
            .is_some_and(|c| c.split_whitespace().any(|x| x == class))
    }
    /// Strings, keywords and booleans can be matched; other kinds cannot.
    fn attr(&self, name: &str) -> Option<&str> {
        let a = self.ctx.lookup_atom(name)?;
        match self.node().get_set(a)? {
            Value::String(s) => Some(s),
            Value::Atom(x) => self.atom_names.get(x.0 as usize).map(|s| &**s),
            Value::Bool(true) => Some("true"),
            Value::Bool(false) => None,
            _ => Some(""),
        }
    }
    fn parent(&self) -> Option<Self> {
        self.node().parent.map(|p| El { id: p, ..*self })
    }
    fn sibling_position(&self) -> (usize, usize) {
        match self.node().parent.and_then(|p| self.ctx.node(p)) {
            Some(p) => (p.children.iter().position(|&c| c == self.id).unwrap_or(0), p.children.len()),
            None => (0, 1),
        }
    }
    fn host(&self) -> Option<Self> {
        let h = self.node().host;
        (!h.is_null() && self.ctx.node(h).is_some()).then_some(El { id: h, ..*self })
    }
    /// A component type's id: the scope of its instances' insides. The
    /// container of a sandboxed document has the document's scope.
    fn type_scope(&self) -> u32 {
        let ty = self.node().ty;
        if self.ctx.registry().get(ty).is_some_and(|t| t.component) { ty.0 } else { self.ctx.document_scope(self.id).map_or(0, |s| s.0) }
    }
    fn scope(&self) -> u32 {
        let h = self.node().host;
        if h.is_null() {
            return 0;
        }
        match self.ctx.document_scope(h) {
            // the container of a sandboxed document: the document's scope
            Some((scope, _)) => scope,
            // The host is a component: its inside is a scope of its own. Any
            // other host is a widget that made the node as a part
            // (`slider::part(thumb)`): such parts stay in the scope of the page.
            None => self.ctx.node(h).map_or(0, |n| if self.ctx.registry().get(n.ty).is_some_and(|t| t.component) { n.ty.0 } else { 0 }),
        }
    }
    /// Inside a sandboxed document that lets the app's styles in.
    fn outer_rules(&self) -> bool {
        let h = self.node().host;
        !h.is_null() && self.ctx.document_scope(h).is_some_and(|s| s.1)
    }
    fn state(&self) -> u32 {
        let mut s = self.states.get(&self.id).copied().unwrap_or(0);
        if self.node().get_set(atoms::DISABLED) == Some(&Value::Bool(true)) {
            s |= rf_markup::state::DISABLED;
        }
        if self.node().get_set(atoms::CHECKED) == Some(&Value::Bool(true)) {
            s |= rf_markup::state::CHECKED;
        }
        if let Some(Value::Atom(v)) = self.node().get_set(atoms::VALIDITY) {
            use rf_markup::state::{INVALID, USER_INVALID, VALID};
            s |= match *v {
                atoms::VALID => VALID,
                atoms::INVALID => INVALID,
                atoms::USER_INVALID => INVALID | USER_INVALID,
                _ => 0,
            };
        }
        s
    }
}

struct Adapter<'a> {
    ctx: &'a Context,
    /// The nodes' styles (their places are not read: layout makes them).
    styles: &'a [Option<NodeLayout>],
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    types: TextTypes,
    svg_type: Option<TypeId>,
    language: Option<&'a HashMap<String, String>>,
    ime: Ime<'a>,
    vectors: &'a VectorStore,
    images: &'a HashMap<String, Arc<rf_render::Image>>,
    /// Results. In a `RefCell` because measuring a text node lays out the
    /// boxes inside it, each as a small layout of its own.
    out: &'a RefCell<Local>,
    /// The boxes inside text nodes laid out in this update.
    inline: RefCell<FastMap<NodeId, InlineChild>>,
    /// How many layouts on the side are running (they nest).
    nested: std::cell::Cell<u32>,
    /// Caches for layouts on the side, see `Adapter::side`.
    scratch: &'a RefCell<Vec<L::LayoutCache<NodeId>>>,
    text_cache: &'a RefCell<TextCache>,
    /// Native widgets (native.rs) measure themselves.
    native: Option<crate::native::LayoutHook<'a>>,
}

impl<'a> Adapter<'a> {
    /// `styles`, `vars`, `text_cache` and `scale` are the frame's; `out`
    /// takes the layout.
    #[allow(clippy::too_many_arguments)]
    fn new(
        ctx: &'a Context,
        styles: &'a [Option<NodeLayout>],
        vars: &'a [Option<Arc<Vars>>],
        text_cache: &'a RefCell<TextCache>,
        scale: f32,
        fonts: &'a FontCollection,
        font_set: Option<FontSet>,
        inputs: &'a StyleInputs<'a>,
        types: TextTypes,
        out: &'a RefCell<Local>,
        scratch: &'a RefCell<Vec<L::LayoutCache<NodeId>>>,
    ) -> Adapter<'a> {
        Adapter {
            ctx,
            styles,
            fonts,
            font_set,
            types,
            svg_type: ctx.registry().find(atoms::SVG),
            language: inputs.language,
            ime: inputs.ime,
            vectors: inputs.vectors,
            images: inputs.images,
            out,
            inline: RefCell::default(),
            nested: Default::default(),
            scratch,
            text_cache,
            native: inputs.native.map(|store| crate::native::LayoutHook::new(store, vars, scale, inputs.now, inputs.focused)),
        }
    }

    /// Run a layout on the side: of a part of the tree that the main layout
    /// sees as one leaf (a box in text, the child of a widget that places
    /// its children). `f` gets a cache that only such layouts use: measured
    /// sizes are shared between them during one update (the tree does not
    /// change meanwhile), layouts are not. What is written is noted, so the
    /// frame's own cache can forget those nodes.
    fn side<R>(&self, f: impl FnOnce(&mut L::LayoutCache<NodeId>) -> R) -> R {
        // taken out while it is used: layouts on the side nest
        let mut cache = self.scratch.borrow_mut().pop().unwrap_or_default();
        self.nested.set(self.nested.get() + 1);
        let r = f(&mut cache);
        self.nested.set(self.nested.get() - 1);
        cache.keep_measured();
        self.scratch.borrow_mut().push(cache);
        r
    }

    fn computed(&self, node: NodeId) -> Option<&'a ComputedStyle> {
        self.styles.get(node.index()?)?.as_ref().filter(|l| l.id == node).map(|l| &l.style)
    }

    /// The CSS `icon` of an svg node.
    fn computed_icon(&self, node: NodeId) -> Option<&'a str> {
        self.styles.get(node.index()?)?.as_ref().filter(|l| l.id == node)?.icon.as_deref()
    }

    fn rect(&self, node: NodeId) -> Option<L::Rect> {
        Some(self.out.borrow().rects.get(node.index()?)?.as_ref()?.rect)
    }

    fn pieces(&self, node: NodeId) -> Pieces<'a> {
        pieces(self.ctx, node, self.ime, self.language, self.types, &|n| self.computed(n).map(|c| c.text))
    }

    /// The text of `node` laid out for a wrap width, with its boxes.
    fn paragraph(&self, set: &FontSet, p: &Pieces, text: &TextStyle, w: Widths) -> Arc<TextLayout> {
        let boxes = boxes_at(&p.inlines, |c| Some(self.inline_child(c, w.wrap, text.font_size).bx));
        self.text_cache.borrow_mut().layout(self.fonts, set, &p.list, &boxes, text, w)
    }

    /// The text of a text node as it is in its laid-out box: the top of its
    /// content box (from the top of its border box) and the layout. This
    /// also gives the boxes in the text their final layout.
    fn final_text(&self, node: NodeId) -> Option<(f32, Arc<TextLayout>)> {
        let (set, cs, r) = (self.font_set?, self.computed(node)?, self.rect(node)?);
        let content = content_box(Rect::new(r.x, r.y, r.width, r.height), &cs.layout);
        let w = final_widths(self.ctx, node, self.types, &cs.text, content.width);
        Some((content.y - r.y, self.paragraph(&set, &self.pieces(node), &cs.text, w)))
    }

    /// A child of a text node as a box in the text: laid out on its own, as
    /// wide as it wants but at most `room` (the wrap width). `em` is the
    /// text node's font size. Laid out once per frame unless the room changes.
    fn inline_child(&self, child: NodeId, room: Option<f32>, em: f32) -> InlineChild {
        let cached = self.inline.borrow().get(&child).copied();
        let c = cached.unwrap_or_else(|| self.lay_inline(child, None, None, em));
        let margins = c.bx.width - self.rect(child).map_or(0.0, |r| r.width);
        // whole pixels (this also drops the half pixel of slack in the final wrap width)
        let limit = room.map(|r| (r.floor() - margins).max(0.0)).filter(|&r| c.natural > r + 0.01);
        if c.limit == limit { c } else { self.lay_inline(child, limit, Some(c.natural), em) }
    }

    fn lay_inline(&self, child: NodeId, limit: Option<f32>, natural: Option<f32>, em: f32) -> InlineChild {
        let width = limit.map_or(L::AvailableSpace::MaxContent, L::AvailableSpace::Definite);
        let mut tree = self;
        self.side(|cache| L::compute_layout_cached(&mut tree, child, L::Size { width, height: L::AvailableSpace::MaxContent }, cache));
        let r = self.rect(child).unwrap_or_default();
        let (m, align) = match self.computed(child) {
            Some(cs) if cs.layout.display != L::Display::None => (cs.layout.margin, cs.vertical_align),
            _ => (L::Edges::all(L::Dimension::Auto), VerticalAlign::Baseline),
        };
        let (w, h) = (r.width + px(m.left) + px(m.right), r.height + px(m.top) + px(m.bottom));
        let align = match align {
            VerticalAlign::Top => InlineAlign::Top,
            VerticalAlign::Bottom => InlineAlign::Bottom,
            // CSS: the middle of the box is half an x-height above the baseline
            VerticalAlign::Middle => InlineAlign::Baseline(h * 0.5 + em * 0.27),
            // the first text line in the box, else the bottom of the box
            VerticalAlign::Baseline => InlineAlign::Baseline(self.first_baseline(child).map_or(h, |b| px(m.top) + b)),
        };
        let bx = InlineBox { offset: 0, width: w, height: h, align };
        let c = InlineChild { bx, margin: (px(m.left), px(m.top)), natural: natural.unwrap_or(r.width), limit };
        self.inline.borrow_mut().insert(child, c);
        c
    }

    /// Baseline of the first text line inside a laid-out node, measured
    /// from the top of its border box.
    fn first_baseline(&self, node: NodeId) -> Option<f32> {
        let s = &self.computed(node)?.layout;
        if s.display == L::Display::None || s.position == L::Position::Absolute {
            return None;
        }
        if is_kind(self.ctx, node, self.types.text) {
            let (top, text) = self.final_text(node)?;
            return Some(top + text.lines.first()?.baseline);
        }
        if let Some(native) = self.native {
            // a native widget may name its baseline (a formula)
            if let Some(b) = native.store.borrow().baseline(node) {
                let r = self.rect(node)?;
                return Some(content_box(Rect::new(r.x, r.y, r.width, r.height), s).y - r.y + b);
            }
            // a widget that places its children does so later: no boxes to look at yet
            if native.places(node) {
                return None;
            }
        }
        self.ctx.node(node)?.children.iter().find_map(|&c| {
            let b = self.first_baseline(c)?;
            Some(self.rect(c)?.y + b)
        })
    }
}

// Native widgets that place their children (native.rs).
impl Adapter<'_> {
    fn text_env(&self) -> crate::native::TextEnv<'_> {
        crate::native::TextEnv { fonts: self.fonts, set: self.font_set, cache: self.text_cache }
    }

    fn set(&self, node: NodeId, layout: L::Layout) {
        let mut tree = self;
        L::LayoutTree::set_layout(&mut tree, node, layout);
    }

    /// Give `node` and everything under it an empty box.
    fn hide(&self, node: NodeId) {
        self.set(node, L::Layout::default());
        self.out.borrow_mut().hidden.insert(node);
        // (if it is a box in text: its layout is not the one last made for the text)
        self.inline.borrow_mut().remove(&node);
        for &c in self.ctx.node(node).map_or(&[][..], |n| &n.children) {
            self.hide(c);
        }
    }

    /// Everything under `node` loses its box (the node keeps its own).
    fn drop_boxes(&self, node: NodeId) {
        let mut out = self.out.borrow_mut();
        let mut stack: Vec<NodeId> = self.ctx.node(node).map_or(Vec::new(), |n| n.children.clone());
        while let Some(n) = stack.pop() {
            if let Some(l) = out.rects.get_mut(n.index().unwrap()).filter(|l| l.is_some()) {
                *l = None;
                out.side.push(n);
                self.inline.borrow_mut().remove(&n);
                stack.extend(self.ctx.node(n).map_or(&[][..], |n| &n.children));
            }
        }
        // the node is looked at again, and with it what is under it
        out.changed.push((node, true));
        out.unplaced.insert(node);
    }

    /// The node has its box: if its widget places the children, ask it
    /// where they go and lay out what is inside each of them.
    fn place_children(&self, node: NodeId) {
        let Some(hook) = self.native.filter(|n| n.places(node)) else { return };
        let (Some(cs), Some(r)) = (self.computed(node), self.rect(node)) else { return };
        // inside a hidden subtree: nothing to place (the children have no boxes)
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.computed(n).is_some_and(|c| c.layout.display == L::Display::None) {
                return self.drop_boxes(node);
            }
            cur = self.ctx.node(n).and_then(|n| n.parent);
        }
        // the content box, from the corner of the border box
        let content = content_box(Rect::new(0.0, 0.0, r.width, r.height), &cs.layout);
        let size = crate::native::Size::new(content.width, content.height);
        let Some((rects, space)) = hook.layout(self.ctx, node, Some(cs), self.text_env(), self, size) else { return self.drop_boxes(node) };
        if let Some(space) = space {
            self.out.borrow_mut().spaces.push((node, space));
        }
        self.out.borrow_mut().unplaced.remove(&node);
        // the same room as before: children that did not change only move
        let same_room = self.out.borrow_mut().placer_sizes.insert(node, (content.width, content.height)) == Some((content.width, content.height));
        let (mut right, mut bottom) = (0.0f32, 0.0f32);
        let children = self.ctx.node(node).map_or(&[][..], |n| &n.children);
        for (&child, placed) in children.iter().zip(rects) {
            let shown = self.computed(child).is_some_and(|c| c.layout.display != L::Display::None);
            let Some((rc, clip, placing)) = placed.filter(|(rc, ..)| shown && rc.x.is_finite() && rc.y.is_finite()) else {
                self.side(|_| self.hide(child));
                // nothing of it shows: not for hit tests, not for screen readers
                self.out.borrow_mut().clips.push((child, Some(Rect::new(0.0, 0.0, 0.0, 0.0)), None));
                continue;
            };
            // it was hidden and shows now: it and what is inside it are
            // laid out and built again (images are asked for)
            let was_hidden = self.out.borrow().hidden.contains(&child);
            if was_hidden {
                let mut stack = vec![child];
                while let Some(n) = stack.pop() {
                    let mut out = self.out.borrow_mut();
                    out.hidden.remove(&n);
                    out.changed.push((n, true));
                    stack.extend(self.ctx.node(n).map_or(&[][..], |n| &n.children));
                }
            }
            // the clip from the child's own corner: it moves with the child
            let clip = clip.map(|c| Rect::new(c.x - rc.x, c.y - rc.y, c.width.max(0.0), c.height.max(0.0)));
            self.out.borrow_mut().clips.push((child, clip, placing));
            let kept = !was_hidden && same_room && {
                let out = self.out.borrow();
                let had = out.rects.get(child.index().unwrap()).copied().flatten();
                !out.dirty.contains(&child) && had.is_some_and(|l| l.rect.width == rc.width && l.rect.height == rc.height)
            };
            if !kept {
                let mut tree = self;
                let parent = L::Size { width: Some(content.width), height: Some(content.height) };
                self.side(|cache| L::compute_layout_sized(&mut tree, child, L::Size { width: rc.width, height: rc.height }, parent, cache));
            }
            self.out.borrow_mut().edit(child, |l| {
                l.rect.x = content.x + rc.x;
                l.rect.y = content.y + rc.y;
                right = right.max(rc.x + l.rect.width);
                bottom = bottom.max(rc.y + l.rect.height);
            });
        }
        // what a scroll container scrolls over: from the padding box to
        // the furthest child, plus the padding after it
        let (b, p) = (cs.layout.border, cs.layout.padding);
        self.out.borrow_mut().edit(node, |l| l.content_size = L::Size { width: content.x - b.left + right + px(p.right), height: content.y - b.top + bottom + px(p.bottom) });
    }
}

impl Adapter<'_> {
    /// Ask each of `placers` (widgets that place their children, parents
    /// first) where its children go. A text node with boxes under such a
    /// widget gets its size only now: its boxes are laid out again.
    /// Returns those text nodes (`boxed`: all text nodes with boxes).
    fn place_all(&self, placers: &[NodeId], boxed: &FastSet<NodeId>) -> Vec<NodeId> {
        let mut texts = Vec::new();
        for &w in placers {
            self.place_children(w);
            let under = by_depth(self.ctx, boxed.iter().copied().filter(|&t| is_under(self.ctx, t, w)));
            under.iter().for_each(|&t| drop(self.final_text(t)));
            texts.extend(under);
        }
        texts
    }
}

impl crate::native::ChildSizer for Adapter<'_> {
    fn child_size(&self, child: NodeId, available: crate::native::Size) -> crate::native::Size {
        if self.computed(child).is_none() {
            return crate::native::Size::default();
        }
        let room = |v: f32| match v {
            v if v.is_infinite() => L::AvailableSpace::MaxContent,
            v if v > 0.0 => L::AvailableSpace::Definite(v),
            _ => L::AvailableSpace::MinContent,
        };
        let s = self.side(|cache| L::measure_node(&self, child, L::Size { width: room(available.width), height: room(available.height) }, cache));
        crate::native::Size::new(s.width, s.height)
    }
}

/// Is `node` somewhere below `ancestor`?
fn is_under(ctx: &Context, node: NodeId, ancestor: NodeId) -> bool {
    let mut cur = ctx.node(node).and_then(|n| n.parent);
    while let Some(p) = cur {
        if p == ancestor {
            return true;
        }
        cur = ctx.node(p).and_then(|n| n.parent);
    }
    false
}

/// True if `node` is of type `ty` or derives from it.
fn is_kind(ctx: &Context, node: NodeId, ty: Option<TypeId>) -> bool {
    match (ctx.node(node), ty) {
        (Some(n), Some(t)) => ctx.registry().is_a(n.ty, t),
        _ => false,
    }
}

/// Why an `svg` or `image` node has no graphic.
pub(crate) enum NoImage {
    /// A broken inline SVG.
    Bad(String),
    /// No image of that name (yet): the asset loader may fetch it
    /// (assets/mod.rs). `placeholder` is the graphic to show meanwhile.
    Missing { src: String, svg: bool, placeholder: Option<Graphic> },
}

/// The graphic of an `svg` or `image` node (None for other nodes; Err for a bad `src`).
/// How the scroll bar of a scroll container looks. A skin sets it with
/// the variables `--scrollbar-color`, `--scrollbar-size` (the thickness
/// of the thumb; 0 hides it) and `--scrollbar-radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollBar {
    color: u32,
    size: f32,
    radius: f32,
}

impl ScrollBar {
    const DEFAULT: ScrollBar = ScrollBar { color: 0x66FF_FFFF, size: 5.0, radius: 2.5 };

    /// From the variables at a scroll container.
    fn read(vars: &Vars) -> ScrollBar {
        let d = ScrollBar::DEFAULT;
        let px = |name: &str, d: f32| vars.get(name).and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map_or(d, |v| v.max(0.0));
        let size = px("--scrollbar-size", d.size);
        ScrollBar { color: vars.get("--scrollbar-color").and_then(|v| rf_core::value::parse_color(v.trim())).unwrap_or(d.color), size, radius: px("--scrollbar-radius", size / 2.0) }
    }
}

/// The graphic a CSS `icon` value names: `none` and "" are no icon,
/// `url(a.svg)` is the file `a.svg`, anything else (a registered name or
/// inline SVG) is used as it is.
fn icon_source(value: &str) -> Option<Arc<str>> {
    let v = value.trim();
    let v = v.strip_prefix("url(").and_then(|u| u.strip_suffix(')')).map_or(v, str::trim);
    let v = v.strip_prefix(['"', '\'']).and_then(|u| u.strip_suffix(['"', '\''])).unwrap_or(v);
    (!v.is_empty() && v != "none").then(|| Arc::from(v))
}

/// `icon`: the CSS `icon` of an svg node, which wins over its `src`.
fn image_of(ctx: &Context, node: NodeId, icon: Option<&str>, svg_type: Option<TypeId>, vectors: &VectorStore, images: &HashMap<String, Arc<rf_render::Image>>) -> Option<Result<Graphic, NoImage>> {
    let get = |prop| ctx.node(node)?.get_set(prop).and_then(Value::as_str);
    let svg = is_kind(ctx, node, svg_type);
    let found = if svg {
        let src = icon.or_else(|| get(atoms::SRC))?;
        match vectors.get(src) {
            Ok(v) => return Some(Ok(Graphic::Vector(v))),
            Err(e) if src.trim_start().starts_with('<') => return Some(Err(NoImage::Bad(e))),
            Err(_) => src,
        }
    } else if is_kind(ctx, node, ctx.registry().find(atoms::IMAGE)) {
        let src = get(atoms::SRC)?;
        match images.get(src) {
            Some(p) => return Some(Ok(Graphic::Pixels(p.clone()))),
            None => src,
        }
    } else {
        return None;
    };
    let placeholder = get(atoms::PLACEHOLDER).and_then(|name| match svg {
        true => vectors.get(name).ok().map(Graphic::Vector),
        false => images.get(name).cloned().map(Graphic::Pixels),
    });
    Some(Err(NoImage::Missing { src: found.to_string(), svg, placeholder }))
}

impl L::LayoutTree for &Adapter<'_> {
    type NodeId = NodeId;

    fn child_count(&self, node: NodeId) -> usize {
        // text nodes are leaves: their span children are part of the text
        if is_kind(self.ctx, node, self.types.text) {
            return 0;
        }
        // so is a native widget that places its children itself
        if let Some(n) = &self.native
            && n.places(node)
        {
            return 0;
        }
        self.ctx.node(node).map_or(0, |n| n.children.len())
    }
    fn child(&self, node: NodeId, index: usize) -> NodeId {
        self.ctx.node(node).unwrap().children[index]
    }
    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.ctx.node(node)?.parent
    }
    fn index(&self, node: NodeId) -> usize {
        node.index().unwrap()
    }
    fn style(&self, node: NodeId) -> &L::Style {
        &self.styles[node.index().unwrap()].as_ref().unwrap().style.layout
    }
    fn measure(&self, node: NodeId, known: L::Size<Option<f32>>, available: L::Size<L::AvailableSpace>) -> Option<L::Size<f32>> {
        if let Some(Ok(img) | Err(NoImage::Missing { placeholder: Some(img), .. })) = image_of(self.ctx, node, self.computed_icon(node), self.svg_type, self.vectors, self.images) {
            let (w, h) = img.size_for(known.width, known.height);
            return Some(L::Size { width: w, height: h });
        }
        // native widgets (native.rs) measure themselves; results are cached
        if let Some(n) = &self.native
            && let Some(size) = n.measure(self.ctx, node, self.computed(node), self.text_env(), *self, known, available)
        {
            return Some(size);
        }
        if !is_kind(self.ctx, node, self.types.text) {
            return None;
        }
        let set = self.font_set?;
        let ts = &self.computed(node)?.text;
        if is_kind(self.ctx, node, self.types.textarea) {
            // a textarea does not grow with its text (it scrolls): 10 em by 3 lines
            let (w, h) = ((ts.font_size * 10.0).ceil(), (ts.font_size * ts.line_height * 3.0).ceil());
            return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
        }
        let p = self.pieces(node);
        let one_line = self.types.one_line(self.ctx, node) || ts.nowrap;
        let max_width = match (known.width, available.width) {
            _ if one_line => None,
            (Some(w), _) => Some(w),
            (None, L::AvailableSpace::Definite(w)) => Some(w),
            (None, L::AvailableSpace::MaxContent) => None,
            (None, L::AvailableSpace::MinContent) => {
                // min-content: the widest word or box
                let w = p
                    .list
                    .iter()
                    .flat_map(|p| p.text.split_whitespace().map(move |word| (word, p)))
                    .map(|(word, p)| {
                        let one = [Piece { text: Cow::Borrowed(word), style: p.style, node: p.node }];
                        self.text_cache.borrow_mut().layout(self.fonts, &set, &one, &[], ts, Widths::default()).width
                    })
                    .chain(p.inlines.iter().map(|&(_, c)| self.inline_child(c, None, ts.font_size).bx.width))
                    .fold(0.0f32, f32::max);
                let h = self.paragraph(&set, &p, ts, Widths::wrap(Some(w.max(1.0)))).height;
                return Some(L::Size { width: known.width.unwrap_or(w.ceil()), height: known.height.unwrap_or(h.ceil()) });
            }
        };
        let tl = self.paragraph(&set, &p, ts, Widths::wrap(max_width));
        // round up so rounding never forces an extra line break
        let (w, h) = (tl.width.ceil(), tl.height.ceil());
        Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) })
    }
    fn set_layout(&mut self, node: NodeId, layout: L::Layout) {
        let i = node.index().unwrap();
        let mut out = self.out.borrow_mut();
        if out.rects.len() <= i {
            out.rects.resize(i + 1, None);
        }
        let old = out.rects[i].replace(layout);
        if self.nested.get() > 0 {
            out.side.push(node);
        }
        if old != Some(layout) {
            out.changed.push((node, resized(old, layout)));
        }
    }
    fn layout(&self, node: NodeId) -> Option<L::Layout> {
        *self.out.borrow().rects.get(node.index()?)?
    }
}

impl FrameState {
    /// Force a full restyle and relayout on the next update.
    pub fn invalidate(&mut self) {
        self.force = true;
        // types may have changed (hot reload): parse CSS values again
        self.converted.clear();
    }

    /// Recompute all styles on the next update. Layout is redone only if a
    /// layout-relevant style changed (hover colors do not relayout).
    pub fn invalidate_style(&mut self) {
        self.restyle = true;
    }

    /// Recompute the styles of these nodes and their subtrees only.
    pub fn invalidate_style_of(&mut self, nodes: &[NodeId]) {
        self.style_dirty.extend(nodes.iter().copied());
    }

    // ---- hooks for native widgets (native.rs) ----

    /// Lay `node` out again on the next update (a native widget's wanted
    /// size changed): only that node, up to the next relayout boundary.
    pub(crate) fn invalidate_layout_of(&mut self, node: NodeId) {
        self.layout_dirty.push(node);
    }

    pub(crate) fn text_cache(&self) -> &RefCell<TextCache> {
        &self.text_cache
    }

    /// The CSS variables in effect at `node`.
    pub(crate) fn vars_of(&self, node: NodeId) -> Option<&Arc<Vars>> {
        self.vars.get(node.index()?)?.as_ref()
    }

    /// The layout of a placed node, to change how it is drawn (placing.rs).
    pub(crate) fn layout_mut(&mut self, id: NodeId) -> Option<&mut NodeLayout> {
        self.layouts.get_mut(id.index()?)?.as_mut().filter(|l| l.id == id && l.placed)
    }

    /// Children of `node` are drawn in other places (placing.rs): a new
    /// display list. The kept pictures of `node` and of the layers above
    /// it hold the old places; the children's own pictures stay.
    pub(crate) fn children_moved(&mut self, ctx: &Context, node: NodeId) {
        self.visual_version += 1;
        self.touch(ctx, node, true);
    }

    /// Force a new display list (for paint-only changes such as scrolling).
    pub fn invalidate_paint(&mut self) {
        self.visual_version += 1;
        // what changed is not known: no kept layer picture holds
        self.content_all = self.paint_clock + 1;
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    pub(crate) fn warn(&mut self, w: String) {
        // (content from outside can make any number of different warnings:
        // neither list grows without end)
        if self.warned.len() >= 4096 {
            self.warned.clear();
        }
        if self.warned.insert(w.clone()) {
            if self.warnings.len() >= 4096 {
                self.warnings.drain(..2048);
            }
            self.warnings.push(w);
        }
    }

    pub fn layout(&self, node: NodeId) -> Option<&NodeLayout> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node && l.placed)
    }

    /// The CSS custom property `name` (with its `--`) in effect at `node`
    /// after the last update.
    pub fn css_var(&self, node: NodeId, name: &str) -> Option<&str> {
        self.layout(node)?;
        self.vars.get(node.index()?)?.as_ref()?.get(name).map(|v| v.as_str())
    }

    /// What the stylesheets give `prop` of `node` (the cascade's winning
    /// value, in the property's kind), as of the last update.
    pub fn sheet_value(&self, node: NodeId, prop: Atom) -> Option<&Value> {
        let sheet = self.sheets.get(node.index()?)?.as_ref()?;
        self.layout(node)?;
        sheet.values.iter().find(|(a, _)| *a == prop).map(|(_, v)| v)
    }

    /// Drop everything kept from earlier updates: the next one starts over.
    fn forget(&mut self) {
        self.layouts.clear();
        *self.local.get_mut() = Local::default();
        self.cache.clear();
        self.inline.clear();
        self.boxed.clear();
        self.placing.clear();
        self.modal_set.clear();
        self.modals.clear();
        self.sheets.clear();
        self.vars.clear();
        self.styled_at.clear();
        self.chunks.clear();
        self.root = None;
        self.count = 0;
    }

    /// Note that the picture of `node` changed, for the kept pictures of
    /// layers (layers.rs). `own`: what the node's own layer holds changed
    /// (not only its opacity, transform or filter, which are applied to the
    /// finished picture). The layers of all nodes above it are always out
    /// of date. Costs nothing while no layer picture is kept.
    fn touch(&mut self, ctx: &Context, node: NodeId, own: bool) {
        if self.chunks.is_empty() {
            return;
        }
        let stamp = self.paint_clock + 1;
        let mut next = if own { Some(node) } else { ctx.node(node).and_then(|n| n.parent) };
        while let Some(id) = next {
            let Some(at) = id.index().and_then(|i| self.content_at.get_mut(i)) else { break };
            // noted already: so are the nodes above
            if *at == stamp {
                break;
            }
            *at = stamp;
            next = ctx.node(id).and_then(|n| n.parent);
        }
    }

    /// Forget the kept state of a node that left the tree: `node` was taken
    /// out of its parent or destroyed. Nothing to do if it is back under
    /// `root` (its new parent styles it again).
    fn drop_detached(&mut self, ctx: &Context, root: NodeId, node: NodeId) {
        let mut top = node;
        while let Some(p) = ctx.node(top).and_then(|n| n.parent) {
            top = p;
        }
        if top == root && ctx.node(node).is_some() {
            return;
        }
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            let Some(i) = n.index() else { continue };
            if self.layouts.get(i).is_some_and(|l| l.as_ref().is_some_and(|l| l.id == n)) {
                self.layouts[i] = None;
                self.count -= 1;
                self.vars[i] = None;
                self.sheets[i] = None;
                if let Some(l) = self.local.get_mut().rects.get_mut(i) {
                    *l = None;
                }
                self.inline.remove(&n);
                self.boxed.remove(&n);
                self.placing.remove(&n);
                self.modal_set.remove(&n);
            }
            if let Some(node) = ctx.node(n) {
                stack.extend(node.children.iter().copied());
            }
        }
    }

    /// What the children of a styled node inherit from it.
    fn inherited(&self, node: NodeId) -> Option<Inherited> {
        let i = node.index()?;
        let l = self.layouts.get(i)?.as_ref().filter(|l| l.id == node)?;
        Some(Inherited { text: l.style.text, vars: self.vars.get(i)?.clone()?, cursor: l.cursor, ignores: l.ignores_pointer, inert: l.inert })
    }

    /// Compute the style of `node`, and of its whole subtree when `deep`
    /// (the change can reach the nodes below through selectors and
    /// inherited values). `unseen`: no selector can see what changed at
    /// `node` (see `style_node`); this holds for the nodes below too, until
    /// one has a change of its own that selectors see.
    fn style_subtree(&mut self, ctx: &Context, pass: &mut StylePass, node: NodeId, inherited: Inherited, deep: bool, unseen: bool) {
        let mut stack = vec![(node, inherited, unseen)];
        while let Some((id, inherited, unseen)) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            let unseen = unseen && n.dirty & rf_core::tree::dirty::SELECTORS == 0 && !pass.states.contains(&id);
            let below = self.style_node(ctx, pass, id, &inherited, unseen);
            if deep {
                for &c in n.children.iter().rev() {
                    stack.push((c, below.clone(), unseen));
                }
            }
        }
    }

    /// What the stylesheets give `node`: the cascade's winning values,
    /// converted to their property kinds, and the node's variables.
    fn cascade<'a>(&mut self, ctx: &Context, pass: &mut StylePass<'a, '_>, index: &'a StyleIndex, node: NodeId, parent_vars: &Arc<Vars>) -> Sheet {
        let el = El { ctx, id: node, type_names: &pass.type_names, atom_names: &pass.atom_names, states: pass.inputs.states };
        let mut decls = std::mem::take(&mut pass.decls);
        let own_vars = index.cascade_into(el, pass.viewport, &[], parent_vars, &mut decls);
        let mut vals: Vec<(Atom, Value)> = Vec::with_capacity(decls.len());
        let ty = ctx.node(node).map_or(TypeId(0), |n| n.ty);
        // Shorthands whose value had a var(): they could not be taken apart
        // before (rf_markup::shorthand). Their parts are read at the end.
        let mut late: rf_markup::shorthand::Parts = Vec::new();
        let mut take_apart = |name: &str, value: &str, warnings: &mut Vec<String>| match rf_markup::shorthand::expand(name, value, rf_markup::shorthand::Uses::NONE) {
            None => false,
            Some(Ok(parts)) => {
                late.extend(parts);
                true
            }
            Some(Err(e)) => {
                warnings.push(format!("CSS: {e}"));
                true
            }
        };
        for (name, value) in decls.drain(..) {
            let atom = match self.names.get(name) {
                Some(a) => *a,
                None => {
                    let a = ctx.lookup_atom(name);
                    self.names.insert(name.to_string(), a);
                    a
                }
            };
            let Some(a) = atom else {
                if !take_apart(name, &value, &mut pass.warnings) {
                    pass.warnings.push(format!("CSS: unknown property '{name}'"));
                }
                continue;
            };
            let per_prop = self.converted.entry((ty, a)).or_default();
            let v = match per_prop.get(value.as_ref()) {
                Some(v) => v.clone(),
                None => {
                    let v = match ctx.convert(node, a, &Value::from(value.as_ref())) {
                        Ok(v) => Some(v),
                        Err(rf_core::Error::UnknownProperty) => None, // fine: the rule also matched other node types
                        // (`border-radius: var(--r)` with two values in --r)
                        Err(_) if take_apart(name, &value, &mut pass.warnings) => None,
                        Err(e) => {
                            pass.warnings.push(format!("CSS: {name}: {value}: {e}"));
                            None
                        }
                    };
                    if per_prop.len() > 1024 {
                        per_prop.clear();
                    }
                    per_prop.insert(value.into_owned(), v.clone());
                    v
                }
            };
            if let Some(v) = v {
                vals.push((a, v));
            }
        }
        pass.decls = decls;
        // The parts of the late shorthands go in front: a single property
        // that a rule sets by name wins over them.
        if !late.is_empty() {
            let mut front: Vec<(Atom, Value)> = Vec::new();
            for (name, value) in late {
                let Some(a) = ctx.lookup_atom(name) else { continue };
                if vals.iter().any(|(x, _)| *x == a) {
                    continue;
                }
                match ctx.convert(node, a, &Value::from(value.as_str())) {
                    Ok(v) => front.push((a, v)),
                    Err(rf_core::Error::UnknownProperty) => {}
                    Err(e) => pass.warnings.push(format!("CSS: {name}: {value}: {e}")),
                }
            }
            vals.splice(0..0, front);
        }
        // a node without its own variables shares its parent's map
        Sheet { values: vals.into(), parent_vars: parent_vars.clone(), vars: own_vars.map_or_else(|| parent_vars.clone(), Arc::new) }
    }

    /// Compute the style of one node from what its parent hands down.
    /// `unseen`: no selector can see what changed (a text, a color set on
    /// the node), so the node still matches the rules it matched before
    /// and the cascade's result is reused. Returns what its children inherit.
    fn style_node(&mut self, ctx: &Context, pass: &mut StylePass, id: NodeId, parent: &Inherited, unseen: bool) -> Inherited {
        let i = id.index().unwrap();
        let (values, vars) = match pass.inputs.index {
            Some(index) => {
                let kept = self.sheets[i].as_ref().filter(|s| unseen && Arc::ptr_eq(&s.parent_vars, &parent.vars));
                let sheet = match kept {
                    Some(s) => s,
                    None => {
                        let s = self.cascade(ctx, pass, index, id, &parent.vars);
                        self.sheets[i].insert(s)
                    }
                };
                (Some(sheet.values.clone()), sheet.vars.clone())
            }
            None => (None, parent.vars.clone()),
        };
        let values: &[(Atom, Value)] = values.as_deref().unwrap_or(&[]);
        let lookup = |a: Atom| values.iter().find(|(x, _)| *x == a).map(|(_, v)| v.clone());
        let mut cs = style::compute_layered(ctx, id, &parent.text, values, &mut pass.warnings);
        if !self.contained.is_empty() && self.contained.contains_key(&id) {
            // the container of a sandboxed document: nothing of it is
            // drawn or hit outside this box, whatever the styles say
            cs.paint.clip = true;
        }
        if let Some(set) = &pass.font_set {
            remember_family(ctx, pass.fonts, set, &cs.text);
        }
        if id == pass.root {
            // the root fills the viewport unless sized explicitly (like html, body { height: 100% })
            if cs.layout.size.width == L::Dimension::Auto {
                cs.layout.size.width = L::Dimension::Px(pass.viewport.0);
            }
            if cs.layout.size.height == L::Dimension::Auto {
                cs.layout.size.height = L::Dimension::Px(pass.viewport.1);
            }
        }
        // set on the node, else CSS, else the node type's own default
        let explicit = |a: Atom| ctx.get_set(id, a).cloned().or_else(|| lookup(a)).or_else(|| ctx.type_default(id, a));
        let now = pass.inputs.now;
        let (mut transform_animating, mut origin_animated) = (false, false);
        let no_transform = cs.paint.transform.is_none();
        match explicit(atoms::TRANSITION) {
            Some(Value::String(t)) if !t.is_empty() => {
                let specs = self.animator.specs(&t, &mut pass.warnings);
                let last = self.layout(id).map(|l| (l.rect.width, l.rect.height));
                let r = self.animator.apply(id, &mut cs, &specs, now, last);
                pass.any_running |= r.any;
                transform_animating |= r.transform;
            }
            _ => self.animator.clear(id),
        }
        match explicit(atoms::ANIMATION) {
            Some(Value::String(a)) if !a.is_empty() => {
                let r = self.animator.animate(id, &mut cs, &a, pass.inputs.keyframes, now, &mut pass.warnings);
                pass.any_running |= r.any;
                transform_animating |= r.transform;
                origin_animated = r.origin;
            }
            _ => self.animator.stop_animations(id),
        }
        if cs.paint.transform.as_ref().is_some_and(|t| t.preserve_3d) {
            self.spaces = true;
        }
        if no_transform && !origin_animated && let Some(t) = &mut cs.paint.transform {
            // an animation brought a transform: now its origin matters
            // (unless the keyframes set the origin too)
            t.origin = style::transform_origin(explicit(atoms::TRANSFORM_ORIGIN), &mut pass.warnings);
        }
        if !transform_animating {
            // no CSS animation moves it: does the app, frame after frame?
            let before = self.layouts[i].as_ref().filter(|l| l.id == id).map(|l| &l.style.paint.transform);
            transform_animating = match before {
                Some(before) if *before != cs.paint.transform => self.code_moves.changed(id, now),
                _ => !self.code_moves.is_empty() && self.code_moves.is_moving(id, now),
            };
        }
        let cursor = match explicit(atoms::CURSOR) {
            Some(Value::Atom(c)) => c,
            _ => parent.cursor,
        };
        let inert = parent.inert || matches!(explicit(atoms::INERT), Some(Value::Bool(true)));
        let ignores = parent.ignores
            || inert
            || matches!(explicit(atoms::POINTER_EVENTS), Some(Value::Atom(a)) if a == atoms::NONE)
            || matches!(explicit(atoms::DISABLED), Some(Value::Bool(true)));
        let text = cs.text;
        // a span in a text node has no box of its own to point at
        let span = is_kind(ctx, id, pass.types.span) && ctx.node(id).and_then(|n| n.parent).is_some_and(|p| is_kind(ctx, p, pass.types.text));
        // (a node of a sandboxed document cannot make the app around it inert)
        let sandboxed = ctx.node(id).is_some_and(|n| !n.host.is_null() && ctx.document_scope(n.host).is_some());
        let modal = !span && !sandboxed && matches!(explicit(atoms::MODAL), Some(Value::Bool(true)));
        // `icon` (svg nodes): from the sheet, else the type's default
        let icon = match lookup(atoms::ICON).or_else(|| if is_kind(ctx, id, pass.types.svg) { ctx.type_default(id, atoms::ICON) } else { None }) {
            Some(Value::String(s)) => icon_source(&s),
            _ => None,
        };
        // the scroll bar of a scroll container: from the skin's variables
        let bar = if cs.layout.overflow == L::Overflow::Scroll && !vars.is_empty() { ScrollBar::read(&vars) } else { ScrollBar::DEFAULT };
        // for the kept layer pictures: did the node's picture change, and
        // was it more than how the finished picture is shown? (see `touch`)
        let mut touched = None;
        if !self.chunks.is_empty() {
            let dirty = ctx.node(id).map_or(0, |n| n.dirty);
            touched = match self.layouts[i].as_ref().filter(|l| l.id == id) {
                None => Some(true),
                Some(l) => {
                    let (old, shown) = (&l.style, l.transform_animating == transform_animating && l.icon == icon && l.bar == bar);
                    let content = old.paint.same_content(&cs.paint) && old.layout == cs.layout && old.text == cs.text && old.vertical_align == cs.vertical_align;
                    let own = dirty & !rf_core::tree::dirty::COMPOSITE != 0 || !content || l.icon != icon || l.bar != bar;
                    (own || dirty != 0 || !shown || *old != cs).then_some(own)
                }
            };
        }
        let old = match &mut self.layouts[i] {
            Some(l) if l.id == id => {
                l.bar = bar;
                if l.icon != icon {
                    // another graphic: another size, another picture
                    l.icon = icon;
                    self.layout_dirty.push(id);
                }
                l.cursor = cursor;
                l.ignores_pointer = ignores || span;
                (l.inert, l.modal) = (inert, modal);
                l.transform_animating = transform_animating;
                Some(std::mem::replace(&mut l.style, cs))
            }
            slot => {
                self.count += slot.is_none() as usize;
                let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
                *slot = Some(NodeLayout {
                    id,
                    rect: zero,
                    content: zero,
                    content_size: (0.0, 0.0),
                    style: cs,
                    text: None,
                    cursor,
                    ignores_pointer: ignores || span,
                    inert,
                    modal,
                    image: None,
                    icon,
                    bar,
                    placeholder: false,
                    field: None,
                    spans: Vec::new(),
                    is_span: false,
                    transform_animating,
                    placed: false,
                    inlines: Vec::new(),
                    clip: None,
                    placing: None,
                    child_space: None,
                });
                None
            }
        };
        if let Some(own) = touched {
            self.touch(ctx, id, own);
        }
        pass.restyled.push((id, old));
        self.vars[i] = Some(vars.clone());
        self.styled_at[i] = self.epoch;
        // a focus scope (a span has no box: it cannot be one)
        if modal {
            self.modal_set.insert(id);
        } else if !self.modal_set.is_empty() {
            self.modal_set.remove(&id);
        }
        // a text node with boxes inside (most nodes: no children, or not text)
        let is = |ty, kind: Option<TypeId>| kind.is_some_and(|k| ctx.registry().is_a(ty, k));
        let types = pass.types;
        let boxed = ctx.node(id).is_some_and(|n| !n.children.is_empty() && is(n.ty, types.text) && !is(n.ty, types.input) && n.children.iter().any(|&c| !is_kind(ctx, c, types.span)));
        if boxed {
            self.boxed.insert(id);
        } else if !self.boxed.is_empty() {
            self.boxed.remove(&id);
        }
        // a native widget that places its children
        if pass.inputs.native.is_some_and(|n| n.borrow().places(id)) {
            self.placing.insert(id);
        } else if !self.placing.is_empty() {
            self.placing.remove(&id);
        }
        Inherited { text, vars, cursor, ignores, inert }
    }

    /// Frame boundary: bring styles, layout and text up to date with the
    /// tree. The work follows the change, not the size of the tree:
    /// 1. styles: only changed nodes (and their subtrees when the change can
    ///    reach them) get a new style;
    /// 2. layout: rf-layout visits the nodes whose layout-relevant style or
    ///    content changed, up to the next relayout boundary;
    /// 3. places and text: only nodes with a new box are placed again;
    ///    subtrees that only moved get new positions, nothing else.
    pub fn update(&mut self, ctx: &mut Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, width: f32, height: f32) -> FrameStats {
        let key = (ctx.layout_version(), width.to_bits(), height.to_bits());
        let same_tree = key == self.layout_key && !self.force;
        let paint_same = ctx.paint_version() == self.styled_paint;
        if same_tree && paint_same && !self.restyle && !self.animating && self.style_dirty.is_empty() && self.layout_dirty.is_empty() {
            // nothing to do: no node is styled, nothing is laid out
            self.stats.relayout = false;
            self.stats.styled = 0;
            return self.stats;
        }
        let t0 = Instant::now();
        rf_trace::zone!(_phase = "ui.style");
        let same_size = (key.1, key.2) == (self.layout_key.1, self.layout_key.2);
        let root = ctx.root();
        // `invalidate` or another root: start over
        let fresh = self.force || self.root != root || root.is_none();
        if fresh {
            self.forget();
        }
        // New stylesheets, or a new window size that changes what a media
        // query says, restyle every node. Else only the dirty ones: nodes
        // changed through the API, nodes whose state changed, running
        // animations; after a plain resize the root, which fills the window.
        let media = inputs.index.map_or(0, |i| i.media_state((width, height)));
        let all = fresh || self.restyle || media != self.media;
        self.media = media;
        let dirty = std::mem::take(&mut self.style_dirty);
        self.force = false;
        self.restyle = false;
        self.layout_key = key;
        self.styled_paint = ctx.paint_version();
        self.paint_key = (0, 0, 0);
        // Styles may change the picture (a :hover color) even when no
        // version above moved: make `paint_state` differ so the app redraws.
        self.visual_version += 1;
        let Some(root) = root else {
            ctx.clear_dirty();
            self.stats = FrameStats { relayout: true, ..Default::default() };
            return self.stats;
        };
        self.root = Some(root);
        self.epoch += 1;
        // transforms the app moved from code and that rest now: sharp again
        if !self.code_moves.is_empty() {
            let layouts = &mut self.layouts;
            let mut rested = Vec::new();
            self.code_moves.settle(inputs.now, |node| {
                if let Some(l) = node.index().and_then(|i| layouts.get_mut(i)).and_then(Option::as_mut).filter(|l| l.id == node) {
                    l.transform_animating = false;
                    rested.push(node);
                }
            });
            for node in rested {
                self.touch(ctx, node, false);
            }
        }
        let cap = ctx.tree().capacity();
        if self.layouts.len() < cap {
            self.layouts.resize_with(cap, || None);
            self.sheets.resize_with(cap, || None);
            self.vars.resize(cap, None);
            self.styled_at.resize(cap, 0);
            self.content_at.resize(cap, 0);
        }
        for k in 0..ctx.tree().detached().len() {
            self.drop_detached(ctx, root, ctx.tree().detached()[k]);
        }

        // 1. cascade + styles, parents first. Inherited properties and CSS
        //    variables flow from parent to child.
        let mut pass = StylePass {
            inputs,
            type_names: type_names(ctx),
            atom_names: ctx.atom_names(),
            types: TextTypes::of(ctx),
            viewport: (width, height),
            root,
            fonts,
            font_set,
            states: dirty,
            decls: Vec::new(),
            warnings: Vec::new(),
            restyled: Vec::new(),
            any_running: false,
        };
        let top = Inherited { text: TextStyle::ROOT, vars: Arc::new(Vars::new()), cursor: atoms::DEFAULT, ignores: false, inert: false };
        if all {
            self.style_subtree(ctx, &mut pass, root, top, true, false);
        } else {
            // (depth, node, the change reaches the nodes below): a changed
            // property does so only when its dirty bit says so; a state
            // change (hover) or a running animation always can.
            let mut list: Vec<(u32, NodeId, bool)> = Vec::new();
            let mut add = |id: NodeId, deep: bool| {
                if let Some(depth) = depth_under(ctx, root, id) {
                    list.push((depth, id, deep));
                }
            };
            for &id in ctx.tree().changed() {
                if let Some(n) = ctx.node(id).filter(|n| n.dirty != 0) {
                    add(id, n.dirty & rf_core::tree::dirty::SUBTREE != 0);
                }
            }
            pass.states.iter().for_each(|&id| add(id, true));
            if !same_size {
                add(root, false);
            }
            self.animator.active().for_each(|(id, deep)| add(id, deep));
            // parents first; a node listed twice is styled the deep way
            list.sort_unstable_by_key(|&(depth, id, deep)| (depth, id, !deep));
            for (_, id, deep) in list {
                // styled already: it is in the subtree of a node styled before
                if self.styled_at[id.index().unwrap()] == self.epoch {
                    continue;
                }
                let inherited = match ctx.node(id).and_then(|n| n.parent) {
                    None => Some(top.clone()),
                    Some(p) => self.inherited(p),
                };
                if let Some(inherited) = inherited {
                    self.style_subtree(ctx, &mut pass, id, inherited, deep, true);
                }
            }
        }
        let StylePass { warnings, restyled, any_running, types, .. } = pass;
        for w in warnings {
            self.warn(w);
        }
        // (a transform moved from code needs one more frame once it rests)
        self.animating = any_running || self.code_moves.any_moving();
        // the focus scopes, in tree order
        if !self.modal_set.is_empty() || !self.modals.is_empty() {
            self.modals = tree_order(ctx, self.modal_set.iter().copied());
        }
        let nodes = self.count;
        if self.animator.len() > 2 * nodes + 64 {
            self.animator.prune(|n| ctx.node(n).is_some());
        }
        let viewport = L::Size { width: L::AvailableSpace::Definite(width), height: L::AvailableSpace::Definite(height) };
        // sizes animating to `auto`: measure them with one layout of the end
        // styles, on the side (the kept layout is not touched)
        let pending = self.animator.take_pending();
        if !pending.is_empty() {
            // every moving node is measured at its end, not where it is now
            let mut now_styles: Vec<(usize, ComputedStyle)> = Vec::new();
            for (id, end) in self.animator.ends() {
                if let Some(i) = id.index()
                    && let Some(Some(nl)) = self.layouts.get_mut(i)
                {
                    now_styles.push((i, std::mem::replace(&mut nl.style, end.clone())));
                }
            }
            let side = RefCell::new(Local::default());
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &side, &self.scratch);
            adapter.side(|cache| L::compute_layout_cached(&mut &adapter, root, viewport, cache));
            for t in by_depth(ctx, self.boxed.iter().copied()) {
                adapter.final_text(t);
            }
            adapter.place_all(&by_depth(ctx, self.placing.iter().copied()), &self.boxed);
            let side = side.into_inner();
            for (i, style) in now_styles {
                if let Some(Some(nl)) = self.layouts.get_mut(i) {
                    nl.style = style;
                }
            }
            // the styles change now: nothing measured with them holds
            self.scratch.get_mut().iter_mut().for_each(|c| c.clear());
            for id in pending {
                let i = id.index().unwrap();
                if let (Some(Some(l)), Some(Some(nl))) = (side.rects.get(i), self.layouts.get_mut(i)) {
                    self.animator.resolve(id, (l.rect.width, l.rect.height), &mut nl.style, inputs.now);
                }
            }
        }

        // Which nodes need a new layout: new ones, ones with a changed
        // layout property or content, ones whose style changed in a way
        // layout can see.
        let is_native = |id: NodeId| inputs.native.is_some_and(|n| n.borrow().has(id));
        let mut relaid: Vec<NodeId> = std::mem::take(&mut self.layout_dirty);
        relaid.retain(|&id| self.layout(id).is_some());
        for (id, old) in &restyled {
            let (Some(new), Some(n)) = (self.layouts[id.index().unwrap()].as_ref(), ctx.node(*id)) else { continue };
            let same = old.as_ref().is_some_and(|old| n.dirty & rf_core::tree::dirty::LAYOUT == 0 && same_layout(old, &new.style, is_native(*id)));
            if !same {
                relaid.push(*id);
            }
        }
        let styled = restyled.len();
        drop(restyled);
        let t_style = t0.elapsed().as_micros();
        if relaid.is_empty() && same_size {
            // only paint changed: every box stays where it is
            ctx.clear_dirty();
            self.stats = FrameStats { nodes, layout_micros: t_style, relayout: false, styled, ..Default::default() };
            return self.stats;
        }

        // 2. flexbox, block and grid: only what changed (see rf-layout)
        rf_trace::zone!(_phase => "ui.layout");
        let is_text = |id: NodeId| is_kind(ctx, id, types.text);
        self.local.get_mut().changed.clear();
        self.local.get_mut().dirty.clear();
        self.scratch.get_mut().iter_mut().for_each(|c| c.clear());
        // text nodes whose boxes were laid out again, parents first
        let mut redo: Vec<NodeId> = Vec::new();
        {
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &self.local, &self.scratch);
            for &n in &relaid {
                self.cache.mark(n.index().unwrap());
            }
            // Some nodes lay out what is inside them on the side, not through
            // the kept cache: text nodes with boxes (`lay_inline`) and widgets
            // that place their children (`place_children`). Find the ones
            // that hold a changed node. What the cache may still know about
            // the nodes between (from a time they were elsewhere) is dropped,
            // so that the change reaches them.
            let parent = |n: NodeId| ctx.node(n).and_then(|n| n.parent);
            let alive = |n: &NodeId| ctx.node(*n).is_some();
            self.boxed.retain(alive);
            self.placing.retain(alive);
            self.local.borrow_mut().unplaced.retain(alive);
            self.local.borrow_mut().hidden.retain(alive);
            let (boxed, placing) = (&self.boxed, &self.placing);
            let any = !boxed.is_empty() || !placing.is_empty();
            let owner = |n: &NodeId| boxed.contains(n) || placing.contains(n);
            let mut seeds: FastSet<NodeId> = FastSet::default();
            if any {
                let mut path = Vec::new();
                for &n in &relaid {
                    path.clear();
                    for a in std::iter::successors(Some(n), |&n| parent(n)) {
                        if owner(&a) {
                            seeds.insert(a);
                            let mut local = self.local.borrow_mut();
                            path.drain(..).for_each(|p: NodeId| {
                                self.cache.mark(p.index().unwrap());
                                local.dirty.insert(p);
                            });
                        }
                        path.push(a);
                    }
                }
            }
            for &n in &relaid {
                self.cache.propagate(&&adapter, n);
            }
            L::compute_layout_cached(&mut &adapter, root, viewport, &mut self.cache);
            if any {
                // Measuring laid the boxes in text out for some width. Now
                // every text node has its size: lay its boxes out for that.
                // Only text nodes that were measured, resized or changed
                // inside need it, and the ones inside those. Parents first,
                // because this can change the layout inside a box.
                let resized = |seeds: &mut FastSet<NodeId>| seeds.extend(self.local.borrow().changed.iter().filter(|c| c.1 && owner(&c.0)).map(|c| c.0));
                let inside = |seeds: &FastSet<NodeId>, n: &NodeId| std::iter::successors(Some(*n), |&n| parent(n)).any(|n| seeds.contains(&n));
                seeds.extend(adapter.inline.borrow().keys().filter_map(|&c| parent(c)));
                resized(&mut seeds);
                redo = by_depth(ctx, boxed.iter().copied().filter(|n| inside(&seeds, n)));
                for &t in &redo {
                    adapter.final_text(t);
                }
                // The same for widgets that place their children: the ones
                // that changed, got another size or hold a changed node, and
                // the ones inside those.
                resized(&mut seeds);
                seeds.extend(self.local.borrow().unplaced.iter().copied());
                let placers = by_depth(ctx, placing.iter().copied().filter(|n| inside(&seeds, n)));
                redo.extend(adapter.place_all(&placers, boxed));
            }
            self.inline.extend(adapter.inline.into_inner());
        }
        // What was laid out on the side did not go through the kept cache:
        // what the cache knows about those nodes (from a time they were
        // elsewhere) holds no more.
        for n in self.local.get_mut().side.drain(..) {
            self.cache.forget(n.index().unwrap());
        }
        let t_flex = t0.elapsed().as_micros();

        // 3. places in the window + final text layout, for nodes with a new box
        rf_trace::zone!(_phase => "ui.text");
        let changed = std::mem::take(&mut self.local.get_mut().changed);
        self.last_changed = changed.len();
        // incremental layout: how many boxes this update changed
        rf_trace::counter!("new boxes", changed.len());
        // nodes to build again (the others only move)
        let mut rebuild: FastSet<NodeId> = relaid.iter().chain(&redo).copied().collect();
        rebuild.extend(changed.iter().filter(|c| c.1).map(|c| c.0));
        let mut todo: Vec<NodeId> = rebuild.iter().copied().collect();
        todo.extend(changed.iter().filter(|c| !c.1).map(|c| c.0));
        // a span or a box in text changed: its text node shows it
        for k in 0..todo.len() {
            if let Some(p) = ctx.node(todo[k]).and_then(|n| n.parent).filter(|&p| is_text(p))
                && rebuild.insert(p)
            {
                todo.push(p);
            }
        }
        // kept layer pictures: a node that is built again has a new picture;
        // one that only moved changes the pictures of the nodes above it
        if !self.chunks.is_empty() {
            for &id in &todo {
                self.touch(ctx, id, rebuild.contains(&id));
            }
        }
        let env = PlaceEnv { ctx, fonts, font_set, inputs, types, svg_type: ctx.registry().find(atoms::SVG) };
        // (node, the point its local box is measured from)
        let mut stack: Vec<(NodeId, f32, f32)> = Vec::new();
        for &id in &todo {
            let origin = match ctx.node(id).and_then(|n| n.parent) {
                None if id == root => Some((0.0, 0.0)),
                None => None,
                // a text node places what is inside it
                Some(p) if is_text(p) => None,
                // (a span has no box: nothing in it has a place)
                Some(p) => self.layout(p).filter(|l| !l.is_span).map(|l| (l.rect.x, l.rect.y)),
            };
            if let Some((x, y)) = origin {
                stack.push((id, x, y));
            }
            while let Some((id, x, y)) = stack.pop() {
                self.place(&env, id, x, y, &mut rebuild, &mut stack);
            }
        }
        // the clips of children placed by native widgets in this layout
        for (id, clip, placing) in std::mem::take(&mut self.local.get_mut().clips) {
            if let Some(Some(l)) = self.layouts.get_mut(id.index().unwrap()).filter(|l| l.as_ref().is_some_and(|l| l.id == id)) {
                l.clip = clip;
                // (most children: no placing before, none now)
                if l.placing.as_deref() != placing.as_ref() {
                    l.placing = placing.map(Box::new);
                    // the pictures of the layers above hold the old place
                    self.touch(ctx, id, false);
                }
            }
        }
        for (id, space) in std::mem::take(&mut self.local.get_mut().spaces) {
            if let Some(Some(l)) = self.layouts.get_mut(id.index().unwrap()).filter(|l| l.as_ref().is_some_and(|l| l.id == id)) {
                l.child_space = Some(Box::new(space));
                self.touch(ctx, id, true);
            }
        }
        // a changed node that has no place (it is inside a span, say) gives
        // none to its children: one may have come here from a place it had
        for &id in &todo {
            if self.layout(id).is_none() {
                let children = ctx.node(id).map_or(&[][..], |n| &n.children);
                children.iter().for_each(|&c| self.unplace(ctx, c));
            }
        }
        ctx.clear_dirty();
        let total = t0.elapsed().as_micros();
        self.stats = FrameStats { nodes, layout_micros: total, style_micros: t_style, flex_micros: t_flex - t_style, text_micros: total - t_flex, relayout: true, styled, ..Default::default() };
        self.stats
    }

    /// Give `id` its place in the window: its local box from (px, py).
    /// A node in `rebuild` (or never placed) also gets its text, image and
    /// sizes made again. A node that moved hands the move on to its
    /// children; one that did not is done.
    fn place(&mut self, env: &PlaceEnv, id: NodeId, px: f32, py: f32, rebuild: &mut FastSet<NodeId>, stack: &mut Vec<(NodeId, f32, f32)>) {
        let PlaceEnv { ctx, fonts, font_set, inputs, types, svg_type } = *env;
        let i = id.index().unwrap();
        // no box (never laid out, or dropped): no place
        let Some(l) = self.local.get_mut().rects.get(i).copied().flatten() else { return self.unplace(ctx, id) };
        let Some(slot) = self.layouts.get_mut(i) else { return };
        // taken out while it is built: the text of a node reads the styles of others
        let Some(mut nl) = slot.take_if(|n| n.id == id) else { return };
        let rect = Rect::new(px + l.rect.x, py + l.rect.y, l.rect.width, l.rect.height);
        // (a node that was a span in a text has nothing of a box yet)
        let full = rebuild.remove(&id) || !nl.placed || nl.is_span;
        let moved = !nl.placed || (rect.x, rect.y) != (nl.rect.x, nl.rect.y);
        if !full && !moved {
            self.layouts[i] = Some(nl);
            return;
        }
        let content = content_box(rect, &nl.style.layout);
        (nl.rect, nl.content, nl.placed, nl.is_span) = (rect, content, true, false);
        let is_text = is_kind(ctx, id, types.text);
        if full {
            let mut placeholder = false;
            let mut spans = Vec::new();
            let mut inlines = Vec::new();
            let mut field = None;
            let text = match font_set {
                Some(set) if is_text => {
                    let own = nl.style.text;
                    let style_of = |n: NodeId| if n == id { Some(own) } else { self.layout_style(n).map(|c| c.text) };
                    let p = pieces(ctx, id, inputs.ime, inputs.language, types, &style_of);
                    placeholder = p.placeholder;
                    let mut end = 0;
                    for p in p.list.iter().filter(|p| p.node != id) {
                        end += p.text.len();
                        spans.push((end, p.node));
                    }
                    let w = final_widths(ctx, id, types, &own, content.width);
                    if is_kind(ctx, id, types.textarea) {
                        let ime = inputs.ime.filter(|i| i.0 == id).map(|i| (i.1, i.2));
                        // drop the old block first: the field then changes it in place
                        nl.field = None;
                        if let Some(piece) = p.list.first() {
                            let (block, shows_placeholder) = self.fields.layout(ctx, fonts, &set, id, piece, p.placeholder, &own, w, ime);
                            field = Some(block);
                            placeholder = shows_placeholder;
                        }
                        None
                    } else {
                        let boxes = boxes_at(&p.inlines, |c| self.inline.get(&c).map(|b| b.bx));
                        let tl = self.text_cache.borrow_mut().layout(fonts, &set, &p.list, &boxes, &own, w);
                        if is_kind(ctx, id, types.input) {
                            field = Some(Arc::new(rf_text::TextBlock::single(tl.clone())));
                        }
                        inlines = p.inlines.iter().map(|&(_, c)| c).collect();
                        Some(tl)
                    }
                }
                _ => None,
            };
            let icon = nl.icon.clone();
            nl.image = match image_of(ctx, id, icon.as_deref(), svg_type, inputs.vectors, inputs.images) {
                Some(Ok(img)) => Some(img),
                Some(Err(NoImage::Bad(e))) => {
                    self.warn(e);
                    None
                }
                Some(Err(NoImage::Missing { src, svg, placeholder })) => {
                    // the Ui loads it from its assets or warns (assets/mod.rs).
                    // Not for a node its widget hid: it asks when it shows.
                    if !self.local.get_mut().hidden.contains(&id) {
                        self.missing.push((id, src, svg));
                    }
                    placeholder
                }
                None => None,
            };
            // a field scrolls over its text (plus room for the caret)
            nl.content_size = match &field {
                Some(b) => (rect.width - content.width + b.width + 2.0, rect.height - content.height + b.height),
                None => (l.content_size.width, l.content_size.height),
            };
            (nl.text, nl.placeholder, nl.field, nl.spans, nl.inlines) = (text, placeholder, field, spans, inlines);
        }
        if is_text {
            // span children: no box, but they keep their style (live colors)
            for &(_, sp) in &nl.spans {
                if let Some(s) = self.layouts.get_mut(sp.index().unwrap()).and_then(|s| s.as_mut()).filter(|s| s.id == sp) {
                    (s.rect, s.content, s.placed, s.is_span, s.ignores_pointer) = (rect, content, true, true, true);
                    // nothing of a box (it may have been one, elsewhere)
                    (s.content_size, s.text, s.image, s.placeholder, s.field, s.transform_animating) = ((0.0, 0.0), None, None, false, None, false);
                    s.spans.clear();
                    s.inlines.clear();
                }
            }
            // the boxes in the text go where the text layout put them
            // (on whole pixels, so text inside a box stays sharp)
            if let Some(tl) = &nl.text {
                for (&c, at) in nl.inlines.iter().zip(&tl.inlines) {
                    let m = self.inline.get(&c).map_or((0.0, 0.0), |b| b.margin);
                    stack.push((c, content.x + (at.x + m.0).round(), content.y + (at.y + m.1).round()));
                }
            }
            if full && let Some(n) = ctx.node(id) {
                // what is in a text node but not part of its text has no place:
                // the children of spans, and the children of a text field
                for &c in &n.children {
                    if nl.spans.iter().any(|s| s.1 == c) {
                        let below = ctx.node(c).map_or(&[][..], |n| &n.children);
                        below.iter().for_each(|&c| self.unplace(ctx, c));
                    } else if !nl.inlines.contains(&c) {
                        self.unplace(ctx, c);
                    }
                }
            }
        } else if let Some(n) = ctx.node(id) {
            // The children follow a move. After a rebuild they are looked at
            // too: one may be new here with the box it had elsewhere.
            for &c in n.children.iter().rev() {
                stack.push((c, rect.x, rect.y));
            }
        }
        self.layouts[i] = Some(nl);
    }

    /// `node` and its subtree have no place in the layout any more.
    fn unplace(&mut self, ctx: &Context, node: NodeId) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            // (its local box stays: the layout cache may still stand for it,
            // and gives it back when the node gets a place again)
            let Some(l) = n.index().and_then(|i| self.layouts.get_mut(i)).and_then(|l| l.as_mut()).filter(|l| l.id == n && l.placed) else { continue };
            l.placed = false;
            if let Some(n) = ctx.node(n) {
                stack.extend(n.children.iter().copied());
            }
        }
    }

    /// The style of a node, placed or not.
    fn layout_style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node).map(|l| &l.style)
    }

    /// The margin, border, padding and content boxes of `node` on screen.
    pub(crate) fn box_model(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId) -> Option<BoxModel> {
        let l = self.layout(node)?;
        let s = &l.style.layout;
        // a percentage is of the parent's content width, as in CSS
        let parent_width = ctx.node(node).and_then(|n| n.parent).and_then(|p| self.layout(p)).map_or(0.0, |p| p.content.width);
        let px = |d: L::Dimension| d.linear().map_or(0.0, |(percent, px)| percent / 100.0 * parent_width + px);
        let margin_widths = [px(s.margin.top), px(s.margin.right), px(s.margin.bottom), px(s.margin.left)];
        let border_widths = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let (b, c) = (l.rect, l.content);
        let padding = Rect::new(b.x + border_widths[3], b.y + border_widths[0], b.width - border_widths[1] - border_widths[3], b.height - border_widths[0] - border_widths[2]);
        let padding_widths = [c.y - padding.y, padding.x + padding.width - c.x - c.width, padding.y + padding.height - c.y - c.height, c.x - padding.x];
        let margin = Rect::new(b.x - margin_widths[3], b.y - margin_widths[0], b.width + margin_widths[1] + margin_widths[3], b.height + margin_widths[0] + margin_widths[2]);
        // `rect_out` takes rectangles from the content box's corner
        let out = |r: Rect| self.rect_out(ctx, scroll, node, Rect::new(r.x - c.x, r.y - c.y, r.width, r.height));
        Some(BoxModel { margin: out(margin), border: out(b), padding: out(padding), content: out(c), margin_widths, border_widths, padding_widths })
    }

    /// The overlay of a flex or grid container: an outline around each item
    /// and a tint over the room of the content box that no item covers.
    fn layout_overlay(&self, dl: &mut DisplayList, ctx: &Context, node: NodeId, content: Rect, scroll: &HashMap<NodeId, (f32, f32)>) {
        const LINE: u32 = 0xD0A1_5CE0;
        const ROOM: u32 = 0x38A1_5CE0;
        let Some(n) = ctx.node(node) else { return };
        let items: Vec<Rect> = n
            .children
            .iter()
            .filter(|&&c| self.layout(c).is_some_and(|l| l.style.layout.display != L::Display::None && l.style.layout.position != L::Position::Absolute && !l.is_span))
            .filter_map(|&c| self.box_model(ctx, scroll, c).map(|b| b.border))
            .collect();
        // the free room: cut the content box into the rows and columns the
        // items' edges make, and tint the cells that no item covers
        let mut xs: Vec<f32> = items.iter().flat_map(|r| [r.x, r.x + r.width]).chain([content.x, content.x + content.width]).collect();
        let mut ys: Vec<f32> = items.iter().flat_map(|r| [r.y, r.y + r.height]).chain([content.y, content.y + content.height]).collect();
        for v in [&mut xs, &mut ys] {
            v.sort_by(f32::total_cmp);
            v.dedup_by(|a, b| (*a - *b).abs() < 0.25);
        }
        // (many items: only the outlines, the cells would be too many)
        if xs.len() * ys.len() <= 4096 {
            for y in ys.windows(2) {
                for x in xs.windows(2) {
                    let (cx, cy) = ((x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0);
                    let inside = |r: &Rect| cx >= r.x && cx < r.x + r.width && cy >= r.y && cy < r.y + r.height;
                    if inside(&content) && !items.iter().any(inside) {
                        dl.rect(Rect::new(x[0], y[0], x[1] - x[0], y[1] - y[0]), 0.0, Fill::Solid(ROOM));
                    }
                }
            }
        }
        for r in &items {
            dl.border(*r, 0.0, 1.0, LINE);
        }
    }

    /// The debug overlay and the inspector's highlight: `node` marked
    /// where it is on screen, and a label with its type, id, classes and size.
    #[allow(clippy::too_many_arguments)]
    fn debug_outline(&self, dl: &mut DisplayList, ctx: &Context, node: NodeId, look: Option<Highlight>, set: FontSet, fonts: &FontCollection, scroll: &HashMap<NodeId, (f32, f32)>) {
        let (Some(l), Some(bm)) = (self.layout(node), self.box_model(ctx, scroll, node)) else { return };
        let r = bm.border;
        match look {
            Some(h) if h.box_model => {
                // the colors of browser inspectors: margin, border, padding, content
                for (outer, inner, color) in [(bm.margin, bm.border, 0xA8F6_B26B), (bm.border, bm.padding, 0xA8FF_E599), (bm.padding, bm.content, 0x8C93_C47D)] {
                    for part in ring(outer, inner) {
                        dl.rect(part, 0.0, Fill::Solid(color));
                    }
                }
                dl.rect(bm.content, 0.0, Fill::Solid(0xA86F_A8DC));
            }
            _ => {
                // The outline is the node's box as it is drawn: scrolled, and
                // turned and scaled by the transforms at and above it.
                let m = self.node_to_screen(ctx, scroll, node);
                let shape = if rf_render::only_moves(&m) { rf_render::map_rect(&m, &l.rect) } else { l.rect };
                let turned = !rf_render::only_moves(&m);
                if turned {
                    dl.push_transform(m, false);
                }
                dl.rect(shape, 0.0, Fill::Solid(0x224A_8CFF));
                dl.border(shape, 0.0, 1.0, 0xFF4A_8CFF);
                if turned {
                    dl.pop_transform();
                }
            }
        }
        if look.is_some_and(|h| h.layout) && matches!(l.style.layout.display, L::Display::Flex | L::Display::Grid) {
            self.layout_overlay(dl, ctx, node, bm.content, scroll);
        }
        if look.is_some_and(|h| !h.label) {
            return;
        }
        let Some(n) = ctx.node(node) else { return };
        let mut label = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
        if let Some(Value::String(id)) = n.get_set(atoms::ID) {
            label.push_str(&format!("#{id}"));
        }
        if let Some(Value::String(c)) = n.get_set(atoms::CLASS) {
            for c in c.split_whitespace() {
                label.push_str(&format!(".{c}"));
            }
        }
        label.push_str(&format!("  {} x {}", l.rect.width.round(), l.rect.height.round()));
        // above the node (and its margin), or below it when there is no room
        let r = if look.is_some() { bm.margin } else { r };
        self.plate(dl, label, node, set, fonts, |_, h| (r.x.max(0.0), if r.y >= h { r.y - h } else { r.y + r.height }));
    }

    /// A small text on a dark plate. `place` gets the plate's size and
    /// says where its top left corner is.
    fn plate(&self, dl: &mut DisplayList, text: String, node: NodeId, set: FontSet, fonts: &FontCollection, place: impl FnOnce(f32, f32) -> (f32, f32)) {
        let style = TextStyle { color: 0xFFFF_FFFF, font_size: 11.0, family: FontFamily::MONO, line_height: 1.3, nowrap: true, ..TextStyle::ROOT };
        let piece = [Piece { text: Cow::Owned(text), style, node }];
        let t = self.text_cache.borrow_mut().layout(fonts, &set, &piece, &[], &style, Widths::default());
        let (w, h) = (t.width + 8.0, t.height + 4.0);
        let (x, y) = place(w, h);
        let bg = Rect::new(x, y, w, h);
        dl.rect(bg, 3.0, Fill::Solid(0xE01B_2A44));
        let glyphs = t.glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: bg.x + 4.0 + g.x, y: bg.y + 2.0 + g.y, size: g.size }).collect();
        dl.glyphs(0xFFFF_FFFF, glyphs);
    }

    /// The shapes of `Ui::set_marks`, over everything else.
    fn draw_marks(&self, dl: &mut DisplayList, root: Option<NodeId>) {
        for m in &self.marks {
            match m {
                Mark::Fill { rect, color, radius } => dl.rect(*rect, *radius, Fill::Solid(*color)),
                Mark::Outline { rect, color, width } => dl.border(*rect, 0.0, *width, *color),
                Mark::Label { x, y, text } => {
                    if let (Some((set, fonts)), Some(root)) = (&self.marks_fonts, root) {
                        self.plate(dl, text.clone(), root, *set, fonts, |_, _| (*x, *y));
                    }
                }
            }
        }
    }

    /// Make `node` the container of a sandboxed document (or a plain node
    /// again): it clips, and shows `badge` when there is one.
    pub(crate) fn set_contained(&mut self, node: NodeId, on: bool, badge: Option<Badge>) {
        if on {
            self.contained.insert(node, badge);
        } else {
            self.contained.remove(&node);
        }
        self.invalidate();
    }

    /// Shape the label of a document's badge.
    pub(crate) fn badge(&self, fonts: &FontCollection, set: FontSet, label: &str) -> Badge {
        let style = TextStyle { color: 0xFFFF_FFFF, font_size: 11.0, line_height: 1.3, nowrap: true, ..TextStyle::ROOT };
        let piece = [Piece { text: Cow::Owned(label.to_string()), style, node: NodeId(0) }];
        let t = self.text_cache.borrow_mut().layout(fonts, &set, &piece, &[], &style, Widths::default());
        let glyphs = t.glyphs.iter().map(|g| GlyphInstance { font: g.font, glyph: g.glyph, x: g.x, y: g.y, size: g.size }).collect();
        Badge { glyphs, size: (t.width, t.height) }
    }

    /// Largest scroll offset of a scroll container (0 when content fits).
    pub fn max_scroll(&self, node: NodeId) -> (f32, f32) {
        match self.layout(node) {
            Some(l) => ((l.content_size.0 - l.rect.width).max(0.0), (l.content_size.1 - l.rect.height).max(0.0)),
            None => (0.0, 0.0),
        }
    }

    /// Identifies what the display list would show; changes whenever it would.
    /// How text of style `t` in `color` (straight alpha) is drawn: resolves
    /// `font-smooth` and `text-rendering` for this screen.
    ///
    /// LCD smoothing blends each color channel on its own, which is only
    /// right for opaque text. `auto` also wants a known stripe order and a
    /// scale below 2 (above that the pixels are too small to gain from it).
    pub(crate) fn text_render(&self, t: &TextStyle, color: u32) -> rf_render::TextRender {
        use rf_render::Smoothing;
        use style::{FontSmooth, TextRendering};
        let lcd = match t.smooth {
            FontSmooth::Subpixel => true,
            FontSmooth::Auto => self.pixel_scale < 2.0 && t.rendering != TextRendering::OptimizeSpeed,
            FontSmooth::Grayscale | FontSmooth::None => false,
        };
        let smoothing = match self.subpixel_order {
            _ if t.smooth == FontSmooth::None => Smoothing::None,
            Some(order) if lcd && color >> 24 == 0xFF => Smoothing::Lcd(order),
            _ => Smoothing::Gray,
        };
        rf_render::TextRender { smoothing, hint: t.rendering != TextRendering::GeometricPrecision, contrast: self.text_contrast.unwrap_or(rf_render::TextRender::CONTRAST) }
    }

    /// Identifies what the display list would show; changes whenever it would.
    pub fn paint_state(&self, ctx: &Context) -> (u64, u64, u64, u32, u32) {
        (ctx.paint_version(), self.layout_key.0, self.visual_version, self.layout_key.1, self.layout_key.2)
    }

    /// The display list of `node` and its subtree, with the node's top left
    /// corner at 0,0 (for render targets). The frame's own list is kept.
    #[allow(clippy::too_many_arguments)]
    pub fn subtree_list(
        &mut self,
        node: NodeId,
        ctx: &Context,
        scroll: &HashMap<NodeId, (f32, f32)>,
        edit: Option<EditView>,
        images: &HashMap<String, Arc<rf_render::Image>>,
        drawings: &HashMap<String, crate::canvas::Prepared>,
        native: Option<crate::native::PaintHook>,
    ) -> DisplayList {
        let (frame_list, stats) = (std::mem::take(&mut self.display_list), self.stats);
        self.paint_root = Some(node);
        // the kept list is empty now, so this paints
        self.display_list(ctx, scroll, edit, images, drawings, native);
        self.paint_root = None;
        self.stats = stats;
        std::mem::replace(&mut self.display_list, frame_list)
    }

    pub fn display_list(
        &mut self,
        ctx: &Context,
        scroll: &HashMap<NodeId, (f32, f32)>,
        edit: Option<EditView>,
        images: &HashMap<String, Arc<rf_render::Image>>,
        drawings: &HashMap<String, crate::canvas::Prepared>,
        native: Option<crate::native::PaintHook>,
    ) -> &DisplayList {
        if let Some(n) = &native {
            n.frame_shown();
        }
        let key = (ctx.paint_version(), self.layout_key.0, self.visual_version);
        if key == self.paint_key && !self.display_list.is_empty() {
            return &self.display_list;
        }
        let t0 = Instant::now();
        rf_trace::zone!("ui.display_list");
        self.paint_key = key;
        let mut dl = std::mem::take(&mut self.display_list);
        dl.clear();
        // layers (layers.rs): the kept pictures, and the nodes being recorded
        self.paint_clock += 1;
        let clock = self.paint_clock;
        let mut chunks = std::mem::take(&mut self.chunks);
        let mut open: Vec<OpenChunk> = Vec::new();
        let mut versions = self.chunk_versions;
        // the open `preserve-3d` nodes with their matrix in the 3D space
        // (space3d.rs). Empty in a frame without one.
        let mut spaces: Vec<(NodeId, rf_render::Matrix3d)> = Vec::new();
        if let Some(root) = self.paint_root.or(ctx.root()) {
            // a subtree is painted with its top left corner at 0,0
            let origin = self.paint_root.and_then(|n| self.layout(n)).map_or((0.0f32, 0.0f32), |l| (l.rect.x, l.rect.y));
            // (node, opacity, offset applied to this node (scrolling and moves),
            //  what to pop when leaving (0 = entering), snap boxes to pixels?)
            let mut stack = vec![(root, 1.0f32, origin, 0u8, true)];
            while let Some((id, parent_opacity, mut off, leave, mut snapping)) = stack.pop() {
                let Some(l) = self.layout(id) else { continue };
                if leave != 0 {
                    if leave & POP_CLIP != 0 {
                        // leaving a clipping node: draw its scrollbar on top, then pop the clip
                        self.scrollbar(&mut dl, id, off, scroll);
                        if !self.contained.is_empty()
                            && let Some(Some(badge)) = self.contained.get(&id)
                        {
                            badge.draw(&mut dl, Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height));
                        }
                        dl.pop_clip_radii(crate::deco::clip_is_layer(&l.style.paint, &l.rect));
                    }
                    if leave & POP_LAYER != 0 {
                        // the node's subtree is recorded: add it as a layer
                        let OpenChunk { parent, at, phase, opacity } = open.pop().expect("opened when the node was entered");
                        let list = std::mem::replace(&mut dl, parent);
                        let ps = &l.style.paint;
                        let effects = ps.effects.as_deref();
                        let shape = effects.and_then(|e| e.clip_path.as_ref()).map(|c| c.geometry(l.rect.width, l.rect.height));
                        if let Some(bounds) = rf_render::bounds_of(&list.cmds) {
                            let key = effects.and_then(|e| crate::layers::mask_key(e, shape, l.rect.width, l.rect.height, images));
                            // the mask of the last recording, when it is the same
                            let kept = chunks.remove(&id).and_then(|c| c.mask).filter(|(k, _)| Some(k) == key.as_ref());
                            let mask = key.map(|key| kept.unwrap_or_else(|| {
                                let list = Arc::new(crate::layers::mask_list(&key, images));
                                (key, list)
                            }));
                            versions += 1;
                            let grid = if snapping { self.pixel_scale } else { 0.0 };
                            let chunk = crate::layers::Chunk { list: Arc::new(list), bounds, mask, version: versions, recorded: clock, used: clock, grid, phase };
                            crate::layers::emit(&mut dl, id, &chunk, at, ps, opacity);
                            chunks.insert(id, chunk);
                        }
                    }
                    if leave & POP_SHAPE != 0 {
                        dl.pop_clip();
                    }
                    if leave & POP_OWN_CLIP != 0 {
                        dl.pop_clip();
                    }
                    if leave & POP_TRANSFORM != 0 {
                        dl.pop_transform();
                        if spaces.last().is_some_and(|(n, _)| *n == id) {
                            spaces.pop();
                        }
                    }
                    continue;
                }
                if l.style.layout.display == L::Display::None || l.is_span {
                    continue;
                }
                let ps = &l.style.paint;
                // the node's opacity, and whether its transform changes from
                // frame to frame: from CSS, or from the widget that placed
                // it (placing.rs)
                let (own_opacity, animating, moving) = match &l.placing {
                    None => (ps.opacity, l.transform_animating, false),
                    Some(p) => {
                        let moving = self.placed_animating(ctx, id);
                        (ps.opacity * p.opacity, l.transform_animating || moving, moving)
                    }
                };
                // (a node with a layer is drawn as it is; the layer fades)
                let mut op = parent_opacity * own_opacity;
                if op <= 0.0 {
                    continue;
                }
                let mut leave = 0;
                match self.placement(ctx, scroll, id, l, off) {
                    None => {}
                    Some(Placement::Offset(moved)) => off = moved,
                    Some(Placement::Matrix(m)) => {
                        dl.push_transform(m, animating);
                        leave |= POP_TRANSFORM;
                        // turned or scaled: there is no pixel grid to snap to
                        snapping = false;
                    }
                    Some(Placement::Space { matrix, flatten, backface_hidden }) => {
                        dl.push_transform3d(matrix, flatten, backface_hidden, animating);
                        leave |= POP_TRANSFORM;
                        snapping = false;
                        // a `preserve-3d` node: its children are sorted by depth
                        if crate::space3d::shares(l) {
                            let outer = spaces.last().filter(|(parent, _)| !flatten && ctx.node(id).and_then(|n| n.parent) == Some(*parent)).map(|(_, m)| crate::space3d::Space { matrix: *m, point: (0.0, 0.0) });
                            spaces.push((id, crate::space3d::total(outer.as_ref(), &matrix, flatten)));
                        }
                    }
                }
                let snapped = |r: Rect| if snapping { snap(r, self.pixel_scale) } else { r };
                let mut r = snapped(Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height));
                // a clip from the native widget that placed the node
                if let Some(c) = l.clip {
                    dl.push_clip(Rect::new(r.x + c.x, r.y + c.y, c.width, c.height), 0.0);
                    leave |= POP_OWN_CLIP;
                }
                // nearly no node: an effect, or a fade
                if own_opacity < 1.0 || ps.effects.is_some() || moving {
                    if let Some(e) = ps.effects.as_deref() {
                        if !e.backdrop.is_none() {
                            // the node names the backdrop: a GPU keeps its picture while nothing behind it changes
                            dl.backdrop(r, crate::deco::radii(ps), crate::layers::to_filter(&e.backdrop), Some(id.0));
                        }
                        // inset() and circle() are rounded clips
                        if let Some(rf_core::effects::ClipShape::Round { rect: [x0, y0, x1, y1], radius }) = e.clip_path.as_ref().map(|c| c.geometry(l.rect.width, l.rect.height)) {
                            dl.push_clip(Rect::new(r.x + x0, r.y + y0, x1 - x0, y1 - y0), radius);
                            leave |= POP_SHAPE;
                        }
                    }
                    // group opacity: with more than one child that is drawn,
                    // the children fade as one picture
                    let group = own_opacity < 1.0 && ctx.node(id).is_some_and(|n| n.children.iter().filter(|c| self.layout(**c).is_some_and(|c| !c.is_span && c.style.layout.display != L::Display::None && c.style.paint.opacity > 0.0)).nth(1).is_some());
                    // (a child its widget moves: the kept picture is moved)
                    if group || moving || ps.effects.as_deref().is_some_and(|e| crate::layers::effect_layer(e, None)) {
                        let at = (r.x, r.y);
                        let grid = if snapping { self.pixel_scale } else { 0.0 };
                        // where the node's true corner is inside its pixel
                        let phase = (l.rect.x - off.0 - at.0, l.rect.y - off.1 - at.1);
                        let same_phase = |c: &crate::layers::Chunk| animating || ((c.phase.0 - phase.0).abs() < 1e-3 && (c.phase.1 - phase.1).abs() < 1e-3);
                        let changed = self.content_at.get(id.index().unwrap_or(usize::MAX)).copied().unwrap_or(u64::MAX).max(self.content_all);
                        if let Some(chunk) = chunks.get_mut(&id).filter(|c| c.recorded >= changed && c.grid == grid && same_phase(c)) {
                            // nothing inside changed: the kept picture, and the
                            // subtree is not visited
                            chunk.used = clock;
                            crate::layers::emit(&mut dl, id, chunk, at, ps, op);
                            if leave != 0 {
                                stack.push((id, op, off, leave, snapping));
                            }
                            continue;
                        }
                        // record the subtree with this node's corner at 0,0
                        open.push(OpenChunk { parent: std::mem::take(&mut dl), at, phase, opacity: op });
                        leave |= POP_LAYER;
                        op = 1.0;
                        off = (off.0 + at.0, off.1 + at.1);
                        r = Rect::new(r.x - at.0, r.y - at.1, r.width, r.height);
                    }
                }
                // nearly no node: shadows, background images, corners and
                // sides that differ, an outline (deco.rs)
                let styled = match ps.deco.as_deref() {
                    Some(d) => {
                        let args = crate::deco::BoxArgs { rect: r, opacity: op, text_color: l.style.text.color, images, scale: if snapping { self.pixel_scale } else { 0.0 } };
                        if crate::deco::is_styled(d) {
                            crate::deco::paint(&mut dl, ps, d, &args);
                            true
                        } else {
                            // only shadows or an outline: the plain box between them
                            crate::deco::outer_shadows(&mut dl, ps, d, &args);
                            plain_box(&mut dl, ps, r, op);
                            crate::deco::inset_shadows(&mut dl, ps, d, &args);
                            crate::deco::paint_outline(&mut dl, ps, d, &args);
                            true
                        }
                    }
                    None => false,
                };
                if !styled {
                    plain_box(&mut dl, ps, r, op);
                }
                // text, and the selection, composition and caret of the edited field
                crate::textfield::paint_text(self, &mut dl, l, edit.filter(|e| e.node == id), scroll, (l.content.x - off.0, l.content.y - off.1), op);
                // a canvas: the app's drawing, in its content box
                if !drawings.is_empty()
                    && let Some(Value::String(name)) = ctx.get_set(id, atoms::SRC)
                    && let Some(d) = drawings.get(name.as_ref() as &str)
                    && is_kind(ctx, id, ctx.registry().find(atoms::CANVAS))
                {
                    let c = l.content;
                    d.draw(&mut dl, Rect::new(c.x - off.0, c.y - off.1, c.width, c.height), op);
                }
                // a native widget (native.rs): its own drawing, cached per node
                if let Some(n) = &native {
                    n.paint(&mut dl, crate::native::PaintArgs { ctx, layout: l, rect: r, off, opacity: op, scale: self.pixel_scale, cache: &self.text_cache, vars: self.vars_of(id), images });
                }
                if let Some(img) = &l.image {
                    let c = l.content;
                    let content = Rect::new(c.x - off.0, c.y - off.1, c.width, c.height);
                    match img {
                        Graphic::Vector(v) => v.draw(&mut dl, content, l.style.text.color, op),
                        Graphic::Pixels(p) => {
                            // the newest pixels (an image can change without a new layout)
                            let p = ctx.get_set(id, atoms::SRC).and_then(Value::as_str).and_then(|s| images.get(s)).unwrap_or(p);
                            let fit = match ctx.get(id, atoms::FIT) {
                                Ok(Value::Atom(a)) => ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default(),
                                _ => String::new(),
                            };
                            let r = fit_rect(content, p.width as f32, p.height as f32, &fit);
                            let cut = r.width > content.width + 0.01 || r.height > content.height + 0.01;
                            if cut {
                                dl.push_clip(content, 0.0);
                            }
                            // app pixels and render targets take the node's opacity too
                            dl.image_with_opacity(snapped(r), p.clone(), op);
                            if cut {
                                dl.pop_clip();
                            }
                        }
                    }
                }
                let mut child_off = off;
                if ps.clip {
                    // (corners that differ: a layer with the shape as its mask)
                    let _layered = dl.push_clip_radii(r, &crate::deco::radii(ps));
                    leave |= POP_CLIP;
                    if let Some(s) = scroll.get(&id) {
                        child_off = (off.0 + s.0, off.1 + s.1);
                    }
                }
                if leave != 0 {
                    stack.push((id, op, off, leave, snapping));
                }
                let Some(n) = ctx.node(id) else { continue };
                if l.child_space.is_some()
                    && let Some(order) = self.placed_order(ctx, scroll, id, l, child_off)
                {
                    // the order the widget that placed them asked for
                    for c in order.into_iter().rev() {
                        stack.push((c, op, child_off, 0, snapping));
                    }
                    continue;
                }
                if let Some((_, space)) = spaces.last().filter(|(node, _)| *node == id && n.children.len() > 1) {
                    // in a 3D space: from back to front
                    for c in self.depth_order(ctx, scroll, id, space, child_off).into_iter().rev() {
                        stack.push((c, op, child_off, 0, snapping));
                    }
                    continue;
                }
                for &c in n.children.iter().rev() {
                    stack.push((c, op, child_off, 0, snapping));
                }
            }
        }
        for overlay in [&self.debug, &self.highlight] {
            if let Some((node, look, font_set, fonts)) = overlay.as_ref().and_then(|d| Some((d.node?, d.look, d.font_set?, d.fonts.clone()?))) {
                self.debug_outline(&mut dl, ctx, node, look, font_set, &fonts, scroll);
            }
        }
        // forget the pictures of nodes that are layers no more
        if !chunks.is_empty() {
            chunks.retain(|_, c| c.used == clock);
        }
        self.chunks = chunks;
        self.chunk_versions = versions;
        if !self.marks.is_empty() {
            self.draw_marks(&mut dl, ctx.root());
        }
        self.stats.commands = dl.len();
        self.stats.display_list_micros = t0.elapsed().as_micros();
        self.display_list = dl;
        &self.display_list
    }

    fn scrollbar(&self, dl: &mut DisplayList, id: NodeId, off: (f32, f32), scroll: &HashMap<NodeId, (f32, f32)>) {
        let Some(l) = self.layout(id) else { return };
        if l.style.layout.overflow != L::Overflow::Scroll {
            return;
        }
        let (_, max_y) = self.max_scroll(id);
        if max_y <= 0.5 {
            return;
        }
        let sy = scroll.get(&id).map_or(0.0, |s| s.1);
        // a rubber band past an edge squeezes the thumb
        let over = (-sy).max(sy - max_y).max(0.0);
        let sy = sy.clamp(0.0, max_y);
        let h = l.rect.height;
        let thumb = ((h * h / l.content_size.1).max(24.0).min(h) - over).max(8.0);
        let y = l.rect.y - off.1 + (h - thumb) * (sy / max_y);
        // at the end of the lines: the left edge in a right-to-left node
        let bar = l.bar;
        if bar.size <= 0.0 {
            return;
        }
        let x = l.rect.x - off.0 + if l.style.text.rtl { 3.0 } else { l.rect.width - 3.0 - bar.size };
        dl.rect(Rect::new(x, y + 2.0, bar.size, thumb - 4.0), bar.radius, Fill::Solid(bar.color));
    }

    /// The topmost node under (x, y) that takes pointer input.
    pub fn hit_test(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, x: f32, y: f32) -> Option<NodeId> {
        let root = ctx.root()?;
        self.hit(ctx, scroll, root, x, y, (0.0, 0.0), false, None)
    }

    /// The topmost node under (x, y), also one that takes no pointer input
    /// (`pointer-events: none`, disabled, inert): what an inspector picks.
    pub(crate) fn pick(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, x: f32, y: f32) -> Option<NodeId> {
        let root = ctx.root()?;
        self.hit(ctx, scroll, root, x, y, (0.0, 0.0), true, None)
    }

    /// Layout coordinates of `node` to the window (`Ui::node_to_screen`):
    /// the scroll offsets and the transforms of the nodes above it, and its
    /// own transform, the way `display_list` applies them.
    pub(crate) fn node_to_screen(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId) -> Transform {
        self.to_screen(ctx, scroll, node).unwrap_or_else(|h| self.flat_transform(node, &h))
    }

    /// `node_to_screen`, or for a node inside a 3D transform the 3 x 3
    /// matrix of its plane (space3d.rs).
    fn to_screen(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId) -> Result<Transform, rf_render::effect::Homography> {
        let mut chain = vec![node];
        while let Some(p) = ctx.node(*chain.last().unwrap()).and_then(|n| n.parent) {
            chain.push(p);
        }
        // boxes are drawn at their layout place minus `off`, through `turns`
        let (mut off, mut turns) = ((0.0, 0.0), rf_render::IDENTITY);
        for &id in chain.iter().rev() {
            let Some(l) = self.layout(id) else { continue };
            match self.placement(ctx, scroll, id, l, off) {
                None => {}
                Some(Placement::Offset(moved)) => off = moved,
                // the innermost transform is applied first, as the picture is drawn
                Some(Placement::Matrix(m)) => turns = rf_render::mul(&turns, &m),
                // a 3D transform: the long way
                Some(Placement::Space { .. }) => return Err(self.node_homography(ctx, scroll, node)),
            }
            if id != node
                && l.style.paint.clip
                && let Some(s) = scroll.get(&id)
            {
                off = (off.0 + s.0, off.1 + s.1);
            }
        }
        Ok(rf_render::mul(&turns, &[1.0, 0.0, 0.0, 1.0, -off.0, -off.1]))
    }

    /// The box in the window around `r`, a rectangle in the layout
    /// coordinates of `node` (`Ui::screen_rect` for the node's own box).
    pub(crate) fn rect_to_screen(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, r: Rect) -> Rect {
        let h = match self.to_screen(ctx, scroll, node) {
            Ok(t) => return rf_render::map_rect(&t, &r),
            Err(h) => h,
        };
        // inside a 3D transform: the box around the four corners
        let corners = [(r.x, r.y), (r.x + r.width, r.y), (r.x, r.y + r.height), (r.x + r.width, r.y + r.height)].map(|(x, y)| rf_render::effect::map_point3d(&h, x, y));
        if let [Some(a), Some(b), Some(c), Some(d)] = corners {
            let (x0, y0) = (a.0.min(b.0).min(c.0).min(d.0), a.1.min(b.1).min(c.1).min(d.1));
            let (x1, y1) = (a.0.max(b.0).max(c.0).max(d.0), a.1.max(b.1).max(c.1).max(d.1));
            return Rect::new(x0, y0, x1 - x0, y1 - y0);
        }
        rf_render::map_rect(&self.node_to_screen(ctx, scroll, node), &r)
    }

    /// The window point (x, y) in the layout coordinates of `node`: exact
    /// also under 3D transforms. `None` for a node squashed to nothing, and
    /// for a point that is behind the eye.
    pub(crate) fn point_to_node(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        match self.to_screen(ctx, scroll, node) {
            Ok(t) => Some(rf_render::map_point(&rf_render::invert(&t)?, x, y)),
            Err(h) => rf_render::effect::map_point3d(&rf_render::effect::invert_homography(&h)?, x, y),
        }
    }

    /// Hook for native widgets (native.rs): the window point (x, y) seen
    /// from the content box of `node`, with the scrolling and the transforms
    /// at and above the node undone (the way `hit` walks down).
    pub(crate) fn point_in(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, x: f32, y: f32) -> (f32, f32) {
        let Some(l) = self.layout(node) else { return (x, y) };
        // (a node squashed to nothing cannot be hit: any answer will do)
        let (x, y) = self.point_to_node(ctx, scroll, node, x, y).unwrap_or((x, y));
        (x - l.content.x, y - l.content.y)
    }

    /// The names of the images that `image` nodes show on screen (inside
    /// the `viewport`, after scrolling) without `playing="false"`. Animated
    /// images not in this set wait.
    pub(crate) fn playing_images(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, viewport: (f32, f32)) -> HashSet<String> {
        let mut out = HashSet::new();
        for l in self.layouts.iter().flatten() {
            if !matches!(l.image, Some(Graphic::Pixels(_))) || ctx.get(l.id, atoms::PLAYING) == Ok(Value::Bool(false)) {
                continue;
            }
            let Some(name) = ctx.node(l.id).and_then(|n| n.get_set(atoms::SRC)).and_then(Value::as_str) else { continue };
            let r = self.rect_out(ctx, scroll, l.id, Rect::new(0.0, 0.0, l.content.width, l.content.height));
            if r.x < viewport.0 && r.y < viewport.1 && r.x + r.width > 0.0 && r.y + r.height > 0.0 {
                out.insert(name.to_string());
            }
        }
        out
    }

    /// Hook for native widgets (native.rs): the other way of `point_in`.
    /// The box in the window around `r`, a rectangle in the content box of
    /// `node`, with the scrolling and the transforms at and above the node.
    pub(crate) fn rect_out(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, r: Rect) -> Rect {
        let origin = self.layout(node).map_or((0.0, 0.0), |l| (l.content.x, l.content.y));
        self.rect_to_screen(ctx, scroll, node, Rect::new(origin.0 + r.x, origin.1 + r.y, r.width, r.height))
    }

    /// `all`: nodes that ignore the pointer count too.
    #[allow(clippy::too_many_arguments)]
    /// `space`: the 3D space of the parent, when it is `preserve-3d`.
    #[allow(clippy::too_many_arguments)]
    fn hit(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, x: f32, y: f32, off: (f32, f32), all: bool, space: Option<&crate::space3d::Space>) -> Option<NodeId> {
        let l = self.layout(id)?;
        if l.style.layout.display == L::Display::None || l.is_span {
            return None;
        }
        // a child its widget placed with opacity 0 is not there
        if l.placing.as_deref().is_some_and(|p| p.opacity <= 0.0) {
            return None;
        }
        // a transformed node is hit by the shape it is drawn with: look at
        // the point from inside the transform
        let (mut x, mut y, mut off) = (x, y, off);
        // the 3D space this node gives its children
        let mut inner = None;
        match self.placement(ctx, scroll, id, l, off) {
            None => {}
            Some(Placement::Offset(moved)) => off = moved,
            Some(Placement::Matrix(m)) => (x, y) = rf_render::map_point(&rf_render::invert(&m)?, x, y),
            Some(Placement::Space { matrix, flatten, backface_hidden }) => {
                use rf_render::effect as fx;
                let point = match space {
                    Some(s) if !flatten => s.point,
                    _ => (x, y),
                };
                let matrix = crate::space3d::total(space, &matrix, flatten);
                let h = fx::homography(&matrix);
                if backface_hidden && fx::faces_away(&h) {
                    return None;
                }
                // (a point behind the eye hits nothing)
                (x, y) = fx::map_point3d(&fx::invert_homography(&h)?, point.0, point.1)?;
                if crate::space3d::shares(l) {
                    inner = Some(crate::space3d::Space { matrix, point });
                }
            }
        }
        let r = Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height);
        let inside = x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height;
        if l.style.paint.clip && !inside {
            return None;
        }
        // outside the node's `clip-path` nothing of it is drawn or hit
        if let Some(shape) = l.style.paint.effects.as_deref().and_then(|e| e.clip_path.as_ref())
            && !shape.contains(r.width, r.height, x - r.x, y - r.y)
        {
            return None;
        }
        // the clip of a node placed by a native widget: nothing outside it is hit
        if let Some(c) = l.clip
            && !(x >= r.x + c.x && y >= r.y + c.y && x < r.x + c.x + c.width && y < r.y + c.y + c.height)
        {
            return None;
        }
        let mut child_off = off;
        if l.style.paint.clip
            && let Some(s) = scroll.get(&id) {
                child_off = (off.0 + s.0, off.1 + s.1);
            }
        // children paint after their parent, so the last child is on top
        let children = &ctx.node(id)?.children;
        if l.child_space.is_some()
            && let Some(order) = self.placed_order(ctx, scroll, id, l, child_off)
        {
            // the child painted last is on top
            for c in order.into_iter().rev() {
                if let Some(h) = self.hit(ctx, scroll, c, x, y, child_off, all, inner.as_ref()) {
                    return Some(h);
                }
            }
            return (inside && (all || !l.ignores_pointer)).then_some(id);
        }
        if let Some(s) = inner.as_ref().filter(|_| children.len() > 1) {
            // in a 3D space the front child is painted last
            for c in self.depth_order(ctx, scroll, id, &s.matrix, child_off).into_iter().rev() {
                if let Some(h) = self.hit(ctx, scroll, c, x, y, child_off, all, inner.as_ref()) {
                    return Some(h);
                }
            }
            return (inside && (all || !l.ignores_pointer)).then_some(id);
        }
        for &c in children.iter().rev() {
            if let Some(h) = self.hit(ctx, scroll, c, x, y, child_off, all, inner.as_ref()) {
                return Some(h);
            }
        }
        (inside && (all || !l.ignores_pointer)).then_some(id)
    }

    pub fn dump(&self, ctx: &Context, language: Option<&HashMap<String, String>>) -> String {
        let mut out = String::new();
        let Some(root) = ctx.root() else { return "(no root)\n".into() };
        let mut stack = vec![(root, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            let ty = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
            let _ = write!(out, "{}{}", "  ".repeat(depth), ty);
            if let Some(Value::String(s)) = n.get_set(atoms::ID) {
                let _ = write!(out, " #{s}");
            }
            if let Some(Value::String(s)) = n.get_set(atoms::CLASS) {
                for c in s.split_whitespace() {
                    let _ = write!(out, " .{c}");
                }
            }
            if let Some(l) = self.layout(id) {
                let r = l.rect;
                let _ = write!(out, " [{} {} {}x{}]", r.x, r.y, r.width, r.height);
            }
            // sorted by name, so the dump does not change when atom ids do
            let mut props: Vec<(Arc<str>, &Value)> = n
                .props
                .iter()
                .filter(|(a, _)| *a != atoms::ID && *a != atoms::CLASS)
                .map(|(a, v)| (ctx.atom_name(*a).unwrap_or_default(), v))
                .collect();
            props.sort_by(|x, y| x.0.cmp(&y.0));
            for (name, v) in props {
                let _ = write!(out, " {name}={}", fmt_value(ctx, v));
            }
            if n.get_set(atoms::TEXT_KEY).is_some() {
                let _ = write!(out, " shown={:?}", resolve_text(ctx, id, language));
            }
            out.push('\n');
            for &c in n.children.iter().rev() {
                stack.push((c, depth + 1));
            }
        }
        out
    }
}

pub(crate) fn fmt_value(ctx: &Context, v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::String(s) => format!("{:?}", &**s),
        Value::Color(c) => format!("#{:06x}{:02x}", c & 0xFF_FFFF, c >> 24),
        Value::Length(l) => l.to_string(),
        Value::Edges(e) => format!("{} {} {} {}", e[0], e[1], e[2], e[3]),
        Value::Atom(a) => ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default(),
        Value::Node(n) => format!("node:{:x}", n.0),
    }
}

impl Badge {
    /// A frame around `r` (the container's box) and the label in its top
    /// right corner, over the document's own drawing.
    fn draw(&self, dl: &mut DisplayList, r: Rect) {
        const COLOR: u32 = 0xFFD9_7706;
        dl.border(r, 0.0, 2.0, COLOR);
        let (w, h) = (self.size.0 + 10.0, self.size.1 + 4.0);
        let bg = Rect::new(r.x + r.width - w, r.y, w, h);
        dl.rect(bg, 0.0, Fill::Solid(COLOR));
        let glyphs = self.glyphs.iter().map(|g| GlyphInstance { x: bg.x + 5.0 + g.x, y: bg.y + 2.0 + g.y, ..*g }).collect();
        dl.glyphs(0xFFFF_FFFF, glyphs);
    }
}
