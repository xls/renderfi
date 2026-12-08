//! Work done once per frame on the owner thread:
//! CSS cascade -> styles -> layout -> text -> display list.
//! Also hit testing, because it walks the same tree in the same order.

use crate::FontSet;
use crate::match_memo::{MatchMemo, NO_CHAIN, TOP};
use crate::animate::Animator;
use crate::scrollbar::{Axis, BarGeom, ContainerBar, Scrollbar, ScrollbarStyle};
use crate::vectors::{Graphic, VectorStore, fit_rect};
use rf_core::style::{self, ComputedStyle, FontFamily, TextAlign, TextStyle, VerticalAlign};
use rf_core::{Atom, Context, NodeId, TypeId, Value, atoms};
use rf_layout as L;
use rf_markup::{AncestorFilter, Change, Declaration, Element, Invalidation, StyleIndex, Targets, Vars};
use rf_render::{DisplayList, Fill, GlyphInstance, Rect, Transform, with_opacity};
use rf_text::{FontCollection, FontId, InlineAlign, InlineBox, InlineKind, LayoutOptions, Span, TextLayout};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use rf_util::{FastMap, FastSet};
use rf_util::time::Instant;

#[path = "anchor_pos.rs"]
mod anchor_pos;
#[path = "containing.rs"]
mod containing;
#[path = "lift.rs"]
mod lift;

/// The work of all updates so far, as counts. A frame can be more than
/// one update (`FrameStats` has the last one), and a test of what a
/// change costs wants all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Totals {
    /// Rounds of style and layout (`FrameState::update_once`) that did work.
    pub updates: u64,
    /// Nodes that got a new style.
    pub styled: u64,
    /// Of those, the nodes whose selectors were matched again.
    pub matched: u64,
    /// Of the matched nodes, those whose stable rules came from the match memo.
    pub memo_hits: u64,
    /// Rules asked about a node: selectors run for the cascade (not the
    /// rules that the filters passed over), rules filed under a class
    /// that a node was asked for, and `:has()` rules tested for a change
    /// of the tree.
    pub rule_tests: u64,
    /// Sheets made: the cascade of the declarations of a node's rules.
    /// The other nodes took a sheet that an alike node had made.
    pub sheets: u64,
    /// Styles computed from a sheet. The other nodes took a style that an
    /// alike node had.
    pub computed: u64,
    /// Nodes whose names (tag, id, classes, properties) were read for the
    /// set of names in use (`NamesInUse`).
    pub named: u64,
    /// The work of the lists of lifted nodes (lift.rs): nodes looked at on
    /// the path and lifted nodes whose entry was made.
    pub lifted: u64,
}

/// What all updates of one frame did ([`crate::Ui::frame_work`]). A
/// frame is often more than one update: the app's loop asks
/// `needs_render` (an update, and at times one more inside it for what
/// the first one made: generated nodes, observers), then `prepare_frame`
/// (an update for what the app wrote in between). [`FrameStats`] of
/// [`crate::Ui::stats`] is the last one alone, often the smallest.
///
/// A frame starts with the first update after a display list was made,
/// and ends with its display list. An update that found nothing to do
/// does not count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameWork {
    /// The updates of the frame that did work.
    pub updates: usize,
    /// The sums over these updates: the times, and the counts of nodes
    /// styled, matched, laid out, measured and shaped. `nodes` is the
    /// last update's, `relayout` is true when one of them laid out. The
    /// numbers of the display list and the renderer are the frame's (0
    /// for a list that was used again as it was).
    pub sum: FrameStats,
    /// The update that took the longest (`layout_micros`), alone.
    pub largest: FrameStats,
}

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
    /// Of those, the nodes whose selectors were matched again (the others
    /// reused what the stylesheets gave them before).
    pub matched: usize,
    /// Of the matched nodes, those whose stable rules came from the match
    /// memo: alike nodes matched before (see match_memo.rs).
    pub memo_hits: usize,
    /// Of the styled nodes, those below a change of custom properties
    /// that kept their style: their values read none of the properties
    /// that changed, so only the new properties were passed on to their
    /// children.
    pub passed: usize,
    /// Nodes laid out in the update. The others kept their layout: a
    /// change ends at the first node above it that keeps its size.
    pub laid_out: usize,
    /// Sizes the layout worked out in the update (a node can be measured
    /// more than once: for its smallest, its widest and its final size).
    /// Sizes that the layout cache had are not counted.
    pub measured: usize,
    /// Texts shaped in the update: text that was not shaped before, or not
    /// for a long time. Text that is in the text cache is not shaped again.
    pub shaped: usize,
    /// Nodes whose commands the last display list recorded. A node in a
    /// kept piece that was used again is not counted.
    pub painted: usize,
    /// Kept pieces the last display list used again (kept.rs).
    pub reused: usize,
}

/// Layout result of one node.
#[derive(Clone, Debug)]
pub struct NodeLayout {
    pub id: NodeId,
    /// Border box in viewport coordinates (scrolling not applied).
    pub rect: Rect,
    /// Content box (inside border and padding), viewport coordinates. For
    /// an `input`: the box of its line, in the middle of the content box
    /// (see `field_line`).
    pub content: Rect,
    /// Size of the children's area, for scrolling.
    pub content_size: (f32, f32),
    /// Shared by nodes with the same style (see `FrameState::share_style`):
    /// rows and cells of a list keep one copy.
    pub style: Arc<ComputedStyle>,
    /// Laid-out text of text nodes; positions are relative to `content`.
    pub text: Option<Arc<TextLayout>>,
    /// The `cursor` property (inherited).
    pub cursor: Atom,
    /// `pointer-events: none`, `disabled` or `inert` (inherited down the tree).
    pub ignores_pointer: bool,
    /// Why (`POINTER_NONE`, `POINTER_OFF`): what the children inherit.
    pub(crate) pointer: u8,
    /// The node was the first or the last child when it was styled
    /// (`edge_bits`): rules with `:first-child` saw that.
    pub(crate) edges: u8,
    /// `inert` here or above: no pointer, no keys, no focus, not in the
    /// accessibility tree.
    pub inert: bool,
    /// `modal` (or the attribute `aria-modal="true"`): the node is a focus
    /// scope (see `Ui::modal_scope`).
    pub modal: bool,
    /// The focus scope comes from `aria-modal="true"` alone, not from
    /// `modal`: it holds the keyboard focus and hides the rest from the
    /// accessibility tree, but the nodes outside it still take the
    /// pointer (as in a browser).
    pub aria_modal: bool,
    /// An empty `input` showing its placeholder.
    pub placeholder: bool,
    /// Text fields (`input`, `textarea`): the text by paragraph, for
    /// editing and painting. A textarea has only this, not `text`.
    pub field: Option<Arc<rf_text::TextBlock>>,
    /// The lines of `text-decoration`, from the top left of the text.
    /// (Boxed: few nodes have any.)
    pub(crate) decorations: Option<Box<[Decoration]>>,
    /// This node is a span inside a text node: it has no box of its own.
    pub is_span: bool,
    /// A transition or animation is changing the `transform` in this frame.
    pub transform_animating: bool,
    /// A transition or animation is changing a property that moves or
    /// sizes boxes (`width`, `font-size`, ...) in this frame. The node and
    /// what is in it are drawn off the pixel grid while it does (text
    /// unhinted, on quarter pixels), so they move smoothly; at rest they
    /// are sharp on the grid again.
    pub layout_animating: bool,
    /// The node has a place in the layout. False for a node that only has
    /// a style so far (`FrameState::layout` does not show it).
    pub(crate) placed: bool,
    /// The node or one above it is `display: none`. A node that is not
    /// hidden any more appears: its transitions start from its starting
    /// style (`@starting-style`).
    pub(crate) hidden: bool,
    /// What few nodes have (images, rich text, clips, scroll bars): kept
    /// apart, so that a plain box stays small. `None`: all of it empty.
    rare: Option<Box<Rare>>,
}

/// The parts of a `NodeLayout` few nodes use.
#[derive(Clone, Debug)]
struct Rare {
    image: Option<Graphic>,
    icon: Option<Arc<str>>,
    bar: ScrollbarStyle,
    spans: Vec<(usize, NodeId)>,
    /// (byte offset in the text, node) of each box in the text.
    inlines: Vec<(usize, NodeId)>,
    clip: Option<Rect>,
    placing: Option<Box<crate::native::Placing>>,
    child_space: Option<Box<crate::native::ChildSpace>>,
    /// How the first line and letter of the text are drawn (first_line.rs).
    first: Option<Arc<crate::first_line::FirstPaint>>,
    /// How the placeholder is drawn, when `::placeholder` rules style it
    /// (placeholder.rs).
    placeholder: Option<Box<crate::placeholder::Look>>,
}

impl Default for Rare {
    fn default() -> Self {
        Rare { image: None, icon: None, bar: ScrollbarStyle::DEFAULT, spans: Vec::new(), inlines: Vec::new(), clip: None, placing: None, child_space: None, first: None, placeholder: None }
    }
}

impl NodeLayout {
    /// The image of an `svg` or `image` node.
    pub fn image(&self) -> Option<&Graphic> {
        self.rare.as_ref()?.image.as_ref()
    }

    /// Rich text: (end byte, span node) per piece, for per-span colors.
    pub fn spans(&self) -> &[(usize, NodeId)] {
        self.rare.as_ref().map_or(&[], |r| &r.spans)
    }

    /// A clip around the node and what is inside it, from its border box's
    /// top left corner: a native widget placed it with
    /// `Children::place_clipped` (an empty one: the widget did not place
    /// it). Paint and hit tests stop at its edges; a node cut away whole
    /// is not in the accessibility tree.
    pub fn clip(&self) -> Option<Rect> {
        self.rare.as_ref()?.clip
    }

    /// A native widget placed the node with `Children::place_with`: the
    /// transform and opacity it is drawn with (placing.rs).
    pub(crate) fn placing(&self) -> Option<&crate::native::Placing> {
        self.rare.as_ref()?.placing.as_deref()
    }

    /// For a native widget that places its children: how they are drawn
    /// together (`native::ChildSpace`).
    pub(crate) fn child_space(&self) -> Option<&crate::native::ChildSpace> {
        self.rare.as_ref()?.child_space.as_deref()
    }

    pub(crate) fn set_placing(&mut self, placing: Option<crate::native::Placing>) {
        self.edit_rare(placing.is_none(), |r| r.placing = placing.map(Box::new));
    }

    pub(crate) fn set_child_space(&mut self, space: crate::native::ChildSpace) {
        self.edit_rare(false, |r| r.child_space = Some(Box::new(space)));
    }

    /// CSS `icon` of an `svg` node: shown in place of its `src`.
    pub(crate) fn icon(&self) -> Option<&Arc<str>> {
        self.rare.as_ref()?.icon.as_ref()
    }

    /// The look of the scroll bars of a scroll container (the skin's
    /// `--rf-scrollbar-*` variables).
    pub(crate) fn bar(&self) -> ScrollbarStyle {
        self.rare.as_ref().map_or(ScrollbarStyle::DEFAULT, |r| r.bar)
    }

    /// How the first line and the first letter of the text are drawn
    /// (`::first-line`, `::first-letter`; first_line.rs).
    pub(crate) fn first(&self) -> Option<&crate::first_line::FirstPaint> {
        self.rare.as_ref()?.first.as_deref()
    }

    /// How the placeholder of a field is drawn (only when it shows it):
    /// in the look of its `::placeholder` rules, else in its own style
    /// (placeholder.rs).
    pub(crate) fn placeholder_look(&self) -> Option<crate::placeholder::Look> {
        if !self.placeholder {
            return None;
        }
        let own = self.rare.as_ref().and_then(|r| r.placeholder.as_deref()).copied();
        Some(own.unwrap_or_else(|| crate::placeholder::Look::of(None, &self.style.text, true)))
    }

    /// The boxes that flow in this node's text, in the order of
    /// `text.inlines`: (the byte offset they stand before, node).
    pub(crate) fn inlines(&self) -> &[(usize, NodeId)] {
        self.rare.as_ref().map_or(&[], |r| &r.inlines)
    }

    /// Change the rare parts; `empty`: the change only empties them (then
    /// nothing is made for a node that has none).
    fn edit_rare(&mut self, empty: bool, f: impl FnOnce(&mut Rare)) {
        if empty && self.rare.is_none() {
            return;
        }
        f(self.rare.get_or_insert_default());
    }
}

/// One line of a `text-decoration`: an underline, an overline or a line
/// through one piece of one text line.
#[derive(Clone, Debug)]
pub(crate) struct Decoration {
    /// From the top left of the text.
    pub rect: Rect,
    /// text-decoration-style (see `TextStyle::decoration_style`).
    pub style: u8,
    /// The node whose style gives the color (the text node or a span).
    pub node: NodeId,
    /// A wavy line: its shape, made with the layout so backends keep it
    /// rasterized (paths are cached by id).
    pub wave: Option<Arc<rf_render::Path>>,
    /// The color of a line of the first line or letter (first_line.rs),
    /// which `node` does not give; 0: `node`'s color.
    pub color: u32,
    /// Whole pixels from the line's baseline down to `rect` (`rect.y` is
    /// the baseline plus this). Painting puts the baseline on the pixel row
    /// the glyphs go to and the line this many rows from it, so every line
    /// of a text has its decoration the same rows away.
    pub drop: f32,
}

impl PartialEq for Decoration {
    fn eq(&self, o: &Decoration) -> bool {
        // (two waves of one shape are equal, whatever their ids)
        (self.rect, self.style, self.node, self.color, self.drop) == (o.rect, o.style, o.node, o.color, o.drop) && self.wave.as_ref().map(|w| &w.verbs) == o.wave.as_ref().map(|w| &w.verbs)
    }
}

/// The text-decoration-style number of `wavy`.
pub(crate) const DECORATION_WAVY: u8 = 4;

/// The most points on the middle line of a wavy line ([`wave_path`]): 16
/// per wave length up to lines of about 100 000 pixels.
const WAVE_POINTS: i64 = 1 << 18;

/// The shape of a wavy line drawn in `r` (from the top left of the text):
/// a wave of the line's thickness around the middle of `r`, as a band to
/// fill. Its wave length and height grow with the thickness. The phase
/// comes from x, so the pieces of one text line join; the ends are cut
/// straight at the edges of `r`.
fn wave_path(r: Rect) -> rf_render::Path {
    use rf_render::PathVerb::{Close, LineTo, MoveTo};
    let t = r.height.max(1.0);
    // wave length, height of the middle line above and below, half thickness
    let (len, amp, half) = (6.0 * t, t, t * 0.5);
    let mid = r.y + r.height * 0.5;
    let (x0, x1) = (r.x, r.x + r.width);
    let k = std::f32::consts::TAU / len;
    // points on the middle line, 16 per wave length, and the end; a line
    // longer than a screen can show (a huge `letter-spacing`) gets fewer
    // per wave, so its cost has a limit
    let step = (len / 16.0).max((x1 - x0) / WAVE_POINTS as f32);
    if !(step.is_finite() && x0.is_finite() && x1.is_finite()) {
        return rf_render::Path::new(Vec::new());
    }
    let first = (x0 / step).floor() as i64;
    let last = (x1 / step).ceil() as i64;
    let mut top = Vec::with_capacity((last - first + 1).max(0) as usize);
    let mut bottom = Vec::with_capacity(top.capacity());
    for i in first..=last {
        let x = (i as f32 * step).max(x0).min(x1);
        let (sin, cos) = (k * x).sin_cos();
        let (y, slope) = (mid + amp * sin, amp * k * cos);
        // the normal of the line, times half the thickness
        let n = half / (1.0 + slope * slope).sqrt();
        let (nx, ny) = (-slope * n, n);
        top.push(((x - nx).max(x0).min(x1), y - ny));
        bottom.push(((x + nx).max(x0).min(x1), y + ny));
    }
    let mut verbs = Vec::with_capacity(top.len() * 2 + 1);
    verbs.extend(top.iter().enumerate().map(|(i, &(x, y))| if i == 0 { MoveTo(x, y) } else { LineTo(x, y) }));
    verbs.extend(bottom.iter().rev().map(|&(x, y)| LineTo(x, y)));
    verbs.push(Close);
    rf_render::Path::new(verbs)
}

/// The decoration lines of a laid-out text: one per text line and piece
/// that has a `text-decoration-line`. `pieces`: (end byte, node, style).
/// The pieces before byte `first` are styled by `::first-line` or
/// `::first-letter`: their lines keep the color of the piece's style.
/// Underlines and overlines leave gaps where glyphs cross them, unless
/// `text-decoration-skip-ink` is `none` (skip_ink.rs).
fn decorations(fonts: &FontCollection, set: &FontSet, tl: &TextLayout, pieces: &[(usize, NodeId, TextStyle)], first: usize, ink: &mut crate::skip_ink::InkCache) -> Vec<Decoration> {
    let mut out = Vec::new();
    let mut clear = Vec::new();
    let mut start = 0;
    for &(end, node, st) in pieces {
        let from = std::mem::replace(&mut start, end);
        let lines = st.bits & TextStyle::DECORATION;
        if lines == 0 {
            continue;
        }
        // what the font says about its lines, else shares of the font size
        let m = fonts.get(font_for(fonts, set, &st)).map(|f| f.metrics()).unwrap_or_default();
        let k = st.font_size / m.units_per_em.max(1) as f32;
        let auto = if m.underline_thickness > 0.0 { m.underline_thickness * k } else { st.font_size / 15.0 };
        let rare = st.rare();
        let thick = rare.thickness(st.font_size).unwrap_or(auto.max(1.0));
        // tops of the lines, px above the baseline. The underline: where
        // the font puts it, or `text-underline-offset` below the baseline;
        // with `text-underline-position: under` below the descenders
        let auto_under = if m.underline_thickness > 0.0 { m.underline_position * k } else { -st.font_size * 0.1 };
        let edge = if st.bits & TextStyle::UNDERLINE_UNDER != 0 { if m.units_per_em > 0 { m.descender * k } else { -st.font_size * 0.2 } } else { 0.0 };
        let under = match rare.underline_offset(st.font_size) {
            Some(offset) => edge - offset,
            None if st.bits & TextStyle::UNDERLINE_UNDER != 0 => edge,
            None => auto_under,
        };
        let through = if m.strikeout_thickness > 0.0 { m.strikeout_position * k } else { st.font_size * 0.3 };
        let over = if m.units_per_em > 0 { m.ascender * k } else { st.font_size * 0.9 };
        let color = match from < first {
            true => Some(rare.decoration_color).filter(|c| c >> 24 != 0).unwrap_or(st.color),
            false => 0,
        };
        // (1: text-decoration-skip-ink: none)
        let skip = (st.bits & TextStyle::SKIP_INK) >> TextStyle::SKIP_INK_SHIFT != 1;
        for (li, line) in tl.lines.iter().enumerate() {
            let (a, z) = (from.max(line.start), end.min(line.end));
            if a >= z {
                continue;
            }
            tl.line_range(li, a, z, &mut |x0, x1| {
                for (bit, up) in [(TextStyle::UNDERLINE, under), (TextStyle::OVERLINE, over), (TextStyle::LINE_THROUGH, through)] {
                    if lines & bit != 0 && x1 > x0 {
                        // whole pixels from the baseline: painting counts them from
                        // the row the glyphs' baseline goes to (`paint_decorations`)
                        let drop = (-up).round();
                        let y = line.baseline - st.rise + drop;
                        let style = st.decoration_style() as u8;
                        let mut push = |x0: f32, x1: f32| {
                            let rect = Rect::new(x0, y, x1 - x0, thick);
                            let wave = (style == DECORATION_WAVY).then(|| Arc::new(wave_path(rect)));
                            out.push(Decoration { rect, style, node, wave, color, drop });
                        };
                        // (a wave is as high as three lines: cut at every
                        // letter it would be bits; it and a line through stay whole)
                        if !skip || bit == TextStyle::LINE_THROUGH || style == DECORATION_WAVY {
                            push(x0, x1);
                            continue;
                        }
                        // the height the line's ink takes: a double line is higher
                        let (top, bottom) = if style == 1 { (y, y + 3.0 * thick) } else { (y, y + thick) };
                        let glyphs = tl.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
                        ink.clear_pieces(fonts, glyphs, x0, x1, top, bottom, thick.max(1.0), &mut clear);
                        for &(a, z) in &clear {
                            push(a, z);
                        }
                    }
                }
            });
        }
    }
    out
}

/// A [`Decoration`] that is the box of a span (its background and border),
/// with the bits [`SPAN_START`] and [`SPAN_END`] for the ends it has.
pub(crate) const SPAN_BOX: u8 = 0x80;
/// The piece of a span's box has its start (left) side.
pub(crate) const SPAN_START: u8 = 1;
/// The piece of a span's box has its end (right) side.
pub(crate) const SPAN_END: u8 = 2;

/// The pieces of the box of span `node` (style `s`), whose text is the
/// bytes `a..z` of `tl`: one per line it is on, around its letters (the
/// font's ascent and descent) and its padding and border. With
/// `box-decoration-break: slice` only the first piece has the start side
/// and only the last the end side; with `clone` every piece has both.
/// The left side of the first box in line `li` of `tl` that stands after
/// the letters of `node` and is not inside it (`boxes`: the node of each
/// entry of `tl.inlines`, `NodeId::NULL` for the room of a margin, border
/// or padding), right of `from`: the end of the node's piece on that line.
/// A box sits in the text where the next letter is, so the run of a piece
/// that ends before an inline-block would take the box in (gap 182).
fn box_after(ctx: &Context, tl: &TextLayout, boxes: &[NodeId], li: usize, node: NodeId, from: f32) -> Option<f32> {
    tl.inlines
        .iter()
        .zip(boxes)
        .filter(|(p, c)| p.line == li && p.x > from + 0.01 && **c != NodeId::NULL && **c != node && !is_below(ctx, **c, node))
        .map(|(p, _)| p.x)
        .reduce(f32::min)
}

#[allow(clippy::too_many_arguments)]
fn span_boxes(ctx: &Context, fonts: &FontCollection, set: &FontSet, tl: &TextLayout, boxes: &[NodeId], node: NodeId, s: &ComputedStyle, a: usize, z: usize, out: &mut Vec<Decoration>) {
    let st = &s.text;
    let m = fonts.get(font_for(fonts, set, st)).map(|f| f.metrics()).unwrap_or_default();
    let k = st.font_size / m.units_per_em.max(1) as f32;
    let (asc, desc) = if m.units_per_em > 0 { (m.ascender * k, -m.descender * k) } else { (st.font_size * 0.9, st.font_size * 0.25) };
    let (b, p) = (s.layout.border, s.layout.padding);
    let (top, bottom) = (b.top + px(p.top), b.bottom + px(p.bottom));
    let (left, right) = (b.left + px(p.left), b.right + px(p.right));
    let clone = st.bits & TextStyle::DECORATION_CLONE != 0;
    let mut pieces: Vec<(f32, f32, f32, f32)> = Vec::new();
    for (li, line) in tl.lines.iter().enumerate() {
        // (an empty span still has a place: its ends' room is on this line)
        let (from, to) = (a.max(line.start), z.min(line.end));
        if from > to || (from == to && !(a == z && (line.start..=line.end).contains(&a))) {
            continue;
        }
        let (mut x0, mut x1) = (f32::INFINITY, f32::NEG_INFINITY);
        tl.line_range(li, from, to, &mut |l, r| {
            (x0, x1) = (x0.min(l), x1.max(r));
        });
        if x0 > x1 {
            continue;
        }
        // (not over a box after it: an inline-block that follows)
        if !st.rtl && let Some(cut) = box_after(ctx, tl, boxes, li, node, x0) {
            x1 = x1.min(cut);
        }
        let y = line.baseline - st.rise;
        pieces.push((x0, x1, y - asc - top, y + desc + bottom));
    }
    let n = pieces.len();
    let rtl = st.rtl;
    for (i, (x0, x1, y0, y1)) in pieces.into_iter().enumerate() {
        let (first, last) = (clone || i == 0, clone || i + 1 == n);
        // (the start is the right side in right-to-left text)
        let (has_left, has_right) = if rtl { (last, first) } else { (first, last) };
        let x0 = if has_left { x0 - left } else { x0 };
        let x1 = if has_right { x1 + right } else { x1 };
        let bits = SPAN_BOX | if has_left { SPAN_START } else { 0 } | if has_right { SPAN_END } else { 0 };
        out.push(Decoration { rect: Rect::new(x0, y0, x1 - x0, y1 - y0), style: bits, node, wave: None, color: 0, drop: 0.0 });
    }
}

/// The box of each piece of a text (`spans`: the end byte and the node of
/// each piece, in order) in the window: around its run of letters and the
/// runs of the pieces inside it, on all its lines; on each line from the
/// top to the bottom of its own font where its letters stand (the content
/// area of CSS: the ascent and descent of the piece's font, not the
/// line's height). A piece with `display: block` is a block of lines: as
/// wide as the text, from the top of its first line to the bottom of its
/// last. `style` gives a piece's text style and its room ([`PieceRoom`]).
/// The box is the border box of CSS: it has the piece's border and
/// padding (also above and below the font's area), and not its margin,
/// nor the room of the margins of the pieces around it. The margin boxes
/// of the atomic inlines inside it (`boxes`: an svg, an img, an
/// inline-block) are in it, at its start, in its middle or at its end, and
/// those of the boxes around it are not. A piece's line break after its letters adds nothing (`None`:
/// the box of its first entry holds). `None` where it is not known
/// (vertical text, no lines): the piece then has the text's box.
#[allow(clippy::too_many_arguments)]
fn piece_boxes(ctx: &Context, text: NodeId, fonts: &FontCollection, set: &FontSet, style: &dyn Fn(NodeId) -> Option<PieceRoom>, spans: &[(usize, NodeId)], boxes: &[TextBox], tl: Option<&TextLayout>, ts: &TextStyle, content: Rect) -> Vec<Option<Rect>> {
    let Some(tl) = tl.filter(|_| !ts.vertical() && ts.writing_mode() == 0) else { return vec![None; spans.len()] };
    let mut out = Vec::with_capacity(spans.len());
    for (k, &(end, node)) in spans.iter().enumerate() {
        let start = if k == 0 { 0 } else { spans[k - 1].0 };
        // (a piece on the lines past a line clamp: as laid out with no
        // clamp, below the box, which clips it)
        let tl = match (&tl.unclamped, tl.lines.last()) {
            (Some(full), Some(last)) if start >= last.end => &**full,
            _ => tl,
        };
        // (the pieces inside it come right after it)
        let last = spans[k + 1..].iter().take_while(|&&(_, n)| ctx.tree().is_ancestor(node, n)).last().map_or(end, |e| e.0);
        let own = style(node);
        let block = own.is_some_and(|s| s.block);
        let area = own.map(|s| content_area(fonts, set, &s.text));
        let room = own.unwrap_or(PieceRoom { text: *ts, block: false, edges: [0.0; 2], margin: [0.0; 2], above: 0.0, below: 0.0 });
        // (the room that the pieces around it take on its lines: what is
        // inside it stays in its box, what is outside is taken out)
        // (the line break after a box on a line of its own has the box's
        // node: it is no piece, its room is not in the line)
        let edges_of = |j: usize| if boxes.iter().any(|b| b.node == spans[j].1) { 0.0 } else { style(spans[j].1).map_or(0.0, |r| r.edges[0]) };
        let start_of = |j: usize| if j == 0 { 0 } else { spans[j - 1].0 };
        let sub_end = k + 1 + spans[k + 1..].iter().take_while(|&&(_, n)| ctx.tree().is_ancestor(node, n)).count();
        let mut inner_in = 0.0;
        for (j, &(_, n)) in spans.iter().enumerate().take(sub_end).skip(k + 1) {
            if start_of(j) > start {
                break;
            }
            if n != node {
                inner_in += edges_of(j);
            }
        }
        let mut outer_out = 0.0;
        // (the pieces that start where it ends, and those around it that end there)
        let mut j = sub_end;
        while j < spans.len() && start_of(j) == last {
            outer_out += edges_of(j);
            j += 1;
        }
        let mut up = ctx.node(node).and_then(|n| n.parent);
        while let Some(a) = up.filter(|&a| a != text) {
            if spans.get(sub_end).is_some_and(|&(_, n)| ctx.tree().is_ancestor(a, n)) {
                break;
            }
            outer_out += style(a).map_or(0.0, |r| r.edges[1]);
            up = ctx.node(a).and_then(|n| n.parent);
        }
        let mut fragments = Vec::new();
        let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        // (a line break after a piece that came before: nothing more)
        if spans[..k].iter().any(|&(_, n)| n == node) {
            out.push(None);
            continue;
        }
        for (li, line) in tl.lines.iter().enumerate() {
            if block {
                // (a block of lines: the whole width, the whole lines it
                // is on, also those of only boxes)
                if line.start < last.max(start + 1) && start < line.end.max(line.start + 1) {
                    (x0, x1) = (0.0, content.width);
                    (y0, y1) = (y0.min(line.top), y1.max(line.top + line.height));
                }
                continue;
            }
            let (from, to) = (start.max(line.start), last.min(line.end));
            // (no letters of it on this line: the boxes of it there, if any)
            let only_boxes = from >= to;
            let (mut b0, mut b1) = (f32::INFINITY, f32::NEG_INFINITY);
            if only_boxes {
                for b in boxes.iter().filter(|b| b.line == li && (start..=last).contains(&b.offset) && ctx.tree().is_ancestor(node, b.node)) {
                    (b0, b1) = (b0.min(b.x), b1.max(b.x + b.width));
                }
                if b0 > b1 {
                    continue;
                }
            }
            // (its baseline: the line's, raised; or its own line's, from the
            // top of the line, with `vertical-align: top`)
            let (top, bottom) = match area {
                Some(a) => {
                    let base = if a.top { line.top + a.lead + a.asc } else { line.baseline - a.rise };
                    (base - a.asc.round(), base + a.desc.round())
                }
                None => (line.top, line.top + line.height),
            };
            if only_boxes {
                fragments.push((b0, b1, top - room.above, bottom + room.below, true, true));
                continue;
            }
            let (mut l0, mut l1) = (f32::INFINITY, f32::NEG_INFINITY);
            tl.line_range(li, from, to, &mut |l, r| {
                (l0, l1) = (l0.min(l), l1.max(r));
            });
            if l0 <= l1 {
                // (a line with a run right to left: the gaps are not in the
                // order of the text there, the room is not taken out)
                let a = tl.runs.partition_point(|r| r.line < li);
                let rtl = tl.runs[a..].iter().take_while(|r| r.line == li).any(|r| r.is_rtl());
                if !rtl {
                    // (a box stands before the letter at its offset, and the
                    // carets do not see it: the boxes of this piece at its
                    // start are before `l0`, those of others at its end
                    // before `l1`)
                    for b in boxes.iter().filter(|b| b.line == li) {
                        let mine = ctx.tree().is_ancestor(node, b.node);
                        if mine && b.offset == from && from == start {
                            l0 -= b.width;
                        } else if !mine && b.offset == to {
                            l1 -= b.width;
                        }
                    }
                }
                // (not over a box after it that is not inside it: an
                // inline-block that follows, gap 182)
                if !rtl && let Some(cut) = boxes.iter().filter(|b| b.line == li && b.x > l0 + 0.01 && !ctx.tree().is_ancestor(node, b.node)).map(|b| b.x).reduce(f32::min) {
                    l1 = l1.min(cut);
                }
                fragments.push((l0, l1, top - room.above, bottom + room.below, !rtl, false));
            }
        }
        // (the first fragment has the start side, the last the end side:
        // the room of the margins is taken out, that of the border and
        // padding stays)
        let n = fragments.len();
        let bp_start = room.edges[0] - room.margin[0];
        for (i, &(mut l0, mut l1, top, bottom, ltr, only_boxes)) in fragments.iter().enumerate() {
            if ltr && i == 0 {
                l0 -= inner_in + bp_start;
            }
            // (a fragment of boxes ends at the last box: then its own
            // border and padding)
            if ltr && i + 1 == n {
                l1 = if only_boxes { l1 + room.edges[1] - room.margin[1] } else { l1 - outer_out - room.margin[1] };
            }
            (x0, x1) = (x0.min(l0), x1.max(l1));
            (y0, y1) = (y0.min(top), y1.max(bottom));
        }
        if x0 > x1 {
            // (no letters: where it stands, no wide)
            let (x, top, h) = tl.caret(start);
            (x0, x1, y0, y1) = (x, x, top, top + h);
        }
        out.push(Some(Rect::new(content.x + x0, content.y + y0, x1 - x0, y1 - y0)));
    }
    out
}

/// A box in the flow of a text (an atomic inline), for [`piece_boxes`]:
/// the byte offset it stands before, its node, its line, and the left
/// side and width of its margin box in the text's content box.
struct TextBox {
    offset: usize,
    node: NodeId,
    line: usize,
    x: f32,
    width: f32,
}

/// What a piece of text takes around its letters, for [`piece_boxes`].
#[derive(Clone, Copy)]
struct PieceRoom {
    text: TextStyle,
    /// `display: block`.
    block: bool,
    /// The room of the gaps at its start and end in the text layout: margin,
    /// border and padding (see `PieceStyle::edges`).
    edges: [f32; 2],
    /// How much of each is margin (it may be negative).
    margin: [f32; 2],
    /// Border and padding above and below.
    above: f32,
    below: f32,
}

/// The [`PieceRoom`] of a piece in style `c`.
fn piece_room(c: &ComputedStyle) -> PieceRoom {
    let s = &c.layout;
    let edges = piece_style(c).map_or([0.0; 2], |p| p.edges);
    let (ml, mr) = (px(s.margin.left), px(s.margin.right));
    let (bl, br) = (s.border.left + px(s.padding.left), s.border.right + px(s.padding.right));
    let (start, end) = if c.text.rtl { ((mr, br), (ml, bl)) } else { ((ml, bl), (mr, br)) };
    // (what a gap that was cut to 0 holds: no margin out of it)
    let margin = [if edges[0] > 0.0 { edges[0] - start.1 } else { 0.0 }, if edges[1] > 0.0 { edges[1] - end.1 } else { 0.0 }];
    PieceRoom { text: c.text, block: piece_style(c).is_some_and(|p| p.block), edges, margin, above: s.border.top + px(s.padding.top), below: s.border.bottom + px(s.padding.bottom) }
}

/// The vertical measures of text in style `st` (see [`content_area`]).
#[derive(Clone, Copy)]
struct Area {
    /// The ascent and descent of the font at its size.
    asc: f32,
    desc: f32,
    /// Half of what the line height adds to them.
    lead: f32,
    /// How far it is raised (`vertical-align`), or whether it hangs from
    /// the top of the line (`vertical-align: top`).
    rise: f32,
    top: bool,
}

/// The [`Area`] of text in style `st`, as rf-text places it.
fn content_area(fonts: &FontCollection, set: &FontSet, st: &TextStyle) -> Area {
    let m = fonts.get(font_for(fonts, set, st)).map(|f| f.metrics()).unwrap_or_default();
    let (size, k) = (st.font_size, st.font_size / m.units_per_em.max(1) as f32);
    let (asc, desc) = if m.units_per_em > 0 { (m.ascender * k, -m.descender * k) } else { (size * 0.8, size * 0.2) };
    let (asc, desc, lead) = if st.line_height > 0.0 { (asc, desc, (size * st.line_height - asc - desc) * 0.5) } else { (asc.round(), desc.round(), (m.line_gap.max(0.0) * k).round() * 0.5) };
    let top = st.rare != 0 && st.rare().text4 & rf_core::style::TextRare::LINE_TOP != 0;
    Area { asc, desc, lead, rise: st.rise, top }
}

/// The letters `text-transform` shows for `text` (`how`: the transform
/// bits of a text style, not 0).
pub(crate) fn transform_text(text: Cow<'_, str>, how: u32) -> Cow<'_, str> {
    match how >> TextStyle::TRANSFORM_SHIFT {
        1 => Cow::Owned(text.to_uppercase()),
        2 => Cow::Owned(text.to_lowercase()),
        _ => {
            // capitalize: the first letter of every word
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = c.is_whitespace();
            }
            Cow::Owned(out)
        }
    }
}

/// `text-transform` for the text of a field: a letter changes only where
/// its new form is one char of the same length in bytes (`ß` stays), so
/// the caret and the selection keep their byte offsets in what was typed.
pub(crate) fn transform_kept(text: Cow<'_, str>, how: u32) -> Cow<'_, str> {
    // the one char of `it` (None for none or more)
    fn one(mut it: impl Iterator<Item = char>) -> Option<char> {
        let c = it.next()?;
        it.next().is_none().then_some(c)
    }
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for c in text.chars() {
        let to = match how >> TextStyle::TRANSFORM_SHIFT {
            1 => one(c.to_uppercase()),
            2 => one(c.to_lowercase()),
            // capitalize: the first letter of every word
            _ if start && c.is_alphabetic() => one(c.to_uppercase()),
            _ => None,
        };
        out.push(to.filter(|t| t.len_utf8() == c.len_utf8()).unwrap_or(c));
        start = c.is_whitespace();
    }
    Cow::Owned(out)
}

/// The pieces of a field that shows its placeholder, in the look of the
/// `::placeholder` rules (placeholder.rs): its style and its
/// `text-transform`. `own`: the field's text style. The look, when the
/// field shows its placeholder.
fn placeholder_pieces(p: &mut Pieces, part: Option<&crate::placeholder::Part>, own: &TextStyle, input: bool) -> Option<crate::placeholder::Look> {
    if !p.placeholder {
        return None;
    }
    let look = crate::placeholder::Look::of(part, own, input);
    if let Some(piece) = p.list.first_mut() {
        piece.style = TextStyle { rise: 0.0, ..look.text };
        let how = look.text.bits & TextStyle::TRANSFORM;
        if how != 0 {
            piece.text = transform_text(std::mem::take(&mut piece.text), how);
        }
    }
    Some(look)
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

/// A node drawn out of tree order, in the list of its stacking context.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lifted {
    node: NodeId,
    /// `z-index` (0 for auto).
    z: i32,
    /// `position: fixed`: drawn from the window's corner, with none of the
    /// clips, scroll offsets and transforms of the nodes above it.
    fixed: bool,
    /// For a fixed node: the opacity of the nodes above it and below the
    /// root, multiplied.
    opacity: f32,
    /// A node in the top layer (`top-layer`): when it joined it (1 is the
    /// oldest). 0 for the others. The top layer is drawn after them all.
    top: u64,
}

/// The child of `from` that is `to` or has `to` below it.
fn child_toward(ctx: &Context, from: NodeId, to: NodeId) -> NodeId {
    let mut cur = to;
    while let Some(p) = ctx.node(cur).and_then(|n| n.parent) {
        if p == from {
            break;
        }
        cur = p;
    }
    cur
}

/// For one hit test: the nodes whose subtree it cannot hit (the point is
/// outside the node's clip, or far from all it draws). A node is in it
/// when its stamp is the one of the hit test that runs (`next` starts one),
/// so nothing is cleared between hit tests.
#[derive(Default)]
struct HitDead {
    stamp: u32,
    at: FastMap<NodeId, u32>,
    /// Nodes marked in this hit test.
    count: usize,
    /// `lift_unsettled` for this hit test, made when a layer asks first.
    unsettled: Option<FastSet<NodeId>>,
}

impl HitDead {
    fn next(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 || self.at.len() > 1 << 16 {
            self.at.clear();
            self.stamp = 1;
        }
        self.count = 0;
        self.unsettled = None;
    }

    fn mark(&mut self, node: NodeId) {
        self.at.insert(node, self.stamp);
        self.count += 1;
    }

    /// Is `node`, or a node above it below `top`, marked in this hit test?
    fn below(&self, ctx: &Context, node: NodeId, top: NodeId) -> bool {
        if self.count == 0 {
            return false;
        }
        let mut cur = Some(node);
        while let Some(n) = cur.filter(|&n| n != top) {
            if self.at.get(&n) == Some(&self.stamp) {
                return true;
            }
            cur = ctx.node(n).and_then(|x| x.parent);
        }
        false
    }
}

/// How a hit test or the display list comes to a node.
#[derive(Clone, Copy, PartialEq)]
enum Visit {
    /// In tree order (a lifted node is skipped: its layer shows it).
    Tree,
    /// As a lifted node, from its layer.
    Lifted,
    /// On the way down to this lifted node: the node only gives its clip,
    /// scroll offset and transform.
    Toward(NodeId),
}

/// What the display list does when it leaves a node (bits).
/// A box as (x0, y0, x1, y1), for culling: the parts of the display list
/// that are outside the clip around them are not made (see `FrameState::ink_of`).
type Bounds = [f32; 4];
/// What `FrameState::skip_open` was made for: the key of the layers and the
/// number of `content-visibility` nodes.
type SkipOpenKey = (Option<(u64, usize, usize, usize)>, usize);
/// Everything: what a subtree with a transform or a shadow may draw, and
/// the clip where nothing is culled.
const ALL: Bounds = [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY];
/// Nothing.
const NO_INK: Bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
/// Room around a box for what is drawn just outside it (edges that are
/// smoothed, boxes snapped to pixels).
const CULL_MARGIN: f32 = 4.0;

/// The kept ink bounds (`FrameState::ink_of`).
#[derive(Default)]
struct Ink {
    /// By node index: (stamp, bounds). The bounds hold when the stamp is
    /// `INK_VALID`.
    at: Vec<(u32, Bounds)>,
    /// Counts the calls of `ink_sync` that dropped bounds.
    round: u32,
    /// For nodes with many children: the ink bounds of the children in
    /// groups (see `InkGroups`).
    groups: FastMap<NodeId, InkGroups>,
    /// By node index: the place of the node among its parent's children
    /// when the parent's groups were made. A hint: `ink_sync` checks it,
    /// and looks through the children only when it is wrong.
    place: Vec<u32>,
    /// The chunks of the lists of lifted nodes whose ink is to be made
    /// again (lift.rs, `chunk_far`).
    stale: FastSet<u32>,
}

/// The ink bounds of a node's children, `GROUP` children at a time: the box
/// around all a group draws. A long list (thousands of rows in a scroll
/// container) is then culled and hit-tested a group at a time: when a
/// group's box is outside, every child in it is outside. The groups follow
/// the kept bounds: `ink_sync` drops the group of a child whose bounds it
/// drops.
struct InkGroups {
    /// By group: the box, or `None` when it must be made again.
    bounds: Vec<Option<Bounds>>,
    /// The number of children the groups were made for.
    children: usize,
    /// Searches for the group of a child since the groups were all made.
    dropped: u32,
    /// The groups that are made (`Some`).
    made: u32,
}

/// Children in a group of `InkGroups` (few in tests, so that the random
/// tests use groups).
const GROUP: usize = if cfg!(test) { 3 } else { 32 };
/// A node gets groups from this many children on.
const GROUPED: usize = if cfg!(test) { 7 } else { 256 };
/// The same for `near_nodes` (the observers of a feed): it runs in each
/// scroll frame, and a test of a group's box is all it does per group.
const NEAR_GROUPED: usize = if cfg!(test) { 7 } else { 64 };
/// With more searches for the group of a child than this, the groups of a
/// node are forgotten (a search looks through the children; most children
/// are found at the place noted for them, `Ink::place`).
const GROUPS_DROPPED: u32 = 16;

/// The stamp of ink bounds that hold.
const INK_VALID: u32 = u32::MAX;

fn bounds_of(r: Rect) -> Bounds {
    [r.x, r.y, r.x + r.width, r.y + r.height]
}

fn union(a: Bounds, b: Bounds) -> Bounds {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn intersection(a: Bounds, b: Bounds) -> Bounds {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// All that `b` can reach under a transform that moves within `reach`
/// (`FrameState::reach_of`): a square around the transform's origin.
fn reach_square(b: Bounds, reach: [f32; 4]) -> Bounds {
    let [a, shift, x, y] = reach;
    let d = (b[0] - x).abs().max((b[2] - x).abs()).hypot((b[1] - y).abs().max((b[3] - y).abs()));
    let r = a * d + shift;
    if !r.is_finite() {
        return ALL;
    }
    [x - r, y - r, x + r, y + r]
}

/// True when `ink` (layout coordinates), moved by `off`, is all outside `clip`.
fn outside(ink: Bounds, off: (f32, f32), clip: Bounds) -> bool {
    ink[0] - off.0 - CULL_MARGIN >= clip[2] || ink[2] - off.0 + CULL_MARGIN <= clip[0] || ink[1] - off.1 - CULL_MARGIN >= clip[3] || ink[3] - off.1 + CULL_MARGIN <= clip[1]
}

/// Is `ink` (layout coordinates), moved by `off`, inside `clip` across and
/// down? Nothing of it is left out of the list for the clip there.
fn inside(ink: Bounds, off: (f32, f32), clip: Bounds) -> crate::kept::Whole {
    [ink[0] - off.0 >= clip[0] && ink[2] - off.0 <= clip[2], ink[1] - off.1 >= clip[1] && ink[3] - off.1 <= clip[3]]
}

/// `b` grown on each side by `by` times its own width and height (the
/// room around a view in which pictures count as near; image_cache.rs).
fn grow(b: Bounds, by: f32) -> Bounds {
    let (w, h) = ((b[2] - b[0]).max(1.0) * by, (b[3] - b[1]).max(1.0) * by);
    [b[0] - w, b[1] - h, b[2] + w, b[3] + h]
}

/// The box around the part of a plane that can show inside `clip`. `h`
/// takes the points of the plane to the coordinates of `clip` (a 3D
/// transform, also with perspective), and `clip` is grown by `margin`
/// first. `ALL` when that is not known: `clip` has no end on a side, the
/// plane has no inverse, or it passes the eye inside the clip (a corner of
/// the clip is at the horizon of the plane or past it).
///
/// It is exact for what shows: a point of the plane outside the box is
/// drawn outside the clip, or it is behind the eye and not drawn.
fn clip_in_plane(h: &rf_render::effect::Homography, clip: Bounds, margin: f32) -> Bounds {
    use rf_render::effect as fx;
    if !clip.iter().all(|v| v.is_finite()) {
        return ALL;
    }
    let Some(back) = fx::invert_homography(h) else { return ALL };
    let c = [clip[0] - margin, clip[1] - margin, clip[2] + margin, clip[3] + margin];
    let (mut b, mut least, mut most) = (NO_INK, f32::INFINITY, 0.0f32);
    for (x, y) in [(c[0], c[1]), (c[2], c[1]), (c[2], c[3]), (c[0], c[3])] {
        // (w is 1 / the w of the point of the plane: more than 0 in front
        // of the eye, and 0 at the horizon)
        let (px, py, w) = fx::homography_point(&back, x, y);
        (least, most) = (least.min(w), most.max(w));
        if w > 0.0 {
            b = union(b, [px / w, py / w, px / w, py / w]);
        }
    }
    // (a corner near the horizon: the box has no sensible end)
    let in_front = least > most * 1e-3;
    if !in_front || !b.iter().all(|v| v.is_finite()) {
        return ALL;
    }
    b
}

/// The box in the window around `b` seen through `h` (its four corners).
/// `None` when a corner is behind the eye, or `b` has no end on a side.
fn project(h: &rf_render::effect::Homography, b: Bounds) -> Option<Bounds> {
    if !b.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut out = NO_INK;
    for (x, y) in [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])] {
        let (px, py) = rf_render::effect::map_point3d(h, x, y)?;
        out = union(out, [px, py, px, py]);
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// `outside` for boxes below a transform: `ink` (layout coordinates),
/// moved by `off` and seen through `h`, is all outside `clip` (window
/// coordinates) by `margin` or more. False when that is not known.
fn outside_turned(h: &rf_render::effect::Homography, ink: Bounds, off: (f32, f32), clip: Bounds, margin: f32) -> bool {
    if ink[0] > ink[2] || ink[1] > ink[3] {
        return true; // (nothing is drawn)
    }
    match project(h, [ink[0] - off.0, ink[1] - off.1, ink[2] - off.0, ink[3] - off.1]) {
        Some(b) => b[0] - margin >= clip[2] || b[2] + margin <= clip[0] || b[1] - margin >= clip[3] || b[3] + margin <= clip[1],
        None => false,
    }
}

/// Where an `image` node is for the image cache (`FrameState::near_images`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImageSeen {
    /// Some of it shows in the window.
    pub(crate) visible: bool,
    /// It is within the room around every box that clips it and around
    /// the window (`prefetch` times their sizes).
    pub(crate) near: bool,
    /// For the order of decodes: shown, its distance from the top of the
    /// view; else its distance from the view.
    pub(crate) order: f32,
}

impl ImageSeen {
    /// `r`: the content box on screen; `view`: the part of the window the
    /// boxes that clip it leave (`open`: not empty, else the last part that
    /// was not); `near`: the room around them.
    fn of(r: Rect, view: Bounds, near: Bounds, open: bool) -> ImageSeen {
        let b = [r.x, r.y, r.x + r.width, r.y + r.height];
        let dx = (view[0] - b[2]).max(b[0] - view[2]).max(0.0);
        let dy = (view[1] - b[3]).max(b[1] - view[3]).max(0.0);
        // (a box with no size yet, inside the view, shows too)
        let empty_box = r.width < 0.5 || r.height < 0.5;
        let cut = intersection(b, view);
        let visible = open && ((cut[0] < cut[2] && cut[1] < cut[3]) || (empty_box && dx <= 0.0 && dy <= 0.0));
        let near = b[0] <= near[2] && b[2] >= near[0] && b[1] <= near[3] && b[3] >= near[1];
        let order = if visible { (b[1] - view[1]).max(0.0) } else { dx + dy };
        ImageSeen { visible, near: visible || near, order }
    }
}

/// For `FrameState::lifted_far`: per node between, the scroll offset and
/// the clip of its children (`None`: not known), and a list to reuse.
type Between = (FastMap<NodeId, Option<((f32, f32), Bounds)>>, Vec<NodeId>);

/// A node to visit in `FrameState::near_images`: its scroll offset above,
/// the near area, the view, whether the view is not empty, the
/// transforms above, and the 3D space it may be in (an index into the
/// walk's list of spaces, `u32::MAX` for none).
type NearStep = (NodeId, (f32, f32), Bounds, Bounds, bool, Turn, u32);

/// The transforms above a node, for a walk that follows them: the node's
/// coordinates to the window.
#[derive(Clone, Copy)]
enum Turn {
    No,
    Flat(Transform),
    /// A 3D transform is among them.
    Plane(rf_render::effect::Homography),
}

impl Turn {
    /// With the 2D transform `m` below.
    fn flat(self, m: &Transform) -> Turn {
        use rf_render::effect as fx;
        match self {
            Turn::No => Turn::Flat(*m),
            Turn::Flat(t) => Turn::Flat(rf_render::mul(&t, m)),
            Turn::Plane(h) => Turn::Plane(fx::mul_homography(&h, &fx::homography_from_2d(m))),
        }
    }

    /// The box around `b` seen through the transforms. `ALL` when that
    /// is not known: a corner of `b` is behind the eye.
    fn around(&self, b: Bounds) -> Bounds {
        match self {
            Turn::No => b,
            Turn::Flat(m) => bounds_of(rf_render::map_rect(m, &Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]))),
            Turn::Plane(h) => project(h, b).unwrap_or(ALL),
        }
    }

    /// With the plane `h` below.
    fn plane(self, h: &rf_render::effect::Homography) -> Turn {
        use rf_render::effect as fx;
        match self {
            Turn::No => Turn::Plane(*h),
            Turn::Flat(t) => Turn::Plane(fx::mul_homography(&fx::homography_from_2d(&t), h)),
            Turn::Plane(b) => Turn::Plane(fx::mul_homography(&b, h)),
        }
    }
}

/// An open `preserve-3d` node of `FrameState::near_images`: its matrix in
/// the 3D space, and the near area, the view and the transforms around
/// the space.
struct NearSpace {
    node: NodeId,
    total: rf_render::Matrix3d,
    near: Bounds,
    view: Bounds,
    turns: Turn,
}

/// What the nodes above a node give to the view of an intersection
/// observer (`FrameState::observer_view`): kept per node for one pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewStep {
    /// A node at or above is not shown.
    nothing: bool,
    /// A node above the observer's root moves it (a transform, fixed).
    above_moves: bool,
    /// A node at or below the root is drawn elsewhere than its layout place.
    moves: bool,
    /// The root is at or above.
    inside_root: bool,
    /// What the boxes above leave of the root's view. In the window's
    /// coordinates: a box inside is there at its layout place less `off`,
    /// seen through `turn`.
    clip: Bounds,
    off: (f32, f32),
    /// The transforms above (`sight_step`). `None`: none.
    turn: Option<rf_render::effect::Homography>,
    /// The 3D space of the node (`sight_step`).
    space: Option<SightSpace>,
}

impl ViewStep {
    const START: ViewStep = ViewStep { nothing: false, above_moves: false, moves: false, inside_root: false, clip: ALL, off: (0.0, 0.0), turn: None, space: None };
}

/// The 3D space a `preserve-3d` node gives its children, for
/// `FrameState::sight_step`: its matrix in the space, and the transforms
/// around the space.
type SightSpace = (rf_render::Matrix3d, rf_render::effect::Homography);

/// The transforms above a node and its 3D space (`FrameState::sight_step`).
type Sight = (Option<rf_render::effect::Homography>, Option<SightSpace>);

/// A node to visit in `FrameState::near_nodes`: its scroll offset above,
/// the clip in the window, whether something is left out below, and the
/// transforms above (an index into the walk's list of them).
type SightNode = (NodeId, (f32, f32), Bounds, bool, u32);

/// A node whose children are drawn in parts (they cross in 3D,
/// space3d.rs), while the display list is built. Every child is recorded
/// once, one after the other. Then `close` puts the parts in paint order.
struct Parted {
    /// The children in the order they are recorded.
    children: Vec<NodeId>,
    /// Where the commands of each child start in the list, as far as the
    /// children are recorded.
    starts: Vec<usize>,
    /// The parts in paint order: the child (an index into `children`) and
    /// the lines that cut the part out of it (`None`: all of it).
    parts: Vec<(usize, Option<Box<rf_render::effect::Cut>>)>,
}

impl Parted {
    /// All children are recorded at the end of `dl`: put their parts there
    /// instead, in paint order. A child with one part keeps its commands
    /// as they are. A child with more parts becomes a list of its own, and
    /// each part is that list inside a `PushTransform3d` with the part's
    /// cut and no transform of its own. A child that is in no part comes
    /// after all parts.
    fn close(self, dl: &mut DisplayList) {
        let Some(&first) = self.starts.first() else { return };
        let mut rest: Vec<rf_render::Cmd> = dl.cmds.drain(first..).collect();
        // the commands of each child: taken from the back
        let mut own: Vec<Vec<rf_render::Cmd>> = vec![Vec::new(); self.children.len()];
        for (child, start) in self.starts.iter().enumerate().rev() {
            own[child] = rest.split_off(start - first);
        }
        let mut uses = vec![0u32; self.children.len()];
        for (child, _) in &self.parts {
            uses[*child] += 1;
        }
        let mut shared: Vec<Option<Arc<DisplayList>>> = vec![None; self.children.len()];
        for (child, cut) in self.parts {
            if own[child].is_empty() && shared[child].is_none() {
                continue; // it draws nothing
            }
            if uses[child] < 2 {
                dl.cmds.append(&mut own[child]);
                continue;
            }
            let list = shared[child].get_or_insert_with(|| Arc::new(DisplayList { cmds: std::mem::take(&mut own[child]) })).clone();
            dl.cmds.push(rf_render::Cmd::PushTransform3d { matrix: rf_render::effect::IDENTITY3D, flatten: false, backface_hidden: false, animating: false, cut });
            dl.cmds.push(rf_render::Cmd::List { list, offset: (0.0, 0.0) });
            dl.cmds.push(rf_render::Cmd::PopTransform);
        }
        // The children that are in no part are not in the 3D space (the
        // ones a widget listed in its paint order: the arrows and dots of
        // a carousel). They are painted after the space, as recorded.
        for (child, _) in uses.iter().enumerate().filter(|(_, n)| **n == 0) {
            dl.cmds.append(&mut own[child]);
        }
    }
}

const POP_CLIP: u16 = 1;
const POP_TRANSFORM: u16 = 2;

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
    /// See `Chunk::view`.
    view: Bounds,
}
/// The clip a native widget gave a child it placed (`NodeLayout::clip`).
const POP_OWN_CLIP: u16 = 4;
/// Close the node's recording and add its layer (see layers.rs).
const POP_LAYER: u16 = 8;
/// Pop the rounded clip of a `clip-path: inset()` or `circle()`.
const POP_SHAPE: u16 = 16;
/// The five bits above: an entry with one of them leaves a node.
const POPS: u16 = 31;
/// Entering a node on the way to a lifted one (`Visit::Toward`), and
/// leaving such a node: nothing of its own is drawn.
const PASS: u16 = 32;
/// Entering a lifted node from its layer (`Visit::Lifted`).
const LIFTED: u16 = 64;
/// The node's commands may become a kept piece (`Kept::close`).
const CLOSE_KEPT: u16 = 128;
/// An entry of its own, right after the children of a node whose children
/// are drawn in parts (space3d.rs): put the parts in paint order.
const CLOSE_PARTS: u16 = 256;
/// An entry of the display list's walk: (node, opacity, offset applied to
/// this node (scrolling and moves), what to pop when leaving (0 =
/// entering), snap boxes to pixels?, the lifted node an entry with PASS
/// leads to, quiet (`QUIET_SCROLL`, `QUIET_MOVED` or 0), the clip around it).
type WalkEntry = (NodeId, f32, (f32, f32), u16, bool, NodeId, u8, Bounds);
/// `WalkEntry`, quiet: the node is below a scroll container whose offset
/// changed for this list. Everything there moved, so no kept piece of a
/// node holds, and none is looked up or noted. A run of children may
/// still be used again at an offset (kept.rs, "a run that only moved"),
/// at any depth below the container.
const QUIET_SCROLL: u8 = 1;
/// `WalkEntry`, quiet: nothing is kept of the node or looked up for it,
/// also no run: it moves in another way than by a scroll (it was recorded
/// for other values from above), or the list is built in one piece.
const QUIET_MOVED: u8 = 2;
/// At most this many spare glyph lists are kept (`FrameState::spare_glyphs`).
const SPARE_GLYPHS: usize = 4096;
/// Entries of their own around a run of children that may become a kept
/// piece (kept.rs, "Runs of children"): the run starts (the entry's node
/// is its first child, its target the last), the run ends, or the run's
/// kept piece goes here (`Kept::held`).
const RUN_OPEN: u16 = 512;
const RUN_CLOSE: u16 = 1024;
const RUN_PIECE: u16 = 2048;
/// With `RUN_OPEN`: every child of the run is drawn and in the clip across
/// and down (`kept::Whole`).
const RUN_WHOLE_X: u16 = 4096;
const RUN_WHOLE_Y: u16 = 8192;
/// With `POP_CLIP`: a scroll container with round corners. Its rounded
/// clip has a plain clip inside, at the same box. A rounded clip cuts each
/// shape on its own, so where a shape covers another one in a corner, the
/// one below shows a little at the curve (a faint arc in the color of a
/// row's hidden button). A browser draws a scroll container's content as
/// one picture and cuts that. So when the content overlaps in a corner
/// (`rf_render::overlap_in_corners`), the plain clip becomes a layer: the
/// content is one picture, cut once by the rounded clip around it. Else
/// it stays a clip, which costs nothing.
const ROUND_SCROLL: u16 = 16384;

/// Close the inner clip of a round scroll container (`ROUND_SCROLL`) that
/// is at `at` in `dl`: as a layer when the content overlaps in a corner.
fn close_round_scroll(dl: &mut DisplayList, at: usize) {
    let (Some(rf_render::Cmd::PushClip { rect, radius: 0.0 }), Some(rf_render::Cmd::PushClip { radius, .. })) = (dl.cmds.get(at), at.checked_sub(1).and_then(|i| dl.cmds.get(i))) else {
        dl.pop_clip();
        return;
    };
    let rect = *rect;
    if dl.cmds.len() > at + 1 && rf_render::overlap_in_corners(&dl.cmds[at + 1..], rect, *radius) {
        dl.cmds[at] = rf_render::Cmd::PushLayer(Box::new(rf_render::Layer::new(rect)));
        dl.pop_layer();
    } else {
        dl.pop_clip();
    }
}

/// What the display list needs to draw a text field being edited.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditView {
    pub node: NodeId,
    pub caret: usize,
    pub anchor: usize,
    /// Byte length of an input method's composition: the text just before
    /// the caret, underlined (0 = none).
    pub preedit: usize,
    /// The caret is at the end of a wrapped line, not at the start of the next.
    pub upstream: bool,
    /// The caret is drawn (a `readonly` field shows only its selection).
    pub caret_shown: bool,
}

/// The custom properties the sheets register with `@property`.
#[derive(Default)]
pub(crate) struct Registered {
    /// The initial values: the variables of the root's parent.
    pub top: Arc<Vars>,
    /// The properties with `inherits: false`, each with its initial value.
    pub no_inherit: Vec<(String, Option<String>)>,
    /// The properties with a type (a syntax other than `*`): they can move
    /// in transitions and keyframes. Empty in most apps: then styling pays
    /// nothing for it.
    pub typed: Vec<(String, rf_markup::Syntax)>,
}

impl Registered {
    pub fn new(rules: &[&rf_markup::PropertyRule]) -> Registered {
        let mut r = Registered::default();
        let mut top = Vars::new();
        // (a later rule for the same name wins)
        for rule in rules {
            r.no_inherit.retain(|(n, _)| *n != rule.name);
            r.typed.retain(|(n, _)| *n != rule.name);
            if !rule.types.is_universal() {
                r.typed.push((rule.name.clone(), rule.types.clone()));
            }
            match &rule.initial {
                Some(v) => top.insert(rule.name.clone(), v.clone()),
                None => top.remove(&rule.name),
            };
            if !rule.inherits {
                r.no_inherit.push((rule.name.clone(), rule.initial.clone()));
            }
        }
        r.top = Arc::new(top);
        r
    }
}

/// What styling needs besides the tree.
pub(crate) struct StyleInputs<'a> {
    /// `@property` rules.
    pub registered: &'a Registered,
    pub index: Option<&'a StyleIndex>,
    /// Interaction state bits per node (`rf_markup::state`).
    pub states: &'a HashMap<NodeId, u32>,
    /// Active language table.
    pub language: Option<crate::lang::ActiveLang<'a>>,
    pub vectors: &'a VectorStore,
    pub images: &'a HashMap<String, Arc<rf_render::Image>>,
    /// Pictures of `images` that are only a tiny preview or nothing (the
    /// image cache dropped their pixels: `image_cache::Cache::standing`).
    pub standing: &'a std::collections::HashSet<String>,
    /// Seconds, for transitions and animations.
    pub now: f64,
    /// `@keyframes` by name.
    pub keyframes: &'a HashMap<String, rf_markup::Keyframes>,
    /// Native widgets (native.rs); None when the UI has none.
    pub native: Option<&'a RefCell<crate::native::NativeStore>>,
    /// The focused node (native widgets ask for it).
    pub focused: Option<NodeId>,
    /// The user asked for less motion: layout glides jump.
    pub reduced_motion: bool,
    /// Some nodes leave with an exit motion (`:exiting`, exit.rs).
    pub exiting: bool,
    /// The app's color scheme is dark (`Ui::preferred_color_scheme`): the
    /// side of `light-dark()` where `color-scheme` does not choose one.
    pub dark: bool,
    /// The scroll offsets of now: anchored nodes are placed with them
    /// (anchor_pos.rs).
    pub scroll: &'a HashMap<NodeId, (f32, f32)>,
    /// The `@position-try` rules of the sheets by name (a later one wins).
    pub position_tries: &'a HashMap<String, Arc<rf_markup::PositionTry>>,
}

/// The HTML preset paints the page like a browser: the background of the
/// root element, or of `body` when the root has none, fills the whole
/// window. The root paints it (it fills the window), and `body` then
/// paints no background of its own.
#[derive(Default)]
pub(crate) struct Canvas {
    /// The type of `body`; None when the preset is off.
    pub body: Option<TypeId>,
    /// The root element has a background of its own.
    own: bool,
    /// The background that `body` gave to the root.
    from_body: Option<u32>,
    /// The root element's `overflow` is `visible`: the one of `body` goes
    /// to the viewport (CSS Overflow: the root, then body, sets it).
    root_visible: bool,
    /// The `overflow` that `body` gave to the viewport (the root).
    overflow_from_body: Option<(L::Overflow, u8)>,
}

/// The color of a page whose root and body have no background.
const CANVAS_DEFAULT: u32 = 0xFFFF_FFFF;

/// Is the root with the style `cs` the viewport, in a window of the size
/// `window`? It is when it fills the window (a size of `auto`, `100%` or
/// the window's own) and its `overflow` is `visible`: then it scrolls what
/// does not fit, like a page in a browser ([`ComputedStyle::viewport_overflow`]).
fn is_viewport(cs: &ComputedStyle, window: (f32, f32)) -> bool {
    let fills = |d: L::Dimension, w: f32| match d {
        L::Dimension::Auto => true,
        L::Dimension::Percent(p) => p == 100.0,
        L::Dimension::Px(px) => (px - w).abs() < 0.5,
        _ => false,
    };
    cs.own_overflow().is_none() && fills(cs.layout.size.width, window.0) && fills(cs.layout.size.height, window.1)
}

/// The scroll range along one axis: how far `content` goes past `size`, 0
/// when both round to the same whole pixels (Chromium snaps `scrollHeight`
/// and `clientHeight`, so a fraction of a pixel does not scroll).
fn scroll_range(content: f32, size: f32) -> f32 {
    if content.round() <= size.round() { 0.0 } else { (content - size).max(0.0) }
}

/// A length of an inset, a size or a margin in px, with percentages of
/// `of`: px, percent, `calc()` with both and `min()`, `max()`, `clamp()`
/// with a percentage (None: `auto` and the content sizes). A `calc()`
/// with a percentage is a length too (gap 271).
pub(crate) fn inset_len(d: L::Dimension, of: f32) -> Option<f32> {
    match d {
        L::Dimension::Px(v) => Some(v),
        L::Dimension::Percent(p) => Some(p * of / 100.0),
        L::Dimension::Calc(p, v) => Some(p * of / 100.0 + v),
        L::Dimension::Expr(id) => L::eval_expr(id, of),
        _ => None,
    }
}

/// The shapes of `clip-path: url()`: (url, box size in bits) to the shape.
type ClipUrls = FastMap<(String, [u32; 2]), Option<rf_core::effects::ClipShape>>;

#[derive(Default)]
pub(crate) struct FrameState {
    /// Style and place of every node, by node index. Kept between updates:
    /// an update only touches the nodes that changed.
    layouts: Vec<Option<NodeLayout>>,
    /// The layouts from before `invalidate`, while the nodes are styled
    /// again: what was on screen. A transition starts from it (the size
    /// of a node that was `auto`, the transform the app moved). Empty at
    /// all other times.
    before: Vec<Option<NodeLayout>>,
    /// The boxes of the nodes in their parents from before `invalidate`
    /// (as `before`): where a node that asks for layout glides was.
    before_rects: Vec<Option<L::Layout>>,
    /// The selected bytes of plain text nodes (select.rs), for painting.
    pub(crate) selected: FastMap<NodeId, (usize, usize)>,
    /// The caret of editable content (rich/): the text node of its block,
    /// the byte offset in its layout, and whether it is drawn at the end
    /// of a wrapped line.
    pub(crate) rich_caret: Option<(NodeId, usize, bool)>,
    /// Each node's box relative to its parent, as rf-layout wrote it.
    local: RefCell<Local>,
    /// rf-layout's results, kept so the next layout only visits what changed.
    cache: L::LayoutCache<NodeId>,
    /// The boxes inside text nodes as they were last laid out.
    inline: FastMap<NodeId, InlineChild>,
    /// Text nodes with boxes inside.
    boxed: FastSet<NodeId>,
    /// Absolute and fixed boxes in text (`out_of_line_origin`).
    out_of_line: FastSet<NodeId>,
    /// Native widgets that place their children themselves.
    placing: FastSet<NodeId>,
    /// Nodes that are not drawn at their place in tree order: those with a
    /// `z-index`, and `position: fixed` and `sticky` ones. Empty in most apps: then
    /// painting and hit tests walk the tree as it is.
    lifted: FastSet<NodeId>,
    /// The `position: fixed` nodes (also in `lifted`).
    fixed: FastSet<NodeId>,
    /// Positioned nodes without a `z-index` (`position: absolute`, or a
    /// declared `relative`), not fixed or sticky. One that has an in-flow
    /// sibling after it is drawn after the in-flow boxes of its stacking
    /// context (CSS 2.1 Appendix E): it is in `auto_lifted` and `lifted`.
    /// It also has the nodes of `contexts`.
    positioned: FastSet<NodeId>,
    /// The nodes in the flow that are a stacking context by an opacity
    /// below 1, a transform or an effect, with no z-index and not
    /// positioned. CSS paints them as positioned nodes with `z-index: 0`.
    /// renderfi lifts one only when a lifted positioned sibling comes
    /// before it (it is drawn over that sibling, as in a browser), not for
    /// the in-flow boxes after it: so a row with a faded icon in a long
    /// list is lifted by nothing and can still be skipped
    /// (`content-visibility`).
    contexts: FastSet<NodeId>,
    /// The positioned nodes that are lifted for that (z 0, no stacking context).
    pub(crate) auto_lifted: FastSet<NodeId>,
    /// `positioned` or the display of a node changed: `auto_lifted` follows.
    positioned_dirty: bool,
    /// The nodes that made `positioned_dirty` true (`lift_positioned`
    /// looks at the boxes around them).
    lift_changed: Vec<NodeId>,
    /// `auto_lifted` is made from all positioned nodes (after `forget`).
    lift_all: bool,
    /// `Context::structure_version` when `auto_lifted` was made.
    positioned_version: u64,
    /// The absolute boxes of a web page (the HTML preset): the ones whose
    /// containing block may be above their parent (containing.rs).
    abs_web: FastSet<NodeId>,
    /// Gap 560. The absolute boxes of `abs_web` that a box between them and
    /// their containing block clips (`overflow`), with that block and the
    /// boxes between that clip, from the nearest up. CSS: a
    /// box clips only the boxes whose containing block is it or inside
    /// it, so these are not clipped there, and do not scroll with it.
    /// Each is lifted (`lift_in`), so it can be drawn from above that box,
    /// and adds nothing to its parent's scroll size (`placed_later`).
    /// Empty in nearly every page.
    pub(crate) escapes: FastMap<NodeId, (NodeId, Vec<NodeId>)>,
    /// `Context::structure_version` when `escapes` was made.
    escapes_tree: u64,
    /// The absolute boxes of `abs_web` that `abs_path` counts, with every
    /// node above them (containing.rs, `find_escapes`).
    abs_counted: FastSet<NodeId>,
    abs_path: lift::PathMap,
    /// The nodes that came into `abs_web` or left it since `find_escapes`.
    abs_log: Vec<NodeId>,
    /// Nodes on `abs_path` that are spans now, or no longer.
    abs_touch: Vec<NodeId>,
    /// `escapes` are made from all of `abs_web` in the next update.
    abs_full: bool,
    /// Per lifted node: the boxes above it that clip but do not clip it,
    /// nor scroll it (see `escapes`). Made with the layers. A node not in
    /// it is clipped by every box above it that clips (a fixed node: by
    /// none). See `clip_skips`.
    pub(crate) lift_skips: FastMap<NodeId, Vec<NodeId>>,
    /// The keys of `lift_skips` and every node above them: walks that
    /// leave out what is far (`near_nodes`, `near_images`) go down these.
    skip_path: FastSet<NodeId>,
    /// The boxes in the lists of `lift_skips`: their ink holds what is
    /// inside them (`ink_of`), as a box that does not clip.
    skip_clippers: FastSet<NodeId>,
    /// What `layers` were made from: the structure version and the sizes
    /// of `lifted`, `auto_lifted` and `top`. With the same, and no node
    /// on `lift_path` styled again, the layers are the same
    /// (`layers_wanted`).
    layers_key: Option<(u64, usize, usize, usize)>,
    /// Nodes with `position: fixed`, also the ones under a transform
    /// (which are placed as absolute nodes, so not in `fixed`).
    declared_fixed: FastSet<NodeId>,
    /// The `position: sticky` nodes, and the anchored ones (both are drawn
    /// moved by scrolling).
    sticky: FastSet<NodeId>,
    /// Absolutely and fixed positioned nodes that anchors place, with what
    /// their last placing found (anchor_pos.rs). They are in `lifted` and
    /// `sticky` too. Empty in most apps.
    anchors: FastMap<NodeId, anchor_pos::Anchored>,
    /// The last place that fit, for anchored nodes with fallbacks
    /// (anchor_pos.rs). Kept by `invalidate`, like the transitions.
    anchor_last: FastMap<NodeId, anchor_pos::LastTry>,
    /// The nodes with an `anchor-name`.
    anchor_named: FastSet<NodeId>,
    /// The absolute nodes of a web page (HTML preset) with an inset: their
    /// containing block may be above their parent (containing.rs).
    cb_nodes: FastSet<NodeId>,
    /// What the last placing of `cb_nodes` was made with: the window
    /// size. Another one places every node again; with the same, only the
    /// nodes with a moved box on their way up to their containing block
    /// (containing.rs).
    cb_key: Option<(u32, u32)>,
    /// The structure version when `cb_nodes` lost its gone nodes.
    cb_tree: u64,
    /// The nodes that started or stopped holding the absolute nodes below
    /// them in this update (the style pass notes them): the absolute nodes
    /// below are placed again (containing.rs).
    cb_moved: Vec<NodeId>,
    /// Of those placed against a block above the parent: the box rf-layout
    /// gave them and the box they got (containing.rs).
    cb_static: FastMap<NodeId, (L::Rect, L::Rect)>,
    /// The absolute nodes in a text of a web page: the text, the
    /// containing block they were placed against (None: the text) and its
    /// box then (containing.rs).
    cb_text: FastMap<NodeId, (NodeId, Option<NodeId>, Option<Rect>)>,
    /// A scroll offset moved the anchor of a node that tries other places
    /// or hides when it does not fit: the next update places it again.
    anchor_again: bool,
    /// Nodes with a background that does not move with the box
    /// (`background-attachment: fixed` or `local`): they are drawn again
    /// in every list, as sticky nodes are. Empty in nearly every app.
    attached: FastSet<NodeId>,
    /// SVG documents with a `clipPath`, by name, for `clip-path: url()`.
    pub(crate) clip_svgs: FastMap<String, Arc<str>>,
    /// The SVG `<filter>` elements that `filter: url(#id)` and
    /// `backdrop-filter: url(#id)` can name (svg_filters.rs).
    pub(crate) svg_filters: crate::svg_filters::SvgFilters,
    /// The shapes of `clip-path: url()` made so far: (url, box size) to
    /// the shape (`None`: no such `clipPath`).
    clip_urls: RefCell<ClipUrls>,
    /// Per stacking context: its lifted nodes, in paint order (by z-index,
    /// then tree order). Made in `update` when `lifted` is not empty, and
    /// kept: it follows the changes (lift.rs).
    layers: FastMap<NodeId, lift::LiftList>,
    /// The lifted nodes and every node above them. The display list does
    /// not cull these: a lifted node is drawn from its stacking context,
    /// which is above it, and not always inside the clip around it.
    lift_path: lift::PathMap,
    /// Where each lifted node is in `layers` (lift.rs).
    lift_at: FastMap<NodeId, lift::LiftAt>,
    /// The nodes that came into `lifted` or left it since `layers` were made.
    lift_log: Vec<NodeId>,
    /// Nodes that were styled again, laid out, placed or no longer placed
    /// since `layers` were made: those on `lift_path` are looked at again.
    lift_touch: Vec<NodeId>,
    /// `layers` are made from all lifted nodes in the next update.
    lift_full: bool,
    /// The root `layers` were made for.
    lift_root: Option<NodeId>,
    /// `Context::structure_version` when `layers` were made or followed.
    lift_tree: u64,
    /// `top` when `layers` were made.
    layers_top: FastMap<NodeId, u64>,
    /// The last number given to a chunk of `layers`.
    lift_next: u32,
    /// The absolute nodes whose escape (gap 560) changed since `layers`
    /// were made.
    escapes_changed: Vec<NodeId>,
    /// Tests of lifted nodes and of chunks of them that the display lists
    /// made (`lifted_far`, `chunk_far`): a count for tests.
    pub(crate) far_tests: std::cell::Cell<u64>,
    /// For the nodes whose transform moves from frame to frame (an
    /// animation, a motion): the part of the node's plane its children were
    /// culled with, and the list that used it last (`steady_clip`).
    turn_views: RefCell<FastMap<NodeId, (Bounds, u64)>>,
    /// For tests: the most lifted nodes in a chunk (0: `lift::CHUNK`).
    #[cfg(test)]
    pub(crate) chunk_size: usize,
    /// Caches for layouts on the side (see `Adapter::side`), emptied in
    /// every update but kept for their memory.
    scratch: RefCell<Vec<L::LayoutCache<NodeId>>>,
    /// The root the kept state belongs to.
    root: Option<NodeId>,
    /// Nodes to lay out again though nothing in the tree says so (a native
    /// widget wants another size).
    layout_dirty: Vec<NodeId>,
    /// Nodes whose transform changed in this update, with where the old
    /// one drew their far corner (right, bottom): see `transform_reach`.
    moved_transforms: Vec<(NodeId, (f32, f32))>,
    /// Per node index: the update (`epoch`) that last styled the node.
    styled_at: Vec<u32>,
    epoch: u32,
    /// The cascade's result per node, for restyles that selectors cannot see.
    sheets: Vec<Option<Arc<Sheet>>>,
    /// How many nodes got another box in the last layout (for tests).
    pub(crate) last_changed: usize,
    /// The type number of `pseudo-before` (see `ElEnv::generated`).
    pub(crate) generated: u32,
    /// `::first-line` and `::first-letter` (first_line.rs).
    pub(crate) first: crate::first_line::FirstLines,
    /// What glyphs cover at the height of decoration lines (skip_ink.rs).
    skip_ink: RefCell<crate::skip_ink::InkCache>,
    /// Keep the nodes each update styles in `styled_nodes` (generated.rs).
    pub(crate) keep_styled: bool,
    pub(crate) styled_nodes: Vec<NodeId>,
    /// The styled nodes whose style has `display: list-item` (markers.rs).
    pub(crate) list_items_seen: Vec<NodeId>,
    /// The name lists of the last use, see [`Names`].
    name_tables: RefCell<Option<Arc<Names>>>,
    /// Per node type: the type's defaults of [`OWN_PROPS`].
    type_defaults: Vec<Option<Arc<[Option<Value>; OWN_PROPS.len()]>>>,
    /// The root node's font size: what `rem` means.
    root_font: f32,
    /// Which relative units the styles use (`LenEnv::VIEWPORT`, `LenEnv::REM`).
    units_used: u8,
    /// The root node's line height in px: what `rlh` means.
    root_lh: f32,
    /// What CSS `env()` reads (`Ui::set_css_env`).
    css_env: rf_core::CssEnv,
    /// Room past the end of a scroll container, so that a field low in a
    /// short page still scrolls above the keyboard on the screen: the
    /// container and how many pixels (keyboard.rs). [`FrameState::max_scroll`]
    /// adds it.
    pub(crate) keyboard_room: Option<(NodeId, f32)>,
    /// The nodes whose styles read `env()`: a new [`rf_core::CssEnv`]
    /// styles only these again.
    env_nodes: FastSet<NodeId>,
    /// What `env(device-tilt-x)` and `env(device-tilt-y)` read (tilt.rs);
    /// `None`: their fallback.
    tilt: Option<[f32; 2]>,
    /// The nodes whose sheets read `env(device-tilt-*)`: a new tilt
    /// makes their sheets again, and only theirs. While there is one, the
    /// device's motion sensor runs.
    tilt_nodes: FastSet<NodeId>,
    /// The nodes whose styles read the window's size: `vw`, `vh`, `vmin`,
    /// `vmax`, and the container units (the window's size while there is
    /// no container). A new window size styles only these again.
    viewport_nodes: FastSet<NodeId>,
    /// Which `@media` rules held in the last update (`StyleIndex::media_state`).
    media: u64,
    /// How many nodes are under the root (the ones with a style).
    count: usize,
    /// The nodes with `modal`, in tree order (see `Ui::modal_scope`).
    pub(crate) modals: Vec<NodeId>,
    /// The same nodes, kept between updates.
    modal_set: FastSet<NodeId>,
    /// The nodes in the top layer (`top-layer`), with the number of their
    /// joining: the newest is drawn on top. Empty in most apps.
    top: FastMap<NodeId, u64>,
    /// The number the next node that joins the top layer gets.
    top_next: u64,
    /// The nodes that joined the top layer in this style pass: several
    /// get their numbers in tree order, whatever order they were styled in.
    top_joined: Vec<NodeId>,
    /// Nodes that were hidden (`display: none` here or above) and are not
    /// any more, or the other way, in this style pass, whose children were
    /// not styled for it: the flag of the nodes below follows after the pass.
    hidden_flips: Vec<NodeId>,
    /// The text nodes that laid their children out as boxes when they were
    /// last styled (`holds_boxes`). That also hangs on the node's own words
    /// (`pieces_are_items`), which a new text changes without a new style.
    boxes_held: FastSet<NodeId>,
    /// A disabled node with a `cursor` of its own was styled (ever): only
    /// then the cursor is looked up under the pointer a second time.
    disabled_cursors: bool,
    layout_key: (u64, u32, u32),
    paint_key: (u64, u64, u64),
    display_list: DisplayList,
    /// The pieces the list is built from, kept between lists (kept.rs).
    pub(crate) kept: crate::kept::Kept,
    /// The stack of the display list's walk, kept for the next list.
    walk: Vec<WalkEntry>,
    /// The stack of `ink_of`, kept for the next call.
    ink_todo: RefCell<Vec<(NodeId, bool)>>,
    /// Glyph lists of the last display list, empty, for the text of the
    /// next one: a list that records the same text again allocates nothing.
    spare_glyphs: RefCell<Vec<Vec<rf_render::GlyphInstance>>>,
    /// Paint this node's subtree instead of the root's (see `subtree_list`).
    paint_root: Option<NodeId>,
    /// The root when it is the viewport (see [`is_viewport`]): it scrolls
    /// like a scroll container, but the window is its clip, so it draws
    /// no clip of its own and takes the pointer outside its box too.
    viewport: Option<NodeId>,
    /// Build the list in one piece, with nothing kept (see `flat_list`).
    flat: bool,
    /// Leave nothing out of the list for the clip around it
    /// (`RF_PAINT_CULL=0`): for tests, and for telling whether a wrong
    /// picture comes from a node that was left out.
    pub(crate) no_cull: bool,
    pub(crate) stats: FrameStats,
    /// The updates since the last display list (`FrameWork`), and whether
    /// that list was made: then the next update starts a new frame.
    pub(crate) work: FrameWork,
    /// What the updates of the frame followed (causes.rs), kept as `work` is.
    pub(crate) causes: crate::causes::Causes,
    /// The window size that `media` (which `@media` rules hold) is for.
    media_size: Option<(u32, u32)>,
    work_closed: bool,
    force: bool,
    /// Bumped by scrolling and other paint-only changes.
    pub(crate) visual_version: u64,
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
    /// The paint order of the children of each 3D space, kept while their
    /// planes stay the same: (node, planes, order). See
    /// `FrameState::depth_order`.
    pub(crate) space_orders: RefCell<Vec<crate::space3d::KeptOrder>>,
    /// What each subtree can draw, for culling and hit tests (see `ink_of`).
    ink: RefCell<Ink>,
    /// For one hit test (`HitDead`): the nodes whose subtree it cannot hit.
    hit_dead: RefCell<HitDead>,
    /// The hit test visits every node, as it would without ink bounds.
    #[cfg(test)]
    pub(crate) hit_all: bool,
    /// The nodes hit tests visited, for tests.
    #[cfg(test)]
    pub(crate) hit_visits: std::cell::Cell<usize>,
    warnings: Vec<String>,
    warned: HashSet<String>,
    /// `svg` and `image` nodes laid out without their image: (node, src,
    /// is svg). The Ui takes them after each update (assets/mod.rs).
    pub(crate) missing: Vec<(NodeId, String, bool)>,
    /// Picture names that the `url()`s of styles use (backgrounds, masks,
    /// border images) and that are not registered: (node, name). The Ui
    /// loads them from its assets after the update (assets/mod.rs).
    pub(crate) css_missing: Vec<(NodeId, String)>,
    /// The nodes that asked for a picture that was not there, by its name
    /// (a `src`, an `icon`, a `placeholder`, a `url()` of the node's
    /// style). When a picture with a new name arrives, only they are
    /// styled and laid out again (`picture_arrived`).
    waiting: FastMap<String, FastSet<NodeId>>,
    /// The tags, ids and classes in use, for the selectors of a style pass.
    names_in_use: NamesInUse,
    /// Every picture name a `url()` of a style used (backgrounds, masks,
    /// borders): taking such a picture away styles the nodes again, so
    /// that they load it anew (`Ui::remove_image`).
    pub(crate) css_names: HashSet<String>,
    /// Nodes whose new style names a `url()` picture that is not there
    /// yet, with the style they had, whose pictures were all there: the
    /// display list paints the old backgrounds until the new pictures come
    /// (as browsers do: no frame shows the box without its picture
    /// between the old one and the new one). Gone when the node is styled
    /// with all its pictures there, or when a picture fails.
    held_decos: FastMap<NodeId, Arc<ComputedStyle>>,
    /// `image` nodes with a `src` (shown or still missing). The image
    /// cache looks at where they are on screen (image_cache.rs). Destroyed
    /// nodes stay until it sees they have no layout.
    pub(crate) image_nodes: HashSet<NodeId>,
    /// Image nodes laid out since the image cache last looked: their `src`
    /// may be new.
    pub(crate) image_touched: Vec<NodeId>,
    /// The set `image_nodes` changed since the image cache last looked.
    pub(crate) image_nodes_changed: bool,
    /// A node got another transform since the image cache last looked:
    /// boxes moved on screen without a new layout.
    pub(crate) style_moved: bool,
    pub(crate) animator: Animator,
    /// The named timelines nodes declare (`scroll-timeline`,
    /// `view-timeline`, `timeline-scope`): nearly no node has one.
    pub(crate) timelines: FastMap<NodeId, crate::timeline::Declared>,
    /// Counts the changes of `timelines`.
    pub(crate) timelines_version: u64,
    /// The nodes that move on a motion path (`offset-path`): their matrix
    /// is worked out after each layout (`resolve_offsets`).
    offsets: FastSet<NodeId>,
    /// The layouts on the side that measured sizes sliding to `auto` (for
    /// the tests: a slide is measured when it starts and when its content
    /// changes, not in every frame).
    pub(crate) auto_measures: u64,
    /// How many style passes ran (rounds of an update that styled nodes
    /// and laid them out), for tests.
    pub(crate) style_passes: u64,
    /// See [`Totals`].
    pub(crate) totals: Totals,
    /// Moving nodes of which nothing can be seen (see `sleep_pass`): the
    /// style pass leaves them alone until they can be seen again. Their
    /// clocks run on: awake, they have the values of that time.
    asleep: FastSet<NodeId>,
    /// The moving nodes that are awake, while some sleep: the list the
    /// style pass takes, made again when `awake_key` is another
    /// (`Animator::signature` and the changes of `asleep`).
    awake: Vec<NodeId>,
    awake_key: ((u64, u64), u64),
    asleep_changes: u64,
    /// The nodes asleep and every node above them.
    asleep_above: FastSet<NodeId>,
    /// The nodes the last style pass found moving (they made `animating`
    /// true), sorted. The next pass styles them once more, also when they
    /// have stopped: they show where they end.
    ran: Vec<NodeId>,
    /// The list of the pass before `ran`, kept for its memory.
    ran_spare: Vec<NodeId>,
    /// Grows with each change of a scroll offset (`Ui::scroll_version`).
    pub(crate) scroll_version: u64,
    /// A tool moved the animation clock (`Ui::seek_animations`): the next
    /// pass styles every node with an animation, also the ones that keep
    /// their end.
    clock_moved: bool,
    /// A node of `asleep_above` got another transform, clip or
    /// `visibility`: nodes asleep may show now; or a node got another
    /// `visibility`, or a transform that does not move by itself: a moving
    /// node may be hidden now (`sleep_pass` looks).
    pub(crate) sleep_moved: bool,
    /// `Animator::started` when `sleep_pass` last looked.
    sleep_seen: u64,
    /// Nodes whose custom properties move (`move_vars`): what those change
    /// below the node is not known, so such a node does not sleep.
    var_movers: FastSet<NodeId>,
    /// Nodes whose `transform` list moves in an animation or a transition
    /// in a known way: how far it can take them (`reach_of`). Their ink
    /// (`ink_of`) holds every frame, so they may sleep out of view.
    reaches: FastMap<NodeId, crate::animate::Reach>,
    /// Nodes with an animation in its delay that will move their transform
    /// or layout: they do not sleep.
    will_move: FastSet<NodeId>,
    /// Transforms the app changes from code in frame after frame.
    code_moves: crate::animate::CodeMoves,
    /// Nodes that glide to a new place (`transition: layout ...`).
    pub(crate) glides: crate::animate::Glides,
    /// While nodes glide: the nodes placed in this pass whose size
    /// changed, with their box before and after (in the window). A child
    /// of one that kept its bottom or right edge measures its place from
    /// that edge (see `glide_shift`).
    glide_parents: FastMap<NodeId, (Rect, Rect)>,
    /// The children that took the move of their parent's edge in this
    /// pass (a node placed twice takes it once).
    glide_shifted: FastSet<NodeId>,
    /// The poses of nodes that motion values move (motion.rs): drawn on
    /// top of their transform and opacity. Empty in most UIs.
    pub(crate) poses: FastMap<NodeId, crate::motion::Pose>,
    /// What is behind each glass that the renderer measured, and the tint
    /// and the shadow made from it (glass.rs, `Ui::set_glass_stats`).
    pub(crate) glass_looks: FastMap<NodeId, crate::glass::Look>,
    /// The last display list drew a glass that is measured and has no
    /// look yet: `Ui::prepare_frame` guesses its look from the list
    /// (`glass::guess_stats`), so the first frame is not drawn with the
    /// look of a glass over nothing.
    pub(crate) glass_unseen: std::cell::Cell<bool>,
    /// The nodes with transitions that appeared since the last frame
    /// (`Ui::prepare_frame` empties it).
    pub(crate) appeared: Vec<NodeId>,
    /// While `Ui::prepare_frame` styles a frame again for the guessed look
    /// of new glass: the nodes that appeared in that frame. They still
    /// appear: no transition starts from a style no frame showed.
    pub(crate) appearing: FastSet<NodeId>,
    /// The time of the last update (UI clock): the tints and shadows of
    /// the glass are painted at it.
    pub(crate) glass_now: f64,
    /// The last press of the primary button: the point in the window and
    /// the time (UI clock). The glow of a glass starts there (glass.rs).
    pub(crate) last_press: Option<([f32; 2], f64)>,
    /// The glass that glows now (`glass-glow`): where its glow started and
    /// when (glass.rs). Empty nearly always. Painting adds to it, the
    /// update takes away what no longer glows.
    pub(crate) glows: RefCell<FastMap<NodeId, crate::glass::Glow>>,
    /// The user asked for less motion: a glow does not grow nor spread.
    pub(crate) glass_reduced: bool,
    /// The picture of a node dragged inside the app (dnd.rs).
    pub(crate) ghost: Option<crate::dnd::Ghost>,
    /// A view transition: the named nodes it draws, and its pictures
    /// (view_transition.rs). Empty nearly always.
    pub(crate) vt: crate::view_transition::Paint,
    /// A transition is running: the next update must restyle.
    pub(crate) animating: bool,
    /// Every style may have changed (stylesheets): restyle all nodes.
    restyle: bool,
    /// `Context::paint_version` when styles were last computed.
    styled_paint: u64,
    /// Nodes whose style is computed again from the rules they matched
    /// before: what they measure against changed (the window's size for
    /// `vh`, the background of `body` for the root of an HTML page), not
    /// what matches them. The nodes below follow only when what they
    /// inherit is new.
    own_dirty: Vec<NodeId>,
    /// Nodes to restyle with their subtrees, matching every selector again
    /// (a rule a tool edited matches them).
    style_dirty: FastSet<NodeId>,
    /// The page background of the HTML preset (`Canvas`).
    canvas: Canvas,
    /// Nodes whose own state changed (hover, focus...), with the state bits
    /// that changed: the selectors say what they restyle.
    state_changes: FastMap<NodeId, u32>,
    /// Sheets shared by nodes that match the same rules (see `Sheet`), by
    /// a hash of the key. Emptied when the style index is made again (the
    /// rules get other numbers) and when every node is styled again.
    sheet_cache: FastMap<u64, Vec<Arc<Sheet>>>,
    sheet_cache_len: usize,
    /// The sheets with values read from the nodes above (`inherit`), by
    /// their rules, with what they read (`make_sheet`). Counted in
    /// `sheet_cache_len`, emptied with `sheet_cache`.
    inherit_sheets: FastMap<u64, Vec<InheritSheet>>,
    /// The last style made per node type and sheet (`share_style`).
    style_cache: FastMap<(TypeId, usize), Arc<ComputedStyle>>,
    /// The stable rules matched per chain of alike ancestors (see
    /// match_memo.rs). Emptied with `sheet_cache`.
    memo: MatchMemo,
    /// Styles computed once for alike nodes (see `ComputeCache`).
    computed: ComputeCache,
    /// Kept for its memory between updates.
    filter: AncestorFilter,
    /// The nodes with a `container-type`.
    pub(crate) containers: Containers,
    /// The nodes with `content-visibility: auto` or `hidden` (skip.rs).
    pub(crate) skips: crate::skip::Skips,
    /// For `skip_pass`: the parents of `skips` nodes on `lift_path` with a
    /// lifted node below that no `content-visibility` child holds, made
    /// for the layers and the number of `skips` nodes in the key.
    skip_open: (Option<SkipOpenKey>, FastMap<NodeId, bool>),
    /// Skipped `content-visibility` nodes whose children the style walk
    /// did not go into: what is inside is styled when the node shows (as
    /// in a browser). A card of a feed that lands out of view costs its
    /// own style, not that of the nodes inside it.
    style_deferred: FastSet<NodeId>,
    /// Nodes with an `inherit` that reads a declared value of a node
    /// above, with the properties it is for (None: any, or a value that
    /// reads the tree): they are styled again when what their parent
    /// declares for those changes.
    inheriting: FastMap<NodeId, Option<Box<[Atom]>>>,
    /// Nodes whose values use `attr()`, `sibling-index()` or
    /// `sibling-count()` (tree_values.rs): they are styled again when one
    /// of their attributes or their parent's child list changes.
    tree_nodes: FastSet<NodeId>,
    /// Nodes that set a custom property registered with `inherits:
    /// false`: (their own variables, the variables their children get).
    child_vars: FastMap<NodeId, (Arc<Vars>, Arc<Vars>)>,
    /// CSS variables in effect at each node (by node index), for reuse.
    pub(crate) vars: Vec<Option<Arc<Vars>>>,
    /// `--rf-press-x` and `--rf-press-y` of the nodes a press gave them (see
    /// `press_point`), as declarations set on the node itself. They stay
    /// after the release, so that a fade-out still starts at the point.
    press: FastMap<NodeId, Arc<[Declaration]>>,
    /// Nodes whose press point changed: their selectors are matched again.
    press_dirty: Vec<NodeId>,
    /// CSS text -> typed value, per node type and property. The same few
    /// declarations repeat on many nodes and every frame; parse them once.
    converted: FastMap<(TypeId, Atom), FastMap<String, Option<Converted>>>,
    /// CSS property name -> atom (None: unknown property).
    names: FastMap<String, Option<Atom>>,
    text_cache: RefCell<TextCache>,
    /// The text styles of `Ui::measure_text`, by the style text (and the
    /// `white-space` given): see `measure_style`.
    measure_styles: RefCell<FastMap<Box<str>, MeasureStyle>>,
    /// Containers of sandboxed documents (sandbox.rs): they always clip,
    /// and may show a badge. Empty in apps without such documents.
    contained: HashMap<NodeId, Option<Badge>>,
    pub(crate) fields: crate::textfield::FieldCache,
    /// Debug overlay: outline and label of one node.
    pub(crate) debug: Option<DebugOverlay>,
    /// The inspector's highlight (`Ui::set_highlight`): drawn the same way.
    pub(crate) highlight: Option<DebugOverlay>,
    /// More nodes a tool marks with an outline (`Ui::set_highlight_nodes`):
    /// the readers of a signal. Empty in apps without tools.
    pub(crate) highlight_nodes: Vec<NodeId>,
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
    /// The scroll bar of a scroll container that is under the pointer or
    /// held (input.rs): it is drawn hovered or held.
    pub(crate) bar: Option<ContainerBar>,
}

/// `node` is inside `ancestor` (and is not it).
pub(crate) fn is_below(ctx: &Context, node: NodeId, ancestor: NodeId) -> bool {
    let mut up = ctx.node(node).and_then(|n| n.parent);
    while let Some(a) = up {
        if a == ancestor {
            return true;
        }
        up = ctx.node(a).and_then(|n| n.parent);
    }
    false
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
    /// Text nodes that a box with columns broke into pieces: the pieces
    /// after the first (`LayoutTree::set_fragments`).
    frags: FastMap<NodeId, Box<[L::Fragment]>>,
    /// The window has another size and fixed nodes are in the tree: the
    /// children of widgets that place them are laid out again (a fixed
    /// node inside is placed against the window).
    window_moved: bool,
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

/// One CSS value, converted for a property.
#[derive(Clone)]
enum Converted {
    One(Value),
    /// The longhands of a shorthand whose own property cannot hold the
    /// value (`margin: 0 auto`).
    Many(Arc<[(Atom, Value)]>),
}

/// The longhands of `name: value` converted for `node`, when `name` is a
/// shorthand and every part can be read.
fn split_shorthand(ctx: &Context, node: NodeId, name: &str, value: &str) -> Option<Arc<[(Atom, Value)]>> {
    let mut out = Vec::new();
    let mut ok = true;
    let expanded = rf_markup::expand_shorthand(name, value, &mut |n, v| match ctx.lookup_atom(n).and_then(|a| Some((a, ctx.convert(node, a, &Value::from(v)).ok()?))) {
        Some(part) => out.push(part),
        None => ok = false,
    });
    (expanded == rf_markup::Expanded::Yes && ok && !out.is_empty()).then(|| out.into())
}

/// Can a longhand that is a string to its node type (it is read when the
/// node is painted) hold this value? Only the side colors of a border are
/// asked: a `border-color` that `var()` gave splits into them.
fn holds_late(prop: Atom, value: &Value) -> bool {
    match prop {
        atoms::BORDER_TOP_COLOR | atoms::BORDER_RIGHT_COLOR | atoms::BORDER_BOTTOM_COLOR | atoms::BORDER_LEFT_COLOR => {
            value.as_str().is_none_or(|s| s.trim().is_empty() || rf_core::value::parse_color_or_current(s).is_some())
        }
        _ => true,
    }
}

/// The properties `style_node` reads for every node (see there). The
/// longhands of `transition` and of `animation` share a place each: it
/// says that one is set (their defaults are not read).
const OWN_PROPS: [Atom; 11] = [atoms::TRANSITION, atoms::ANIMATION, atoms::CURSOR, atoms::INERT, atoms::POINTER_EVENTS, atoms::DISABLED, atoms::MODAL, atoms::TRANSITION_PROPERTY, atoms::ANIMATION_NAME, atoms::TOP_LAYER, atoms::SCROLL_TIMELINE_NAME];
const OWN_TRANSITION: usize = 0;
const OWN_ANIMATION: usize = 1;
const OWN_CURSOR: usize = 2;
const OWN_INERT: usize = 3;
const OWN_POINTER_EVENTS: usize = 4;
const OWN_DISABLED: usize = 5;
const OWN_MODAL: usize = 6;
const OWN_TRANSITION_PARTS: usize = 7;
const OWN_ANIMATION_PARTS: usize = 8;
const OWN_TOP_LAYER: usize = 9;
/// The properties of named timelines (`scroll-timeline-name`,
/// `view-timeline-name`, `timeline-scope`, ...): nearly no node has one.
const OWN_TIMELINES: usize = 10;

/// The longhands of `transition`, in the order of `rf_markup::TRANSITION_LONGHANDS`.
const TRANSITION_PARTS: [Atom; 5] = [atoms::TRANSITION_PROPERTY, atoms::TRANSITION_DURATION, atoms::TRANSITION_TIMING_FUNCTION, atoms::TRANSITION_DELAY, atoms::TRANSITION_BEHAVIOR];
/// The longhands of `animation`, in the order of `rf_markup::ANIMATION_ALL`.
const ANIMATION_PARTS: [Atom; 12] = [
    atoms::ANIMATION_DURATION,
    atoms::ANIMATION_TIMING_FUNCTION,
    atoms::ANIMATION_DELAY,
    atoms::ANIMATION_ITERATION_COUNT,
    atoms::ANIMATION_DIRECTION,
    atoms::ANIMATION_FILL_MODE,
    atoms::ANIMATION_PLAY_STATE,
    atoms::ANIMATION_NAME,
    atoms::ANIMATION_COMPOSITION,
    atoms::ANIMATION_TIMELINE,
    atoms::ANIMATION_RANGE_START,
    atoms::ANIMATION_RANGE_END,
];

/// The node's `transition` (or `animation`) value: the property, put
/// together with its longhands when one is set (`parts`). The longhands
/// come from `values` (the sheet's) and `node_props` (which win).
fn motion(transition: bool, base: Option<&Value>, parts: bool, values: &[(Atom, Value)], node_props: &[(Atom, Value)]) -> Option<Arc<str>> {
    let base = match base {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s),
        _ => None,
    };
    if !parts {
        return base.cloned();
    }
    let (atoms, names): (&[Atom], &[&str]) = if transition { (&TRANSITION_PARTS, &rf_markup::TRANSITION_LONGHANDS) } else { (&ANIMATION_PARTS, &rf_markup::ANIMATION_ALL) };
    let mut set: Vec<(&str, &str)> = Vec::new();
    for (a, v) in values.iter().chain(node_props) {
        if let (Some(i), Value::String(text)) = (atoms.iter().position(|x| x == a), v)
            && !text.trim().is_empty()
        {
            set.retain(|(n, _)| *n != names[i]);
            set.push((names[i], text));
        }
    }
    rf_markup::join_lists(if transition { "transition" } else { "animation" }, base.map(|b| &**b), &set).map(Arc::from)
}

/// The `transition` value of a node outside the style pass: from what
/// the stylesheets gave it (`sheet`, of the last update), what is set on
/// the node and the type's default. For native widgets
/// (`WidgetCx::transition`).
pub(crate) fn transition_text(ctx: &Context, id: NodeId, sheet: Option<&Sheet>) -> Option<Arc<str>> {
    if !cfg!(feature = "animations") {
        return None;
    }
    let values: &[(Atom, Value)] = sheet.map_or(&[], |s| &s.values);
    let node_props = ctx.node(id).map_or(&[][..], |n| &n.props);
    let (mut base, mut parts) = (None, false);
    let in_order: Box<dyn Iterator<Item = &(Atom, Value)>> = match sheet {
        Some(s) => Box::new(s.in_order(node_props)),
        None => Box::new(node_props.iter()),
    };
    for (a, v) in in_order {
        match own_prop(*a) {
            Some(OWN_TRANSITION) => base = Some(v),
            Some(OWN_TRANSITION_PARTS) => parts = true,
            _ => {}
        }
    }
    let default = if base.is_none() { ctx.type_default(id, atoms::TRANSITION) } else { None };
    motion(true, base.or(default.as_ref()), parts, values, node_props)
}

/// The place of `a` in [`OWN_PROPS`].
#[inline]
fn own_prop(a: Atom) -> Option<usize> {
    Some(match a {
        atoms::TRANSITION => OWN_TRANSITION,
        atoms::ANIMATION => OWN_ANIMATION,
        atoms::CURSOR => OWN_CURSOR,
        atoms::INERT => OWN_INERT,
        atoms::POINTER_EVENTS => OWN_POINTER_EVENTS,
        atoms::DISABLED => OWN_DISABLED,
        atoms::MODAL => OWN_MODAL,
        atoms::TOP_LAYER => OWN_TOP_LAYER,
        atoms::TRANSITION_PROPERTY | atoms::TRANSITION_DURATION | atoms::TRANSITION_TIMING_FUNCTION | atoms::TRANSITION_DELAY | atoms::TRANSITION_BEHAVIOR => OWN_TRANSITION_PARTS,
        atoms::ANIMATION_NAME
        | atoms::ANIMATION_DURATION
        | atoms::ANIMATION_TIMING_FUNCTION
        | atoms::ANIMATION_DELAY
        | atoms::ANIMATION_ITERATION_COUNT
        | atoms::ANIMATION_DIRECTION
        | atoms::ANIMATION_FILL_MODE
        | atoms::ANIMATION_PLAY_STATE
        | atoms::ANIMATION_COMPOSITION
        | atoms::ANIMATION_TIMELINE
        | atoms::ANIMATION_RANGE_START
        | atoms::ANIMATION_RANGE_END => OWN_ANIMATION_PARTS,
        atoms::SCROLL_TIMELINE_NAME | atoms::SCROLL_TIMELINE_AXIS | atoms::VIEW_TIMELINE_NAME | atoms::VIEW_TIMELINE_AXIS | atoms::VIEW_TIMELINE_INSET | atoms::TIMELINE_SCOPE => OWN_TIMELINES,
        _ => return None,
    })
}

/// A node's values and variables with its moving custom properties in
/// place (see `FrameState::move_vars`).
type Moved = (Arc<[(Atom, Value)]>, usize, Arc<Vars>);

/// What the stylesheets give one node: the cascade's values, converted.
/// Valid while the node matches the same rules under the same variables.
/// Nodes of one type that match the same rules under the same parent
/// variables share one (`FrameState::sheet_cache`): rows and cells of a
/// list are matched once, and their values are kept once.
pub(crate) struct Sheet {
    /// The rules that matched, in cascade order: (cascade key, rule).
    rules: Box<[(u64, u32)]>,
    /// What the values read of the parent's variables. A sheet is kept
    /// when the variables above the node change but none it reads
    /// (`Sheet::holds_for`).
    reads: rf_markup::VarReads,
    ty: TypeId,
    values: Box<[(Atom, Value)]>,
    /// `values[important..]` come from `!important` declarations: they
    /// win over what is set on the node itself.
    important: usize,
    /// The parent's variables the values were made with.
    parent_vars: Arc<Vars>,
    /// The node's own variables.
    vars: Arc<Vars>,
    /// The declarations of the node's own style the values were made with
    /// (`FrameState::press`); None for most nodes.
    own: Option<Arc<[Declaration]>>,
}

/// Two lists of own declarations say the same (where they are in the
/// source does not count).
fn same_decls(a: &[Declaration], b: &[Declaration]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.important == b.important && a.name == b.name && a.value == b.value)
}

impl Sheet {
    /// The values are those the cascade gives under the parent's
    /// variables `vars`: they are the variables the sheet was made with,
    /// or the variables it reads have the same values in both.
    fn holds_for(&self, vars: &Arc<Vars>) -> bool {
        use rf_markup::VarReads;
        Arc::ptr_eq(&self.parent_vars, vars)
            || match &self.reads {
                VarReads::Nothing => true,
                VarReads::Names(names) => names.iter().all(|n| self.parent_vars.get(&**n) == vars.get(&**n)),
                VarReads::All => false,
            }
    }

    /// The sheet's values and the node's own (`set`) in the order in which
    /// they apply: the later ones win.
    fn in_order<'a>(&'a self, set: &'a [(Atom, Value)]) -> impl Iterator<Item = &'a (Atom, Value)> {
        let (normal, important) = self.values.split_at(self.important);
        normal.iter().chain(set).chain(important)
    }

    /// The winning value the sheet gives `prop`.
    fn value(&self, prop: Atom) -> Option<&Value> {
        self.values.iter().rev().find(|(a, _)| *a == prop).map(|(_, v)| v)
    }

    /// The sheet's `!important` value of `prop`.
    fn important_value(&self, prop: Atom) -> Option<&Value> {
        self.values[self.important..].iter().rev().find(|(a, _)| *a == prop).map(|(_, v)| v)
    }
}

/// The styles computed last per node type and sheet, each with what it
/// was computed from: a node of that type with that sheet, the same
/// inherited text, the same units (`rem`, viewport, container) and the
/// same style properties set on the node itself gets the same style.
/// Such nodes share the style without computing or comparing it again.
/// A few are kept per type and sheet (`ALIKE_STYLES`): the texts of a
/// row stand under parents with other fonts, and the row after it has
/// the same ones.
#[derive(Default)]
struct ComputeCache {
    styles: FastMap<(TypeId, usize), Vec<Computed>>,
    /// By atom number: 1 = a style property, 2 = not one (it changes no
    /// style: `text`, `class`...), 0 = not known yet. Learned from
    /// `style::compute_layered_own`.
    kinds: Vec<u8>,
}

struct Computed {
    /// (kept so that its address names no other sheet)
    _sheet: Option<Arc<Sheet>>,
    parent_text: TextStyle,
    /// `rem`, viewport and container sizes and `rlh`, as bits.
    units: [u32; 6],
    /// The style properties that were set on the node (`display` of a
    /// `<show>`, the `style` of a part that every row has), in the
    /// node's order.
    own: Box<[(Atom, Value)]>,
    /// The units the style used (`LenEnv::used`).
    used: u8,
    style: Arc<ComputedStyle>,
}

/// Styles kept per node type and sheet (`ComputeCache`).
const ALIKE_STYLES: usize = 16;

impl ComputeCache {
    /// (the cache holds the shared values of its styles, see `rf_core::intern`)
    fn clear(&mut self) {
        for c in self.styles.values().flatten() {
            TextStyle::unpin(c.style.text.handles());
        }
        self.styles.clear();
    }

    fn learn(&mut self, a: Atom, style: bool) {
        let i = a.0 as usize;
        if self.kinds.len() <= i {
            self.kinds.resize(i + 1, 0);
        }
        self.kinds[i] = if style { 1 } else { 2 };
    }

    /// It is known of each of `props` (set on a node) whether it is a style property.
    fn known(&self, props: &[(Atom, Value)]) -> bool {
        props.iter().all(|(a, _)| self.kinds.get(a.0 as usize).is_some_and(|k| *k != 0))
    }

    /// The style properties among `props` (set on a node) are `own`, with
    /// the same values. False when one of `props` is not known yet.
    fn same_own(&self, props: &[(Atom, Value)], own: &[(Atom, Value)]) -> bool {
        let mut own = own.iter();
        for p in props {
            match self.kinds.get(p.0.0 as usize) {
                Some(2) => {}
                Some(1) if own.next() == Some(p) => {}
                _ => return false,
            }
        }
        own.next().is_none()
    }

    fn units(env: &rf_core::LenEnv) -> [u32; 6] {
        [env.rem.to_bits(), env.viewport.0.to_bits(), env.viewport.1.to_bits(), env.container.0.to_bits(), env.container.1.to_bits(), env.rlh.to_bits()]
    }

    fn key(ty: TypeId, sheet: Option<&Arc<Sheet>>) -> (TypeId, usize) {
        (ty, sheet.map_or(0, |s| Arc::as_ptr(s) as usize))
    }

    /// The style kept for a node of type `ty` with `sheet` and the set
    /// properties `props`, under `parent_text` and the units of `env`.
    fn get(&self, ty: TypeId, sheet: Option<&Arc<Sheet>>, props: &[(Atom, Value)], parent_text: &TextStyle, env: &rf_core::LenEnv) -> Option<(Arc<ComputedStyle>, u8)> {
        let list = self.styles.get(&Self::key(ty, sheet))?;
        let units = Self::units(env);
        let c = list.iter().find(|c| c.units == units && c.parent_text == *parent_text && self.same_own(props, &c.own))?;
        Some((c.style.clone(), c.used))
    }

    /// Keep `style` (see `get`). Call it when `known(props)`.
    fn put(&mut self, ty: TypeId, sheet: Option<&Arc<Sheet>>, props: &[(Atom, Value)], parent_text: &TextStyle, env: &rf_core::LenEnv, style: &Arc<ComputedStyle>) {
        if self.styles.len() >= SHEET_CACHE_MAX {
            self.clear();
        }
        let own: Box<[(Atom, Value)]> = props.iter().filter(|(a, _)| self.kinds.get(a.0 as usize) == Some(&1)).cloned().collect();
        let c = Computed { _sheet: sheet.cloned(), parent_text: *parent_text, units: Self::units(env), own, used: env.used.get(), style: style.clone() };
        TextStyle::pin(style.text.handles());
        let list = self.styles.entry(Self::key(ty, sheet)).or_default();
        // (the same node again: in its place; else the oldest one goes)
        let old = match list.iter().position(|o| o.units == c.units && o.parent_text == c.parent_text && o.own == c.own) {
            Some(i) => Some(std::mem::replace(&mut list[i], c)),
            None => {
                let old = (list.len() >= ALIKE_STYLES).then(|| list.remove(0));
                list.push(c);
                old
            }
        };
        if let Some(old) = old {
            TextStyle::unpin(old.style.text.handles());
        }
    }
}

/// A sheet with values that `inherit` read from the nodes above or that
/// `attr()` read from the node, and what each read: the property and its
/// value above, the attribute and its value on the node.
struct InheritSheet {
    sheet: Arc<Sheet>,
    reads: InheritReads,
    attrs: InheritReads,
}

/// What each `inherit` of a sheet read: the property and its value above.
type InheritReads = Box<[(Atom, Option<Value>)]>;

/// Sheets kept per kind of node for the nodes under other variables or
/// with other values above (`FrameState::make_sheet`).
const FREE_SHEETS: usize = 8;
/// Shared sheets are dropped when there are more than this (and the nodes
/// keep theirs).
const SHEET_CACHE_MAX: usize = 1 << 14;
/// `pointer-events: none` is in effect (a child can set `auto` again).
const POINTER_NONE: u8 = 1;
/// `disabled` or `inert` here or above (nothing below takes it back).
const POINTER_OFF: u8 = 2;
/// Inside a `disabled` node that has a `cursor` of its own (set on it or
/// by a stylesheet, not its type's default): the pointer shows that
/// cursor (`cursor: not-allowed`), though the node takes no input.
const POINTER_DISABLED_CURSOR: u8 = 4;

impl NodeLayout {
    /// `disabled` or `inert` here or above: the node takes no input.
    pub(crate) fn is_off(&self) -> bool {
        self.pointer & POINTER_OFF != 0
    }
}

/// What a node's values read besides its sheets: declared values of the
/// nodes above (`inherit`), or the tree (`attr()`, `sibling-index()`).
#[derive(Default)]
struct Reads {
    /// The place among the siblings (`sibling-index()`), or what can not be said.
    any: bool,
    /// The properties whose value an `inherit` reads from above.
    props: Vec<Atom>,
    /// The attributes of the node that an `attr()` reads, with their values.
    attrs: Vec<(Atom, Option<Value>)>,
    /// `env(device-tilt-*)`: the sheet is the node's own (tilt.rs).
    tilt: bool,
}

impl Reads {
    fn reads(&self) -> bool {
        self.any || !self.props.is_empty() || !self.attrs.is_empty()
    }
}

/// What changed of what a node's children inherit (`style_node`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inherit {
    Same,
    /// Only the variables.
    Vars,
    /// The text style, the cursor, or another inherited value.
    All,
}

/// What a node hands down to its children when styles are computed.
#[derive(Clone)]
struct Inherited {
    text: TextStyle,
    vars: Arc<Vars>,
    cursor: Atom,
    /// Why it ignores the pointer (`POINTER_NONE`, `POINTER_OFF`); 0: it does not.
    pointer: u8,
    inert: bool,
    /// `display: none` here or above (see `NodeLayout::hidden`).
    hidden: bool,
}

/// What the style pass does with a node (bits, see `FrameState::update`;
/// a node that only needs its style computed again, keeping the cascade's
/// result while its parent's variables are the same, is in
/// `StylePass::todo`). Match its selectors again.
const MATCH: u8 = 2;
/// Match its selectors and those of its whole subtree again.
const MATCH_ALL: u8 = 4;

/// What one style pass shares between its nodes.
struct StylePass<'a, 'i> {
    inputs: &'a StyleInputs<'i>,
    /// Type and atom names by number.
    names: Arc<Names>,
    /// The atom of the attribute `aria-modal` (None: no node has it).
    aria_modal: Option<Atom>,
    types: TextTypes,
    viewport: (f32, f32),
    root: NodeId,
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    /// The nodes whose selectors are matched again (`MATCH`, `MATCH_ALL`).
    marks: FastMap<NodeId, u8>,
    /// The nodes to style again that are not in `marks`.
    todo: Vec<NodeId>,
    /// The ancestors of the node being styled, for the cascade (in step
    /// with `path` while `synced`).
    filter: AncestorFilter,
    synced: bool,
    /// The nodes from the top of the running walk down to the node being
    /// styled (not included).
    path: Vec<NodeId>,
    /// The nodes in `filter`, from the root down: the ancestors of the
    /// walk's first node (the first `base`), then the walk's path.
    chain: Vec<NodeId>,
    /// The chain numbers (`MatchMemo::chain`) of the nodes in `chain`.
    chain_ids: Vec<u32>,
    /// The node `cascade` matched last, and its chain number.
    last_chain: (NodeId, u32),
    memo: MatchMemo,
    base: usize,
    /// Scratch for the cascade.
    decls: Vec<rf_markup::Won<'a>>,
    rules: Vec<(u64, u32)>,
    /// A list for the rules that can match a node (`match_rules`), used again.
    candidates: Vec<u32>,
    warnings: Vec<String>,
    /// The styled nodes with the style each had before (None: a new node).
    /// The styled nodes, and whether a layout made with the style each had
    /// before still holds (`same_layout`; None: a new node).
    restyled: Vec<(NodeId, Option<bool>)>,
    any_running: bool,
    /// The nodes that made `any_running` true.
    running: Vec<NodeId>,
    /// How many nodes had their selectors matched.
    matched: usize,
    /// Of those, how many took their stable rules from the memo.
    memo_hits: usize,
    /// Nodes that kept their style below a change of variables (`pass_vars_on`).
    passed: usize,
    /// Pairs of variable maps compared in this pass, and whether they are
    /// equal (`same_vars`): the nodes of a subtree compare the same pair.
    vars_same: Vec<(Arc<Vars>, Arc<Vars>, bool)>,
}

impl StylePass<'_, '_> {
    /// `a` and `b` hold the same variables. A map has hundreds of them
    /// in a web app's sheets: the answer for a pair is kept for the pass.
    fn same_vars(&mut self, a: &Arc<Vars>, b: &Arc<Vars>) -> bool {
        if Arc::ptr_eq(a, b) {
            return true;
        }
        if let Some(k) = self.vars_same.iter().position(|(x, y, _)| (Arc::ptr_eq(x, a) && Arc::ptr_eq(y, b)) || (Arc::ptr_eq(x, b) && Arc::ptr_eq(y, a))) {
            return self.vars_same[k].2;
        }
        let same = **a == **b;
        if self.vars_same.len() >= 16 {
            self.vars_same.remove(0);
        }
        self.vars_same.push((a.clone(), b.clone(), same));
        same
    }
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
/// the next sibling). One walk from the root down the ways to the nodes:
/// the cost is the nodes on those ways with their children, not the place
/// of each node among its siblings (a feed of a thousand cards with a
/// badge each).
fn tree_order(ctx: &Context, nodes: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
    let list: Vec<NodeId> = nodes.collect();
    if list.len() < 2 {
        return list;
    }
    // each node on a way up, with how often it was asked for
    let mut ways: FastMap<NodeId, u32> = FastMap::default();
    let mut top: Option<NodeId> = None;
    for &n in &list {
        if ctx.node(n).is_none() {
            return tree_order_by_paths(ctx, list);
        }
        *ways.entry(n).or_insert(0) += 1;
        let mut at = n;
        while let Some(p) = ctx.node(at).and_then(|x| x.parent) {
            if ways.contains_key(&p) {
                at = NodeId::NULL;
                break;
            }
            ways.insert(p, 0);
            at = p;
        }
        // (the top of a way that met no other way: one tree has one)
        if !at.is_null() {
            if top.is_some_and(|t| t != at) {
                return tree_order_by_paths(ctx, list);
            }
            top = Some(at);
        }
    }
    let mut out = Vec::with_capacity(list.len());
    let mut stack: Vec<NodeId> = top.into_iter().collect();
    while let Some(n) = stack.pop() {
        for _ in 0..ways.get(&n).copied().unwrap_or(0) {
            out.push(n);
        }
        if out.len() == list.len() {
            break;
        }
        stack.extend(ctx.node(n).map_or(&[][..], |x| &x.children).iter().rev().filter(|c| ways.contains_key(c)));
    }
    out
}

/// [`tree_order`] for nodes of more than one tree, or with nodes that are
/// gone: by the place of each node among its siblings, from its top down.
fn tree_order_by_paths(ctx: &Context, nodes: Vec<NodeId>) -> Vec<NodeId> {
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
    let mut list: Vec<(Vec<usize>, NodeId)> = nodes.into_iter().map(|n| (path(n), n)).collect();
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

/// The `contain` bits that make a node hold what is inside it: a
/// `position: fixed` node inside is placed against it, and a `z-index`
/// inside counts inside only (CSS: `contain: layout` and `paint`).
const CONTAINS_ORDER: u8 = L::Style::CONTAIN_LAYOUT | style::CONTAIN_PAINT;

/// A node with this style holds the fixed nodes inside it: they are placed
/// against it, not against the window (CSS: a transform, `translate`,
/// `rotate`, `scale`, `perspective`, `contain: layout` or `paint`, a
/// `container-type` with a size, a `filter`, a `backdrop-filter`, or a
/// `will-change` of one of these). It holds the absolute nodes too.
fn holds_fixed(cs: &ComputedStyle) -> bool {
    cs.paint.transform.is_some()
        || cs.layout.contain & CONTAINS_ORDER != 0
        // (a size container; `container-type: scroll-state` has no size bits and holds nothing)
        || (cs.layout.contain & style::CONTAIN_QUERY != 0 && cs.layout.contain & 0x03 != 0)
        || cs.paint.effects.as_ref().is_some_and(|e| !e.filter.is_none() || !e.backdrop.is_none() || e.will_change_block)
}

/// A node with this style holds the absolute nodes inside it (on a web
/// page; containing.rs): it is positioned, or it holds the fixed nodes.
pub(crate) fn holds_absolute_style(cs: &ComputedStyle) -> bool {
    cs.positioned || cs.layout.position != L::Position::Relative || holds_fixed(cs)
}

/// True if a layout made for style `old` is still right for `new`.
/// `whole_text`: any text property counts (native widgets may use them all).
fn same_layout(old: &ComputedStyle, new: &ComputedStyle, whole_text: bool) -> bool {
    let (a, b) = (&new.text, &old.text);
    new.layout == old.layout
        && new.inline == old.inline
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
        // (the decoration lines are made with the text; their color is not)
        && a.bits == b.bits
        // (the indent and the decoration's thickness; its color comes along)
        && a.rare == b.rare
        && new.vertical_align == old.vertical_align
        && new.anchor == old.anchor
        && (!whole_text || a == b)
}

/// Round a box's edges to the device pixel grid (painting only; layout keeps
/// exact values). Sharp edges instead of edges blurred over two pixels.
impl FrameState {
    /// A scroll offset on the device pixel grid (the display list paints
    /// a scroll container's content there).
    #[inline]
    fn on_grid(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let s = if self.pixel_scale > 0.0 { self.pixel_scale } else { 1.0 };
        ((x * s).round() / s, (y * s).round() / s)
    }
}

fn snap(r: Rect, scale: f32) -> Rect {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let (x0, y0) = ((r.x * s).round() / s, (r.y * s).round() / s);
    let (x1, y1) = (((r.x + r.width) * s).round() / s, ((r.y + r.height) * s).round() / s);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The box `r` (layout coordinates) less `off`, snapped to the device
/// pixel grid. When `off` is on the grid itself, the box is snapped first
/// and then moved: a box moved by whole pixels then has the very same
/// edges, moved (a kept run of children used at an offset draws what a new
/// recording draws, kept.rs).
fn snap_off(r: Rect, off: (f32, f32), scale: f32) -> Rect {
    let s = if scale > 0.0 { scale } else { 1.0 };
    if (off.0 * s).fract() == 0.0 && (off.1 * s).fract() == 0.0 {
        let q = snap(r, scale);
        return Rect::new(q.x - off.0, q.y - off.1, q.width, q.height);
    }
    snap(Rect::new(r.x - off.0, r.y - off.1, r.width, r.height), scale)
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
    /// The label of a part (`Ui::highlight_region`) instead of the node's.
    pub label: Option<String>,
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
    /// A part inside the node (`Ui::highlight_region`): this window
    /// rectangle is marked instead of the node's box.
    pub part: Option<Rect>,
}

impl Highlight {
    /// The full highlight: box model, label and layout overlay.
    pub fn new(node: NodeId) -> Highlight {
        Highlight { node, box_model: true, label: true, layout: true, part: None }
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

impl Drop for FrameState {
    fn drop(&mut self) {
        self.unpin_all();
        self.computed.clear();
        clear_style_cache(&mut self.style_cache);
    }
}

impl FrameState {
    /// The text of a node as a drawing in opaque colors: the mask of
    /// `background-clip: text`. `None` for a node without text.
    #[cold]
    fn text_mask(&self, l: &NodeLayout, scroll: &HashMap<NodeId, (f32, f32)>, at: crate::textfield::TextAt, moving: bool) -> Option<std::sync::Arc<DisplayList>> {
        l.text.as_ref()?;
        // (the text in an opaque color: a transparent text color is the usual way to show the background)
        let mut opaque = l.clone();
        std::sync::Arc::make_mut(&mut opaque.style).text.color = 0xFF00_0000;
        let mut mask = DisplayList::new();
        crate::textfield::paint_text(self, &mut mask, &opaque, None, scroll, at, 1.0, moving);
        for cmd in &mut mask.cmds {
            if let rf_render::Cmd::Glyphs { color, .. } = cmd {
                *color |= 0xFF00_0000;
            }
        }
        Some(std::sync::Arc::new(mask))
    }
}

/// The box of a node without decorations: its background and border.
#[inline]
fn plain_box(dl: &mut DisplayList, ps: &rf_core::style::PaintStyle, r: Rect, op: f32) {
    let fill = match crate::deco::gradient_ends(ps) {
        Some((top, bottom)) => Fill::VerticalGradient(with_opacity(top, op), with_opacity(bottom, op)),
        None => Fill::Solid(with_opacity(ps.background, op)),
    };
    // the background on the whole border box, under the border: the
    // renderers keep its soft edge from showing through an opaque border
    // (the GPU draws both as one shape)
    dl.rect(r, ps.border_radius, fill);
    dl.border(r, ps.border_radius, ps.border_width, with_opacity(ps.border_color, op));
}

/// The font of a text style. Plain sans and mono text (nearly all text)
/// is answered right here; other faces and families are looked up once and
/// then remembered by the font collection.
#[inline]
pub(crate) fn font_for(fonts: &FontCollection, set: &FontSet, t: &TextStyle) -> FontId {
    match (t.family, t.weight, t.italic, t.rare) {
        (FontFamily::SANS, 400, false, 0) => set.sans,
        (FontFamily::SANS, 700, false, 0) => set.sans_bold,
        (FontFamily::MONO, 400, false, 0) => set.mono,
        _ => axes(fonts, stretched(fonts, made_up(styled_font(fonts, set, t), t), t), t),
    }
}

/// The sizes of `ch`, `ex`, `cap` and `ic` in the font of `t`, in em (CSS
/// Values 4): the advance of "0", the x-height, the height of the
/// capitals, the advance of "水". What the font lacks is the CSS guess.
pub(crate) fn font_units(fonts: &FontCollection, set: &FontSet, t: &TextStyle) -> rf_core::FontUnits {
    let guess = rf_core::FontUnits::GUESS;
    let Some(font) = fonts.get(font_for(fonts, set, t)) else { return guess };
    let m = font.metrics();
    if m.units_per_em == 0 {
        return guess;
    }
    let em = m.units_per_em as f32;
    let advance = |c: char| font.glyph_id(c).map(|g| font.advance(g) * font.size_adjust() / em).filter(|a| *a > 0.0);
    let height = |h: f32| (h > 0.0).then_some(h / em);
    rf_core::FontUnits {
        ch: advance('0').unwrap_or(guess.ch),
        ex: height(m.x_height).unwrap_or(guess.ex),
        cap: height(m.cap_height).unwrap_or(guess.cap),
        ic: advance('\u{6C34}').unwrap_or(guess.ic),
    }
}

/// `id` without the bold or the slant drawn for a face the family lacks
/// when `font-synthesis` says not to make them.
fn made_up(id: FontId, t: &TextStyle) -> FontId {
    use rf_core::style::TextRare;
    if t.rare == 0 {
        return id;
    }
    let v = t.rare().variants;
    let weight = if v & TextRare::NO_SYNTH_WEIGHT != 0 { FontId::BOLD | FontId::WEIGHT } else { 0 };
    let style = if v & TextRare::NO_SYNTH_STYLE != 0 { FontId::OBLIQUE } else { 0 };
    FontId(id.0 & !(weight | style))
}

/// `id` at the width of `font-stretch`: another face of its family, or
/// the `wdth` axis of a variable font.
fn stretched(fonts: &FontCollection, id: FontId, t: &TextStyle) -> FontId {
    if t.rare == 0 {
        return id;
    }
    let stretch = t.rare().stretch();
    if stretch == 100.0 { id } else { fonts.stretched(id, stretch) }
}

/// `id` with the axes of a variable font the style sets: the optical
/// size from the font size (`opsz`, as `font-optical-sizing: auto`),
/// then `font-variation-settings`. The same id for other fonts.
fn axes(fonts: &FontCollection, id: FontId, t: &TextStyle) -> FontId {
    let Some(font) = fonts.get(id) else { return id };
    if font.axes().is_empty() {
        return id;
    }
    let mut settings = Vec::new();
    // (font-optical-sizing: none leaves the axis alone)
    if font.has_axis(*b"opsz") && (t.rare == 0 || t.rare().variants & rf_core::style::TextRare::NO_OPTICAL_SIZE == 0) {
        // (whole pixels: one instance per size)
        settings.push((*b"opsz", t.font_size.round()));
    }
    if t.rare != 0 {
        settings.extend(rf_core::style::tag_settings(t.rare().variations));
    }
    fonts.instance(id, &settings)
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

/// A text style that `FrameState::measure_style` made, and what it was
/// made from.
struct MeasureStyle {
    parent: TextStyle,
    rem: f32,
    rlh: f32,
    viewport: (f32, f32),
    text: TextStyle,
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
    /// Children that flow in the text as boxes: (byte offset in the text,
    /// node). `NodeId::NULL` is the room at one end of a span with a
    /// margin, a border or padding: its width is the next of `gaps`.
    inlines: Vec<(usize, NodeId)>,
    /// The width of each such room, and the side it goes with when a line
    /// breaks there (the start of a span goes with what follows it).
    gaps: Vec<(f32, InlineKind)>,
    /// The spans that draw a box (a background or a border): (node, first
    /// byte, end byte of their text and the text of what is inside them).
    boxed: Vec<(NodeId, usize, usize)>,
    /// A line break is due before the next text or box: a span with
    /// `display: block` ended (its text style and node, for the break).
    brk: Option<(TextStyle, NodeId)>,
    /// The text is a flex row whose runs of words are items (`items_gap`):
    /// each run is a line of its own, so a space at its start collapses.
    items: bool,
}

/// What [`pieces`] reads of the style of a node in a text.
#[derive(Clone, Copy)]
struct PieceStyle {
    text: TextStyle,
    /// `display: inline`.
    inline: bool,
    /// An atomic inline box ([`atomic`]): a box in the line, not a piece.
    atomic: bool,
    /// A flex or grid box in the line ([`block_box`]): a line of its own.
    block_box: bool,
    /// `display: block` (or `flow-root`, `list-item`): a span with it in
    /// a text starts and ends a line, as a block in an inline does in CSS.
    block: bool,
    /// The room at the start and at the end of the span: margin, border
    /// and padding (left and right, swapped for right to left).
    edges: [f32; 2],
    /// It draws a box: a background or a border.
    boxed: bool,
    /// A text node that is a flex row (`display: flex` or `inline-flex`
    /// set by the page): its boxes and its runs of text are items, with
    /// this `column-gap` between them (see `item_gaps`).
    items_gap: Option<f32>,
    /// `position: absolute` or `fixed`: a box out of the flow, not an
    /// item of a flex row (no gap around it).
    out_of_flow: bool,
    /// `display: contents` (not `contents-box`): no box of its own, its
    /// children are pieces of the text it is in (a `<repeat>` in a `p`).
    contents: bool,
}

/// The text being finished, the padding box its absolute boxes are
/// placed against, and the definite height its boxes in the flow take
/// their percentage heights of (`Adapter::holder`).
type Finishing = (NodeId, (f32, f32), Option<f32>);

/// A child of a text node, laid out as a box that flows in the text.
#[derive(Clone, Copy)]
struct InlineChild {
    /// Its margin box and its place on the line (`offset` is set per use).
    bx: InlineBox,
    /// Left and top margin: where the border box starts in the margin box.
    margin: (f32, f32),
    /// Left plus right margin. (Kept as it is: the margin box width minus
    /// the border box width is not the same number in floats, and a limit
    /// made from that changes a little with every layout.)
    across: f32,
    /// Width of the border box when it has all the room it wants.
    natural: f32,
    /// Width limit of the layout that is in `Adapter::out` now.
    limit: Option<f32>,
    /// The border box an absolute box was given by its insets (`fill_of`),
    /// on the axes where it has both and an `auto` size.
    fill: (Option<f32>, Option<f32>),
    /// The height its percentage heights were of (`Adapter::percent_base`):
    /// none while that is not known.
    base: Option<f32>,
}

/// Where the local box of a box in a text is measured from, in the
/// window: its place `at` in the lines of a text whose content box is
/// `content`, plus its margins (on whole pixels, so text inside a box
/// stays sharp). `b`: the box as it was laid out.
fn inline_corner(content: Rect, text: &TextStyle, at: &rf_text::InlinePos, b: Option<&InlineChild>, page_pixels: bool) -> (f32, f32) {
    let m = b.map_or((0.0, 0.0), |b| b.margin);
    let (x, y) = match text.vertical() {
        // (the box is not turned: its corner goes where the turned box's
        // would; along the line it takes its height, see `along_line`)
        true => {
            let r = b.map_or(rf_render::Rect::new(0.0, 0.0, 0.0, 0.0), |b| rf_render::Rect::new(at.x, at.y, b.bx.height, b.bx.width));
            let r = rf_render::map_rect(&text_turn(content, text), &r);
            (r.x - content.x + m.0, r.y - content.y + m.1)
        }
        false => (at.x + m.0, at.y + m.1),
    };
    // (in an anonymous item that is not on whole pixels, `page_pixels`:
    // on whole pixels of the page, as an item of its own would be. A half
    // pixel goes down and right, also for a box above or left of the
    // content box: a negative margin must not round the other way)
    let whole = |v: f32| (v + 0.5).floor();
    if page_pixels {
        return (whole(content.x + x), whole(content.y + y));
    }
    (content.x + whole(x), content.y + whole(y))
}

/// The box of an atomic inline as the lines of text `text` see it: in
/// vertical text the lines run down the box, so the box takes its height
/// along the line and its width across it (it is not turned), centred on
/// the line.
fn along_line(bx: InlineBox, text: &TextStyle) -> InlineBox {
    if text.vertical() { InlineBox { width: bx.height, height: bx.width, align: InlineAlign::Middle, ..bx } } else { bx }
}

/// The boxes of a text node for rf-text: each child's box at its offset.
fn boxes_at(inlines: &[(usize, NodeId)], gaps: &[(f32, InlineKind)], get: impl Fn(NodeId) -> Option<InlineBox>) -> Vec<InlineBox> {
    let mut gaps = gaps.iter();
    inlines
        .iter()
        .filter_map(|&(offset, c)| match c {
            // (the room at an end of a span: a box with no height)
            NodeId::NULL => {
                let &(width, kind) = gaps.next()?;
                Some(InlineBox { offset, width, height: 0.0, align: InlineAlign::Baseline(0.0), kind })
            }
            c => Some(InlineBox { offset, ..get(c)? }),
        })
        .collect()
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

/// Where `l` is drawn with the transform `t` (its border box and what
/// sticks out of it): the right and the bottom of the bounds.
fn drawn_end(l: &NodeLayout, t: Option<&style::NodeTransform>) -> (f32, f32) {
    let b = l.style.layout.border;
    let r = l.rect;
    let area = L::Rect { x: r.x, y: r.y, width: r.width.max(b.left + l.content_size.0), height: r.height.max(b.top + l.content_size.1) };
    match t.filter(|t| t.moves()) {
        Some(t) => {
            let m = t.matrix3d(crate::space3d::transform_box(l, t, (0.0, 0.0)));
            let e = L::transformed_bounds(&m, area);
            (e.x + e.width, e.y + e.height)
        }
        None => (area.x + area.width, area.y + area.height),
    }
}

/// The box of the one line of an input (its text is `height` high) in its
/// content box: in the middle, moved by whole pixels (a half pixel rounds
/// toward the top of the content box, so a line one pixel lower than its
/// box stays at the top). Browsers do the same with the inner editor of an
/// `<input>`.
pub(crate) fn field_line(content: Rect, height: f32) -> Rect {
    let half = (content.height - height) / 2.0;
    let dy = half.signum() * (half.abs() - 0.5).ceil().max(0.0);
    Rect::new(content.x, content.y + dy, content.width, height.max(content.height - 2.0 * dy))
}

/// The text of a text node with `display: flex` or `grid` (set by the
/// page, `ComputedStyle::items`) and no children is one anonymous item of
/// it, as in CSS: `justify-content` and `align-items` (in a grid
/// `justify-items` and `align-items`) place the block of its lines in the
/// content box `c`. The lines keep their `text-align` inside the block.
/// The content box is moved, not its size: the text sits in it as laid
/// out, and its widest line starts at the item's left edge.
fn anonymous_item(c: Rect, tl: &rf_text::TextLayout, s: &L::Style) -> Rect {
    use L::{AlignItems as A, JustifyContent as J};
    let Some(left) = tl.lines.iter().map(|l| l.x).reduce(f32::min) else { return c };
    let (w, h) = (tl.width, tl.height);
    // (the offset of a block of `size` in `room` for a place at start, center or end)
    let at = |room: f32, size: f32, place: u8| match place {
        1 => (room - size) / 2.0,
        2 => room - size,
        _ => 0.0,
    };
    let align = |a: A| match a {
        A::Center => 1,
        A::FlexEnd => 2,
        _ => 0,
    };
    let (x, y) = match s.display {
        L::Display::Grid => (s.grid.as_ref().map_or(0, |g| align(g.justify_items)), align(s.align_items)),
        _ => {
            let main = match s.justify_content {
                J::Center | J::SpaceAround | J::SpaceEvenly => 1,
                J::FlexEnd => 2,
                _ => 0,
            };
            let main = if matches!(s.flex_direction, L::FlexDirection::RowReverse | L::FlexDirection::ColumnReverse) { 2 - main } else { main };
            // (a row starts at the right in right to left)
            let main = if s.rtl && matches!(s.flex_direction, L::FlexDirection::Row | L::FlexDirection::RowReverse) { 2 - main } else { main };
            match s.flex_direction {
                L::FlexDirection::Row | L::FlexDirection::RowReverse => (main, align(s.align_items)),
                _ => (align(s.align_items), main),
            }
        }
    };
    // (the item is as wide as its widest line: `text-align` does not move it)
    Rect::new(c.x + at(c.width, w, x) - left, c.y + at(c.height, h, y), c.width, c.height)
}

/// The length of the lines of a text in content box `c`: its width, or
/// its height in a vertical writing mode (the lines run down the box).
fn line_room(c: Rect, t: &TextStyle) -> f32 {
    if t.vertical() { c.height } else { c.width }
}

/// The transform that turns the text of a vertical text node from the
/// horizontal lines it is laid out in to its content box `c` (on the
/// screen): clockwise (the first line at the right), or counter-clockwise
/// for `sideways-lr` (the text runs up, the first line at the left).
pub(crate) fn text_turn(c: Rect, t: &TextStyle) -> rf_render::Transform {
    if t.writing_mode() == 4 { [0.0, -1.0, 1.0, 0.0, c.x, c.y + c.height] } else { [0.0, 1.0, -1.0, 0.0, c.x + c.width, c.y] }
}

/// A point from the top left of the content box of a vertical text node
/// (`c`, its size) to the horizontal lines its text is laid out in.
pub(crate) fn text_point(c: (f32, f32), t: &TextStyle, x: f32, y: f32) -> (f32, f32) {
    if !t.vertical() {
        (x, y)
    } else if t.writing_mode() == 4 {
        (c.1 - y, x)
    } else {
        (y, c.0 - x)
    }
}

/// The lines of `tl` in the other order inside a box `height` high (the
/// lines of `vertical-lr` text, drawn turned clockwise, start at the left).
fn lines_reversed(tl: &TextLayout, height: f32) -> TextLayout {
    let pieces: Vec<rf_text::TextPiece> = tl.lines.iter().enumerate().map(|(line, ln)| rf_text::TextPiece { line, dx: 0.0, dy: height - 2.0 * ln.top - ln.height }).collect();
    let mut out = tl.fragmented(&pieces);
    // (not pieces of columns: hit tests and the ink read those)
    out.pieces.clear();
    out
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
        // (the exact width: text keeps its fractional widths, as in
        // browsers, and the line breaker lets a line be a hair wider, so a
        // text laid out again at its own measured width keeps its lines)
        Widths::wrap(Some(width))
    }
}

/// The spans rf-text shapes for `pieces`.
fn spans_of<'a>(fonts: &FontCollection, set: &FontSet, pieces: &'a [Piece], para_rare: u32) -> Vec<Span<'a>> {
    pieces.iter().map(|p| Span { text: &p.text, style: text_style(fonts, set, &p.style, para_rare) }).collect()
}

/// The style rf-text lays out text of style `st` in (`para_rare`: the rare
/// values of the paragraph it is in).
fn text_style(fonts: &FontCollection, set: &FontSet, st: &TextStyle, para_rare: u32) -> rf_text::TextStyle {
    let rare = if st.rare != 0 { st.rare() } else { rf_core::style::TextRare::default() };
    rf_text::TextStyle {
        font: font_for(fonts, set, st),
        size: st.font_size,
        line_height: st.line_height,
        letter_spacing: st.letter_spacing,
        color: st.color,
        rise: st.rise,
        tabular: st.bits & TextStyle::TABULAR != 0,
        word_spacing: rare.word_spacing,
        caps: caps_of(st.caps()),
        kerning: st.bits & TextStyle::NO_KERNING == 0,
        no_caps_synthesis: rare.variants & rf_core::style::TextRare::NO_SYNTH_CAPS != 0,
        // (the text node's own text is not a span on a line of
        // another text: it keeps its baseline)
        line_top: rare.text4 & rf_core::style::TextRare::LINE_TOP != 0 && st.rare != para_rare,
        // (the families after the first: for the characters it lacks)
        family: match st.family {
            FontFamily::SANS | FontFamily::MONO => rf_text::FamilyList::default(),
            FontFamily(list) => rf_text::FamilyList { key: list.0, weight: st.weight, italic: st.italic },
        },
    }
}

/// `font-variant-caps` by its number (see `TextStyle::CAPS_SHIFT`).
fn caps_of(n: u8) -> rf_text::Caps {
    use rf_text::Caps;
    match n {
        1 => Caps::SmallCaps,
        2 => Caps::AllSmallCaps,
        3 => Caps::PetiteCaps,
        4 => Caps::AllPetiteCaps,
        5 => Caps::Unicase,
        6 => Caps::TitlingCaps,
        _ => Caps::Normal,
    }
}

/// The layout options of a paragraph with the style `para` for the widths
/// `w`. Shaping reads the direction and the breaking rules from them, the
/// line breaker the widths, the alignment and the indent.
fn layout_options(para: &TextStyle, w: Widths) -> LayoutOptions {
    let align = match para.align {
        TextAlign::Start => rf_text::TextAlign::Start,
        TextAlign::Center => rf_text::TextAlign::Center,
        TextAlign::End => rf_text::TextAlign::End,
        TextAlign::Left => rf_text::TextAlign::Left,
        TextAlign::Right => rf_text::TextAlign::Right,
        TextAlign::Justify => rf_text::TextAlign::Justify,
    };
    let (direction, bidi_override) = text_direction(para);
    // (`overflow-wrap: normal`, the default: a word too wide sticks out)
    let keep_words = para.bits & TextStyle::CUT_WORDS == 0;
    let mut options = LayoutOptions { max_width: w.wrap, align, align_width: w.align, direction, bidi_override, keep_words, ..LayoutOptions::default() };
    if para.bits != 0 || para.rare != 0 {
        let indent = para.rare().indent;
        // (a percentage is of the width the text has)
        options.indent = if para.bits & TextStyle::INDENT_PERCENT != 0 { w.wrap.or(w.align).map_or(0.0, |w| w * indent / 100.0) } else { indent };
        options.word_break = match para.bits & (TextStyle::BREAK_ALL | TextStyle::KEEP_ALL) {
            TextStyle::BREAK_ALL => rf_text::WordBreak::BreakAll,
            TextStyle::KEEP_ALL => rf_text::WordBreak::KeepAll,
            _ => rf_text::WordBreak::Normal,
        };
        options.break_spaces = para.bits & TextStyle::BREAK_SPACES != 0;
        // (`pre`: the spaces at the end of a line that does not wrap take room)
        options.keep_end_spaces = para.nowrap && para.bits & TextStyle::PRE_SPACES != 0;
    }
    if para.rare != 0 {
        use rf_core::style::TextRare;
        let rare = para.rare();
        options.no_hyphens = rare.flags & TextRare::NO_HYPHENS != 0;
        if rare.text4 != 0 || rare.hyphen[0] != '\0' {
            text4_options(&mut options, &rare);
        }
        if rare.more & TextRare::TAB != 0 {
            options.tab_size = if rare.more & TextRare::TAB_PX != 0 { rf_text::TabSize::Px(rare.tab_size) } else { rf_text::TabSize::Spaces(rare.tab_size) };
        }
    }
    options
}

/// The layout options of the CSS Text 4 values of a paragraph
/// (`hyphens: auto`, `hyphenate-character`, `line-break`,
/// `text-align-last`, `text-wrap-style: pretty`, `text-box`).
#[cold]
fn text4_options(options: &mut LayoutOptions, rare: &rf_core::style::TextRare) {
    use rf_core::style::TextRare;
    let t = rare.text4;
    options.hyphenate = t & TextRare::HYPHENS_AUTO != 0 && t & TextRare::LANG_OTHER == 0;
    options.hyphen = rare.hyphen;
    options.line_break = match rare.line_break() {
        1 => rf_text::LineBreak::Loose,
        2 => rf_text::LineBreak::Strict,
        3 => rf_text::LineBreak::Anywhere,
        _ => rf_text::LineBreak::Normal,
    };
    options.align_last = match rare.align_last() {
        1 => Some(rf_text::TextAlign::Start),
        2 => Some(rf_text::TextAlign::End),
        3 => Some(rf_text::TextAlign::Left),
        4 => Some(rf_text::TextAlign::Right),
        5 => Some(rf_text::TextAlign::Center),
        6 => Some(rf_text::TextAlign::Justify),
        _ => None,
    };
    options.pretty = t & TextRare::PRETTY != 0;
    options.trim = rf_text::TextBoxTrim {
        start: t & TextRare::TRIM_START != 0,
        end: t & TextRare::TRIM_END != 0,
        over: match (t & TextRare::EDGE_OVER) >> TextRare::EDGE_OVER_SHIFT {
            1 => rf_text::TrimOver::Cap,
            2 => rf_text::TrimOver::Ex,
            _ => rf_text::TrimOver::Text,
        },
        alphabetic: t & TextRare::EDGE_ALPHABETIC != 0,
    };
}

/// The font features of a paragraph with rare text values
/// (`font-feature-settings`, the `font-variant-*` properties); `tnum`,
/// `kern` and the capital forms are put on the spans, the others go to
/// the shaper as they are (`Features::extra`).
#[cold]
fn rare_features(spans: &mut [Span], rare: &rf_core::style::TextRare) -> rf_text::Features {
    use rf_core::style::TextRare;
    let mut features = rf_text::Features::default();
    if rare.flags & TextRare::NO_LIGATURES != 0 {
        (features.liga, features.clig) = (false, false);
    }
    // the font-variant-* properties first, font-feature-settings after them
    for tag in rare.variant_features() {
        features.extra.set(tag, 1);
    }
    for (tag, v) in rf_core::style::tag_settings(rare.features) {
        let on = v != 0.0;
        let caps = |spans: &mut [Span], caps: rf_text::Caps| spans.iter_mut().for_each(|s| s.style.caps = if on { caps } else { rf_text::Caps::Normal });
        match &tag {
            b"liga" => features.liga = on,
            b"clig" => features.clig = on,
            b"rlig" => features.rlig = on,
            b"tnum" => spans.iter_mut().for_each(|s| s.style.tabular = on),
            b"kern" => spans.iter_mut().for_each(|s| s.style.kerning = on),
            b"smcp" => caps(spans, rf_text::Caps::SmallCaps),
            b"c2sc" => caps(spans, rf_text::Caps::AllSmallCaps),
            b"pcap" => caps(spans, rf_text::Caps::PetiteCaps),
            b"c2pc" => caps(spans, rf_text::Caps::AllPetiteCaps),
            b"unic" => caps(spans, rf_text::Caps::Unicase),
            b"titl" => caps(spans, rf_text::Caps::TitlingCaps),
            // (a number picks an alternate)
            _ => features.extra.set(tag, v.clamp(0.0, u16::MAX as f32) as u16),
        }
    }
    features
}

/// Shape pieces and boxes, with no width: [`text_lines`] gives the lines
/// for any widths. `para` (the text node's style) gives the direction and
/// the breaking rules.
pub(crate) fn text_shape(fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle) -> rf_text::ShapedText {
    let mut spans = spans_of(fonts, set, pieces, para.rare);
    let features = if para.rare == 0 { rf_text::Features::default() } else { rare_features(&mut spans, &para.rare()) };
    rf_text::shape(fonts, &spans, boxes, &layout_options(para, Widths::default()), &features)
}

/// The lines of shaped text for the widths `w`: what [`text_layout`]
/// gives for the same pieces, boxes, style and widths.
pub(crate) fn text_lines(fonts: &FontCollection, set: &FontSet, shaped: &rf_text::ShapedText, para: &TextStyle, w: Widths) -> TextLayout {
    let options = LayoutOptions { strut: Some(text_style(fonts, set, para, para.rare)), ..layout_options(para, w) };
    if para.rare == 0 {
        return shaped.layout(fonts, &options);
    }
    rare_lines(fonts, &|options| shaped.layout(fonts, options), &options, &para.rare())
}

/// Lay out pieces and boxes. `para` (the text node's style) gives the alignment.
pub(crate) fn text_layout(fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths) -> TextLayout {
    let mut spans = spans_of(fonts, set, pieces, para.rare);
    let options = LayoutOptions { strut: Some(text_style(fonts, set, para, para.rare)), ..layout_options(para, w) };
    if para.rare == 0 {
        return rf_text::layout_inline(fonts, &spans, boxes, &options);
    }
    let rare = para.rare();
    let features = rare_features(&mut spans, &rare);
    // (these values lay the text out for more than one width: shaped once)
    if rare.flags & rf_core::style::TextRare::BALANCE != 0 && w.wrap.is_some() {
        let shaped = rf_text::shape(fonts, &spans, boxes, &options, &features);
        return rare_lines(fonts, &|options| shaped.layout(fonts, options), &options, &rare);
    }
    rare_lines(fonts, &|options| rf_text::layout_inline_features(fonts, &spans, boxes, options, &features), &options, &rare)
}

/// The lines of a paragraph with rare text values: `text-wrap: balance`
/// and `line-clamp`. `run` lays the text out for some options.
#[cold]
fn rare_lines(fonts: &FontCollection, run: &dyn Fn(&LayoutOptions) -> TextLayout, options: &LayoutOptions, rare: &rf_core::style::TextRare) -> TextLayout {
    use rf_core::style::TextRare;
    let mut tl = run(options);
    // balance: the narrowest width that keeps the number of lines
    if rare.flags & TextRare::BALANCE != 0
        && let Some(full) = options.max_width
        && (2..=10).contains(&tl.lines.len())
    {
        let lines = tl.lines.len();
        let (mut lo, mut hi) = (full * (lines - 1) as f32 / lines as f32 * 0.8, full);
        // (only the breaks between words: a width where a word is cut or
        // sticks out is too narrow, as in browsers)
        let whole = LayoutOptions { keep_words: true, ..*options };
        for _ in 0..8 {
            let mid = (lo + hi) * 0.5;
            let t = run(&LayoutOptions { max_width: Some(mid), ..whole });
            if t.lines.len() > lines || t.width > mid + 0.01 { lo = mid } else { hi = mid }
        }
        tl = run(&LayoutOptions { max_width: Some(hi), ..*options });
        // (aligned in the whole width, as the box is that wide)
        if options.align != rf_text::TextAlign::Start {
            tl = run(&LayoutOptions { max_width: Some(hi), align_width: Some(full), ..*options });
        }
    }
    if rare.line_clamp > 0
        && let Some(cut) = tl.clamped(fonts, rare.line_clamp as usize, options.max_width.unwrap_or(tl.width))
    {
        tl = cut;
    }
    tl
}

/// The width of the widest word of `pieces`: one layout per word. With
/// `hyphens: auto` a word counts in its parts, each with the hyphen.
pub(crate) fn words_alone(fonts: &FontCollection, set: &FontSet, pieces: &[Piece], para: &TextStyle) -> f32 {
    let options = layout_options(para, Widths::default());
    let hyphenate = options.hyphenate && !para.rtl;
    pieces
        .iter()
        .flat_map(|p| p.text.split_whitespace().map(move |word| (word, p)))
        .map(|(word, p)| {
            let width = |text: Cow<str>| {
                let one = [Piece { text, style: p.style, node: p.node }];
                text_layout(fonts, set, &one, &[], para, Widths::default()).width
            };
            let breaks = if hyphenate { rf_text::hyphenation_breaks(word) } else { Vec::new() };
            if breaks.is_empty() {
                return width(Cow::Borrowed(word));
            }
            let hyphen: String = if options.hyphen[0] == '\0' { "-".to_string() } else { options.hyphen.iter().take_while(|c| **c != '\0').collect() };
            let mut start = 0;
            let mut widest = 0.0f32;
            for at in breaks.into_iter().chain(std::iter::once(word.len())) {
                let part = &word[start..at];
                widest = widest.max(width(if at < word.len() { Cow::Owned(format!("{part}{hyphen}")) } else { Cow::Borrowed(part) }));
                start = at;
            }
            widest
        })
        .fold(0.0f32, f32::max)
}

/// `words_alone` with one layout for all words: each word is a paragraph
/// of its own, in a piece of its own, so it gets the glyphs, the kerning
/// and the width it has alone, and the widest line is the widest word.
/// Only for plain text, where that is sure: ASCII (no marks, no clusters
/// of characters, nothing right to left), left to right, without rare
/// paragraph values (an indent, a line clamp). `None`: not such a text.
pub(crate) fn words_together(fonts: &FontCollection, set: &FontSet, pieces: &[Piece], para: &TextStyle) -> Option<f32> {
    if para.rare != 0 || para.rtl || pieces.len() > 16 || !pieces.iter().all(|p| p.text.is_ascii()) {
        return None;
    }
    // "word\nword\nword": every word with the line end after it
    let mut text = String::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        for word in p.text.split_whitespace() {
            if !text.is_empty() {
                text.push('\n');
            }
            // (the line end belongs to the piece of the word before it)
            if let Some(last) = ends.last_mut() {
                last.0 = text.len();
            }
            text.push_str(word);
            ends.push((text.len(), i));
        }
    }
    if ends.len() < 2 {
        return None;
    }
    let mut start = 0;
    let words: Vec<Piece> = ends
        .iter()
        .map(|&(end, i)| {
            let piece = Piece { text: Cow::Borrowed(&text[start..end]), style: pieces[i].style, node: pieces[i].node };
            start = end;
            piece
        })
        .collect();
    Some(text_layout(fonts, set, &words, &[], para, Widths::default()).width)
}

/// Whether one-line text of this style depends on the width it is aligned
/// in: not when it starts at the left.
pub(crate) fn needs_width(para: &TextStyle) -> bool {
    !matches!(para.align, TextAlign::Start | TextAlign::Left) || para.rtl || para.bidi == rf_core::style::UnicodeBidi::Plaintext || (para.rare != 0 && last_line_moves(para))
}

/// `text-align-last` moves or stretches the last line: it depends on the
/// width the text is aligned in.
#[cold]
fn last_line_moves(para: &TextStyle) -> bool {
    !matches!(para.rare().align_last(), 0 | 1 | 3)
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
///
/// Text is shaped once, whatever widths it is laid out for:
/// - One line that sits where it starts (a label, any text that is
///   measured) is one layout. The same line aligned in a box is that
///   layout moved (`TextLayout::aligned`), for every width of the box.
/// - Text that is wrapped, or has more lines to align, keeps its shaped
///   form (`rf_text::ShapedText`: the glyphs chosen, joined and kerned,
///   with no width in it). The lines for each width are broken from it.
/// - A line cut with "…" is kept by the width it was cut to.
///
/// The cache has a byte budget and two generations. New entries and the
/// entries that are used go into the young one. When the young one is
/// full, the old one is dropped and the young one becomes the old one. So
/// the text that shows stays, and text that was not used for a while goes.
pub(crate) struct TextCache {
    young: TextGen,
    old: TextGen,
    /// The bytes one generation may hold.
    budget: usize,
    /// What the cache did so far.
    stats: TextStats,
    /// The key being built (kept to reuse its allocation).
    key: Vec<u8>,
}

/// What the text cache holds and did (`Ui::text_stats`): counts since the
/// `Ui` was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStats {
    /// Entries in the cache now: layouts, shaped texts, widths of words.
    pub entries: usize,
    /// The bytes of the entries now. The cache holds at most twice its
    /// budget (16 MB).
    pub bytes: usize,
    /// Texts shaped: the glyphs of a text were chosen, joined and kerned.
    /// Text that is in the cache is not shaped again.
    pub shaped: u64,
    /// Layouts made from text that was shaped before: its lines broken
    /// for another width, one line aligned in another width, a line cut
    /// with "…".
    pub derived: u64,
    /// Layouts taken from the cache as they are.
    pub hits: u64,
    /// Entries dropped because the cache was full.
    pub evicted: u64,
}

/// One generation of the text cache.
#[derive(Default)]
struct TextGen {
    map: Buckets<Arc<TextLayout>>,
    /// The widest word of a text (`widest_word`), by key.
    words: Buckets<f32>,
    /// Shaped text, by key (with no width).
    shaped: Buckets<Arc<rf_text::ShapedText>>,
    /// The bytes of the entries (keys and values).
    bytes: usize,
    entries: usize,
}

/// The bytes one generation of the text cache may hold.
const TEXT_CACHE_BUDGET: usize = 8 << 20;

/// Text of this many bytes and more that may wrap keeps its shaped form
/// from its first layout on (see `TextCache::layout`).
const KEEP_SHAPED_FROM: usize = 64;

impl Default for TextCache {
    fn default() -> TextCache {
        TextCache { young: TextGen::default(), old: TextGen::default(), budget: TEXT_CACHE_BUDGET, stats: TextStats::default(), key: Vec::new() }
    }
}

/// The first byte of a key says what the entry is: a layout has the
/// alignment there (a small number).
const KEY_WORDS: u8 = u8::MAX;
const KEY_SHAPED: u8 = u8::MAX - 1;
const KEY_CUT: u8 = u8::MAX - 2;

/// A kind of value in the text cache: where it is kept in a generation,
/// and the bytes an entry holds (its key and its value).
trait Cached: Clone {
    fn map(g: &mut TextGen) -> &mut Buckets<Self>;
    fn bytes(key: &[u8], value: &Self) -> usize;
}

impl Cached for Arc<TextLayout> {
    fn map(g: &mut TextGen) -> &mut Buckets<Self> {
        &mut g.map
    }
    fn bytes(key: &[u8], value: &Self) -> usize {
        key.len() + size_of::<(Box<[u8]>, Self)>() + size_of::<TextLayout>() + value.heap_bytes()
    }
}

impl Cached for f32 {
    fn map(g: &mut TextGen) -> &mut Buckets<Self> {
        &mut g.words
    }
    fn bytes(key: &[u8], _: &Self) -> usize {
        key.len() + size_of::<(Box<[u8]>, Self)>()
    }
}

impl Cached for Arc<rf_text::ShapedText> {
    fn map(g: &mut TextGen) -> &mut Buckets<Self> {
        &mut g.shaped
    }
    fn bytes(key: &[u8], value: &Self) -> usize {
        key.len() + size_of::<(Box<[u8]>, Self)>() + size_of::<rf_text::ShapedText>() + value.heap_bytes()
    }
}

/// Cache entries by the hash of their key: the keys with that hash and their values.
type Buckets<V> = FastMap<u64, Vec<(Box<[u8]>, V)>>;

/// The entry of `sig` in a bucket list, if it is there.
fn find_in<V>(map: &Buckets<V>, hash: u64, sig: &[u8]) -> Option<usize> {
    map.get(&hash)?.iter().position(|(k, _)| **k == *sig)
}

/// Take the entry `i` of bucket `hash` out of `map`.
fn take_from<V>(map: &mut Buckets<V>, hash: u64, i: usize) -> (Box<[u8]>, V) {
    let bucket = map.get_mut(&hash).expect("found before");
    let e = bucket.swap_remove(i);
    if bucket.is_empty() {
        map.remove(&hash);
    }
    e
}

/// The hash of a key.
fn key_hash(sig: &[u8]) -> u64 {
    use std::hash::Hasher as _;
    let mut h = rf_util::FastHasher::default();
    h.write(sig);
    h.finish()
}

/// Text sizes by (node, known width, known height, available width).
type Measured = FastMap<(NodeId, u32, u32, u32), L::Size<f32>>;

impl TextCache {
    /// For memory reports: the bytes of the entries (keys and values),
    /// and how many there are. The layouts' addresses go into `seen`.
    fn memory(&self, seen: &mut FastSet<usize>) -> (usize, usize) {
        let mut bytes = self.key.capacity();
        for g in [&self.young, &self.old] {
            bytes += rf_util::mem::map_bytes(&g.map) + rf_util::mem::map_bytes(&g.words) + rf_util::mem::map_bytes(&g.shaped);
            for (key, w) in g.words.values().flatten() {
                bytes += <f32 as Cached>::bytes(key, w);
            }
            for (key, shaped) in g.shaped.values().flatten() {
                bytes += Cached::bytes(key, shaped);
            }
            for (key, layout) in g.map.values().flatten() {
                bytes += key.len() + size_of::<(Box<[u8]>, Arc<TextLayout>)>();
                if seen.insert(Arc::as_ptr(layout) as usize) {
                    bytes += size_of::<TextLayout>() + layout.heap_bytes();
                }
            }
        }
        (bytes, self.young.entries + self.old.entries)
    }

    /// What the cache holds and did.
    pub(crate) fn stats(&self) -> TextStats {
        TextStats { entries: self.young.entries + self.old.entries, bytes: self.young.bytes + self.old.bytes, ..self.stats }
    }

    /// (entries, bytes of the entries, entries dropped so far): for tests.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize, u64) {
        let s = self.stats();
        (s.entries, s.bytes, s.evicted)
    }

    /// Set the bytes one generation may hold (for tests).
    #[cfg(test)]
    pub(crate) fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// The value of `sig`: from the young generation, or from the old
    /// one (it moves to the young one: it is used).
    fn find<V: Cached>(&mut self, hash: u64, sig: &[u8]) -> Option<V> {
        let young = V::map(&mut self.young);
        if let Some(i) = find_in(young, hash, sig) {
            return Some(young[&hash][i].1.clone());
        }
        let old = V::map(&mut self.old);
        let i = find_in(old, hash, sig)?;
        let e = take_from(old, hash, i);
        let bytes = V::bytes(&e.0, &e.1);
        self.old.bytes -= bytes;
        self.old.entries -= 1;
        let value = e.1.clone();
        V::map(&mut self.young).entry(hash).or_default().push(e);
        self.added(bytes);
        Some(value)
    }

    /// Keep `value` for `sig` (in the young generation).
    fn keep<V: Cached>(&mut self, hash: u64, sig: &[u8], value: V) {
        let bytes = V::bytes(sig, &value);
        V::map(&mut self.young).entry(hash).or_default().push((sig.into(), value));
        self.added(bytes);
    }

    /// The full key of a layout as bytes (numbers as raw bytes: no
    /// formatting, as this runs for every text node in every layout), and
    /// whether rare things (breaking rules, an indent) are in it.
    fn sign(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths) -> (Vec<u8>, bool) {
        let mut sig = std::mem::take(&mut self.key);
        sig.clear();
        sig.push(para.align as u8);
        // The rarer things (breaking rules, an indent; per piece a raised
        // or tabular span) are in the key only where they are used: a bit
        // in a byte that is there anyway says that they follow.
        let rules = para.bits & (TextStyle::BREAK_ALL | TextStyle::KEEP_ALL | TextStyle::CUT_WORDS | TextStyle::BREAK_SPACES | TextStyle::INDENT_PERCENT);
        let indent = if para.rare != 0 { para.rare().indent } else { 0.0 };
        let extra = rules != 0 || indent != 0.0 || para.rare != 0;
        sig.push(para.rtl as u8 | (para.bidi as u8) << 1 | (extra as u8) << 7);
        // (the widths are in the key at a fixed place: after the two bytes above)
        sig.extend_from_slice(&w.wrap.map_or(u32::MAX, f32::to_bits).to_le_bytes());
        sig.extend_from_slice(&w.align.map_or(u32::MAX, f32::to_bits).to_le_bytes());
        // (the strut: the paragraph's own font and line height)
        sig.extend_from_slice(&font_for(fonts, set, para).0.to_le_bytes());
        sig.extend_from_slice(&para.font_size.to_bits().to_le_bytes());
        sig.extend_from_slice(&para.line_height.to_bits().to_le_bytes());
        if extra {
            sig.extend_from_slice(&rules.to_le_bytes());
            sig.extend_from_slice(&indent.to_bits().to_le_bytes());
            // (the rare values of the paragraph: clamp, balance, features ...)
            sig.extend_from_slice(&para.rare.to_le_bytes());
        }
        for p in pieces {
            let st = &p.style;
            sig.extend_from_slice(&font_for(fonts, set, st).0.to_le_bytes());
            // (the family list: a character the font lacks comes from the next family)
            sig.extend_from_slice(&st.family.0.0.to_le_bytes());
            sig.extend_from_slice(&st.font_size.to_bits().to_le_bytes());
            sig.extend_from_slice(&st.line_height.to_bits().to_le_bytes());
            sig.extend_from_slice(&st.letter_spacing.to_bits().to_le_bytes());
            // (the top bit of the length: a raise and the tabular, caps and
            // kerning bits follow)
            let shaping = (st.bits & TextStyle::TABULAR != 0) as u8 | st.caps() << 1 | ((st.bits & TextStyle::NO_KERNING != 0) as u8) << 4;
            let extra = st.rise != 0.0 || shaping != 0 || st.rare != 0;
            sig.extend_from_slice(&(p.text.len() as u32 | (extra as u32) << 31).to_le_bytes());
            if extra {
                sig.extend_from_slice(&st.rise.to_bits().to_le_bytes());
                sig.push(shaping);
                sig.extend_from_slice(&st.rare.to_le_bytes());
            }
            sig.extend_from_slice(p.text.as_bytes());
        }
        // boxes after a marker no piece header can hold (a font id of u32::MAX)
        sig.extend_from_slice(&u32::MAX.to_le_bytes());
        for b in boxes {
            let (kind, up) = match b.align {
                InlineAlign::Baseline(up) => (0u8, up),
                InlineAlign::Top => (1, 0.0),
                InlineAlign::Bottom => (2, 0.0),
                InlineAlign::Middle => (3, 0.0),
            };
            sig.extend_from_slice(&(b.offset as u64).to_le_bytes());
            sig.extend_from_slice(&b.width.to_bits().to_le_bytes());
            sig.extend_from_slice(&b.height.to_bits().to_le_bytes());
            // (the align in the low bits, how lines break around it above)
            sig.push(kind | (b.kind as u8) << 2);
            sig.extend_from_slice(&up.to_bits().to_le_bytes());
        }
        (sig, extra)
    }

    /// The width of the widest word of `pieces`, each word laid out alone
    /// as `para`: the min-content width of a text without boxes. One
    /// number is kept per text, not a layout per word. Plain text is
    /// measured with one layout for all its words (`words_together`).
    fn widest_word(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], para: &TextStyle) -> f32 {
        let (mut sig, _) = self.sign(fonts, set, pieces, &[], para, Widths::default());
        // (no alignment has this number: the key is not a layout's)
        sig[0] = KEY_WORDS;
        let hash = key_hash(&sig);
        if let Some(w) = self.find::<f32>(hash, &sig) {
            self.key = sig;
            return w;
        }
        self.stats.shaped += 1;
        let w = words_together(fonts, set, pieces, para).unwrap_or_else(|| words_alone(fonts, set, pieces, para));
        self.keep(hash, &sig, w);
        self.key = sig;
        w
    }

    /// An entry of `bytes` went into the young generation: when it is
    /// full, the old generation goes and the young one becomes the old one.
    fn added(&mut self, bytes: usize) {
        self.young.bytes += bytes;
        self.young.entries += 1;
        if self.young.bytes > self.budget {
            let old = std::mem::replace(&mut self.old, std::mem::take(&mut self.young));
            self.stats.evicted += old.entries as u64;
        }
    }

    pub(crate) fn layout(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths) -> Arc<TextLayout> {
        // Start-aligned text does not depend on the width it is aligned
        // in: measuring and the final layout of `nowrap` text share one entry.
        let w = if needs_width(para) { w } else { Widths { align: None, ..w } };
        // The full key as bytes (numbers as raw bytes: no formatting, as
        // this runs for every text node in every layout); its hash finds
        // the bucket. Each piece has a fixed-size header with its length,
        // so text and numbers cannot be mistaken for each other.
        let (mut sig, extra) = self.sign(fonts, set, pieces, boxes, para, w);
        let hash = key_hash(&sig);
        if let Some(tl) = self.find::<Arc<TextLayout>>(hash, &sig) {
            self.stats.hits += 1;
            self.key = sig;
            return tl;
        }
        // (where the two widths are in the key, and a width that is not set)
        const WRAP: std::ops::Range<usize> = 2..6;
        const ALIGN: std::ops::Range<usize> = 6..10;
        const NO_WIDTH: [u8; 4] = u32::MAX.to_le_bytes();
        // Start-aligned text that fits the wrap width is laid out as
        // without one: share that entry (a label is measured without a
        // width, then laid out in its box) instead of keeping a copy.
        if let Some(wrap) = w.wrap.filter(|_| !extra && !needs_width(para) && boxes.is_empty()) {
            sig[WRAP].copy_from_slice(&NO_WIDTH);
            let free_hash = key_hash(&sig);
            let mut free = self.find::<Arc<TextLayout>>(free_hash, &sig);
            // A short text that is asked for with a width first (a label
            // in a column): it is laid out without one now. Most often it
            // fits, and then nothing more is kept of it: no shaped form
            // and no second layout.
            if free.is_none() && pieces.iter().map(|p| p.text.len()).sum::<usize>() < KEEP_SHAPED_FROM {
                self.stats.shaped += 1;
                let tl = Arc::new(text_layout(fonts, set, pieces, boxes, para, Widths::default()));
                self.keep(free_hash, &sig, tl.clone());
                free = Some(tl);
            }
            sig[WRAP].copy_from_slice(&wrap.to_bits().to_le_bytes());
            if let Some(tl) = free.filter(|tl| tl.width <= wrap) {
                self.stats.hits += 1;
                self.key = sig;
                return tl;
            }
        }
        let tl = match (w.wrap, w.align) {
            // One line per paragraph, where it starts: one layout, and no
            // more is asked of most texts. A long text that may wrap most
            // often does, in the box it gets: its shaped form is kept now.
            (None, None) if para.nowrap || pieces.iter().map(|p| p.text.len()).sum::<usize>() < KEEP_SHAPED_FROM => {
                self.stats.shaped += 1;
                text_layout(fonts, set, pieces, boxes, para, w)
            }
            // One line aligned in a width: the line laid out where it
            // starts (the measured one), moved. Text with more lines, and
            // text whose indent comes from the width, is laid out from its
            // shaped form.
            (None, Some(width)) if !extra => {
                sig[ALIGN].copy_from_slice(&NO_WIDTH);
                let free_hash = key_hash(&sig);
                let free = match self.find::<Arc<TextLayout>>(free_hash, &sig) {
                    Some(tl) => tl,
                    None => {
                        self.stats.shaped += 1;
                        let tl = Arc::new(text_layout(fonts, set, pieces, boxes, para, Widths::default()));
                        self.keep(free_hash, &sig, tl.clone());
                        tl
                    }
                };
                sig[ALIGN].copy_from_slice(&width.to_bits().to_le_bytes());
                // (one line: the last line of its paragraph)
                match free.aligned(layout_options(para, w).last_align(), width) {
                    Some(tl) => {
                        self.stats.derived += 1;
                        tl
                    }
                    None => self.lines(fonts, set, pieces, boxes, para, w, &mut sig),
                }
            }
            _ => self.lines(fonts, set, pieces, boxes, para, w, &mut sig),
        };
        let tl = Arc::new(tl);
        self.keep(hash, &sig, tl.clone());
        self.key = sig;
        tl
    }

    /// The layout of text for the widths `w`, from its shaped form: taken
    /// from the cache, or made and kept there. `sig` is the key of the
    /// layout (it is the same after the call).
    #[allow(clippy::too_many_arguments)]
    fn lines(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths, sig: &mut [u8]) -> TextLayout {
        // the key of the shaped text: the layout's, with no widths and no alignment
        let (kind, widths) = (sig[0], <[u8; 8]>::try_from(&sig[2..10]).expect("eight bytes"));
        sig[0] = KEY_SHAPED;
        sig[2..10].fill(u8::MAX);
        let hash = key_hash(sig);
        let shaped = match self.find::<Arc<rf_text::ShapedText>>(hash, sig) {
            Some(shaped) => {
                self.stats.derived += 1;
                shaped
            }
            None => {
                self.stats.shaped += 1;
                let shaped = Arc::new(text_shape(fonts, set, pieces, boxes, para));
                self.keep(hash, sig, shaped.clone());
                shaped
            }
        };
        sig[0] = kind;
        sig[2..10].copy_from_slice(&widths);
        text_lines(fonts, set, &shaped, para, w)
    }

    /// `tl` (the layout of this text for `w`) cut to `width` with "…" at
    /// its end (`TextLayout::ellipsize`), kept by that width. `None`: it
    /// fits, or it is not text that is cut.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ellipsized(&mut self, fonts: &FontCollection, set: &FontSet, pieces: &[Piece], boxes: &[InlineBox], para: &TextStyle, w: Widths, tl: &TextLayout, width: f32) -> Option<Arc<TextLayout>> {
        if !tl.overflows(width) {
            return None;
        }
        let w = if needs_width(para) { w } else { Widths { align: None, ..w } };
        let (mut sig, _) = self.sign(fonts, set, pieces, boxes, para, w);
        // the key of the cut line: the layout's, with the alignment and the cut width after it
        sig.push(sig[0]);
        sig.extend_from_slice(&width.to_bits().to_le_bytes());
        sig[0] = KEY_CUT;
        let hash = key_hash(&sig);
        let cut = match self.find::<Arc<TextLayout>>(hash, &sig) {
            Some(cut) => {
                self.stats.hits += 1;
                Some(cut)
            }
            None => tl.ellipsize(fonts, width).map(|cut| {
                self.stats.derived += 1;
                let cut = Arc::new(cut);
                self.keep(hash, &sig, cut.clone());
                cut
            }),
        };
        self.key = sig;
        cut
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
    image: Option<TypeId>,
    /// `pseudo-before`, when a sheet has `::before` rules.
    before: Option<TypeId>,
    /// `anonymous-text`: the text node the HTML preset makes for loose
    /// text and inline elements in a box (html.rs).
    anonymous: Option<TypeId>,
    /// `select` (the widget of rf-widgets), a form control like `input`.
    select: Option<TypeId>,
    /// `anonymous-span`: a piece of loose text in an anonymous text.
    anonymous_span: Option<TypeId>,
}

impl TextTypes {
    fn of(ctx: &Context, generated: u32) -> TextTypes {
        let r = ctx.registry();
        TextTypes { text: r.find(atoms::TEXT), input: r.find(atoms::INPUT), textarea: r.find(atoms::TEXTAREA), span: r.find(atoms::SPAN), svg: r.find(atoms::SVG), image: r.find(atoms::IMAGE), before: (generated != 0).then_some(TypeId(generated)), anonymous: ctx.lookup_atom(crate::html::ANONYMOUS).and_then(|a| r.find(a)), anonymous_span: ctx.lookup_atom(crate::html::ANONYMOUS_SPAN).and_then(|a| r.find(a)), select: ctx.lookup_atom("select").and_then(|a| r.find(a)) }
    }

    /// A one-line text field (an `input` that is not a textarea).
    fn one_line(&self, ctx: &Context, node: NodeId) -> bool {
        is_kind(ctx, node, self.input) && !is_kind(ctx, node, self.textarea)
    }
}

/// What a text node shows: its pieces if it has any (rich text), else its
/// own text (or an input's placeholder). Pieces are spans and text nodes
/// with `display: inline` (see [`flows`]), and the pieces inside them, in
/// tree order: a piece's own text comes before its children. Its other
/// children, and those of its pieces, are boxes that flow in the text,
/// each where it stands among the pieces (after the node's own text when
/// there are no pieces). Text fields have no boxes. `styles` gives a
/// node's text style and whether it has `display: inline` (see
/// [`piece_style`]).
fn pieces<'a>(
    ctx: &'a Context,
    node: NodeId,
    language: Option<crate::lang::ActiveLang<'a>>,
    types: TextTypes,
    styles: &dyn Fn(NodeId) -> Option<PieceStyle>,
) -> Pieces<'a> {
    let children = ctx.node(node).map(|n| n.children.as_slice()).unwrap_or(&[]);
    let flowing = |c: NodeId| flows(ctx, c, types, styles(c).map_or((false, false, false), |s| (s.inline, s.atomic, s.contents)));
    let rich = children.iter().any(|&c| flowing(c));
    let boxes = !children.is_empty() && !is_kind(ctx, node, types.input);
    let items = styles(node).is_some_and(|s| s.items_gap.is_some());
    let mut out = Pieces { list: Vec::new(), placeholder: false, inlines: Vec::new(), gaps: Vec::new(), boxed: Vec::new(), brk: None, items };
    if !rich {
        let own = styles(node).map_or(TextStyle::ROOT, |s| s.text);
        // (an input method's composition is part of a field's text: edit.rs)
        let (mut text, placeholder) = shown_text(ctx, node, language, types.input);
        if !placeholder && is_password(ctx, node) {
            text = Cow::Owned(mask_text(&text));
        }
        out.placeholder = placeholder;
        if !placeholder && !is_kind(ctx, node, types.input) {
            text = shown_breaks(text, &own, types);
        }
        // on a web page a text that is its own paragraph (a flex item of
        // words, say) starts a line: a collapsible space at its start goes
        if types.anonymous.is_some()
            && !placeholder
            && text.starts_with(' ')
            && own.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0
            && !is_kind(ctx, node, types.input)
        {
            text = match text {
                Cow::Borrowed(t) => Cow::Borrowed(t.trim_start_matches(' ')),
                Cow::Owned(t) => Cow::Owned(t.trim_start_matches(' ').to_string()),
            };
        }
        // (a field keeps the byte offsets of what was typed, for the caret;
        // its placeholder gets the transform of its look, see `placeholder_pieces`)
        if own.bits & TextStyle::TRANSFORM != 0 && !placeholder {
            text = match is_kind(ctx, node, types.input) {
                true => transform_kept(text, own.bits & TextStyle::TRANSFORM),
                false => transform_text(text, own.bits & TextStyle::TRANSFORM),
            };
        }
        // (`rise` is for a span on its line; the node's own text sits on the baseline)
        out.list = vec![Piece { text, style: TextStyle { rise: 0.0, ..own }, node }];
    }
    if rich || boxes {
        let mut at = out.list.first().map_or(0, |p| p.text.len());
        add_pieces(ctx, children, 0, language, types, styles, boxes, &mut at, &mut out);
        if let Some(gap) = styles(node).and_then(|s| s.items_gap) {
            item_gaps(&mut out, gap, |c| styles(c).is_some_and(|s| s.out_of_flow));
        }
    }
    // on a web page a collapsible space at the start of the text starts
    // its first line and shows nothing (CSS), in pieces too (the text of
    // a row that is a whole inline-block, say), unless a box comes before
    // it: the values of `<text>` and of rows change while the page runs
    // (the parser took the space off text written in the page)
    if rich && types.anonymous.is_some() && !out.items {
        let start: usize = out.list.iter().take_while(|p| p.text.is_empty()).count();
        // (a block before it, a `display: block` ::before, ends a line)
        let boxed_before = out.inlines.iter().any(|&(o, b)| o == 0 && b != NodeId::NULL && !styles(b).is_some_and(|s| s.block || s.block_box));
        if !boxed_before
            && let Some(first) = out.list.get_mut(start)
            && first.text.starts_with(' ')
            && first.style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0
        {
            let n = first.text.len() - first.text.trim_start_matches(' ').len();
            first.text = match std::mem::take(&mut first.text) {
                Cow::Borrowed(t) => Cow::Borrowed(&t[n..]),
                Cow::Owned(t) => Cow::Owned(t[n..].to_string()),
            };
            let shift = |o: usize| o - o.min(n);
            out.inlines.iter_mut().for_each(|e| e.0 = shift(e.0));
            out.boxed.iter_mut().for_each(|e| (e.1, e.2) = (shift(e.1), shift(e.2)));
        }
    }
    // (and so does one at the end of its last line, unless a box comes
    // after it)
    if types.anonymous.is_some() && !out.placeholder && !is_kind(ctx, node, types.input) {
        let len: usize = out.list.iter().map(|p| p.text.len()).sum();
        let spaces = out.list.iter().rev().find(|p| !p.text.is_empty()).map_or(0, |p| p.text.len() - p.text.trim_end_matches(' ').len());
        // (no box stands in the line after the space; the room of an
        // empty span after it does not keep it, nor a block, a `display:
        // block` ::after, which starts a line)
        let after = out.inlines.iter().any(|&(o, b)| o > len - spaces && b != NodeId::NULL && !styles(b).is_some_and(|s| s.block || s.block_box));
        if !after
            && let Some(last) = out.list.iter_mut().rev().find(|p| !p.text.is_empty())
            && last.text.ends_with(' ')
            && last.style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0
        {
            last.text = match std::mem::take(&mut last.text) {
                Cow::Borrowed(t) => Cow::Borrowed(t.trim_end_matches(' ')),
                Cow::Owned(t) => Cow::Owned(t.trim_end_matches(' ').to_string()),
            };
            let end = len - spaces;
            out.inlines.iter_mut().for_each(|e| e.0 = e.0.min(end));
            out.boxed.iter_mut().for_each(|e| (e.1, e.2) = (e.1.min(end), e.2.min(end)));
        }
    }
    out
}

/// The text of a web page with its white space as `white-space` shows
/// it: a line break that a page read as HTML has in its text (a run of
/// white space with a line break, see rf-markup) is a space unless
/// `white-space` keeps line breaks (`pre-line`, `pre-wrap` ...). Unless it
/// keeps spaces (`pre`, `pre-wrap`, `break-spaces`), a run of spaces is
/// one space: the parser collapsed the text written in the page, but not
/// a value that comes in while the page runs (`pre {x} post`).
fn shown_breaks<'a>(text: Cow<'a, str>, st: &TextStyle, types: TextTypes) -> Cow<'a, str> {
    if types.anonymous.is_none() {
        return text;
    }
    let keep_breaks = st.rare != 0 && st.rare().text4 & rf_core::style::TextRare::KEEP_BREAKS != 0;
    if st.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) != 0 {
        if !text.contains('\n') || keep_breaks {
            return text;
        }
        return Cow::Owned(text.replace('\n', " "));
    }
    let b = text.as_bytes();
    let collapses = b.iter().enumerate().any(|(i, &c)| match c {
        b'\t' => true,
        b'\n' => !keep_breaks || b.get(i + 1) == Some(&b' '),
        b' ' => b.get(i + 1).is_some_and(|&d| d == b' ' || d == b'\t' || (keep_breaks && d == b'\n')),
        _ => false,
    });
    if !collapses {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        match ch {
            // (spaces around a kept line break go)
            '\n' if keep_breaks => {
                space = false;
                out.push('\n');
            }
            ' ' | '\t' | '\n' => space = !out.ends_with('\n'),
            _ => {
                if space {
                    out.push(' ');
                    space = false;
                }
                out.push(ch);
            }
        }
    }
    if space {
        out.push(' ');
    }
    Cow::Owned(out)
}

/// The pieces and boxes of `children` for [`pieces`]: `start` is where the
/// text of the node they are in starts (a `::before` box stands there).
/// `styles` gives no style for a node with `display: none`: a span that is
/// not shown has no text and no boxes in the text.
#[allow(clippy::too_many_arguments)]
fn add_pieces<'a>(
    ctx: &'a Context,
    children: &'a [NodeId],
    start: usize,
    language: Option<crate::lang::ActiveLang<'a>>,
    types: TextTypes,
    styles: &dyn Fn(NodeId) -> Option<PieceStyle>,
    boxes: bool,
    at: &mut usize,
    out: &mut Pieces<'a>,
) {
    for &c in children {
        let style = styles(c);
        if !flows(ctx, c, types, style.map_or((false, false, false), |s| (s.inline, s.atomic, s.contents))) {
            // (on a web page a box with `display: none` is not in the line:
            // no room, no line of its own, no strut; gap 200. Elsewhere a
            // marker with `content: none` stays a box of no size.)
            if boxes && (style.is_some() || types.anonymous.is_none()) {
                // (a ::before node stands before the text of the node it is in)
                let first = types.before.is_some() && ctx.node(c).map(|n| n.ty) == types.before;
                // (a flex or grid box starts a line and ends one, as a block does)
                let own_line = style.filter(|s| s.block_box && !first);
                if let Some(s) = own_line {
                    let (last, node) = out.list.last().map_or((s.text, c), |p| (p.style, p.node));
                    out.brk.get_or_insert((last, node));
                }
                if !first && style.is_some() {
                    line_break(out, at, types.anonymous.is_some());
                }
                out.inlines.push((if first { start } else { *at }, c));
                if let Some(s) = own_line {
                    out.brk = Some((s.text, c));
                }
            }
            continue;
        }
        let Some(PieceStyle { text: style, edges, boxed, block, .. }) = style else { continue };
        let kids = ctx.node(c).map_or(&[][..], |n| n.children.as_slice());
        // a text node with pieces inside shows them, not its own text (as a
        // text node at the top does); a span shows its text, then its pieces
        let own = is_kind(ctx, c, types.span) || !kids.iter().any(|&k| flows(ctx, k, types, styles(k).map_or((false, false, false), |s| (s.inline, s.atomic, s.contents))));
        let mut text = if own { shown_breaks(resolve_text(ctx, c, language), &style, types) } else { Cow::Borrowed("") };
        if style.bits & TextStyle::TRANSFORM != 0 {
            text = transform_text(text, style.bits & TextStyle::TRANSFORM);
        }
        // on a web page a space at the start of a piece collapses into the
        // space the text before ends with (CSS, white-space: normal): the
        // values of `<text>` and of spans change while the page runs
        // (in a flex row each run of words between its boxes is an item
        // of its own, a line: a space at its start goes)
        let boxed_before = out.inlines.iter().any(|&(o, b)| o == *at && b != NodeId::NULL);
        let before = out.list.iter().rev().find(|p| !p.text.is_empty());
        if types.anonymous.is_some()
            && text.starts_with(' ')
            && style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0
            && ((out.items && (boxed_before || before.is_none()))
                // (a line break is due before it: a block ended, it starts a line)
                || out.brk.is_some()
                // (a box between them keeps both)
                || (!boxed_before && before.is_some_and(|p| p.text.ends_with(' ') && p.style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0)))
        {
            text = match text {
                Cow::Borrowed(t) => Cow::Borrowed(&t[1..]),
                Cow::Owned(t) => Cow::Owned(t[1..].to_string()),
            };
        }
        // a block starts a line (unless the text starts there), and ends
        // one when more follows; a break is not text that wraps, so the
        // max-content width is the widest of these lines
        if block {
            let (last, node) = out.list.last().map_or((style, c), |p| (p.style, p.node));
            out.brk.get_or_insert((last, node));
            line_break(out, at, types.anonymous.is_some());
        } else if !text.trim_ascii().is_empty() || edges[0] > 0.0 {
            line_break(out, at, types.anonymous.is_some());
        }
        let begin = *at;
        // the room at the start of a span with a margin, a border or padding
        if edges[0] > 0.0 {
            out.inlines.push((begin, NodeId::NULL));
            out.gaps.push((edges[0], InlineKind::Lead));
        }
        *at += text.len();
        out.list.push(Piece { text, style, node: c });
        if !kids.is_empty() {
            add_pieces(ctx, kids, begin, language, types, styles, boxes, at, out);
        }
        if edges[1] > 0.0 {
            out.inlines.push((*at, NodeId::NULL));
            out.gaps.push((edges[1], InlineKind::Trail));
        }
        if boxed {
            out.boxed.push((c, begin, *at));
        }
        if block {
            out.brk = Some((style, c));
        }
    }
}

/// The line break that is due ([`Pieces::brk`]), as a new line in the
/// text. None when the line is empty: at the start of the text, or after
/// a new line with no box after it. On a web page (`web`) a space that
/// ends the line before it goes, as CSS takes the spaces at the end of a
/// line away.
fn line_break(out: &mut Pieces, at: &mut usize, web: bool) {
    let Some((style, node)) = out.brk.take() else { return };
    let boxed = out.inlines.iter().any(|&(b, c)| b == *at && c != NodeId::NULL);
    let new_line = |out: &Pieces| out.list.iter().rev().find(|p| !p.text.is_empty()).is_none_or(|p| p.text.ends_with('\n'));
    if new_line(out) && !boxed {
        return;
    }
    // (a box after the space keeps it: the space is not at the end then)
    if web && !boxed
        && let Some(p) = out.list.iter_mut().rev().find(|p| !p.text.is_empty())
        && p.text.ends_with(' ')
        && p.style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0
    {
        p.text = match std::mem::take(&mut p.text) {
            Cow::Borrowed(t) => Cow::Borrowed(&t[..t.len() - 1]),
            Cow::Owned(mut t) => {
                t.pop();
                Cow::Owned(t)
            }
        };
        let end = *at;
        *at -= 1;
        for (b, _) in out.inlines.iter_mut().filter(|(b, _)| *b == end) {
            *b -= 1;
        }
        for (_, a, z) in out.boxed.iter_mut() {
            *a = (*a).min(*at);
            *z = (*z).min(*at);
        }
        // (the line held only that space, after a template that shows
        // nothing, say: CSS makes no line box for it; gap 608)
        if new_line(out) {
            return;
        }
    }
    *at += 1;
    out.list.push(Piece { text: Cow::Borrowed("\n"), style: TextStyle { rise: 0.0, ..style }, node });
}

/// Are the pieces of a text only spaces that collapse, with no box and
/// no room of a span's edge in them (the space between two templates
/// that show nothing)? CSS makes no line box for them (gap 291): in a
/// flex or grid box they are no item, in a block no line.
fn blank_pieces(p: &Pieces) -> bool {
    p.inlines.is_empty() && p.list.iter().all(|p| p.style.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0 && p.text.bytes().all(|b| b == b' ' || b == b'\t'))
}

/// What [`pieces`] reads of a node's style: its text style and whether it
/// has `display: inline`. `None` for `display: none`: a span that is not
/// shown adds no text.
fn piece_style(c: &ComputedStyle) -> Option<PieceStyle> {
    if c.layout.display == L::Display::None {
        return None;
    }
    let s = &c.layout;
    let (l, r) = (px(s.margin.left) + s.border.left + px(s.padding.left), px(s.margin.right) + s.border.right + px(s.padding.right));
    let edges = if c.text.rtl { [r, l] } else { [l, r] };
    let boxed = c.paint.background >> 24 != 0 || s.border.top + s.border.right + s.border.bottom + s.border.left > 0.0;
    let block = s.display == L::Display::Block && !c.inline && !c.inline_box && !s.position.out_of_flow();
    Some(PieceStyle { text: c.text, inline: c.inline, atomic: atomic(c), block_box: block_box(c), block, edges: edges.map(|e| e.max(0.0)), boxed, items_gap: items_gap(c), out_of_flow: s.position.out_of_flow(), contents: s.display == L::Display::Contents && !c.contents_box })
}

/// The `column-gap` of a text node that is a flex row set by the page
/// (`ComputedStyle::items`): its pieces are items (see `item_gaps`).
fn items_gap(c: &ComputedStyle) -> Option<f32> {
    let s = &c.layout;
    (c.items && s.display == L::Display::Flex && matches!(s.flex_direction, L::FlexDirection::Row | L::FlexDirection::RowReverse)).then_some(s.gap.width)
}

/// The align of a box in the text of a flex row (`items_gap`): its
/// `align-items` in the line, as a flex item is placed across the row
/// (`stretch` and `flex-start` at the top). None: not in such a text.
fn item_align(parent: &ComputedStyle) -> Option<InlineAlign> {
    items_gap(parent)?;
    Some(match parent.layout.align_items {
        L::AlignItems::Center => InlineAlign::Middle,
        L::AlignItems::FlexEnd => InlineAlign::Bottom,
        L::AlignItems::Baseline => return None,
        _ => InlineAlign::Top,
    })
}

/// The text of a flex row is one anonymous item per run of words between
/// its boxes, and each box is an item (CSS: the anonymous flex items):
/// `gap` goes between two items, as a room with no height. A run of
/// white space only is no item. The boxes come out in text order. A box
/// out of the flow (`out_of_flow`) is no item: it takes no gap and does
/// not split the text (CSS Flexbox 4.1).
fn item_gaps(out: &mut Pieces, gap: f32, out_of_flow: impl Fn(NodeId) -> bool) {
    if gap <= 0.0 || !out.inlines.iter().any(|&(_, c)| c != NodeId::NULL && !out_of_flow(c)) {
        return;
    }
    let text: String = out.list.iter().map(|p| &*p.text).collect();
    let mut gaps = out.gaps.iter();
    let none = (0.0, InlineKind::Lead);
    let mut all: Vec<(usize, NodeId, (f32, InlineKind))> = out.inlines.iter().map(|&(at, c)| (at, c, if c == NodeId::NULL { gaps.next().copied().unwrap_or(none) } else { none })).collect();
    rf_util::sort::sort_by_key(&mut all, |e| e.0);
    let words = |a: usize, b: usize| text.get(a.min(b)..b).is_some_and(|t| !t.trim_ascii().is_empty());
    let mut with = Vec::with_capacity(all.len() * 2);
    let (mut cursor, mut item) = (0, false);
    for e in all {
        if e.1 != NodeId::NULL && !out_of_flow(e.1) {
            if words(cursor, e.0) {
                if item {
                    with.push((cursor, NodeId::NULL, (gap, InlineKind::Lead)));
                }
                item = true;
            }
            cursor = e.0;
            if item {
                with.push((e.0, NodeId::NULL, (gap, InlineKind::Lead)));
            }
            item = true;
        }
        with.push(e);
    }
    if item && words(cursor, text.len()) {
        with.push((cursor, NodeId::NULL, (gap, InlineKind::Lead)));
    }
    // (stable: a room after a box at the same place stays after it)
    rf_util::sort::sort_by_key(&mut with, |e| e.0);
    out.inlines = with.iter().map(|e| (e.0, e.1)).collect();
    out.gaps = with.iter().filter(|e| e.1 == NodeId::NULL).map(|e| e.2).collect();
}

/// The display set on node `n` itself when it is `none` or `contents`
/// (the markup sets it on a `<show>` and a `<repeat>`): what it is before
/// it is styled.
fn set_display(n: &rf_core::Node) -> Option<Atom> {
    match n.get_set(atoms::DISPLAY) {
        Some(Value::Atom(d)) => Some(*d),
        Some(Value::String(d)) if &**d == "none" => Some(atoms::NONE),
        Some(Value::String(d)) if &**d == "contents" => Some(atoms::CONTENTS),
        _ => None,
    }
}

/// Is `node` loose text of a web page (an anonymous piece), a `<br>`, or
/// a node without a box (a `<show>`, a `<repeat>`) with only such text in
/// it? A `<br>` is a part of the run of text it is in, as in browsers
/// (they make it a piece of text, not an element box): text, a `<br>`
/// and text in a flex or grid box are one item of two lines.
fn text_piece(ctx: &Context, node: NodeId) -> bool {
    let Some(n) = ctx.node(node) else { return true };
    let name = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name));
    if matches!(name.as_deref(), Some(crate::html::ANONYMOUS_SPAN | "br")) {
        return true;
    }
    match set_display(n) {
        Some(d) if d == atoms::NONE => true,
        Some(d) if d == atoms::CONTENTS => n.get_set(atoms::CLASS).is_none() && n.children.iter().all(|&c| text_piece(ctx, c)),
        _ => false,
    }
}

/// Is `node` a node without a box that holds nothing now: a `<show>` that
/// is false, or a `<show>` or a `<repeat>` with only such nodes in it (by
/// the display the markup sets on them, so before they are styled)?
fn holds_nothing(ctx: &Context, node: NodeId) -> bool {
    let Some(n) = ctx.node(node) else { return true };
    match set_display(n) {
        Some(d) if d == atoms::NONE => true,
        Some(d) if d == atoms::CONTENTS => n.get_set(atoms::CLASS).is_none() && n.children.iter().all(|&c| holds_nothing(ctx, c)),
        _ => false,
    }
}

/// Does `node` flow in a text node it is in (as a piece of its text): a
/// span, a text node (not a field) with `display: inline`, or a node with
/// no box on a web page (`display: contents`, a `<repeat>`: its children
/// are pieces)?
/// `(inline, atomic, contents)` are from its style: an atomic inline box
/// ([`atomic`]) is a box in the line, not a piece.
fn flows(ctx: &Context, node: NodeId, types: TextTypes, (inline, atomic, contents): (bool, bool, bool)) -> bool {
    !atomic && (is_kind(ctx, node, types.span) || (contents && types.anonymous.is_some()) || (inline && is_kind(ctx, node, types.text) && !is_kind(ctx, node, types.input)))
}

/// Has a node with style `cs` no box (`display: contents`, not
/// `contents-box`): in a text its children are pieces of the text.
fn no_box(cs: &ComputedStyle) -> bool {
    cs.layout.display == L::Display::Contents && !cs.contents_box
}

/// Is a node with style `cs` a box of its own when it is in a line, not a
/// piece of the text: an atomic inline box (`display: inline-block`,
/// `inline-flex` or `inline-grid`), laid out on its own (as wide as its
/// content or its width) and sitting in the line as one object like a
/// picture; a box with `display: flex` or `grid` (a block in the line: on
/// a line of its own, as wide as the line, its children are its items);
/// or a box with `display: block` set by the page (a block in the line,
/// as a flex box: its text is laid out on its own, with its own
/// `white-space` and line height; CSS splits the inline around it); or a
/// box with `position: absolute` or `fixed`, which takes no room in the
/// line and is placed against its containing block.
fn atomic(cs: &ComputedStyle) -> bool {
    (cs.inline_box || cs.items || (cs.block && !cs.inline) || cs.layout.position.out_of_flow()) && cs.layout.display != L::Display::None
}

/// Is a node with style `cs` a block-level box that is in a line of text:
/// one with `display: flex` or `grid` (see [`atomic`]), or with `display:
/// block` set by the page. It stands on a line of its own, as wide as the
/// line (a button: as wide as its content), with no line of text around it
/// (CSS has no line box there).
fn block_box(cs: &ComputedStyle) -> bool {
    (cs.items || cs.block) && !cs.inline_box && !cs.inline && !cs.layout.position.out_of_flow() && cs.layout.display != L::Display::None
}

/// The left side of the border box of a block on a line of its own in a
/// text ([`block_box`], laid out as `b`) whose content box is `content`:
/// as for a block in a block, by its margins, not by `text-align` (`x`:
/// where the line put it). An `auto` margin takes the free room (both: half
/// each, the box in the middle); with none the box is at the start side.
fn block_in_line_x(content: Rect, s: &ComputedStyle, b: &InlineChild, x: f32) -> f32 {
    let m = s.layout.margin;
    let free = content.width - b.bx.width;
    let (la, ra) = (m.left == L::Dimension::Auto, m.right == L::Dimension::Auto);
    let left = match (la, ra) {
        _ if free <= 0.0 => return x,
        (true, true) => free * 0.5,
        (true, false) => free,
        (false, true) => 0.0,
        (false, false) if s.text.rtl => free,
        (false, false) => 0.0,
    };
    // (not on whole pixels: a block in a block is not either)
    content.x + left + b.margin.0
}

/// Is `node` inside a text node: is its parent one, or a span inside one?
/// A span among boxes is a text node of its own (see [`text_leaf`]); so
/// is a span in a text node that lays its children out as boxes, and an
/// atomic inline box ([`atomic`]). `layouts` gives the styles.
fn in_text(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>]) -> bool {
    !style_in(layouts, node).is_some_and(atomic) && in_text_above(ctx, node, types, layouts)
}

/// [`in_text`] without the node's own style (for a node being styled: its
/// style in `layouts` is the old one).
fn in_text_above(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>]) -> bool {
    // On a web page, where the walk ends at a node that lays its children
    // out as boxes (a flex or grid item each): a span passed on the way
    // up is a text of its own then, and `node` a piece of it (a `<br>` in
    // a span that is a grid item, say).
    let leaf = |at: NodeId| types.anonymous.is_some() && at != node && is_kind(ctx, at, types.span) && span_words(ctx, at, types, layouts);
    let mut at = node;
    while let Some(p) = ctx.node(at).and_then(|n| n.parent) {
        if is_kind(ctx, p, types.text) {
            return !holds_boxes(ctx, p, style_in(layouts, p)) || leaf(at);
        }
        // (a node without a box, a `<repeat>`, passes the text on)
        if !is_kind(ctx, p, types.span) {
            if types.anonymous.is_some() && style_in(layouts, p).is_some_and(no_box) {
                at = p;
                continue;
            }
            return leaf(at);
        }
        // (an atomic span with words is a text of its own; one with
        // `display: flex` or `grid` lays its children out as items,
        // unless they are one run of text)
        if let Some(ps) = style_in(layouts, p).filter(|s| atomic(s)) {
            let empty = ctx.node(p).and_then(|n| n.get_set(atoms::TEXT)).and_then(Value::as_str).is_none_or(str::is_empty);
            if ps.items && empty && pieces_are_items(ctx, p) {
                return leaf(at);
            }
            return span_words(ctx, p, types, layouts);
        }
        at = p;
    }
    false
}

/// Has the span `node` words: a text, or pieces (spans, text nodes)
/// inside? Else it is a box around its boxes (a span with only boxes in
/// it, or nothing). A span or a text in it that CSS takes out of the
/// line ([`blockified_box`]: a positioned one, say) is such a box too.
fn span_words(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>]) -> bool {
    let Some(n) = ctx.node(node) else { return false };
    if n.get_set(atoms::TEXT).and_then(Value::as_str).is_some_and(|t| !t.is_empty()) {
        return true;
    }
    // (on a web page an inline svg, picture or inline-block is a box in a
    // line too: the span is a line with its strut, not a box around it)
    let atomic_inline = |c: NodeId| types.anonymous.is_some() && (is_kind(ctx, c, types.svg) || is_kind(ctx, c, types.image) || style_in(layouts, c).is_some_and(|s| s.inline_box));
    let in_line = |c: NodeId| (is_kind(ctx, c, types.span) || is_kind(ctx, c, types.text) || atomic_inline(c)) && !style_in(layouts, c).is_some_and(blockified_box);
    // (through the nodes without a box of a web page: an empty `<repeat>`
    // is no child, the rows of one are)
    fn kids(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>], in_line: &dyn Fn(NodeId) -> bool, any: &mut bool) -> bool {
        let Some(n) = ctx.node(node) else { return false };
        n.children.iter().any(|&c| {
            if types.anonymous.is_some() && style_in(layouts, c).is_some_and(no_box) {
                return kids(ctx, c, types, layouts, in_line, any);
            }
            // (a node not shown, a false `<show>`: not there)
            if types.anonymous.is_some() && style_in(layouts, c).is_some_and(|cs| cs.layout.display == L::Display::None) {
                return false;
            }
            *any = true;
            in_line(c)
        })
    }
    let mut any = false;
    kids(ctx, node, types, layouts, &in_line, &mut any) || !any
}

/// The style of `node` in `layouts`.
fn style_in(layouts: &[Option<NodeLayout>], node: NodeId) -> Option<&ComputedStyle> {
    layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node).map(|l| &*l.style)
}

/// Does a text node with style `cs` lay its children out as boxes, not
/// as pieces of its text? With `display: flex` or `grid` set on it (CSS
/// blockification), or `contents` (the anonymous text of the HTML preset
/// in a flex or grid container has it: see `FrameState::style_node`).
/// Only when it has children: else it shows its own text. With `display:
/// flex` or `grid`, children that are all pieces of text ([`text_piece`]:
/// loose text and `<br>`) are one run of text, one anonymous item: the
/// text lays them out as its own text then (CSS Flexbox 4, CSS Grid 6.1).
pub(crate) fn holds_boxes(ctx: &Context, node: NodeId, cs: Option<&ComputedStyle>) -> bool {
    cs.is_some_and(|cs| (cs.layout.display == L::Display::Contents || (cs.items && pieces_are_items(ctx, node))) && !cs.contents_box && !cs.inline)
}

/// Are the children of the flex or grid text or span `node` items each?
/// Not when all of them are pieces of text ([`text_piece`]): that run is
/// one item. Only the HTML preset has such pieces. Nor when the node has
/// words of its own (a `text` or a `text-key`): a link `<a>` with an
/// `::after` (gap 616). Its text is then laid out as the row of its
/// items: the words, then the boxes, with the gap between them
/// ([`items_gap`]). Without this its words had no box: the link was as
/// wide as its padding.
fn pieces_are_items(ctx: &Context, node: NodeId) -> bool {
    let words = |n: &rf_core::Node, a: Atom| n.get_set(a).and_then(Value::as_str).is_some_and(|t| !t.is_empty());
    ctx.node(node).is_some_and(|n| !words(n, atoms::TEXT) && !words(n, atoms::TEXT_KEY) && n.children.iter().any(|&c| !text_piece(ctx, c)))
}

/// Is a piece of a text with style `cs` a box that CSS takes out of the
/// line (blockifies) when no words are around it: one with `position:
/// absolute` or `fixed`, or with `display: flex` or `grid` (not
/// `inline-flex` or `inline-grid`), or with `display: block` (or
/// `flow-root`, `list-item`) set: whatever its tag, it is a block
/// container then. (A span's own display is not `block`: only a rule or
/// the node sets it.)
fn blockified_box(cs: &ComputedStyle) -> bool {
    let block = cs.layout.display == L::Display::Block && !cs.inline && !cs.inline_box;
    cs.layout.display != L::Display::None && (cs.layout.position.out_of_flow() || (cs.items && !cs.inline_box) || block)
}

/// Is the display of a span with style `cs` the type's default (a flex
/// row): no `display` set by a sheet or the node. (A positioned span is
/// left as it is: it is no item.)
fn span_display_unset(cs: &ComputedStyle) -> bool {
    cs.layout.display == L::Display::Flex && !cs.items && !cs.inline_box && !cs.inline && !cs.block && !cs.layout.position.out_of_flow()
}

/// Has a span with style `cs` the block display that
/// `FrameState::span_holds_blocks` gives it (not one a sheet set)?
fn span_made_block(cs: &ComputedStyle) -> bool {
    cs.layout.display == L::Display::Block && !cs.items && !cs.inline_box && !cs.inline && !cs.block && !cs.layout.position.out_of_flow()
}

/// Is `node` a text node that lays out text: a text node (not one that
/// holds boxes, see [`holds_boxes`]), or a span with words that is not
/// in text (a span among boxes is an item of its own, with its text inside).
fn text_leaf(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>]) -> bool {
    text_leaf_styled(ctx, node, types, layouts, style_in(layouts, node))
}

/// [`text_leaf`] with the node's own style `own` (taken out of `layouts`).
fn text_leaf_styled(ctx: &Context, node: NodeId, types: TextTypes, layouts: &[Option<NodeLayout>], own: Option<&ComputedStyle>) -> bool {
    let Some(n) = ctx.node(node) else { return false };
    let is = |k: Option<TypeId>| k.is_some_and(|k| ctx.registry().is_a(n.ty, k));
    if is(types.text) {
        return n.children.is_empty() || is(types.input) || !holds_boxes(ctx, node, own);
    }
    // (a box is asked this once for each of its children when they are
    // placed: it must not look at all its children to say no)
    if !is(types.span) {
        return false;
    }
    #[cfg(test)]
    SPAN_KIDS_SEEN.set(SPAN_KIDS_SEEN.get() + n.children.len() as u64);
    // (a span with only boxes in it, no words, is a box: its boxes are its
    // children, and a positioned one places against it)
    let words = span_words(ctx, node, types, layouts);
    // (nor is a span among boxes with `display: flex` or `grid`: its
    // children are its items, as for a text node)
    // (a run of pieces of text alone is one item: the span's own text)
    let items = !n.children.is_empty() && own.is_some_and(|cs| cs.items) && n.get_set(atoms::TEXT).and_then(Value::as_str).is_none_or(str::is_empty) && pieces_are_items(ctx, node);
    words && !items && !contents_in_items(ctx, node, layouts, own) && (own.is_some_and(atomic) || !in_text_above(ctx, node, types, layouts))
}

/// Is `node` (a span with style `own`) one with `display: contents` set by
/// the page in a flex or grid container (through other nodes without a
/// box)? CSS gives it no box: its children are the container's items
/// (an inline-block among them is blockified), not pieces of a line.
fn contents_in_items(ctx: &Context, node: NodeId, layouts: &[Option<NodeLayout>], own: Option<&ComputedStyle>) -> bool {
    if !own.is_some_and(|cs| cs.layout.display == L::Display::Contents && !cs.contents_box && !cs.inline) {
        return false;
    }
    let mut at = node;
    for _ in 0..64 {
        let Some(p) = ctx.node(at).and_then(|n| n.parent) else { return false };
        let Some(s) = style_in(layouts, p) else { return false };
        if s.layout.display == L::Display::Contents && !s.contents_box {
            at = p;
            continue;
        }
        return s.items && matches!(s.layout.display, L::Display::Flex | L::Display::Grid);
    }
    false
}

#[cfg(test)]
thread_local! {
    /// The children `text_leaf_styled` may have looked at (for tests: only
    /// the children of spans, never the rows of a box).
    static SPAN_KIDS_SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The children [`text_leaf`] may have looked at on this thread.
#[cfg(test)]
pub(crate) fn span_kids_seen() -> u64 {
    SPAN_KIDS_SEEN.get()
}

/// A piece of text that takes the pointer: one with a handler of its own
/// (a link), set on it or by its type, or a label of the HTML preset that
/// names a control (`for`: a click on it works the control). Other pieces
/// leave the pointer to the text node they are in.
fn takes_pointer(ctx: &Context, node: NodeId) -> bool {
    let handler = [atoms::ON_CLICK, atoms::ON_PRESS, atoms::ON_HOVER, atoms::ON_DOUBLE_CLICK].into_iter().any(|h| {
        let set = ctx.get_set(node, h).cloned().or_else(|| ctx.type_default(node, h));
        set.is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()))
    });
    // (a label acts on a click: it focuses or clicks its control, the one
    // it is for or the one inside it)
    let label = || ctx.node(node).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).is_some_and(|t| &*t == "label");
    handler || ctx.lookup_atom("for").and_then(|f| ctx.get_set(node, f)).is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty())) || label()
}

/// The text a text node shows: the translation of `text-key` if there is one,
/// else `text`. `{name}` placeholders are filled from `text-args` (see `locale::fill`).
pub(crate) fn resolve_text<'a>(ctx: &'a Context, node: NodeId, language: Option<crate::lang::ActiveLang<'a>>) -> Cow<'a, str> {
    let Some(n) = ctx.node(node) else { return Cow::Borrowed("") };
    let plain = n.get_set(atoms::TEXT).and_then(Value::as_str).unwrap_or("");
    let key = n.get_set(atoms::TEXT_KEY).and_then(Value::as_str).unwrap_or("");
    let args = n.get_set(atoms::TEXT_ARGS).and_then(Value::as_str).unwrap_or("");
    let template = match (key.is_empty(), language) {
        (false, Some(l)) => crate::lang::plural_text(l, key, args).or_else(|| l.table.get(key).map(|s| s.as_str())).unwrap_or(plain),
        _ => plain,
    };
    if args.is_empty() || !template.contains('{') {
        return Cow::Borrowed(template);
    }
    // `{n:number:2}` writes the value the language's way; plain `{n}` needs no locale
    let locale = match language {
        Some(l) if template.contains(':') => crate::locale::Locale::from_table(l.table),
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

/// A byte offset in `text` as a byte offset in its dots. (An offset kept
/// from an older text, inside a character now, counts from the start of
/// that character.)
pub(crate) fn mask_offset(text: &str, i: usize) -> usize {
    text[..text.floor_char_boundary(i)].chars().count() * MASK.len_utf8()
}

/// A byte offset in the dots of `text` as a byte offset in `text`.
pub(crate) fn unmask_offset(text: &str, i: usize) -> usize {
    text.char_indices().nth(i / MASK.len_utf8()).map_or(text.len(), |(b, _)| b)
}

/// Text to lay out for a text or input node, and whether it is a placeholder.
fn shown_text<'a>(ctx: &'a Context, node: NodeId, language: Option<crate::lang::ActiveLang<'a>>, input_type: Option<TypeId>) -> (Cow<'a, str>, bool) {
    let t = resolve_text(ctx, node, language);
    if t.is_empty() && is_kind(ctx, node, input_type) {
        let n = ctx.node(node);
        let get = |p| n.and_then(|n| n.get_set(p)).and_then(Value::as_str).filter(|s| !s.is_empty());
        // placeholder-key (translated), else placeholder
        let shown = get(atoms::PLACEHOLDER_KEY).and_then(|k| language.and_then(|t| t.table.get(k)).map(|s| s.as_str())).or_else(|| get(atoms::PLACEHOLDER));
        if let Some(p) = shown {
            return (Cow::Owned(p.to_string()), true);
        }
    }
    (t, false)
}

/// The names of the types and of the atoms by their numbers, for selector
/// matching. Kept between updates (see `FrameState::names`): making the
/// lists costs more than a small restyle.
pub(crate) struct Names {
    pub types: Vec<Arc<str>>,
    pub atoms: Vec<Arc<str>>,
    /// How many types and atoms there were (both only grow).
    key: (usize, usize),
}

/// Type names by type id, for selector matching.
fn type_names(ctx: &Context) -> Vec<Arc<str>> {
    std::iter::once(Arc::<str>::from(""))
        .chain(ctx.registry().ids().map(|t| ctx.registry().get(t).and_then(|i| ctx.atom_name(i.name)).unwrap_or_else(|| Arc::from(""))))
        .collect()
}

/// (tests) What selectors can see of `el` and of the nodes above it.
#[cfg(test)]
fn describe_chain(el: El) -> String {
    let mut out = String::new();
    let mut cur = Some(el);
    while let Some(e) = cur {
        let n = e.node();
        out.push_str(&format!(" <{} {:?} pos={:?} state={} scope={} ts={} outer={} empty={} props={:?}>", e.tag(), n.id, e.sibling_position(), e.state(), e.scope(), e.type_scope(), e.outer_rules(), e.first_child().is_none(), n.props));
        cur = e.parent();
    }
    out
}

/// One copy of a style for the nodes that have it: a node with the `key`
/// (its type and its sheet) gets the style the last such node got, when it
/// is the same (siblings that match the same rules nearly always are).
/// `shared`: `cs` is shared already (from `ComputeCache`): keep it.
fn share_style(cache: &mut FastMap<(TypeId, usize), Arc<ComputedStyle>>, key: (TypeId, usize), cs: Arc<ComputedStyle>, shared: bool) -> Arc<ComputedStyle> {
    if shared {
        return cs;
    }
    if let Some(c) = cache.get(&key)
        && (Arc::ptr_eq(c, &cs) || **c == *cs)
    {
        return c.clone();
    }
    if cache.len() >= SHEET_CACHE_MAX {
        clear_style_cache(cache);
    }
    // (the cache holds the shared values of its styles too)
    TextStyle::pin(cs.text.handles());
    if let Some(old) = cache.insert(key, cs.clone()) {
        TextStyle::unpin(old.text.handles());
    }
    cs
}

/// Empty the style cache (and let go of the shared values it held).
fn clear_style_cache(cache: &mut FastMap<(TypeId, usize), Arc<ComputedStyle>>) {
    for c in cache.values() {
        TextStyle::unpin(c.text.handles());
    }
    cache.clear();
}

/// A box's style changed: it holds the shared values of the new style,
/// not those of the old one (see `rf_core::intern`).
#[inline]
fn repin(old: (u32, u32), new: (u32, u32)) {
    if old != new {
        TextStyle::pin(new);
        TextStyle::unpin(old);
    }
}

/// Being the first child (1) and the last (2), as bits.
fn edge_bits(first: bool, last: bool) -> u8 {
    first as u8 | (last as u8) << 1
}

/// Add to `inv` what the change of `prop` from `old` to `now` (property
/// values of `el`, which selectors look at) can restyle.
fn selector_change(index: &StyleIndex, el: El, prop: Atom, old: &Value, now: Option<&Value>, inv: &mut Invalidation) {
    let name = el.env.atom_names.get(prop.0 as usize).map_or("", |s| &**s);
    // an attribute selector can name any of them
    index.invalidation(el, Change::Attr(name), inv);
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    match prop {
        atoms::CLASS => {
            // the classes added or taken away
            let (old, now) = (text(Some(old)), text(now));
            for c in old.split_ascii_whitespace().filter(|c| !now.split_ascii_whitespace().any(|x| x == *c)) {
                index.invalidation(el, Change::Class(c), inv);
            }
            for c in now.split_ascii_whitespace().filter(|c| !old.split_ascii_whitespace().any(|x| x == *c)) {
                index.invalidation(el, Change::Class(c), inv);
            }
        }
        atoms::ID => {
            for id in [text(Some(old)), text(now)] {
                if !id.is_empty() {
                    index.invalidation(el, Change::Id(&id), inv);
                }
            }
        }
        atoms::CHECKED => index.invalidation(el, Change::State(rf_markup::state::CHECKED), inv),
        atoms::DISABLED => index.invalidation(el, Change::State(rf_markup::state::DISABLED | rf_markup::state::READ_WRITE), inv),
        atoms::READONLY | atoms::CONTENTEDITABLE => index.invalidation(el, Change::State(rf_markup::state::READ_WRITE), inv),
        atoms::VALIDITY => {
            use rf_markup::state::{INVALID, USER_INVALID, USER_VALID, VALID};
            index.invalidation(el, Change::State(VALID | INVALID | USER_INVALID | USER_VALID), inv);
        }
        // :placeholder-shown reads the text of a field, :in-range its number
        atoms::TEXT | atoms::TEXT_KEY => {
            index.invalidation(el, Change::State(rf_markup::state::PLACEHOLDER_SHOWN | rf_markup::state::IN_RANGE | rf_markup::state::OUT_OF_RANGE), inv);
            // :empty: the text came or went
            if index.reach().empty && text(Some(old)).is_empty() != text(now).is_empty() {
                index.invalidation(el, Change::Text, inv);
            }
        }
        atoms::REQUIRED => index.invalidation(el, Change::State(rf_markup::state::REQUIRED | rf_markup::state::OPTIONAL), inv),
        atoms::INDETERMINATE => index.invalidation(el, Change::State(rf_markup::state::INDETERMINATE), inv),
        atoms::DEFAULT => index.invalidation(el, Change::State(rf_markup::state::DEFAULT), inv),
        atoms::MODAL | atoms::TOP_LAYER => index.invalidation(el, Change::State(rf_markup::state::MODAL | rf_markup::state::POPOVER_OPEN), inv),
        atoms::EXPANDED => index.invalidation(el, Change::State(rf_markup::state::OPEN), inv),
        atoms::AUTOFILLED => index.invalidation(el, Change::State(rf_markup::state::AUTOFILL), inv),
        atoms::GLASS_DARK => index.invalidation(el, Change::State(rf_markup::state::GLASS_DARK), inv),
        _ if name == "open" => index.invalidation(el, Change::State(rf_markup::state::OPEN), inv),
        atoms::MIN | atoms::MAX => index.invalidation(el, Change::State(rf_markup::state::IN_RANGE | rf_markup::state::OUT_OF_RANGE), inv),
        // (`value` is a property of the widgets, not an atom of the core)
        _ if name == "value" => index.invalidation(el, Change::State(rf_markup::state::IN_RANGE | rf_markup::state::OUT_OF_RANGE), inv),
        _ => {}
    }
}

/// Adapts a node to `rf_markup::Element` for selector matching.
#[derive(Clone, Copy)]
pub(crate) struct El<'a> {
    pub ctx: &'a Context,
    pub id: NodeId,
    /// What every element of one walk shares (one pointer: an `El` is
    /// copied at every step of selector matching).
    pub env: &'a ElEnv<'a>,
}

/// What the elements of one tree share when selectors are matched.
pub(crate) struct ElEnv<'a> {
    pub type_names: &'a [Arc<str>],
    pub atom_names: &'a [Arc<str>],
    pub states: &'a HashMap<NodeId, u32>,
    /// The nodes with a `container-type` (for `@container` rules).
    pub containers: &'a Containers,
    /// The CSS variables of each node styled so far, by node index (for
    /// `@container style()`: a parent is styled before its children).
    pub vars: &'a [Option<Arc<Vars>>],
    /// The type number of `pseudo-before` (`pseudo-after` is the next
    /// one); 0 while no sheet has `::before` or `::after`. Selectors do
    /// not count these nodes as children.
    pub generated: u32,
    /// The node whose starting style is made (`@starting-style` rules
    /// match it, see `FrameState::starting_style`); NULL nearly always.
    pub starting: NodeId,
    /// The tags, ids and classes in use in the tree, in a style pass
    /// (`Element::document_may_have`). None: not known, any name may be
    /// there.
    pub names: Option<&'a NamesInUse>,
}

/// The tags, ids and classes that the nodes of the tree have, as a set of
/// hashes: made when a selector first asks (a `:has()` in the rules that
/// are matched), kept until the tree changes. `:has(.x)` on a page with
/// no `.x` is then answered without a walk below the element.
#[derive(Default)]
pub(crate) struct NamesInUse {
    /// The names. None: not made yet.
    bits: RefCell<Option<NameBits>>,
    /// Nodes that left the tree since the set was made (their names are
    /// still in it).
    gone: usize,
    /// Which rules of the style index can match nothing with these names
    /// (`Element::rule_states`).
    rules: RefCell<Vec<u8>>,
    /// Rules asked about a node since the last update (`Totals::rule_tests`).
    tests: std::cell::Cell<usize>,
}

/// The set of [`NamesInUse`].
struct NameBits {
    /// Two bits per name in 2^16 bits each (it may say yes for a name
    /// that is not there, never no for one that is).
    bits: Box<[u64; 2048]>,
    /// The types and the properties whose names are in the set, by number.
    tags: Vec<bool>,
    attrs: Vec<bool>,
    /// Nodes read since the last update (`Totals::named`).
    read: usize,
}

impl NamesInUse {
    /// The names are found again when asked for.
    fn forget(&mut self) {
        *self.bits.get_mut() = None;
        self.rules.get_mut().clear();
        self.gone = 0;
    }

    fn hash(kind: rf_markup::Name, name: &str) -> u32 {
        rf_markup::name_hash(kind, name)
    }

    fn slots(h: u32) -> [(usize, u64); 2] {
        let (a, b) = (h & 0xFFFF, h >> 16);
        [((a >> 6) as usize, 1 << (a & 63)), (1024 + (b >> 6) as usize, 1 << (b & 63))]
    }

    /// Add the names of the nodes `tops` and of all below them to
    /// `names`. True when a name came that was not there.
    fn add(names: &mut NameBits, ctx: &Context, type_names: &[Arc<str>], atom_names: &[Arc<str>], tops: impl Iterator<Item = NodeId>, deep: bool) -> bool {
        let NameBits { bits, tags, attrs, read } = names;
        let mut new = false;
        let mut set = |h: u32| {
            for (i, m) in Self::slots(h) {
                new |= bits[i] & m == 0;
                bits[i] |= m;
            }
        };
        // (a type or a property with no name here: nothing is known)
        let mut blind = false;
        let mut stack: Vec<NodeId> = tops.collect();
        while let Some(id) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            *read += 1;
            // (each type's name and each property's name once)
            let t = n.ty.0 as usize;
            if tags.len() <= t {
                tags.resize(t + 1, false);
            }
            if !tags[t] {
                tags[t] = true;
                match type_names.get(t) {
                    Some(name) => set(Self::hash(rf_markup::Name::Tag, name)),
                    None => blind = true,
                }
            }
            // (the HTML name of `<input type="date">`, a `date-picker`: `input`)
            if !n.alias.is_none() {
                match atom_names.get(n.alias.0 as usize) {
                    Some(name) => set(Self::hash(rf_markup::Name::Tag, name)),
                    None => blind = true,
                }
            }
            for (a, v) in n.props.iter() {
                if *a == atoms::CLASS {
                    v.as_str().iter().flat_map(|c| c.split_whitespace()).for_each(|c| set(Self::hash(rf_markup::Name::Class, c)));
                } else if *a == atoms::ID
                    && let Some(i) = v.as_str()
                {
                    set(Self::hash(rf_markup::Name::Id, i));
                }
                // (a property that is set is an attribute for selectors)
                let k = a.0 as usize;
                if attrs.len() <= k {
                    attrs.resize(k + 1, false);
                }
                if !attrs[k] {
                    attrs[k] = true;
                    match atom_names.get(k) {
                        Some(name) => set(Self::hash(rf_markup::Name::Attr, name)),
                        None => blind = true,
                    }
                }
            }
            if deep {
                stack.extend(n.children.iter().copied());
            }
        }
        if blind {
            new |= bits.iter().any(|b| *b != !0);
            bits.fill(!0);
        }
        new
    }

    /// The tree changed since the last update (`Tree::changed`): the
    /// names of the new nodes and of the nodes with other properties
    /// join the set. The names of nodes that went stay in it (it may say
    /// yes for a name that is gone) until many nodes went: then the set
    /// is made again when a selector asks. So a row that lands in a long
    /// list costs its own nodes, not a walk over the list.
    fn follow(&mut self, ctx: &Context, type_names: &[Arc<str>], atom_names: &[Arc<str>], count: usize) {
        use rf_core::tree::dirty::SELECTORS;
        let Some(names) = self.bits.get_mut() else { return };
        self.gone += ctx.tree().detached().len();
        if self.gone > 64 && self.gone * 4 > count {
            self.forget();
            return;
        }
        let new_here = |n: &rf_core::Node| n.dirty & SELECTORS != 0;
        let changed = ctx.tree().changed();
        // a node that came with all below it (the walk from the top of
        // what came reaches the new nodes under it)
        let tops = changed.iter().copied().filter(|&id| ctx.node(id).is_some_and(|n| new_here(n) && !n.parent.and_then(|p| ctx.node(p)).is_some_and(new_here)));
        let mut new = Self::add(names, ctx, type_names, atom_names, tops, true);
        // a node with other properties: its own names
        let own = changed.iter().copied().filter(|&id| ctx.node(id).is_some_and(|n| n.dirty != 0 && !new_here(n)));
        new |= Self::add(names, ctx, type_names, atom_names, own, false);
        // (a rule that could match nothing may match a new name: those
        // are asked again. A rule that could match still can: the names
        // only grow here.)
        if new {
            self.rules.get_mut().iter_mut().filter(|s| **s == 2).for_each(|s| *s = 0);
        }
    }

    /// False when no node of the tree of `ctx` has this name.
    fn may_have(&self, ctx: &Context, type_names: &[Arc<str>], atom_names: &[Arc<str>], kind: rf_markup::Name, name: &str) -> bool {
        let mut names = self.bits.borrow_mut();
        let names = names.get_or_insert_with(|| {
            let mut names = NameBits { bits: Box::new([0u64; 2048]), tags: Vec::new(), attrs: Vec::new(), read: 0 };
            Self::add(&mut names, ctx, type_names, atom_names, ctx.root().into_iter(), true);
            names
        });
        Self::slots(Self::hash(kind, name)).iter().all(|&(i, m)| names.bits[i] & m != 0)
    }

    /// `may_have` for a name by its hash (`rf_markup::name_hash`).
    fn may_have_hash(&self, ctx: &Context, type_names: &[Arc<str>], atom_names: &[Arc<str>], hash: u32) -> bool {
        if self.bits.borrow().is_none() {
            // (made on the first question)
            self.may_have(ctx, type_names, atom_names, rf_markup::Name::Tag, "");
        }
        let names = self.bits.borrow();
        names.as_ref().is_none_or(|names| Self::slots(hash).iter().all(|&(i, m)| names.bits[i] & m != 0))
    }
}

/// A node with a `container-type`: what `@container` rules ask about.
#[derive(Clone, Debug)]
pub(crate) struct Container {
    /// `container-name`: names, space separated.
    names: Arc<str>,
    /// `container-type: inline-size`: only the width can be asked.
    inline_only: bool,
    /// Its content size in the last layout (not a number: not known, or
    /// not to be asked). The styles below it were made with this size.
    size: (f32, f32),
    /// Which queries fit `size` (`StyleIndex::container_state`).
    state: u64,
    /// `container-type: scroll-state`: a container for `scroll-state()`
    /// queries, with no size (`FrameState::settle_scroll_states`).
    scroll: bool,
    /// Its scroll offset when it was last looked at.
    scroll_at: (f32, f32),
    /// What `scroll-state()` reads: the direction of the last scroll and
    /// the directions it can scroll to.
    scroll_state: rf_markup::ScrollState,
}

pub(crate) type Containers = FastMap<NodeId, Container>;

/// The units of a style that are measured against the window's size
/// (`LenEnv::used`): a container unit is, while the node has no container.
const VIEWPORT_UNITS: u8 = rf_core::LenEnv::VIEWPORT | rf_core::LenEnv::CONTAINER;

/// For matching where container sizes do not matter (state parts).
pub(crate) static NO_CONTAINERS: std::sync::LazyLock<Containers> = std::sync::LazyLock::new(Containers::default);

/// How often one update styles and lays out again because a container's
/// new size changed what a `@container` rule says.
const CONTAINER_PASSES: usize = 8;
/// The most nodes `FrameState::appeared` holds (a UI that is updated and
/// never drawn does not grow it).
const APPEARED_MAX: usize = 4096;

/// How often one style pass styles nodes again that asked for it while
/// they were styled (see `FrameState::update_once`). What is left after
/// that waits for the next round of the update.
const STYLE_ROUNDS: usize = 8;

/// A keyword every property takes: 0 `inherit`, 1 `initial`, 2 `unset`,
/// 3 `revert` (and `revert-layer`: the cascade has rolled it back, so
/// one that is left has no layer below).
#[inline]
fn css_wide(v: &str) -> Option<u8> {
    use rf_markup::CssWide as W;
    rf_markup::css_wide(v).map(|w| match w {
        W::Inherit => 0,
        W::Initial => 1,
        W::Unset => 2,
        W::Revert | W::RevertLayer => 3,
    })
}

/// `name` is a CSS property: one of the base `node` type, and not an
/// attribute, a handler or a property for accessibility.
pub(crate) fn is_css_property(ctx: &Context, name: &str) -> bool {
    let base = ctx.registry().node_type().and_then(|t| ctx.registry().get(t));
    let known = ctx.lookup_atom(name).is_some_and(|a| base.is_some_and(|b| b.property(a).is_some()));
    known && (matches!(name, "direction" | "unicode-bidi") || !outside_all(name))
}

/// The properties of the base `node` type that `all` does not set: the
/// ones that are no CSS (attributes, handlers, accessibility), and
/// `direction` and `unicode-bidi`.
fn outside_all(name: &str) -> bool {
    matches!(
        name,
        "direction"
            | "unicode-bidi"
            | "id"
            | "dir"
            | "lang"
            | "class"
            | "slot"
            | "part"
            | "disabled"
            | "draggable"
            | "checked"
            | "debug-only"
            | "editor-only"
            | "role"
            | "label"
            | "label-key"
            | "value-text"
            | "level"
            | "expanded"
            | "selected"
            | "inert"
            | "modal"
            | "top-layer"
            | "active-descendant"
            | "labelled-by"
            | "controls"
            | "caret-offset"
            | "row-count"
            | "col-count"
            | "row-index"
            | "col-index"
            | "focusable"
            | "drop-accept"
            | "in-view"
            | "content-width"
            | "content-height"
            | "validity"
            | "described-by"
            | "scroll-drag"
    ) || name.starts_with("on-")
        // (the logical sides and sizes: `all` resets the physical ones they
        // would replace, and a reset logical value must not win over them)
        || name.contains("inline-") || name.contains("block-") || name.starts_with("border-start-") || name.starts_with("border-end-")
        || name.starts_with("drag-")
        || name.starts_with("gesture-")
        || name.starts_with("intersect-")
}

impl<'a> El<'a> {
    pub(crate) fn node(&self) -> &'a rf_core::Node {
        self.ctx.node(self.id).expect("live node")
    }

    /// `id` is a `::before` or `::after` node (see `ElEnv::generated`).
    #[inline]
    pub(crate) fn is_generated(&self, id: NodeId) -> bool {
        self.env.generated != 0 && self.ctx.node(id).is_some_and(|n| n.ty.0.wrapping_sub(self.env.generated) < 2)
    }

    /// `id` is a node of the markup's logic: a `<show>` or a `<repeat>`
    /// with no box, or the anonymous text of the HTML preset. Selectors do
    /// not see it, as a condition or a list of React adds no element: its
    /// children count as children of the node above it. A show or a
    /// repeat has no box when it has no class and no id and its display is
    /// `contents` (the markup gives it that when it has no class, id or
    /// style: `markup.rs`) or `none` (a show that is false). Else it is a
    /// real element, for the layout and for selectors.
    #[inline]
    pub(crate) fn is_structural(&self, id: NodeId) -> bool {
        self.ctx.node(id).is_some_and(|n| match self.type_name(n.ty) {
            crate::html::ANONYMOUS => true,
            "show" | "repeat" => {
                n.get_set(atoms::CLASS).is_none() && n.get_set(atoms::ID).is_none() && set_display(n).is_some_and(|d| d == atoms::CONTENTS || d == atoms::NONE)
            }
            _ => false,
        })
    }

    /// `id` is a node that selectors do not match: anonymous text of the
    /// HTML preset (`anonymous-text` and its `anonymous-span` pieces), as
    /// CSS selectors never match anonymous boxes and text.
    #[inline]
    pub(crate) fn is_anonymous(&self, id: NodeId) -> bool {
        self.ctx.node(id).is_some_and(|n| matches!(self.type_name(n.ty), crate::html::ANONYMOUS | crate::html::ANONYMOUS_SPAN))
    }

    /// `id` is no child for selectors that count children (`:first-child`,
    /// `+`): anonymous text, or the marker of a list item (`::marker`
    /// rules match it, see markers.rs).
    #[inline]
    fn is_unseen(&self, id: NodeId) -> bool {
        self.ctx.node(id).is_some_and(|n| matches!(self.type_name(n.ty), crate::html::ANONYMOUS | crate::html::ANONYMOUS_SPAN | crate::markers::MARKER))
    }

    fn type_name(&self, ty: TypeId) -> &str {
        self.env.type_names.get(ty.0 as usize).map_or("", |s| &**s)
    }

    /// The parent selectors see: through `<show>` and `<repeat>` nodes.
    pub(crate) fn seen_parent(&self, id: NodeId) -> Option<NodeId> {
        let mut p = self.ctx.node(id)?.parent?;
        while self.is_structural(p) {
            p = self.ctx.node(p)?.parent?;
        }
        Some(p)
    }

    /// Has `id` a `<show>` or a `<repeat>` among its children?
    pub(crate) fn has_structural_child(&self, id: NodeId) -> bool {
        // (the kept list of `with_seen` is one only when there is such a child)
        self.with_seen(id, |seen, _| seen.is_some())
    }

    /// The children selectors see under `id`: the children of `<show>` and
    /// `<repeat>` nodes in their place, without `::before` and `::after`,
    /// anonymous text (loose text in a `p` is no element) and the marker
    /// of a list item.
    /// None when it is the plain list of children (nearly always).
    pub(crate) fn seen_children(&self, id: NodeId) -> Option<Vec<NodeId>> {
        let kids = &self.ctx.node(id)?.children;
        if !kids.iter().any(|&c| self.is_structural(c) || self.is_unseen(c)) {
            return None;
        }
        let mut out = Vec::with_capacity(kids.len());
        let mut todo: Vec<NodeId> = kids.iter().rev().copied().collect();
        while let Some(c) = todo.pop() {
            if self.is_structural(c) {
                todo.extend(self.ctx.node(c).map_or(&[][..], |n| &n.children).iter().rev());
            } else if !self.is_generated(c) && !self.is_unseen(c) {
                out.push(c);
            }
        }
        Some(out)
    }

    /// How many of the children selectors see under `p` (`seen_children`)
    /// come before `stop`, a `<show>` or a `<repeat>` below `p`.
    pub(crate) fn seen_before(&self, p: NodeId, stop: NodeId) -> usize {
        let mut before = 0;
        let mut todo: Vec<NodeId> = self.ctx.node(p).map_or(&[][..], |n| &n.children).iter().rev().copied().collect();
        while let Some(c) = todo.pop() {
            if c == stop {
                break;
            }
            if self.is_structural(c) {
                todo.extend(self.ctx.node(c).map_or(&[][..], |n| &n.children).iter().rev());
            } else if !self.is_generated(c) && !self.is_unseen(c) {
                before += 1;
            }
        }
        before
    }

    /// Has `id` loose text with words among its children (an anonymous
    /// piece, also in a `<show>` or a `<repeat>`)? Selectors do not see
    /// such a child, but it is content: its parent is not `:empty`.
    fn has_anonymous_text(&self, id: NodeId) -> bool {
        self.ctx.node(id).is_some_and(|n| {
            n.children.iter().any(|&c| {
                (self.is_anonymous(c) && self.ctx.node(c).and_then(|k| k.get_set(atoms::TEXT)).and_then(Value::as_str).is_some_and(|t| !t.is_empty()))
                    || (self.is_structural(c) && self.has_anonymous_text(c))
            })
        })
    }

    /// The place of this node among the children of `p`, its parent, and
    /// their number, when selectors see the plain list of children:
    /// without `::before` and `::after` nodes. `at`: see `place_in`.
    fn plain_position(&self, p: &rf_core::Node, at: &mut usize) -> (usize, usize) {
        let (mut i, mut n) = (place_in(&p.children, self.id, at).unwrap_or(0), p.children.len());
        if self.env.generated != 0 {
            // (a ::before node is the first child, an ::after node the last)
            let before = p.children.first().is_some_and(|&c| self.is_generated(c)) as usize;
            let after = (n > before && p.children.last().is_some_and(|&c| self.is_generated(c))) as usize;
            (i, n) = (i.saturating_sub(before), n - before - after);
            // (a generated node itself is nobody's first or last child)
            if self.is_generated(self.id) {
                i = 1 << 30;
            }
        }
        (i, n)
    }

    /// Run `f` with the children selectors see under `p` (`seen_children`;
    /// None: the plain list of children) and the place the last search
    /// found. The lists of the last few parents are kept from call to
    /// call: the children of a parent are styled one after the other,
    /// with their subtrees between, and each asks for its place among
    /// them. Without this a list of n rows walks its n rows once per row.
    fn with_seen<R>(&self, p: NodeId, f: impl FnOnce(Option<&[NodeId]>, &mut usize) -> R) -> R {
        // (a property of a `<show>` can change what selectors see: every
        // version of the tree is in the key)
        let tree = (self.ctx.uid(), self.ctx.structure_version(), self.ctx.layout_version(), self.ctx.paint_version(), self.env.generated);
        SEEN_KIDS.with_borrow_mut(|kept| {
            if kept.tree != Some(tree) {
                kept.parents.clear();
                kept.tree = Some(tree);
            }
            kept.clock += 1;
            let i = match kept.parents.iter().position(|e| e.parent == p) {
                Some(i) => i,
                None => {
                    SEEN_WALKED.set(SEEN_WALKED.get() + self.ctx.node(p).map_or(0, |n| n.children.len() as u64));
                    let entry = SeenParent { parent: p, seen: self.seen_children(p), at: 0, used: 0 };
                    if kept.parents.len() < SEEN_PARENTS {
                        kept.parents.push(entry);
                        kept.parents.len() - 1
                    } else {
                        // in place of the one not asked for the longest
                        let i = (0..SEEN_PARENTS).min_by_key(|&i| kept.parents[i].used).unwrap_or(0);
                        kept.parents[i] = entry;
                        i
                    }
                }
            };
            let e = &mut kept.parents[i];
            e.used = kept.clock;
            f(e.seen.as_deref(), &mut e.at)
        })
    }

    /// The node `step` places after (1) or before (-1) this one, among the
    /// children selectors see (`seen_children`).
    fn seen_sibling(&self, step: isize) -> Option<Self> {
        let p = self.seen_parent(self.id)?;
        let direct = self.node().parent == Some(p);
        self.with_seen(p, |seen, at| match seen {
            None if direct => {
                let kids = &self.ctx.node(p)?.children;
                let i = place_in(kids, self.id, at)?;
                let next = i.checked_add_signed(step)?;
                Some(El { id: *kids.get(next)?, ..*self }).filter(|e| !self.is_generated(e.id))
            }
            None => None,
            Some(seen) => {
                let i = place_in(seen, self.id, at)?;
                Some(El { id: *seen.get(i.checked_add_signed(step)?)?, ..*self })
            }
        })
    }
}

/// The children selectors see under one parent (`El::with_seen`).
struct SeenParent {
    parent: NodeId,
    /// `El::seen_children` of the parent.
    seen: Option<Vec<NodeId>>,
    /// Where the last search found a child.
    at: usize,
    /// When it was last asked for (`SeenKids::clock`).
    used: u64,
}

/// The parents `El::with_seen` keeps: as many as a walk down a deep tree
/// has open at a time.
const SEEN_PARENTS: usize = 32;

/// What `El::with_seen` keeps.
#[derive(Default)]
struct SeenKids {
    /// The context, its versions and the type number of `::before`: the
    /// lists hold for these.
    tree: Option<(u64, u64, u64, u64, u32)>,
    parents: Vec<SeenParent>,
    clock: u64,
}

thread_local! {
    static SEEN_KIDS: RefCell<SeenKids> = RefCell::new(SeenKids::default());
    /// The children `El::with_seen` walked to make its lists (for tests).
    static SEEN_WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The children `El::with_seen` walked on this thread to make its lists:
/// the children of a parent once while they are styled in a row, not once
/// per child.
#[cfg(test)]
pub(crate) fn seen_walked() -> u64 {
    SEEN_WALKED.get()
}

/// The place of `id` in `list`. It is looked for next to `at` first, the
/// place of the last search: siblings ask one after the other.
fn place_in(list: &[NodeId], id: NodeId, at: &mut usize) -> Option<usize> {
    let near = [*at + 1, *at, at.wrapping_sub(1)];
    let i = near.into_iter().find(|&i| list.get(i) == Some(&id)).or_else(|| list.iter().position(|&c| c == id))?;
    *at = i;
    Some(i)
}

impl Element for El<'_> {
    fn tag(&self) -> &str {
        self.env.type_names.get(self.node().ty.0 as usize).map(|s| &**s).unwrap_or("")
    }
    /// The HTML name of a node the HTML preset made as another type
    /// (`<input type="date">` is a `date-picker`): `Node::alias`.
    fn tag_alias(&self) -> Option<&str> {
        let a = self.node().alias;
        if a.is_none() { None } else { self.env.atom_names.get(a.0 as usize).map(|s| &**s) }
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
        let a = match name {
            "class" => atoms::CLASS,
            "id" => atoms::ID,
            _ => self.ctx.lookup_atom(name)?,
        };
        match self.node().get_set(a)? {
            Value::String(s) => Some(s),
            Value::Atom(x) => self.env.atom_names.get(x.0 as usize).map(|s| &**s),
            Value::Bool(true) => Some("true"),
            Value::Bool(false) => None,
            _ => Some(""),
        }
    }
    fn parent(&self) -> Option<Self> {
        self.seen_parent(self.id).map(|p| El { id: p, ..*self })
    }
    fn sibling_position(&self) -> (usize, usize) {
        // (a `<show>` or a `<repeat>` itself is no child for selectors:
        // not the first, not the last, no number)
        if self.is_structural(self.id) {
            return (1 << 30, 0);
        }
        // (under a `<show>` or with one among the siblings: the children selectors see)
        let Some(parent) = self.node().parent.and_then(|p| self.ctx.node(p)) else { return (0, 1) };
        // (a child of a `<repeat>` that is the root: it counts among the repeat's children)
        let Some(p) = self.seen_parent(self.id) else { return self.plain_position(parent, &mut 0) };
        self.with_seen(p, |seen, at| match seen {
            Some(seen) => (place_in(seen, self.id, at).unwrap_or(if self.is_generated(self.id) { 1 << 30 } else { 0 }), seen.len().max(1)),
            None if parent.id != p => (if self.is_generated(self.id) { 1 << 30 } else { 0 }, 1),
            None => self.plain_position(parent, at),
        })
    }
    fn prev_sibling(&self) -> Option<Self> {
        self.seen_sibling(-1)
    }
    fn next_sibling(&self) -> Option<Self> {
        self.seen_sibling(1)
    }
    /// A `::before` or `::after` node, or a piece of one (the span, image
    /// or box of a `content` with pictures): no element for selectors.
    fn is_pseudo_element(&self) -> bool {
        self.env.generated != 0 && (self.is_generated(self.id) || self.node().parent.is_some_and(|p| self.is_generated(p)))
    }
    fn first_child(&self) -> Option<Self> {
        if let Some(seen) = self.seen_children(self.id) {
            return seen.first().map(|&c| El { id: c, ..*self });
        }
        self.node().children.iter().find(|&&c| !self.is_generated(c)).map(|&c| El { id: c, ..*self })
    }
    /// Text of its own (`<span>On now</span>` holds it in `text`) is
    /// content: such an element is not `:empty`. A field's text is its
    /// value, not content (an `<input>` is always empty).
    fn has_text(&self) -> bool {
        let n = self.node();
        let own = n.get_set(atoms::TEXT).and_then(Value::as_str).is_some_and(|t| !t.is_empty()) || n.get_set(atoms::TEXT_KEY).and_then(Value::as_str).is_some_and(|t| !t.is_empty());
        (own && !self.ctx.registry().find(atoms::INPUT).is_some_and(|i| self.ctx.registry().is_a(n.ty, i))) || self.has_anonymous_text(self.id)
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
    fn container_style(&self, name: Option<&str>, var: &str, value: Option<&str>) -> bool {
        // the style container: the parent, or the nearest named container
        let mut at = self.node().parent;
        if let Some(n) = name {
            while let Some(p) = at {
                if self.env.containers.get(&p).is_some_and(|c| c.names.split_ascii_whitespace().any(|x| x == n)) {
                    break;
                }
                at = self.ctx.node(p).and_then(|p| p.parent);
            }
        }
        let Some(vars) = at.and_then(|p| self.env.vars.get(p.index()?)?.as_ref()) else { return false };
        // (a value is compared as written, without the spaces around it)
        vars.get(var).is_some_and(|v| value.is_none_or(|want| v.trim() == want))
    }
    fn container_size(&self, name: Option<&str>) -> Option<(f32, f32)> {
        if self.env.containers.is_empty() {
            return None;
        }
        let mut cur = self.node().parent;
        while let Some(p) = cur {
            if let Some(c) = self.env.containers.get(&p).filter(|c| !c.scroll)
                && name.is_none_or(|n| c.names.split_ascii_whitespace().any(|x| x == n))
            {
                return Some(c.size);
            }
            cur = self.ctx.node(p)?.parent;
        }
        None
    }
    fn container_scroll(&self, name: Option<&str>) -> Option<rf_markup::ScrollState> {
        if self.env.containers.is_empty() {
            return None;
        }
        let mut cur = self.node().parent;
        while let Some(p) = cur {
            if let Some(c) = self.env.containers.get(&p).filter(|c| c.scroll)
                && name.is_none_or(|n| c.names.split_ascii_whitespace().any(|x| x == n))
            {
                return Some(c.scroll_state);
            }
            cur = self.ctx.node(p)?.parent;
        }
        None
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
    /// `attr("class")` is the class list `has_class` reads.
    fn lists_classes(&self) -> bool {
        true
    }
    /// One walk over the nodes below, without the lists of `with_seen`:
    /// `:has(.a)` on the root of a page looks at every node.
    fn any_below(&self, f: &mut dyn FnMut(Self) -> bool) -> bool {
        // (as `seen_children`: through a `<show>`, a `<repeat>` and
        // anonymous text; no generated node, no anonymous piece, no marker)
        let mut stack: Vec<NodeId> = self.node().children.iter().rev().copied().collect();
        while let Some(c) = stack.pop() {
            if self.is_generated(c) {
                continue;
            }
            let structural = self.is_structural(c);
            if !structural {
                if self.is_unseen(c) {
                    continue;
                }
                if f(El { id: c, ..*self }) {
                    return true;
                }
            }
            stack.extend(self.ctx.node(c).map_or(&[][..], |n| &n.children).iter().rev());
        }
        false
    }
    fn document_may_have(&self, kind: rf_markup::Name, name: &str) -> bool {
        self.env.names.is_none_or(|n| n.may_have(self.ctx, self.env.type_names, self.env.atom_names, kind, name))
    }
    fn document_may_have_hash(&self, hash: u32) -> bool {
        self.env.names.is_none_or(|n| n.may_have_hash(self.ctx, self.env.type_names, self.env.atom_names, hash))
    }
    fn rule_states(&self) -> Option<&RefCell<Vec<u8>>> {
        self.env.names.map(|n| &n.rules)
    }
    fn count_rule_tests(&self, n: usize) {
        if let Some(names) = self.env.names {
            names.tests.set(names.tests.get() + n);
        }
    }
    /// Inside a sandboxed document that lets the app's styles in.
    fn outer_rules(&self) -> bool {
        let h = self.node().host;
        !h.is_null() && self.ctx.document_scope(h).is_some_and(|s| s.1)
    }
    /// A field with a placeholder and no text.
    fn placeholder_shown(&self) -> bool {
        // editable content that is empty (rich/) has the state bit
        if self.env.states.get(&self.id).is_some_and(|s| s & rf_markup::state::PLACEHOLDER_SHOWN != 0) {
            return true;
        }
        let n = self.node();
        (n.get_set(atoms::PLACEHOLDER).is_some() || n.get_set(atoms::PLACEHOLDER_KEY).is_some()) && n.get_set(atoms::TEXT).and_then(Value::as_str).is_none_or(str::is_empty)
    }
    fn state(&self) -> u32 {
        let mut s = self.env.states.get(&self.id).copied().unwrap_or(0);
        if self.id == self.env.starting {
            s |= rf_markup::state::STARTING;
        }
        if self.node().get_set(atoms::DISABLED) == Some(&Value::Bool(true)) {
            s |= rf_markup::state::DISABLED;
        }
        if self.node().get_set(atoms::CHECKED) == Some(&Value::Bool(true)) {
            s |= rf_markup::state::CHECKED;
        }
        // :read-write: a text field that is not readonly and not disabled,
        // or the host of editable content (`contenteditable`)
        if s & rf_markup::state::DISABLED == 0
            && ((self.node().get_set(atoms::READONLY) != Some(&Value::Bool(true)) && self.ctx.registry().find(atoms::INPUT).is_some_and(|input| self.ctx.registry().is_a(self.node().ty, input))) || editable(self.node().get_set(atoms::CONTENTEDITABLE)))
        {
            s |= rf_markup::state::READ_WRITE;
        }
        if let Some(Value::Atom(v)) = self.node().get_set(atoms::VALIDITY) {
            use rf_markup::state::{INVALID, USER_INVALID, VALID};
            s |= match *v {
                atoms::VALID => VALID,
                atoms::INVALID => INVALID,
                atoms::USER_INVALID => INVALID | USER_INVALID,
                atoms::USER_VALID => VALID,
                _ => 0,
            };
        }
        s
    }
    fn form_state(&self) -> u32 {
        use rf_markup::state as st;
        let (ctx, n) = (self.ctx, self.node());
        let info = ctx.type_info(self.id);
        // the value set on the node, else its type's default
        let get = |a: Atom| n.get_set(a).cloned().or_else(|| info.and_then(|t| t.property(a)).map(|p| p.default.clone()));
        let on = |a: Atom| matches!(get(a), Some(Value::Bool(true)));
        let mut s = 0;
        // :required and :optional: a control that has the `required` property
        if info.is_some_and(|t| t.property(atoms::REQUIRED).is_some()) {
            s |= if on(atoms::REQUIRED) { st::REQUIRED } else { st::OPTIONAL };
        }
        if on(atoms::INDETERMINATE) {
            s |= st::INDETERMINATE;
        }
        if n.get_set(atoms::DEFAULT) == Some(&Value::Bool(true)) {
            s |= st::DEFAULT;
        }
        // :open: a node that opens and is open (a details or dialog with
        // `open`, an accordion section; a tree item or a combo box with
        // `expanded`)
        let open = ctx.lookup_atom("open").is_some_and(|a| matches!(get(a), Some(Value::Bool(true))));
        if open || matches!(n.get_set(atoms::EXPANDED), Some(Value::Atom(atoms::TRUE))) {
            s |= st::OPEN;
        }
        if let Some(Value::Atom(atoms::USER_VALID)) = n.get_set(atoms::VALIDITY) {
            s |= st::USER_VALID;
        }
        // :glass-dark: renderfi measured a dark backdrop behind the glass
        if n.get_set(atoms::GLASS_DARK) == Some(&Value::Bool(true)) {
            s |= st::GLASS_DARK;
        }
        // :autofill: filled in by autofill, not edited since
        if n.get_set(atoms::AUTOFILLED) == Some(&Value::Bool(true)) {
            s |= st::AUTOFILL;
        }
        // :modal, and :popover-open for the other nodes in the top layer
        // (popups, menus, tooltips, dialogs that are not modal); a
        // backdrop is neither
        let modal = on(atoms::MODAL);
        if modal {
            s |= st::MODAL;
        } else if on(atoms::TOP_LAYER) && !ctx.registry().find(atoms::BACKDROP).is_some_and(|b| ctx.registry().is_a(n.ty, b)) {
            s |= st::POPOVER_OPEN;
        }
        // :in-range and :out-of-range: a control that takes a `min` (not a
        // progress bar), with a `min` or a `max`
        let ranged = info.is_some_and(|t| t.property(atoms::MIN).is_some());
        let (min, max) = if ranged { (range_bound(get(atoms::MIN)), range_bound(get(atoms::MAX))) } else { (None, None) };
        if min.is_some() || max.is_some() {
            let value = ctx.lookup_atom("value").and_then(get).filter(|v| !matches!(v, Value::Null)).or_else(|| n.get_set(atoms::TEXT).cloned());
            let out = match range_bound(value) {
                None => false, // (no value: not out of range, as on the web)
                Some(v) => min.is_some_and(|m| v.below(&m)) || max.is_some_and(|m| m.below(&v)),
            };
            s |= if out { st::OUT_OF_RANGE } else { st::IN_RANGE };
        }
        s
    }
}

/// A `contenteditable` value that makes the node editable (true, empty or
/// plaintext-only).
fn editable(v: Option<&Value>) -> bool {
    match v {
        Some(Value::String(t)) => matches!(t.trim().to_ascii_lowercase().as_str(), "" | "true" | "plaintext-only"),
        Some(Value::Bool(b)) => *b,
        _ => false,
    }
}

/// A limit or a value of a control for `:in-range`: a number, or text
/// (an ISO date compares as text).
enum Bound {
    Number(f64),
    Text(Arc<str>),
}

impl Bound {
    /// True when `self` comes before `other` (values of other kinds never do).
    fn below(&self, other: &Bound) -> bool {
        match (self, other) {
            (Bound::Number(a), Bound::Number(b)) => a < b,
            (Bound::Text(a), Bound::Text(b)) => a < b,
            _ => false,
        }
    }
}

/// The limit or value in `v`: None when there is none (empty text, not a
/// number and not a date-like text).
fn range_bound(v: Option<Value>) -> Option<Bound> {
    match v? {
        Value::Float(f) if f.is_finite() => Some(Bound::Number(f)),
        Value::Int(i) => Some(Bound::Number(i as f64)),
        Value::String(t) => {
            let t = t.trim();
            match t.parse::<f64>() {
                _ if t.is_empty() => None,
                Ok(f) if f.is_finite() => Some(Bound::Number(f)),
                _ => Some(Bound::Text(Arc::from(t))),
            }
        }
        _ => None,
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
    /// The `image` type (asked for every leaf the layout meets).
    image_type: Option<TypeId>,
    language: Option<crate::lang::ActiveLang<'a>>,
    vectors: &'a VectorStore,
    images: &'a HashMap<String, Arc<rf_render::Image>>,
    /// Interaction state bits per node (`:broken`).
    states: &'a HashMap<NodeId, u32>,
    /// Results. In a `RefCell` because measuring a text node lays out the
    /// boxes inside it, each as a small layout of its own.
    out: &'a RefCell<Local>,
    /// The boxes inside text nodes laid out in this update.
    inline: RefCell<FastMap<NodeId, InlineChild>>,
    /// The text being finished (`final_text`), the padding box (width,
    /// height) that its absolute boxes are placed against, and the height
    /// that the percentage heights of the boxes in its flow are of (when
    /// that height is definite).
    holder: std::cell::Cell<Option<Finishing>>,
    /// Sizes of plain text nodes measured in this layout, by (node, known
    /// width, known height, available width): the layout asks again for
    /// the same text with other heights or parent sizes, which text does
    /// not depend on.
    measured: RefCell<Measured>,
    /// How many layouts on the side are running (they nest).
    nested: std::cell::Cell<u32>,
    /// A text is being measured for its own width: a block in its lines
    /// is as wide as its content, not as the line (see `inline_child`).
    natural_blocks: std::cell::Cell<bool>,
    /// Caches for layouts on the side, see `Adapter::side`.
    scratch: &'a RefCell<Vec<L::LayoutCache<NodeId>>>,
    text_cache: &'a RefCell<TextCache>,
    /// Native widgets (native.rs) measure themselves.
    native: Option<crate::native::LayoutHook<'a>>,
    /// The window's size: what fixed nodes are placed against, also
    /// inside a widget that places its children.
    window: L::Size<f32>,
    /// The nodes whose content is skipped (`content-visibility`): the
    /// layout sees each as a leaf of a given content size.
    skips: &'a crate::skip::Skips,
    /// `::first-line` and `::first-letter` (first_line.rs).
    first: &'a crate::first_line::FirstLines,
}

impl<'a> Adapter<'a> {
    /// `styles`, `vars`, `text_cache` and `scale` are the frame's; `out`
    /// takes the layout.
    #[allow(clippy::too_many_arguments)]
    fn new(
        ctx: &'a Context,
        styles: &'a [Option<NodeLayout>],
        vars: &'a [Option<Arc<Vars>>],
        sheets: &'a [Option<Arc<Sheet>>],
        text_cache: &'a RefCell<TextCache>,
        scale: f32,
        fonts: &'a FontCollection,
        font_set: Option<FontSet>,
        inputs: &'a StyleInputs<'a>,
        types: TextTypes,
        out: &'a RefCell<Local>,
        scratch: &'a RefCell<Vec<L::LayoutCache<NodeId>>>,
        window: (f32, f32),
        skips: &'a crate::skip::Skips,
        first: &'a crate::first_line::FirstLines,
    ) -> Adapter<'a> {
        Adapter {
            ctx,
            styles,
            fonts,
            font_set,
            types,
            svg_type: ctx.registry().find(atoms::SVG),
            image_type: ctx.registry().find(atoms::IMAGE),
            language: inputs.language,
            vectors: inputs.vectors,
            images: inputs.images,
            states: inputs.states,
            out,
            inline: RefCell::default(),
            holder: std::cell::Cell::new(None),
            measured: RefCell::default(),
            nested: Default::default(),
            natural_blocks: Default::default(),
            scratch,
            text_cache,
            native: inputs.native.map(|store| crate::native::LayoutHook::new(store, vars, sheets, scale, inputs.now, inputs.focused)),
            window: L::Size { width: window.0, height: window.1 },
            skips,
            first,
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
        // (what a vertical box wraps at when nothing else says)
        cache.set_window(self.window);
        self.nested.set(self.nested.get() + 1);
        let r = f(&mut cache);
        self.nested.set(self.nested.get() - 1);
        cache.keep_measured();
        self.scratch.borrow_mut().push(cache);
        r
    }

    fn computed(&self, node: NodeId) -> Option<&'a ComputedStyle> {
        self.styles.get(node.index()?)?.as_ref().filter(|l| l.id == node).map(|l| &*l.style)
    }

    /// The CSS `icon` of an svg node.
    fn computed_icon(&self, node: NodeId) -> Option<&'a str> {
        self.styles.get(node.index()?)?.as_ref().filter(|l| l.id == node)?.icon().map(|s| &**s)
    }

    fn rect(&self, node: NodeId) -> Option<L::Rect> {
        Some(self.out.borrow().rects.get(node.index()?)?.as_ref()?.rect)
    }

    fn pieces(&self, node: NodeId) -> Pieces<'a> {
        let mut p = pieces(self.ctx, node, self.language, self.types, &|n| self.computed(n).and_then(piece_style));
        if p.placeholder
            && let Some(cs) = self.computed(node)
        {
            let part = crate::placeholder::part_of(&self.first.placeholders, self.ctx, node);
            placeholder_pieces(&mut p, part, &cs.text, !is_kind(self.ctx, node, self.types.textarea));
        }
        p
    }

    /// The text of `node` laid out for a wrap width, with its boxes (and
    /// its `::first-line` and `::first-letter`).
    fn paragraph(&self, node: NodeId, set: &FontSet, p: &Pieces, text: &TextStyle, w: Widths) -> Arc<TextLayout> {
        // (a placeholder is a paragraph in its own style: its `text-align`)
        let text = match p.list.first() {
            Some(piece) if p.placeholder => &piece.style,
            _ => text,
        };
        // (a block in a line that does not wrap, `white-space: nowrap`: as
        // wide as the line all the same)
        let room = |c: NodeId| if w.wrap.is_none() && self.computed(c).is_some_and(block_box) { w.align } else { w.wrap };
        let boxes = boxes_at(&p.inlines, &p.gaps, |c| Some(along_line(self.inline_child(c, room(c), text.font_size).bx, text)));
        match self.first.of(node) {
            Some(parts) => crate::first_line::lay_parts(&mut self.text_cache.borrow_mut(), self.fonts, set, &p.list, &boxes, text, w, parts).layout,
            None => self.text_cache.borrow_mut().layout(self.fonts, set, &p.list, &boxes, text, w),
        }
    }

    /// The text of a text node as it is in its laid-out box: the top of its
    /// content box (from the top of its border box) and the layout. This
    /// also gives the boxes in the text their final layout.
    fn final_text(&self, node: NodeId) -> Option<(f32, Arc<TextLayout>)> {
        // (a span noted as a text with boxes when its children had no
        // style yet may hold only boxes now: then it is a box)
        if !text_leaf(self.ctx, node, self.types, self.styles) {
            return None;
        }
        let (set, cs, r) = (self.font_set?, self.computed(node)?, self.rect(node)?);
        let content = content_box(Rect::new(r.x, r.y, r.width, r.height), &cs.layout);
        let p = self.pieces(node);
        // (a placeholder is aligned in its own style)
        let para = match p.list.first() {
            Some(piece) if p.placeholder => &piece.style,
            _ => &cs.text,
        };
        let w = final_widths(self.ctx, node, self.types, para, line_room(content, &cs.text));
        // (the absolute boxes in it are placed against its padding box, or
        // the block's for the anonymous text of the HTML preset: see
        // `FrameState::out_of_line_origin`)
        let block = self.ctx.node(node).and_then(|n| n.parent).filter(|_| is_kind(self.ctx, node, self.types.anonymous));
        let holder = match block.and_then(|b| Some((self.rect(b)?, self.computed(b)?))) {
            Some((br, bs)) => (br.width - bs.layout.border.left - bs.layout.border.right, br.height - bs.layout.border.top - bs.layout.border.bottom),
            None => (r.width - cs.layout.border.left - cs.layout.border.right, r.height - cs.layout.border.top - cs.layout.border.bottom),
        };
        // (a box in the flow of the lines with a height in percent: of the
        // content box of the block the lines are in, when its height is
        // definite, as CSS has it for a block in an inline or an
        // inline-block; also with white space or an empty span beside it,
        // gap 607)
        let cb = block.unwrap_or(node);
        let base = match cb == node {
            true => self.definite_height(node).then_some(content.height),
            false => self.computed(cb).zip(self.rect(cb)).filter(|_| self.definite_height(cb)).map(|(bs, br)| content_box(Rect::new(br.x, br.y, br.width, br.height), &bs.layout).height),
        };
        // (texts are finished inside others: a box in a text holds a text)
        let outer = self.holder.replace(Some((node, holder, base)));
        let laid = self.paragraph(node, &set, &p, &cs.text, w);
        self.holder.set(outer);
        Some((content.y - r.y, laid))
    }

    /// The padding box that `child`, a box in a text, is placed against,
    /// when that text is being finished (`final_text`).
    fn holder_of(&self, child: NodeId) -> Option<(f32, f32)> {
        self.finishing(child).map(|(size, _)| size)
    }

    /// What the percentages of `child`, an absolute or fixed box in the
    /// text being finished, are of: [`Adapter::holder_of`], or the window
    /// for a fixed box.
    fn out_base(&self, child: NodeId) -> Option<(f32, f32)> {
        let size = self.holder_of(child)?;
        let fixed = self.computed(child).is_some_and(|cs| cs.layout.position == L::Position::Fixed);
        Some(if fixed { (self.window.width, self.window.height) } else { size })
    }

    /// The height that the percentage heights of `child`, a box in the flow
    /// of the text being finished, are of: none while it is not definite,
    /// or for a box out of the flow, or one with no height in percent.
    fn percent_base(&self, child: NodeId) -> Option<f32> {
        let l = &self.computed(child)?.layout;
        if l.position.out_of_flow() || ![l.size.height, l.min_size.height, l.max_size.height].iter().any(|d| d.has_percent()) {
            return None;
        }
        self.finishing(child)?.1
    }

    /// Is the height of `node` definite (CSS): a length, or a percentage of
    /// a definite height (the window's at the root)? An `auto` height comes
    /// from the content.
    fn definite_height(&self, node: NodeId) -> bool {
        let mut at = node;
        for _ in 0..64 {
            let Some(cs) = self.computed(at) else { return false };
            match cs.layout.size.height {
                L::Dimension::Px(_) => return true,
                L::Dimension::Calc(0.0, _) => return true,
                L::Dimension::Percent(_) | L::Dimension::Calc(..) | L::Dimension::Expr(_) => {}
                _ => return false,
            }
            // (an absolute box: of what it is placed against, which this
            // does not follow)
            if cs.layout.position.out_of_flow() {
                return false;
            }
            match self.ctx.node(at).and_then(|n| n.parent) {
                Some(p) => at = p,
                None => return true,
            }
        }
        false
    }

    /// [`Adapter::holder_of`] and the height that the boxes in the flow of
    /// that text take their percentage heights of, when `child` is a box
    /// in the text being finished.
    fn finishing(&self, child: NodeId) -> Option<((f32, f32), Option<f32>)> {
        let (text, size, base) = self.holder.get()?;
        let mut at = self.ctx.node(child)?.parent?;
        // (through spans and boxes with no box of their own: a `<show>`,
        // `display: contents`)
        let through = |at: NodeId| (is_kind(self.ctx, at, self.types.span) && !text_leaf(self.ctx, at, self.types, self.styles)) || self.computed(at).is_some_and(|cs| cs.layout.display == L::Display::Contents);
        while at != text && through(at) {
            at = self.ctx.node(at)?.parent?;
        }
        (at == text).then_some((size, base))
    }

    /// The border box an absolute box in the text being finished gets from
    /// its insets: on an axis with both insets and an `auto` size, the
    /// padding box of what it is placed against less the insets and the
    /// margins. (Else it is as large as its content; a replaced element
    /// is, unless it is `stretch` on that axis, CSS 2 10.3.8.)
    fn fill_of(&self, child: NodeId) -> (Option<f32>, Option<f32>) {
        let (Some((w, h)), Some(cs)) = (self.holder_of(child), self.computed(child)) else { return (None, None) };
        let l = &cs.layout;
        if !l.position.out_of_flow() || l.position == L::Position::Fixed {
            return (None, None);
        }
        let replaced = L::LayoutTree::is_replaced(&self, child);
        let len = inset_len;
        // (margins in percent: of the width, on both axes)
        let margin = |d: L::Dimension| len(d, w).unwrap_or(0.0);
        let axis = |a: L::Dimension, b: L::Dimension, size: L::Dimension, m: (L::Dimension, L::Dimension), of: f32, own: L::AlignSelf| match (len(a, of), len(b, of)) {
            _ if replaced && own == L::AlignSelf::Auto => None,
            (Some(a), Some(b)) if size == L::Dimension::Auto => Some((of - a - b - margin(m.0) - margin(m.1)).max(0.0)),
            _ => None,
        };
        (
            axis(l.inset.left, l.inset.right, l.size.width, (l.margin.left, l.margin.right), w, l.justify_self),
            axis(l.inset.top, l.inset.bottom, l.size.height, (l.margin.top, l.margin.bottom), h, l.align_self),
        )
    }

    /// A child of a text node as a box in the text: laid out on its own, as
    /// wide as it wants but at most `room` (the wrap width). `em` is the
    /// text node's font size. Laid out once per frame unless the room changes.
    fn inline_child(&self, child: NodeId, room: Option<f32>, em: f32) -> InlineChild {
        let cached = self.inline.borrow().get(&child).copied();
        // (an absolute box gets its size from its insets when its text is
        // finished; else it keeps the one it had: it takes no room)
        let out = self.computed(child).is_some_and(|cs| cs.layout.position.out_of_flow());
        if out && self.holder_of(child).is_none()
            && let Some(c) = cached
        {
            return c;
        }
        let mut fill = self.fill_of(child);
        // an absolute box with a size, a min or a max size in percent (or
        // a calc(), min(), max() or clamp() with one): of the box it is
        // placed against, as when it is no piece of a line (CSS: its
        // containing block); not of nothing, which gives a picture its own
        // size and `max(100%, 44px)` no size (gap 619)
        if out
            && let Some((w, h)) = self.out_base(child)
            && let Some(cs) = self.computed(child)
        {
            let l = &cs.layout;
            let pct = |d: [L::Dimension; 3]| d.iter().any(|d| d.has_percent());
            let tree = self;
            let parent = L::Size { width: Some(w), height: Some(h) };
            let avail = L::Size { width: L::AvailableSpace::Definite(w), height: L::AvailableSpace::Definite(h) };
            if fill.0.is_none() && pct([l.size.width, l.min_size.width, l.max_size.width]) {
                fill.0 = Some(self.side(|cache| L::measure_node_known(&tree, child, L::Size { width: None, height: fill.1 }, parent, avail, cache)).width);
            }
            if fill.1.is_none() && pct([l.size.height, l.min_size.height, l.max_size.height]) {
                fill.1 = Some(self.side(|cache| L::measure_node_known(&tree, child, L::Size { width: fill.0, height: None }, parent, avail, cache)).height);
            }
        }
        // a box with a width in percent (or a calc with one): of the room
        // of the line, the width of the block it is in (CSS: its
        // containing block), not of nothing
        if fill.0.is_none()
            && let Some(r) = room
            && self.computed(child).is_some_and(|cs| !cs.layout.position.out_of_flow() && cs.layout.size.width.has_percent())
        {
            let tree = self;
            let known = L::Size { width: None, height: None };
            let avail = L::Size { width: L::AvailableSpace::Definite(r), height: L::AvailableSpace::MaxContent };
            fill.0 = Some(self.side(|cache| L::measure_node_known(&tree, child, known, L::Size { width: Some(r), height: None }, avail, cache)).width);
        }
        let base = self.percent_base(child);
        let c = cached.filter(|c| c.fill == fill && c.base == base).unwrap_or_else(|| self.lay_inline(child, None, None, em, fill, base));
        let margins = c.across;
        // (an absolute box takes no room in the line: it is as wide as it wants)
        let room = room.filter(|_| !self.computed(child).is_some_and(|cs| cs.layout.position.out_of_flow()));
        // (fractions of a pixel count: a box as wide as the room fits; a
        // flex or grid box with an auto width is as wide as the line, but
        // a button is as wide as its content, as in a block: HTML gives it
        // the fit-content width; gap 591)
        let wide = !self.natural_blocks.get() && self.computed(child).is_some_and(|cs| block_box(cs) && cs.layout.size.width == L::Dimension::Auto && !cs.layout.fit_in_block);
        let limit = room.map(|r| (r - margins).max(0.0)).filter(|&r| wide || c.natural > r + 0.01);
        if c.limit == limit { c } else { self.lay_inline(child, limit, Some(c.natural), em, fill, base) }
    }

    fn lay_inline(&self, child: NodeId, limit: Option<f32>, natural: Option<f32>, em: f32, fill: (Option<f32>, Option<f32>), base: Option<f32>) -> InlineChild {
        // (the box itself is laid out as it is: its own blocks are as wide
        // as its lines)
        let natural_blocks = self.natural_blocks.replace(false);
        let c = self.lay_inline_now(child, limit, natural, em, fill, base);
        self.natural_blocks.set(natural_blocks);
        c
    }

    fn lay_inline_now(&self, child: NodeId, limit: Option<f32>, natural: Option<f32>, em: f32, fill: (Option<f32>, Option<f32>), base: Option<f32>) -> InlineChild {
        let width = limit.map_or(L::AvailableSpace::MaxContent, L::AvailableSpace::Definite);
        // (a height in percent is of `base`, the definite height of the
        // block the lines are in; without one it acts as `auto`)
        let height = base.map_or(L::AvailableSpace::MaxContent, L::AvailableSpace::Definite);
        let mut tree = self;
        if fill.0.is_some() || fill.1.is_some() {
            // an absolute box stretched by its insets, or a box with a
            // width in percent: that size, the other from its content
            // (an absolute box's percentages are of what it is placed against)
            let out = self.computed(child).is_some_and(|cs| cs.layout.position.out_of_flow());
            let parent = self.out_base(child).filter(|_| out).map_or(L::Size { width: None, height: base }, |(w, h)| L::Size { width: Some(w), height: Some(h) });
            let room = L::Size { width, height };
            let w = fill.0.unwrap_or_else(|| self.side(|cache| L::measure_node_known(&tree, child, L::Size { width: None, height: fill.1 }, parent, room, cache)).width);
            let h = fill.1.unwrap_or_else(|| self.side(|cache| L::measure_node_known(&tree, child, L::Size { width: Some(w), height: None }, parent, room, cache)).height);
            self.side(|cache| L::compute_layout_sized(&mut tree, child, L::Size { width: w, height: h }, parent, self.window, cache));
        } else {
            // (a fixed box in it: placed against the window)
            self.side(|cache| L::compute_layout_in_window(&mut tree, child, L::Size { width, height }, self.window, cache));
        }
        let r = self.rect(child).unwrap_or_default();
        let (m, align) = match self.computed(child) {
            Some(cs) if cs.layout.display != L::Display::None => (cs.layout.margin, cs.vertical_align),
            _ => (L::Edges::all(L::Dimension::Auto), VerticalAlign::Baseline),
        };
        let (w, h) = (r.width + px(m.left) + px(m.right), r.height + px(m.top) + px(m.bottom));
        // (an item of a flex row: its align-items, not vertical-align)
        let item = self.ctx.node(child).and_then(|n| n.parent).and_then(|p| self.computed(p)).and_then(item_align);
        let align = match align {
            _ if item.is_some() => item.unwrap_or(InlineAlign::Top),
            // (a block on a line of its own: no line of text, no strut)
            _ if self.computed(child).is_some_and(block_box) => InlineAlign::Top,
            VerticalAlign::Top => InlineAlign::Top,
            VerticalAlign::Bottom => InlineAlign::Bottom,
            // CSS: the middle of the box is half an x-height above the baseline
            VerticalAlign::Middle => InlineAlign::Baseline(h * 0.5 + em * 0.27),
            // the top or the bottom of the letters (from the font size)
            VerticalAlign::TextTop => InlineAlign::Baseline(em * 0.9),
            VerticalAlign::TextBottom => InlineAlign::Baseline(h - em * 0.25),
            // the first text line in the box, else the bottom of the box;
            // sub, super and lengths move it from there. (An inline-block:
            // its last line, or the bottom when it clips, as in CSS.)
            raised => {
                let last = self.computed(child).is_some_and(|cs| cs.inline_box && cs.layout.display == L::Display::Block);
                let clips = last && self.computed(child).is_some_and(|cs| cs.paint.clip);
                let b = if clips { None } else { self.baseline_of(child, last) };
                InlineAlign::Baseline(b.map_or(h, |b| px(m.top) + b) + raised.raise(em, em * 1.25))
            }
        };
        // (an absolute or fixed box takes no room: the line only says
        // where it would be, its static position)
        let out = self.computed(child).is_some_and(|cs| cs.layout.position.out_of_flow());
        // (a box in the flow of a line is an atomic inline: a line may
        // break before and after it, also with no space there (gap 602);
        // the items of a flex row keep the breaks they had)
        let kind = if item.is_some() { InlineKind::Lead } else { InlineKind::Atomic };
        let bx = if out {
            InlineBox { offset: 0, width: 0.0, height: 0.0, align: InlineAlign::Top, kind: InlineKind::Lead }
        } else {
            InlineBox { offset: 0, width: w, height: h, align, kind }
        };
        let c = InlineChild { bx, margin: (px(m.left), px(m.top)), across: px(m.left) + px(m.right), natural: natural.unwrap_or(r.width), limit, fill, base };
        self.inline.borrow_mut().insert(child, c);
        c
    }

    /// What a box in the text adds to the min-content width of its text:
    /// its width, but for a picture with a percentage width or max-width
    /// only its margins, border and padding (CSS Sizing 3, compressible
    /// replaced elements: the percentage is of 0).
    fn inline_min(&self, child: NodeId, em: f32) -> f32 {
        let c = self.inline_child(child, None, em);
        match self.computed(child) {
            Some(cs) if (cs.layout.size.width.has_percent() || cs.layout.max_size.width.has_percent()) && L::LayoutTree::is_compressible(&self, child) => {
                let l = &cs.layout;
                let min = match l.min_size.width {
                    L::Dimension::Px(v) => v,
                    _ => 0.0,
                };
                c.across + (px(l.padding.left) + px(l.padding.right) + l.border.left + l.border.right).max(min)
            }
            _ => c.bx.width,
        }
    }

    /// The baseline of the first text line inside a laid-out node, or of
    /// the last (`last`), from the top of its border box.
    fn baseline_of(&self, node: NodeId, last: bool) -> Option<f32> {
        let s = &self.computed(node)?.layout;
        if s.display == L::Display::None || s.position.out_of_flow() {
            return None;
        }
        if text_leaf(self.ctx, node, self.types, self.styles) {
            let (mut top, text) = self.final_text(node)?;
            // (the text of a flex or grid box is an anonymous item: placed
            // by `align-items` in the box, as `place` draws it; an
            // inline-flex chip that centres its words, gap 360)
            if let Some(cs) = self.computed(node).filter(|cs| cs.items && !cs.text.vertical())
                && let Some(r) = self.rect(node)
            {
                let content = content_box(Rect::new(r.x, r.y, r.width, r.height), &cs.layout);
                top += anonymous_item(content, &text, &cs.layout).y - content.y;
            }
            // (an empty text has no line: CSS gives it no baseline; but an
            // empty field has the baseline of its line, as if it held text)
            let field = || self.ctx.node(node).is_some_and(|n| self.ctx.registry().find(atoms::INPUT).is_some_and(|input| self.ctx.registry().is_a(n.ty, input)));
            if text.text_len == 0 && text.inlines.is_empty() && let Some(line) = text.lines.first().filter(|_| field()) {
                return Some(top + line.baseline);
            }
            if text.text_len == 0 && text.inlines.is_empty() {
                return None;
            }
            // (nor has a text whose boxes are all out of the flow: CSS
            // makes no line box for them)
            if text.text_len == 0 && self.pieces(node).inlines.iter().all(|&(_, c)| c == NodeId::NULL || self.computed(c).is_none_or(|cs| cs.layout.position.out_of_flow() || cs.layout.display == L::Display::None)) {
                return None;
            }
            let line = if last { text.lines.last() } else { text.lines.first() };
            return Some(top + line?.baseline);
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
        // the top of `c` in `node`: through the nodes without a box between
        // them (a box with `display: contents` has the rect around its
        // children, and theirs count from its corner: the anonymous text
        // of a flex container, gap 272)
        let top = |c: NodeId| {
            let mut y = self.rect(c)?.y;
            let mut up = self.ctx.node(c)?.parent;
            while let Some(p) = up.filter(|&p| p != node) {
                y += self.rect(p).map_or(0.0, |r| r.y);
                up = self.ctx.node(p)?.parent;
            }
            Some(y)
        };
        let at = |&c: &NodeId| {
            let b = self.baseline_of(c, last)?;
            Some(top(c)? + b)
        };
        // (through the nodes without a box, a `<show>`, a `<repeat>`,
        // `display: contents`: their children are the items; one that
        // shows nothing is no item and gives no baseline)
        let mut kids = Vec::new();
        let mut todo: Vec<NodeId> = self.ctx.node(node)?.children.iter().rev().copied().collect();
        while let Some(c) = todo.pop() {
            match self.computed(c) {
                Some(cs) if no_box(cs) => todo.extend(self.ctx.node(c).map_or(&[][..], |n| &n.children).iter().rev()),
                _ => kids.push(c),
            }
        }
        let kids = &kids;
        // CSS: a flex or grid container set by the page has the baseline of
        // its first item (of an item aligned to the baseline, if one is),
        // and an item without a baseline has one at its bottom edge (an
        // icon before the words of an inline-flex span: the span's bottom
        // sits on the line's baseline)
        let cs = self.computed(node)?;
        if cs.items && matches!(s.display, L::Display::Flex | L::Display::Grid) {
            let item = |c: &&NodeId| self.computed(**c).is_some_and(|c| c.layout.display != L::Display::None && !c.layout.position.out_of_flow()) && !L::LayoutTree::no_box(&self, **c);
            let on_baseline = |c: &&NodeId| item(c) && self.computed(**c).is_some_and(|c| c.layout.align_self == L::AlignSelf::Baseline || (matches!(c.layout.align_self, L::AlignSelf::Auto | L::AlignSelf::LastBaseline) && s.align_items == L::AlignItems::Baseline));
            let first = if last { kids.iter().rev().find(on_baseline).or_else(|| kids.iter().rev().find(item)) } else { kids.iter().find(on_baseline).or_else(|| kids.iter().find(item)) };
            if let Some(&c) = first {
                let r = self.rect(c)?;
                return Some(top(c)? + self.baseline_of(c, last).unwrap_or(r.height));
            }
        }
        let found = if last { kids.iter().rev().find_map(at) } else { kids.iter().find_map(at) };
        // a checkbox or a radio without text sits on the line with the
        // bottom of its border box, as in Chromium (not with its bottom
        // margin edge: Chromium's radio has no bottom margin, its checkbox
        // 3px, and both sit on the same line)
        found.or_else(|| {
            let reg = self.ctx.registry();
            let ty = self.ctx.node(node)?.ty;
            [atoms::CHECKBOX, atoms::RADIO].iter().any(|&c| reg.find(c).is_some_and(|c| reg.is_a(ty, c))).then(|| self.rect(node).map(|r| r.height)).flatten()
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
        let same_room = self.out.borrow_mut().placer_sizes.insert(node, (content.width, content.height)) == Some((content.width, content.height)) && !self.out.borrow().window_moved;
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
                self.side(|cache| L::compute_layout_sized(&mut tree, child, L::Size { width: rc.width, height: rc.height }, parent, self.window, cache));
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

    fn child_changed(&self, child: NodeId) -> bool {
        let out = self.out.borrow();
        out.dirty.contains(&child) || out.hidden.contains(&child) || child.index().is_none_or(|i| out.rects.get(i).copied().flatten().is_none())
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
    /// `decoding`: the image cache has the picture but dropped its pixels
    /// (only a tiny preview is left); it decodes it again by itself.
    Missing { src: String, svg: bool, placeholder: Option<Graphic>, decoding: bool },
}

/// True when `node` is a replaced element for the layout
/// ([`L::LayoutTree::is_replaced`]): an image, an svg, or a canvas with a
/// natural size (an HTML canvas: its `width` and `height`). A canvas of
/// renderfi markup has none: it is a box the app draws in, and an `auto`
/// size fills its block or its insets as any box's does.
fn replaced(ctx: &Context, node: NodeId) -> bool {
    let reg = ctx.registry();
    is_kind(ctx, node, reg.find(atoms::SVG)) || is_kind(ctx, node, reg.find(atoms::IMAGE)) || (is_kind(ctx, node, reg.find(atoms::CANVAS)) && ratio_hints(ctx, node).is_some())
}

/// The `width` and `height` attributes of an HTML img, video or canvas
/// (`width-hint`, `height-hint`: see `Ui::size_hint`) when both are
/// numbers above 0: its aspect ratio before (or without) a picture.
pub(crate) fn ratio_hints(ctx: &Context, node: NodeId) -> Option<(f32, f32)> {
    let n = ctx.node(node)?;
    let num = |name: &str| n.get_set(ctx.lookup_atom(name)?)?.as_str()?.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    Some((num("width-hint")?, num("height-hint")?))
}

/// The graphic of an `svg` or `image` node (None for other nodes; Err for a bad `src`).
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
/// `before`: the graphic the node showed in its last layout (see
/// [`shown_before`]). An `image` node whose new `src` is still on its way
/// keeps it (as browsers do): no frame shows the box without a picture
/// between the old picture and the new one. `standing`: the pictures that
/// are only a tiny preview now (dropped by the image cache); a node that
/// shows another picture keeps that one until such a picture is decoded
/// again, as a browser shows the old picture until the new one is
/// decoded. A node that shows nothing yet shows the preview.
#[allow(clippy::too_many_arguments)]
fn image_of(ctx: &Context, node: NodeId, icon: Option<&str>, svg_type: Option<TypeId>, vectors: &VectorStore, images: &HashMap<String, Arc<rf_render::Image>>, standing: Option<&std::collections::HashSet<String>>, before: Option<&Graphic>) -> Option<Result<Graphic, NoImage>> {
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
        // an SVG file shows as a picture too (`<img src="logo.svg">`), drawn
        // as vectors: crisp at every scale
        match images.get(src) {
            // (only its preview, and the node shows another picture: that stays)
            Some(p) if before.is_some() && standing.is_some_and(|s| !s.is_empty() && s.contains(src)) && !matches!(before, Some(Graphic::Pixels(b)) if b.id() == p.id()) => {
                return Some(Err(NoImage::Missing { src: src.to_string(), svg: false, placeholder: before.cloned(), decoding: true }));
            }
            Some(p) => return Some(Ok(Graphic::Pixels(p.clone()))),
            None => match vectors.named(src) {
                Some(v) => return Some(Ok(Graphic::Vector(v))),
                None => src,
            },
        }
    } else {
        return None;
    };
    // (an empty `src` has no picture: nothing to wait for)
    let held = if svg || found.is_empty() { None } else { before.cloned() };
    let placeholder = held.or_else(|| {
        get(atoms::PLACEHOLDER).and_then(|name| match svg {
            true => vectors.get(name).ok().map(Graphic::Vector),
            false => images.get(name).cloned().map(Graphic::Pixels),
        })
    });
    let svg = svg || crate::assets::is_svg_src(found);
    Some(Err(NoImage::Missing { src: found.to_string(), svg, placeholder, decoding: false }))
}

/// Note that `node` asked for the picture `name`, which is not there
/// (`FrameState::waiting`).
fn wait_for(waiting: &mut FastMap<String, FastSet<NodeId>>, ctx: &Context, node: NodeId, name: &str) {
    let set = match waiting.get_mut(name) {
        Some(s) => s,
        None => waiting.entry(name.to_string()).or_default(),
    };
    // (a name that never comes: the nodes that left do not pile up)
    if set.insert(node) && set.len() >= 64 && set.len().is_power_of_two() {
        set.retain(|n| ctx.node(*n).is_some());
    }
}

/// The graphic `layout` (the node's last layout) showed, unless the node
/// is `:broken`: a new `src` that failed shows no picture (as in Chromium).
fn shown_before<'l>(layout: Option<&'l NodeLayout>, states: &HashMap<NodeId, u32>) -> Option<&'l Graphic> {
    let l = layout?;
    if states.get(&l.id).is_some_and(|s| s & rf_markup::state::BROKEN != 0) {
        return None;
    }
    l.image()
}

/// A text width in the unit of browsers' layout, 1/64 px, rounded up
/// (Chromium's `LayoutUnit::FromFloatCeil`): fractions stay, laid out
/// again at this width the text keeps its lines, and sums of such widths
/// are exact in `f32`, so a box placed after them does not move by a
/// last bit when a text changes.
fn layout_unit(w: f32) -> f32 {
    (w * 64.0).ceil() / 64.0
}

/// A text height in 1/64 px, rounded down as Chromium does for the height
/// of lines (a hair of float error above a step stays on it).
fn layout_unit_floor(h: f32) -> f32 {
    (h * 64.0 + 0.01).floor() / 64.0
}

impl Adapter<'_> {
    /// Has `node` no children, or only nodes without a box that hold
    /// none, nodes not shown and empty pieces of text (an empty
    /// `<repeat>`, a false `<show>` of a web page, an empty value)?
    fn no_children(&self, node: NodeId) -> bool {
        let empty_piece = |c: NodeId| (is_kind(self.ctx, c, self.types.span) || is_kind(self.ctx, c, self.types.text)) && self.ctx.node(c).is_some_and(|k| k.children.is_empty() && k.get_set(atoms::TEXT).and_then(Value::as_str).is_none_or(str::is_empty));
        let gone = |c: NodeId| empty_piece(c) || self.computed(c).is_none_or(|cs| cs.layout.display == L::Display::None || (no_box(cs) && self.no_children(c)));
        self.ctx.node(node).is_some_and(|n| n.children.iter().all(|&c| self.types.anonymous.is_some() && gone(c)))
    }

    /// `measure` for a text node.
    fn measure_text(&self, node: NodeId, known: L::Size<Option<f32>>, available: L::Size<L::AvailableSpace>, set: FontSet, ts: &TextStyle) -> Option<L::Size<f32>> {
        let p = self.pieces(node);
        // an empty span makes no line (CSS: a line with nothing in it and
        // no inline box with padding, a border or a margin is not made):
        // it has no height. (An inline one with room at its sides has one.)
        // (so is an empty element of the HTML preset that is a text node,
        // like an `a` or a `p` with nothing in it: no line, as in CSS)
        let web_text = self.types.anonymous.is_some() && !is_kind(self.ctx, node, self.types.input) && self.ctx.node(node).is_some_and(|n| Some(n.ty) != self.types.text);
        if (is_kind(self.ctx, node, self.types.span) || web_text)
            && ((self.no_children(node) && p.inlines.is_empty() && p.list.iter().all(|p| p.text.is_empty())) || (self.types.anonymous.is_some() && blank_pieces(&p)))
            && self.computed(node).is_some_and(|cs| {
                let l = &cs.layout;
                atomic(cs) || px(l.margin.left) + px(l.margin.right) + px(l.padding.left) + px(l.padding.right) + l.border.left + l.border.right == 0.0
            })
        {
            return Some(L::Size { width: known.width.unwrap_or(0.0), height: known.height.unwrap_or(0.0) });
        }
        // `field-sizing: content`: the field is as large as its text (or its
        // placeholder), with room for the caret; an input keeps one line
        if ts.bits & TextStyle::FIELD_CONTENT != 0 && is_kind(self.ctx, node, self.types.input) {
            let one_line = !is_kind(self.ctx, node, self.types.textarea);
            let max = if one_line { None } else { known.width.or(match available.width {
                L::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            }) };
            let tl = self.paragraph(node, &set, &p, ts, Widths::wrap(max.map(|w| (w - 1.0).max(1.0))));
            let (w, h) = ((tl.width + 1.0).ceil(), tl.height.ceil());
            return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
        }
        if is_kind(self.ctx, node, self.types.input) {
            // an input does not grow with its text either (it scrolls), as
            // in CSS: 10 em wide whatever is typed, one line high. Else a
            // field in a row grows and shrinks while one types in it.
            let h = self.paragraph(node, &set, &p, ts, Widths::wrap(None)).height;
            return Some(L::Size { width: known.width.unwrap_or((ts.font_size * 10.0).ceil()), height: known.height.unwrap_or(h.ceil()) });
        }
        let one_line = self.types.one_line(self.ctx, node) || ts.nowrap;
        // (a text that holds only boxes, no letters: as high as its boxes,
        // as a block of them is. On a web page (the HTML preset) lines of
        // letters keep the fractions of their line height, in 1/64 px, as
        // in Chromium: 0.86 x 48 px is 41.27, not 42; elsewhere a text is
        // whole pixels high)
        let boxes_only = p.inlines.iter().any(|&(_, c)| c != NodeId::NULL) && p.list.iter().all(|p| p.text.bytes().all(|b| b == b'\n'));
        let web = self.types.anonymous.is_some();
        let height = |h: f32| if boxes_only { h } else if web { layout_unit_floor(h) } else { h.ceil() };
        // `size-text`: lines the node is at least as wide as (a select's
        // options, see `size_text_width`)
        let floor = self.size_text_width(node, &set, &p, ts);
        let max_width = match (known.width, available.width) {
            _ if one_line => None,
            // (the wrap width of the drawn text, see `final_widths`: the box
            // gets the height of the lines it shows)
            (Some(w), _) => Some(w),
            (None, L::AvailableSpace::Definite(w)) => Some(w),
            (None, L::AvailableSpace::MaxContent) => None,
            (None, L::AvailableSpace::MinContent) => {
                // min-content: the widest word or box; with
                // `overflow-wrap: anywhere` or `word-break: break-all` the
                // widest piece between two cuts
                let anywhere = ts.bits & TextStyle::BREAK_ALL != 0 || (ts.bits & TextStyle::CUT_WORDS != 0 && ts.rare != 0 && ts.rare().text4 & rf_core::style::TextRare::WRAP_ANYWHERE != 0);
                let mut words = match anywhere {
                    true => self.paragraph(node, &set, &p, ts, Widths::wrap(Some(1.0))).width,
                    false => self.text_cache.borrow_mut().widest_word(self.fonts, &set, &p.list, ts),
                };
                // (a word of the first line may be wider in its style)
                if let Some(parts) = self.first.of(node) {
                    let all = crate::first_line::all_styled(&p.list, parts);
                    words = words.max(self.text_cache.borrow_mut().widest_word(self.fonts, &set, &all, ts));
                }
                let w = p.inlines.iter().filter(|&&(_, c)| c != NodeId::NULL).map(|&(_, c)| self.inline_min(c, ts.font_size)).fold(words.max(floor), f32::max);
                let h = self.paragraph(node, &set, &p, ts, Widths::wrap(Some(w.max(1.0)))).height;
                return Some(L::Size { width: known.width.unwrap_or(layout_unit(w)), height: known.height.unwrap_or(height(h)) });
            }
        };
        // (a block in a line of a text measured for its own width is as
        // wide as its content: the text is not as wide as the room)
        let natural_blocks = self.natural_blocks.replace(known.width.is_none());
        let tl = self.paragraph(node, &set, &p, ts, Widths::wrap(max_width));
        self.natural_blocks.set(natural_blocks);
        // the width keeps its fractions, as in browsers (a tab of 59.47 px
        // is not 60; see `layout_unit`)
        let h = height(tl.height);
        let w = layout_unit(tl.width.max(floor));
        Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) })
    }

    /// The width of the widest line of the node's `size-text` (0 without
    /// one), each line laid out alone in the node's style (with its
    /// `text-transform`). A select's text part has its options there: as
    /// in Chromium, a select's intrinsic width is that of its widest
    /// option's text (plus the select's padding and border), whichever
    /// option is chosen (HTML: "the select element's intrinsic size
    /// depends on the widest option label"). Laid out lines are cached.
    fn size_text_width(&self, node: NodeId, set: &FontSet, p: &Pieces, ts: &TextStyle) -> f32 {
        let Some(Value::String(lines)) = self.ctx.get_set(node, atoms::SIZE_TEXT) else { return 0.0 };
        let style = p.list.first().map_or(*ts, |x| x.style);
        let transform = style.bits & TextStyle::TRANSFORM;
        let mut cache = self.text_cache.borrow_mut();
        let mut widest = 0.0f32;
        for line in lines.split('\n').filter(|l| !l.trim().is_empty()) {
            let text = if transform != 0 { transform_text(Cow::Borrowed(line), transform) } else { Cow::Borrowed(line) };
            let list = [Piece { text, style, node }];
            widest = widest.max(cache.layout(self.fonts, set, &list, &[], ts, Widths::wrap(None)).width);
        }
        widest
    }
}

impl L::LayoutTree for &Adapter<'_> {
    type NodeId = NodeId;

    fn child_count(&self, node: NodeId) -> usize {
        // text nodes are leaves: their span children are part of the text
        // (and a node whose content is skipped has nothing inside)
        if text_leaf(self.ctx, node, self.types, self.styles) || self.skips.skipped(node) {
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
    /// Text, an image or svg, a native widget, or an HTML canvas (its
    /// `width` and `height` are its natural size): `measure` can have
    /// something to say. A plain box never has.
    fn has_content(&self, node: NodeId) -> bool {
        text_leaf(self.ctx, node, self.types, self.styles)
            || is_kind(self.ctx, node, self.svg_type)
            || self.native.as_ref().is_some_and(|n| n.store.borrow().has(node))
            || is_kind(self.ctx, node, self.image_type)
            || self.skips.skipped(node)
            || (is_kind(self.ctx, node, self.ctx.registry().find(atoms::CANVAS)) && ratio_hints(self.ctx, node).is_some())
    }

    fn left_out(&self, node: NodeId) -> bool {
        self.skips.skipped(node)
    }

    /// On a web page an anonymous piece of text with nothing in it, or
    /// only spaces that collapse (a bound value that is "", gap 321): no
    /// flex or grid item, no line.
    fn no_box(&self, node: NodeId) -> bool {
        if self.types.anonymous.is_none() {
            return false;
        }
        let Some(n) = self.ctx.node(node) else { return false };
        if !n.children.is_empty() || !(Some(n.ty) == self.types.anonymous || Some(n.ty) == self.types.anonymous_span) {
            return false;
        }
        let blank = match n.get_set(atoms::TEXT) {
            Some(Value::String(t)) => t.bytes().all(|b| b == b' ' || b == b'\t' || b == b'\n'),
            None => true,
            _ => false,
        };
        blank && self.computed(node).is_some_and(|cs| cs.text.bits & (TextStyle::PRE_SPACES | TextStyle::BREAK_SPACES) == 0 && (cs.text.rare == 0 || cs.text.rare().text4 & rf_core::style::TextRare::KEEP_BREAKS == 0))
    }

    /// Images, svg pictures and HTML canvases (CSS replaced elements;
    /// see [`replaced`]).
    fn is_replaced(&self, node: NodeId) -> bool {
        replaced(self.ctx, node)
    }

    /// The replaced elements, every canvas, and the form controls that
    /// are compressible as they are (CSS Sizing 3, 5.2.2): text fields,
    /// textareas and selects. With a percentage width they add nothing to the
    /// min-content width of their box, as in Chromium (a `width: 100%`
    /// select in a `1fr` grid cell).
    fn is_compressible(&self, node: NodeId) -> bool {
        replaced(self.ctx, node) || [self.ctx.registry().find(atoms::CANVAS), self.types.input, self.types.select].into_iter().any(|t| is_kind(self.ctx, node, t))
    }

    /// The matrix the node is drawn with (as `space3d::transform_box`):
    /// the layout counts the node where it is drawn in the scroll size
    /// of a scroll container (gap 531). Not the matrix a widget that
    /// places its children gives them.
    fn transform(&self, node: NodeId, rect: L::Rect) -> Option<[f32; 16]> {
        let cs = self.computed(node)?;
        let t = cs.paint.transform.as_deref().filter(|t| t.moves())?;
        let r = if t.content_box { content_box(Rect::new(rect.x, rect.y, rect.width, rect.height), &cs.layout) } else { Rect::new(rect.x, rect.y, rect.width, rect.height) };
        Some(t.matrix3d([r.x, r.y, r.width, r.height]))
    }

    /// Start-aligned plain text with nothing rare in it: wrapped at the
    /// width of its longest line it keeps its lines (the text cache even
    /// gives back the layout made without a wrap width).
    fn keeps_height_at_max_width(&self, node: NodeId) -> bool {
        if !text_leaf(self.ctx, node, self.types, self.styles) || is_kind(self.ctx, node, self.types.textarea) || is_kind(self.ctx, node, self.types.input) {
            return false;
        }
        let Some(cs) = self.computed(node) else { return false };
        let ts = &cs.text;
        let rules = ts.bits & (TextStyle::BREAK_ALL | TextStyle::KEEP_ALL | TextStyle::CUT_WORDS | TextStyle::BREAK_SPACES | TextStyle::INDENT_PERCENT);
        !needs_width(ts) && ts.rare == 0 && rules == 0 && self.ctx.node(node).is_some_and(|n| n.children.is_empty())
    }

    fn measure(&self, node: NodeId, known: L::Size<Option<f32>>, available: L::Size<L::AvailableSpace>) -> Option<L::Size<f32>> {
        // a node whose content is skipped: the size that content counts as
        if let Some((w, h)) = self.skips.content_size(node, self.style(node)) {
            return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
        }
        let before = shown_before(node.index().and_then(|i| self.styles.get(i)).and_then(Option::as_ref).filter(|l| l.id == node), self.states);
        if let Some(Ok(img) | Err(NoImage::Missing { placeholder: Some(img), .. })) = image_of(self.ctx, node, self.computed_icon(node), self.svg_type, self.vectors, self.images, None, before) {
            let room = match available.width {
                L::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            };
            let (w, h) = img.size_in(known.width, known.height, room);
            return Some(L::Size { width: w, height: h });
        }
        // a picture that is not there (yet), or a canvas: the ratio of its
        // `width` and `height` attributes (HTML preset), as the web has it
        if self.is_replaced(node)
            && let Some((w, h)) = ratio_hints(self.ctx, node)
        {
            let size = match (known.width, known.height) {
                (Some(kw), None) => (kw, kw * h / w),
                (None, Some(kh)) => (kh * w / h, kh),
                (kw, kh) => (kw.unwrap_or(w), kh.unwrap_or(h)),
            };
            return Some(L::Size { width: size.0, height: size.1 });
        }
        // native widgets (native.rs) measure themselves; results are cached
        if let Some(n) = &self.native
            && let Some(size) = n.measure(self.ctx, node, self.computed(node), self.text_env(), *self, known, available)
        {
            return Some(size);
        }
        if !text_leaf(self.ctx, node, self.types, self.styles) {
            return None;
        }
        let set = self.font_set?;
        let ts = &self.computed(node)?.text;
        // a textarea does not grow with its text (it scrolls): `cols`
        // characters by `rows` lines (HTML's attributes; 10 em by 3 lines
        // without them); with `field-sizing: content` it is as tall as its lines
        if is_kind(self.ctx, node, self.types.textarea) && ts.bits & TextStyle::FIELD_CONTENT == 0 {
            let int = |p| match self.ctx.get_set(node, p) {
                Some(&Value::Int(n)) if n > 0 => Some(n.min(10_000) as f32),
                _ => None,
            };
            let w = match int(atoms::COLS) {
                // as Chromium: the font's character width in whole pixels,
                // and the room of a classic scroll bar (15 px, thin 10 px)
                Some(cols) => {
                    let ch = (font_units(self.fonts, &set, ts).ch * ts.font_size).round();
                    let bar = match (self.style(node).overflow, self.computed(node).map(|c| c.scroll.bar_width)) {
                        (L::Overflow::Scroll, Some(style::BarWidth::Thin)) => 10.0,
                        (L::Overflow::Scroll, Some(style::BarWidth::Auto)) => 15.0,
                        _ => 0.0,
                    };
                    cols * ch + bar
                }
                None => (ts.font_size * 10.0).ceil(),
            };
            let h = match int(atoms::ROWS) {
                // (the height of a line as rf-text lays it out: with
                // `line-height: normal` the font's)
                Some(rows) => {
                    let a = content_area(self.fonts, &set, ts);
                    rows * (a.asc + a.desc + 2.0 * a.lead)
                }
                None => (ts.line_px() * 3.0).ceil(),
            };
            return Some(L::Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) });
        }
        // a plain text (no spans, no boxes inside): asked before in this layout?
        let plain = self.ctx.node(node).is_some_and(|n| n.children.is_empty());
        let bits = |v: Option<f32>| v.map_or(u32::MAX, f32::to_bits);
        let avail = match available.width {
            L::AvailableSpace::Definite(w) => w.to_bits(),
            L::AvailableSpace::MinContent => u32::MAX,
            L::AvailableSpace::MaxContent => u32::MAX - 1,
        };
        let key = (node, bits(known.width), bits(known.height), avail);
        if plain && let Some(&size) = self.measured.borrow().get(&key) {
            return Some(size);
        }
        let size = self.measure_text(node, known, available, set, ts);
        if plain && let Some(size) = size {
            self.measured.borrow_mut().insert(key, size);
        }
        size
    }

    /// The baseline of the first text line of a text node (or the one a
    /// native widget names), for `align-items: baseline`.
    fn baseline(&self, node: NodeId, size: L::Size<f32>) -> Option<f32> {
        if let Some(n) = &self.native
            && let Some(b) = n.store.borrow().baseline(node)
        {
            return Some(b);
        }
        if !text_leaf(self.ctx, node, self.types, self.styles) || is_kind(self.ctx, node, self.types.textarea) {
            return None;
        }
        let set = self.font_set?;
        let ts = &self.computed(node)?.text;
        let p = self.pieces(node);
        let one_line = self.types.one_line(self.ctx, node) || ts.nowrap;
        let tl = self.paragraph(node, &set, &p, ts, Widths::wrap((!one_line).then_some(size.width)));
        // (an empty text has no line: CSS gives it no baseline, and the
        // layout takes the bottom of its box, as `baseline_of` does; nor
        // has one of only spaces on a web page, gap 291)
        if (tl.text_len == 0 && tl.inlines.is_empty()) || (self.types.anonymous.is_some() && blank_pieces(&p)) {
            return None;
        }
        Some(tl.lines.first()?.baseline)
    }
    /// The lines of a text node as it is drawn (`final_text`), so a box
    /// with columns can break it between two lines.
    fn line_bottoms(&self, node: NodeId, width: f32) -> Option<Vec<f32>> {
        if !text_leaf(self.ctx, node, self.types, self.styles) || is_kind(self.ctx, node, self.types.textarea) {
            return None;
        }
        let (set, ts) = (self.font_set?, &self.computed(node)?.text);
        // (vertical text is not broken across columns)
        if ts.vertical() {
            return None;
        }
        let w = final_widths(self.ctx, node, self.types, ts, width);
        w.wrap?;
        let tl = self.paragraph(node, &set, &self.pieces(node), ts, w);
        Some(tl.lines.iter().map(|l| l.top + l.height).collect())
    }
    fn set_fragments(&mut self, node: NodeId, fragments: &[L::Fragment]) {
        let mut out = self.out.borrow_mut();
        let same = match out.frags.get(&node) {
            Some(old) => **old == *fragments,
            None => fragments.is_empty(),
        };
        if same {
            return;
        }
        if fragments.is_empty() {
            out.frags.remove(&node);
        } else {
            out.frags.insert(node, fragments.into());
        }
        // (the text is drawn again: its lines moved)
        out.changed.push((node, true));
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
    /// What the styles, the layout, the text layouts and the display list
    /// hold, for memory reports (see `Ui::memory_usage`). Lists already in
    /// `seen` are not counted again.
    pub(crate) fn memory(&self, out: &mut rf_util::mem::Snapshot, seen: &mut FastSet<usize>) {
        use rf_util::mem::{map_bytes, set_bytes, vec_bytes};
        // styles: shared, so each one once
        let mut styles: FastSet<usize> = FastSet::default();
        let mut style_bytes = map_bytes(&self.style_cache);
        let all_styles = self.layouts.iter().flatten().map(|l| &l.style).chain(self.style_cache.values());
        for s in all_styles {
            if styles.insert(Arc::as_ptr(s) as usize) {
                style_bytes += size_of::<ComputedStyle>() + s.column_rule.as_ref().map_or(0, |_| size_of::<style::ColumnRule>());
            }
        }
        out.usage.add("styles/computed", style_bytes, styles.len());

        // the cascade's results: sheets, and the variables they made
        let mut sheets: FastSet<usize> = FastSet::default();
        let mut vars: FastSet<usize> = FastSet::default();
        let mut var_bytes = vec_bytes(&self.vars) + map_bytes(&self.child_vars);
        let mut add_vars = |v: &Arc<Vars>, var_bytes: &mut usize| {
            if vars.insert(Arc::as_ptr(v) as usize) {
                *var_bytes += map_bytes(v) + v.iter().map(|(k, v)| k.capacity() + v.capacity()).sum::<usize>();
            }
        };
        let mut sheet_bytes = vec_bytes(&self.sheets) + map_bytes(&self.sheet_cache);
        for s in self.sheets.iter().flatten().chain(self.sheet_cache.values().flatten()) {
            if sheets.insert(Arc::as_ptr(s) as usize) {
                sheet_bytes += size_of::<Sheet>() + s.rules.len() * size_of::<(u64, u32)>() + s.values.len() * size_of::<(Atom, Value)>();
                add_vars(&s.parent_vars, &mut var_bytes);
                add_vars(&s.vars, &mut var_bytes);
            }
        }
        for v in self.vars.iter().flatten().chain(self.child_vars.values().flat_map(|(a, b)| [a, b])) {
            add_vars(v, &mut var_bytes);
        }
        // parsed CSS values, kept so the same text is parsed once
        let converted: usize = self.converted.values().map(|m| map_bytes(m) + m.keys().map(String::capacity).sum::<usize>()).sum();
        sheet_bytes += map_bytes(&self.converted) + converted + map_bytes(&self.names);
        out.usage.add("styles/cascade", sheet_bytes, sheets.len());
        out.usage.add("styles/variables", var_bytes, vars.len());

        // boxes and the layout cache
        let local = self.local.borrow();
        let boxes = vec_bytes(&self.layouts) + vec_bytes(&local.rects) + vec_bytes(&local.changed) + vec_bytes(&self.styled_at) + vec_bytes(&self.content_at) + vec_bytes(&self.type_defaults);
        let sets = [&self.boxed, &self.placing, &self.lifted, &self.fixed, &self.declared_fixed, &self.sticky, &self.modal_set].map(set_bytes).iter().sum::<usize>() + map_bytes(&self.inheriting);
        out.usage.add("layout/boxes", boxes + sets + map_bytes(&self.inline) + map_bytes(&self.layers) + map_bytes(&self.lift_at) + self.lift_path.bytes(), self.count);
        let scratch: usize = self.scratch.borrow().iter().map(|c| c.heap_bytes()).sum();
        out.usage.add("layout/cache", self.cache.heap_bytes() + scratch, 1);

        // text layouts: the cache, and the nodes' layouts that are not in it
        let (mut text_bytes, mut texts) = self.text_cache.borrow().memory(seen);
        for t in self.layouts.iter().flatten().filter_map(|l| l.text.as_ref()) {
            if seen.insert(Arc::as_ptr(t) as usize) {
                text_bytes += size_of::<TextLayout>() + t.heap_bytes();
                texts += 1;
            }
        }
        out.usage.add("text/layouts", text_bytes, texts);

        // the display list: kept pieces and layer pictures first, so the list counts only its own commands
        let (kept_bytes, pieces) = self.kept.memory(seen);
        out.usage.add("display/kept pieces", kept_bytes, pieces);
        let mut chunk_bytes = map_bytes(&self.chunks);
        for c in self.chunks.values() {
            for list in std::iter::once(&c.list).chain(c.mask.as_ref().map(|m| &m.1)) {
                if seen.insert(Arc::as_ptr(list) as usize) {
                    chunk_bytes += size_of::<DisplayList>() + list.heap_bytes(seen);
                }
            }
        }
        out.usage.add("display/layer pictures", chunk_bytes, self.chunks.len());
        out.usage.add("display/list", self.display_list.heap_bytes(seen), self.display_list.cmds.len());
    }

    /// `RF_PAINT_FLAT=1` in the environment builds every display list in
    /// one piece, with nothing kept from the frame before: for measuring,
    /// and for telling whether a wrong picture comes from a kept piece.
    /// `RF_PAINT_CULL=0` leaves nothing out of a display list for the clip
    /// around it: every node that is shown is in the list, in view or not.
    pub(crate) fn new() -> FrameState {
        // (FrameState has a Drop: no struct update syntax)
        let mut frame = FrameState::default();
        frame.flat = rf_util::env::on("RF_PAINT_FLAT");
        frame.no_cull = rf_util::env::flag("RF_PAINT_CULL") == Some(false);
        frame.kept.set_runs(rf_util::env::flag("RF_PAINT_RUNS") != Some(false));
        // (kept runs of children used again at an offset, see kept.rs)
        frame.kept.set_moves(rf_util::env::flag("RF_PAINT_MOVES") != Some(false));
        frame.cache.set_checks(rf_util::env::flag("RF_LAYOUT_CHECKS") != Some(false));
        if frame.flat {
            // nothing is kept: no need to note what changed
            frame.kept.drop_all();
        }
        frame
    }

    /// The layout counts a node with a transform where it is drawn, in the
    /// scroll size of a scroll container above (gap 531). A transform
    /// that changed lays out the parent again (the parent places the node
    /// and counts it), but only when the node is drawn past the content
    /// box of its parent, with the old or the new transform: inside it,
    /// it changes no scroll size. So a button that grows on a press, or a
    /// card that turns in its place, stays paint only.
    fn transform_reach(&mut self, ctx: &Context) {
        for (id, old) in std::mem::take(&mut self.moved_transforms) {
            let Some(parent) = ctx.node(id).and_then(|n| n.parent) else { continue };
            let (Some(l), Some(p)) = (self.layout(id), self.layout(parent)) else { continue };
            let now = drawn_end(l, l.style.paint.transform.as_deref());
            // (the content box: a parent that does not clip adds its
            // padding after what is in it)
            let (b, pad) = (p.style.layout.border, p.style.layout.padding);
            let (right, bottom) = (p.rect.x + p.rect.width - b.right - px(pad.right), p.rect.y + p.rect.height - b.bottom - px(pad.bottom));
            const EPS: f32 = 0.01;
            if old.0.max(now.0) > right + EPS || old.1.max(now.1) > bottom + EPS {
                self.layout_dirty.push(parent);
            }
        }
    }

    /// Force a full restyle and relayout on the next update.
    pub fn invalidate(&mut self) {
        self.force = true;
        // types may have changed (hot reload): parse CSS values again
        self.converted.clear();
        // (a list made before the update shows what changed already)
        self.kept.drop_all();
    }

    /// Recompute all styles on the next update. Layout is redone only if a
    /// layout-relevant style changed (hover colors do not relayout).
    pub fn invalidate_style(&mut self) {
        self.restyle = true;
    }

    /// The app's color scheme changed: when a style read it
    /// (`light-dark()`), every node is styled again.
    pub(crate) fn scheme_changed(&mut self) {
        if self.units_used & rf_core::LenEnv::SCHEME != 0 {
            self.restyle = true;
        }
    }

    /// The style index was made again: its rules have new numbers.
    pub(crate) fn new_style_index(&mut self) {
        // (the rules have new numbers)
        self.names_in_use.forget();
        self.sheet_cache.clear();
        self.inherit_sheets.clear();
        self.sheet_cache_len = 0;
        self.memo.clear();
        self.computed.clear();
    }

    /// True when no change waits for the next update: only the tree, the
    /// window size and the clock can give it work (`update_once`).
    pub(crate) fn settled(&self) -> bool {
        !self.force && !self.restyle && self.style_dirty.is_empty() && self.own_dirty.is_empty() && self.state_changes.is_empty() && self.press_dirty.is_empty() && self.layout_dirty.is_empty()
    }

    /// Recompute the styles of these nodes and their subtrees only.
    pub fn invalidate_style_of(&mut self, nodes: &[NodeId]) {
        self.style_dirty.extend(nodes.iter().copied());
    }

    /// The `bits` states (`rf_markup::state`) of these nodes changed: the
    /// next update restyles what the selectors can see the change from.
    /// Nodes no rule can react to (`StyleIndex::reacts_to_state`) are left
    /// out at once, so that most pointer moves cost no update.
    pub(crate) fn invalidate_states(&mut self, ctx: &Context, index: &StyleIndex, states: &HashMap<NodeId, u32>, nodes: &[NodeId], bits: u32) {
        let names = self.names(ctx);
        let env = ElEnv { type_names: &names.types, atom_names: &names.atoms, states, containers: &NO_CONTAINERS, vars: &[], generated: self.generated, starting: rf_core::NodeId::NULL, names: None };
        for &id in nodes {
            if ctx.node(id).is_some() && index.reacts_to_state(El { ctx, id, env: &env }, bits) {
                *self.state_changes.entry(id).or_insert(0) |= bits;
            }
        }
    }

    /// Turn the layout's checks off or on (`RF_LAYOUT_CHECKS`; see
    /// `rf_layout::LayoutCache::set_checks`). The layout is the same.
    #[cfg(test)]
    pub(crate) fn set_layout_checks(&mut self, on: bool) {
        self.cache.set_checks(on);
    }

    // ---- hooks for native widgets (native.rs) ----

    /// Lay `node` out again on the next update (a native widget's wanted
    /// size changed): only that node, up to the next relayout boundary.
    pub(crate) fn invalidate_layout_of(&mut self, node: NodeId) {
        self.layout_dirty.push(node);
    }

    /// `node` asked for the picture `name`, which is not there.
    fn wait_for(&mut self, ctx: &Context, node: NodeId, name: &str) {
        wait_for(&mut self.waiting, ctx, node, name);
    }

    /// A picture arrived under a name that had none (an icon's SVG file,
    /// pixels of the app). Only the nodes that asked for the name and did
    /// not get it are styled and laid out again, not the page. Every
    /// kept piece of the display list is recorded again (a native widget
    /// may draw the picture by its name).
    pub(crate) fn picture_arrived(&mut self, ctx: &Context, name: &str) {
        self.repaint_outside();
        self.kept.drop_all();
        let Some(nodes) = self.waiting.remove(name) else { return };
        for n in nodes {
            if ctx.node(n).is_some() {
                // (its style reads the picture: the shapes of an svg; its
                // box may take its size from it)
                self.own_dirty.push(n);
                self.layout_dirty.push(n);
                self.kept.touch(n);
            }
        }
    }

    /// `node` was styled; `lacks`: a `url()` of its new style names a
    /// picture that is not there yet. Then the style it had stays for its
    /// backgrounds (`held_decos`), when that style had all of its
    /// pictures; else a hold of the node ends.
    fn hold_decos(&mut self, ctx: &Context, node: NodeId, lacks: bool, pixels: &HashMap<String, Arc<rf_render::Image>>, vectors: &VectorStore) {
        if !lacks {
            if self.held_decos.remove(&node).is_some() {
                self.kept.touch(node);
            }
            return;
        }
        if self.held_decos.contains_key(&node) {
            return;
        }
        let Some(old) = node.index().and_then(|i| self.layouts.get(i)).and_then(Option::as_ref).filter(|l| l.id == node).map(|l| l.style.clone()) else { return };
        if old.paint.deco.is_none() {
            return;
        }
        let known = crate::vectors::Pictures { pixels, vectors };
        let (mut any, mut all) = (false, true);
        crate::deco::css_urls(&old.paint, self.pixel_scale, &mut |name| {
            any = true;
            all &= known.has(name);
        });
        if any && all {
            // (nodes that went while they waited do not pile up)
            if self.held_decos.len() >= 64 && self.held_decos.len().is_power_of_two() {
                self.held_decos.retain(|n, _| ctx.node(*n).is_some());
            }
            self.held_decos.insert(node, old);
        }
    }

    /// The `url()` picture `name` could not be loaded: the nodes that
    /// waited for it no longer hold their old backgrounds (they show
    /// none, as in browsers).
    pub(crate) fn css_picture_failed(&mut self, name: &str) {
        if self.held_decos.is_empty() {
            return;
        }
        let Some(nodes) = self.waiting.get(name) else { return };
        for n in nodes.clone() {
            if self.held_decos.remove(&n).is_some() {
                self.kept.touch(n);
                self.repaint_outside();
            }
        }
    }

    /// The image cache decoded `name` again (its pixels were dropped): the
    /// nodes that kept another picture meanwhile are laid out to show it.
    /// (`id`: the picture's; a node that shows it already is left alone)
    pub(crate) fn picture_decoded(&mut self, ctx: &Context, name: &str, id: u64) {
        let Some(nodes) = self.waiting.remove(name) else { return };
        for n in nodes {
            let shows = self.layout(n).and_then(NodeLayout::image).is_some_and(|g| matches!(g, Graphic::Pixels(p) if p.id() == id));
            if ctx.node(n).is_some() && !shows {
                self.layout_dirty.push(n);
                self.kept.touch(n);
            }
        }
    }

    /// A picture arrived for the `image` node `node`, and the node's size
    /// does not depend on it: the node shows it without a new layout.
    /// False when the node has no layout (then it needs one).
    pub(crate) fn show_image(&mut self, node: NodeId, image: Arc<rf_render::Image>) -> bool {
        let Some(l) = node.index().and_then(|i| self.layouts.get_mut(i)).and_then(Option::as_mut).filter(|l| l.id == node) else { return false };
        l.edit_rare(false, |r| r.image = Some(Graphic::Pixels(image)));
        self.kept.touch(node);
        true
    }

    /// The picture of the `image` node `node` was replaced (`Some`) or
    /// taken away (`None`): the node draws that from now on, before its
    /// next layout (`Ui::remove_image`, a picture of a new size).
    pub(crate) fn set_shown_image(&mut self, node: NodeId, image: Option<Arc<rf_render::Image>>) {
        let Some(l) = node.index().and_then(|i| self.layouts.get_mut(i)).and_then(Option::as_mut).filter(|l| l.id == node) else { return };
        l.edit_rare(image.is_none(), |r| r.image = image.map(Graphic::Pixels));
        self.kept.touch(node);
    }

    pub(crate) fn text_cache(&self) -> &RefCell<TextCache> {
        &self.text_cache
    }

    /// The text style of a span with the declarations `values` (made when
    /// asked for) alone below a node whose text style is `parent`: the
    /// style `Ui::measure_text` lays its text out in. Kept by `key` (the
    /// style text) while what it was made from stays.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn measure_style(&self, ctx: &Context, fonts: &FontCollection, set: Option<&FontSet>, key: &str, parent: &TextStyle, viewport: (f32, f32), values: impl FnOnce() -> Result<Vec<(Atom, Value)>, rf_core::Error>) -> Result<TextStyle, rf_core::Error> {
        let made_for = |m: &MeasureStyle| m.parent == *parent && m.rem.to_bits() == self.root_font.to_bits() && m.rlh.to_bits() == self.root_lh.to_bits() && m.viewport == viewport;
        if let Some(m) = self.measure_styles.borrow().get(key).filter(|m| made_for(m)) {
            return Ok(m.text);
        }
        let values = values()?;
        let ty = ctx.registry().find(atoms::SPAN).ok_or(rf_core::Error::InvalidArgument("measure text: there is no span type"))?;
        let mut env = self.len_env(0.0, self.root_font, viewport);
        let mut warnings = Vec::new();
        let mut cs = style::compute_for_type(ctx, ty, parent, &values, &env, &mut warnings);
        // `ch`, `ex`, `cap` or `ic`: measured in the span's font, then the
        // style again with them (as `style_node` does)
        if env.used.get() & rf_core::LenEnv::FONT != 0
            && let Some(set) = set
        {
            let units = font_units(fonts, set, &cs.text);
            if units != env.font {
                env.font = units;
                cs = style::compute_for_type(ctx, ty, parent, &values, &env, &mut warnings);
            }
        }
        if let Some(set) = set {
            remember_family(ctx, fonts, set, &cs.text);
        }
        let mut styles = self.measure_styles.borrow_mut();
        // (a few styles are measured again and again: titles, labels)
        if styles.len() >= 256 {
            styles.clear();
        }
        styles.insert(key.into(), MeasureStyle { parent: *parent, rem: self.root_font, rlh: self.root_lh, viewport, text: cs.text });
        Ok(cs.text)
    }

    /// `text` laid out alone in the text style `ts` as layout lays out a
    /// span with that style (`Ui::measure_text`): the same fonts, the same
    /// cache, and widths and heights in the same units (`layout_unit`).
    pub(crate) fn measure_laid(&self, ctx: &Context, fonts: &FontCollection, set: &FontSet, ts: &TextStyle, text: &str, max_width: Option<f32>) -> crate::TextMeasure {
        let text = match ts.bits & TextStyle::TRANSFORM {
            0 => Cow::Borrowed(text),
            how => transform_text(Cow::Borrowed(text), how),
        };
        let pieces = [Piece { text, style: TextStyle { rise: 0.0, ..*ts }, node: NodeId::NULL }];
        let wrap = max_width.filter(|w| *w > 0.0 && !ts.nowrap);
        let tl = self.text_cache.borrow_mut().layout(fonts, set, &pieces, &[], ts, Widths::wrap(wrap));
        // (on a web page, the HTML preset, lines keep the fractions of
        // their height in 1/64 px, as in Chromium; elsewhere a text is
        // whole pixels high: see `Adapter::measure_text`)
        let web = TextTypes::of(ctx, self.generated).anonymous.is_some();
        let height = if web { layout_unit_floor(tl.height) } else { tl.height.ceil() };
        crate::TextMeasure { width: layout_unit(tl.width), height, line_count: tl.lines.len() as u32, baseline: tl.lines.first().map_or(0.0, |l| l.baseline) }
    }

    /// What the stylesheets gave `node` at the last update.
    pub(crate) fn sheet_of(&self, node: NodeId) -> Option<&Sheet> {
        self.sheets.get(node.index()?)?.as_deref()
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
        self.kept.touch(node);
        self.touch(ctx, node, true);
    }

    /// A child got another place from the widget that placed it. The kept
    /// piece of the child holds its commands at the old place (the place
    /// is applied inside the piece, not from above): it is made again. The
    /// pictures of its layers stay.
    pub(crate) fn child_moved(&mut self, child: NodeId) {
        self.kept.touch(child);
    }

    /// A change the kept pictures of layers (layers.rs) do not follow by
    /// node (a scroll offset, a caret, pixels from outside): none of them
    /// holds. Costs nothing while no layer picture is kept.
    fn layers_stale(&mut self) {
        if !self.chunks.is_empty() {
            self.content_all = self.paint_clock + 1;
        }
    }

    /// Force a new display list, with every node painted again (for
    /// changes whose reach is not known).
    pub fn invalidate_paint(&mut self) {
        self.visual_version += 1;
        self.kept.drop_all();
        self.turn_views.get_mut().clear();
        self.layers_stale();
    }

    /// A new display list is needed for a change the list finds by itself:
    /// a scroll offset, the caret and the selection, the overlays of tools.
    pub(crate) fn repaint(&mut self) {
        self.visual_version += 1;
        self.layers_stale();
    }

    /// The scroll offset of `node` changed: a new display list. A kept
    /// layer picture (layers.rs) holds its subtree from its own corner, so
    /// only the layers at and above `node` record theirs again; a layer
    /// that `node` scrolls only moves. A fixed or anchored node is placed
    /// from outside the tree order and may sit inside any layer: while
    /// there is one, no layer picture holds.
    pub(crate) fn scrolled(&mut self, ctx: &Context, node: NodeId) {
        self.visual_version += 1;
        self.scroll_version += 1;
        if self.fixed.is_empty() && self.anchors.is_empty() {
            self.touch(ctx, node, true);
        } else {
            self.layers_stale();
        }
    }

    /// A new display list is needed; only `node` shows something else.
    pub(crate) fn repaint_node(&mut self, node: NodeId) {
        self.visual_version += 1;
        self.kept.touch(node);
        self.layers_stale();
    }

    /// A new display list is needed: pixels or a drawing that nodes show
    /// were replaced.
    pub(crate) fn repaint_outside(&mut self) {
        self.visual_version += 1;
        self.kept.outside_changed();
        self.layers_stale();
    }

    /// A new display list is needed: the drawing `name` was replaced
    /// (`Ui::set_drawing`). Only a canvas reads a drawing, by its `src`,
    /// and the canvases that were painted are known
    /// (`Kept::shows_outside`). So only the kept layer pictures
    /// (layers.rs) with a canvas of this drawing inside are recorded
    /// again. A blurred layer next to a live chart keeps its picture.
    pub(crate) fn repaint_drawing(&mut self, ctx: &Context, name: &str) {
        self.visual_version += 1;
        self.kept.outside_changed();
        if self.chunks.is_empty() {
            return;
        }
        let stamp = self.paint_clock + 1;
        for &node in self.kept.outside() {
            if ctx.get_set(node, atoms::SRC).and_then(Value::as_str) == Some(name) {
                stamp_above(&mut self.content_at, ctx, Some(node), stamp);
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }

    /// The pose of `node` from motion values (motion.rs), `None` for none:
    /// a new display list, in which only the node's picture moves.
    pub(crate) fn set_pose(&mut self, node: NodeId, pose: Option<crate::motion::Pose>) {
        let old = match pose {
            Some(p) => self.poses.insert(node, p),
            None => self.poses.remove(&node),
        };
        if old != pose {
            self.visual_version += 1;
            self.kept.touch(node);
            self.layers_stale();
        }
    }

    /// The animation clock was moved (a tool): the next update styles the
    /// animated nodes again, also when nothing else changed.
    /// End the layout glide of `node`; its next place starts none.
    pub(crate) fn finish_glide(&mut self, node: NodeId) {
        if !self.glides.is_empty() && self.glides.offset(node).is_some() {
            self.kept.touch(node);
        }
        self.glides.unplaced(node);
    }

    pub(crate) fn animations_moved(&mut self) {
        self.animating = true;
        self.clock_moved = true;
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
            // (tools that listen see it at once: the inspector's console)
            rf_util::log_warn!("ui", "{w}");
            if self.warnings.len() >= 4096 {
                self.warnings.drain(..2048);
            }
            self.warnings.push(w);
        }
    }

    pub fn layout(&self, node: NodeId) -> Option<&NodeLayout> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node && l.placed)
    }

    /// Something moves at `node` or inside it at `now`: a transition,
    /// keyframes that have not ended, a layout glide (for nodes that
    /// leave, exit.rs). Costs the moving nodes, not the subtree.
    pub(crate) fn moves_under(&self, ctx: &Context, node: NodeId, now: f64) -> bool {
        self.animator.active().any(|n| (n == node || is_under(ctx, n, node)) && self.animator.moves(n, now)) || (!self.glides.is_empty() && self.glides.moving().any(|n| n == node || is_under(ctx, n, node)))
    }

    /// A view transition hides or shows other nodes now: no kept piece of
    /// the list holds (it may hold a named node, or lack one).
    pub(crate) fn vt_changed(&mut self) {
        self.kept.drop_all();
        self.chunks.clear();
        self.repaint();
    }

    /// How many glyph bands the decoration lines keep (skip_ink.rs).
    #[cfg(test)]
    pub(crate) fn ink_entries(&self) -> usize {
        self.skip_ink.borrow().len()
    }

    /// The style of `node` (and its layout when it has one), also when it
    /// is not placed (`display: none` here or above).
    #[cfg(test)]
    pub(crate) fn styled(&self, node: NodeId) -> Option<&NodeLayout> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node)
    }

    /// The CSS custom property `name` (with its `--`) in effect at `node`
    /// after the last update.
    pub fn css_var(&self, node: NodeId, name: &str) -> Option<&str> {
        self.layout(node)?;
        self.vars.get(node.index()?)?.as_ref()?.get(name).map(|v| v.as_str())
    }

    /// The text a text node lays out (its own text or its spans', with
    /// `text-transform`) as one string: the offsets of its layout are
    /// offsets in it.
    pub(crate) fn laid_text(&self, ctx: &Context, node: NodeId, language: Option<crate::lang::ActiveLang<'_>>) -> String {
        let styles = |n: NodeId| self.layout_style(n).and_then(piece_style);
        pieces(ctx, node, language, TextTypes::of(ctx, self.generated), &styles).list.iter().map(|p| &*p.text).collect()
    }

    /// The text of `node` as [`Frame::laid_text`] gives it (`written`: as
    /// it is written, without `text-transform`), and the boxes in it (an inline-block, a
    /// picture, a block on a line of its own): (the byte offset in the
    /// text they stand before, node), in order.
    pub(crate) fn text_and_boxes(&self, ctx: &Context, node: NodeId, language: Option<crate::lang::ActiveLang<'_>>, written: bool) -> (String, Vec<(usize, NodeId)>) {
        let styles = |n: NodeId| {
            self.layout_style(n).and_then(piece_style).map(|mut p| {
                if written {
                    p.text.bits &= !TextStyle::TRANSFORM;
                }
                p
            })
        };
        let p = pieces(ctx, node, language, TextTypes::of(ctx, self.generated), &styles);
        let boxes = p.inlines.iter().copied().filter(|&(_, c)| c != NodeId::NULL).collect();
        (p.list.iter().map(|p| &*p.text).collect(), boxes)
    }

    /// `node` is laid out, and neither it nor a node above it is
    /// `display: none`.
    pub fn is_displayed(&self, ctx: &Context, node: NodeId) -> bool {
        let mut at = Some(node);
        while let Some(n) = at {
            match self.layout(n) {
                Some(l) if l.style.layout.display != L::Display::None => {}
                _ => return false,
            }
            at = ctx.node(n).and_then(|n| n.parent);
        }
        true
    }

    /// What the stylesheets give `prop` of `node` (the cascade's winning
    /// value, in the property's kind), as of the last update.
    pub fn sheet_value(&self, node: NodeId, prop: Atom) -> Option<&Value> {
        let sheet = self.sheets.get(node.index()?)?.as_ref()?;
        self.layout(node)?;
        sheet.value(prop)
    }

    /// Let go of the shared values the styles of the boxes hold (see
    /// `rf_core::intern`).
    fn unpin_all(&mut self) {
        for l in self.layouts.iter().flatten() {
            TextStyle::unpin(l.style.text.handles());
        }
    }

    /// Drop everything kept from earlier updates: the next one starts over.
    fn forget(&mut self) {
        self.unpin_all();
        self.layouts.clear();
        *self.local.get_mut() = Local::default();
        self.cache.clear();
        self.inline.clear();
        self.boxed.clear();
        self.out_of_line.clear();
        self.placing.clear();
        self.lifted.clear();
        self.positioned.clear();
        self.contexts.clear();
        self.auto_lifted.clear();
        self.lift_changed.clear();
        self.lift_all = true;
        self.abs_web.clear();
        self.escapes.clear();
        self.abs_counted.clear();
        self.abs_path.clear();
        self.abs_log.clear();
        self.abs_touch.clear();
        self.abs_full = true;
        self.lift_skips.clear();
        self.skip_path.clear();
        self.skip_clippers.clear();
        self.fixed.clear();
        self.declared_fixed.clear();
        self.sticky.clear();
        self.anchors.clear();
        self.anchor_last.clear();
        self.anchor_named.clear();
        self.cb_nodes.clear();
        self.cb_static.clear();
        self.cb_key = None;
        self.cb_text.clear();
        self.cb_moved.clear();
        self.attached.clear();
        self.layers.clear();
        self.lift_path.clear();
        self.lift_at.clear();
        self.lift_log.clear();
        self.lift_touch.clear();
        self.layers_top.clear();
        self.escapes_changed.clear();
        self.lift_full = true;
        self.modal_set.clear();
        self.modals.clear();
        self.top.clear();
        self.containers.clear();
        self.skips.clear();
        self.style_deferred.clear();
        self.inheriting.clear();
        self.tree_nodes.clear();
        self.tilt_nodes.clear();
        self.child_vars.clear();
        self.sheets.clear();
        self.sheet_cache.clear();
        self.inherit_sheets.clear();
        self.sheet_cache_len = 0;
        self.memo.clear();
        self.computed.clear();
        clear_style_cache(&mut self.style_cache);
        self.vars.clear();
        self.styled_at.clear();
        self.chunks.clear();
        self.root = None;
        self.count = 0;
        self.glides.clear();
        self.poses.clear();
        self.glass_looks.clear();
        self.glows.get_mut().clear();
        self.first = Default::default();
        self.kept.drop_all();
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
        let first = if own { Some(node) } else { ctx.node(node).and_then(|n| n.parent) };
        stamp_above(&mut self.content_at, ctx, first, stamp);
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
                if let Some(old) = self.layouts[i].take() {
                    TextStyle::unpin(old.style.text.handles());
                }
                self.kept.forget(n);
                self.glides.forget(n);
                self.animator.forget(n);
                if !self.poses.is_empty() {
                    self.poses.remove(&n);
                }
                if !self.reaches.is_empty() {
                    self.reaches.remove(&n);
                }
                if !self.will_move.is_empty() {
                    self.will_move.remove(&n);
                }
                self.count -= 1;
                self.vars[i] = None;
                self.sheets[i] = None;
                if !self.press.is_empty() {
                    self.press.remove(&n);
                }
                let local = self.local.get_mut();
                if let Some(l) = local.rects.get_mut(i) {
                    *l = None;
                }
                if !local.frags.is_empty() {
                    local.frags.remove(&n);
                }
                self.inline.remove(&n);
                self.boxed.remove(&n);
                self.out_of_line.remove(&n);
                self.placing.remove(&n);
                if !self.env_nodes.is_empty() {
                    self.env_nodes.remove(&n);
                }
                if !self.tilt_nodes.is_empty() {
                    self.tilt_nodes.remove(&n);
                }
                // (what the glass of the node measured, and its glow)
                if !self.glass_looks.is_empty() {
                    self.glass_looks.remove(&n);
                }
                if !self.glows.get_mut().is_empty() {
                    self.glows.get_mut().remove(&n);
                }
                if !self.viewport_nodes.is_empty() {
                    self.viewport_nodes.remove(&n);
                }
                if !self.containers.is_empty() {
                    self.containers.remove(&n);
                }
                self.skips.forget(n);
                if !self.style_deferred.is_empty() {
                    self.style_deferred.remove(&n);
                }
                // (what the layout kept of a node that is gone: its index
                // may come back as a new node, which must not find it)
                if ctx.node(n).is_none() {
                    self.cache.forget(i);
                }
                if !self.inheriting.is_empty() {
                    self.inheriting.remove(&n);
                }
                if !self.tree_nodes.is_empty() {
                    self.tree_nodes.remove(&n);
                }
                if !self.child_vars.is_empty() {
                    self.child_vars.remove(&n);
                }
                self.modal_set.remove(&n);
                if !self.top.is_empty() {
                    self.top.remove(&n);
                }
                if !self.attached.is_empty() {
                    self.attached.remove(&n);
                }
                if !self.lifted.is_empty() {
                    if self.lifted.remove(&n) {
                        self.lift_log.push(n);
                    }
                    self.fixed.remove(&n);
                    self.sticky.remove(&n);
                }
                if !self.positioned.is_empty() {
                    self.positioned.remove(&n);
                    self.contexts.remove(&n);
                    self.auto_lifted.remove(&n);
                }
                if !self.abs_web.is_empty() && self.abs_web.remove(&n) {
                    self.abs_log.push(n);
                }
                if !self.declared_fixed.is_empty() {
                    self.declared_fixed.remove(&n);
                }
                if !self.anchors.is_empty() || !self.anchor_named.is_empty() {
                    self.anchors.remove(&n);
                    self.anchor_last.remove(&n);
                    self.anchor_named.remove(&n);
                }
            }
            if let Some(node) = ctx.node(n) {
                stack.extend(node.children.iter().copied());
            }
        }
    }

    /// The names of the types and atoms by number. New atoms are added
    /// to the list (new rows of a list bring new names: the list of
    /// thousands of atoms is not made again for them); a new type makes
    /// the tables again.
    pub(crate) fn names(&self, ctx: &Context) -> Arc<Names> {
        let key = (ctx.registry().len(), ctx.atom_count());
        let mut slot = self.name_tables.borrow_mut();
        match &mut *slot {
            Some(n) if n.key == key => n.clone(),
            // (only new atoms; in place when no one else holds the tables)
            Some(n) if n.key.0 == key.0 => {
                let mut atoms = match Arc::get_mut(n) {
                    Some(own) => std::mem::take(&mut own.atoms),
                    None => n.atoms.clone(),
                };
                ctx.more_atom_names(&mut atoms);
                let types = match Arc::get_mut(n) {
                    Some(own) => std::mem::take(&mut own.types),
                    None => n.types.clone(),
                };
                // (atoms made by another thread since `key` was read: the key says what is in the list)
                let key = (key.0, atoms.len());
                *n = Arc::new(Names { types, atoms, key });
                n.clone()
            }
            _ => {
                let n = Arc::new(Names { types: type_names(ctx), atoms: ctx.atom_names(), key });
                *slot = Some(n.clone());
                n
            }
        }
    }

    /// A node below a node whose variables changed, and nothing else that
    /// its children inherit (`Inherit::Vars`): when the node itself did not
    /// change and its sheet reads none of the variables that changed, its
    /// style stays as it is. Only its variables are the new ones, for its
    /// children. None when it must be styled (`style_node`).
    ///
    /// A theme or a component that sets custom properties on a box (a
    /// carousel that moves its slides with `--x`) then restyles only the
    /// nodes that read them, not every node below.
    fn pass_vars_on(&mut self, ctx: &Context, pass: &mut StylePass, id: NodeId, parent: &Inherited) -> Option<Inherited> {
        let i = id.index()?;
        let index = pass.inputs.index?;
        let registered = pass.inputs.registered;
        // (a change on the node; a value read from the node above; typed
        // custom properties, which move; `style()` queries, which match
        // with the variables)
        // (a node with `inherit` comes here only when what it reads stayed: `style_walk`)
        if ctx.node(id)?.dirty != 0 || !registered.typed.is_empty() || !registered.no_inherit.is_empty() || index.has_style_queries() {
            return None;
        }
        let l = self.layouts[i].as_ref().filter(|l| l.id == id)?;
        let sheet = self.sheets[i].as_ref()?;
        if sheet.reads == rf_markup::VarReads::All || !sheet.holds_for(&parent.vars) {
            return None;
        }
        // What reads the variables besides the sheet: the pictures of svg
        // nodes, images and icons (`var()` in the SVG), native widgets, a
        // scroll bar (the skin's variables), keyframes and transitions.
        let picture = l.icon().is_some() || is_kind(ctx, id, pass.types.svg) || is_kind(ctx, id, ctx.registry().find(atoms::IMAGE));
        if picture || l.style.layout.overflow == L::Overflow::Scroll || pass.inputs.native.is_some_and(|n| n.borrow().has(id)) || self.animator.is_active(id) || self.animator.has_shape_motion(id) {
            return None;
        }
        let below = Inherited { text: l.style.text, vars: parent.vars.clone(), cursor: l.cursor, pointer: l.pointer, inert: l.inert, hidden: l.hidden };
        // (styled to the same values: `::before` content and first lines
        // look at it again; its layout stays. It is not marked as styled
        // in this pass: a change of its own that waits in the list of
        // `update_once` styles it again.)
        pass.restyled.push((id, Some(true)));
        pass.passed += 1;
        self.vars[i] = Some(parent.vars.clone());
        Some(below)
    }

    /// What the children of a styled node inherit from it.
    fn inherited(&self, node: NodeId) -> Option<Inherited> {
        let i = node.index()?;
        let l = self.layouts.get(i)?.as_ref().filter(|l| l.id == node)?;
        let vars = match self.child_vars.get(&node) {
            Some((_, below)) => below.clone(),
            None => self.vars.get(i)?.clone()?,
        };
        Some(Inherited { text: l.style.text, vars, cursor: l.cursor, pointer: l.pointer, inert: l.inert, hidden: l.hidden })
    }

    /// Style `node` and go down from it: into a child when the node's
    /// selectors are all matched again (`MATCH_ALL`) or when what children
    /// inherit from it changed. Marked nodes the walk does not reach are
    /// styled from the list in `update`.
    fn style_walk(&mut self, ctx: &Context, pass: &mut StylePass, node: NodeId, inherited: Inherited) {
        pass.synced = false;
        pass.path.clear();
        let mut stack = vec![(node, inherited, false, 0usize, false)];
        while let Some((id, inherited, all, depth, vars_only)) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            while pass.path.len() > depth {
                pass.path.pop();
                if pass.synced {
                    pass.chain.pop();
                    pass.chain_ids.pop();
                    pass.filter.pop();
                }
            }
            let mark = pass.marks.get(&id).copied().unwrap_or(0);
            let all = all || mark & MATCH_ALL != 0;
            let matching = all || mark & MATCH != 0;
            if matching && !pass.synced && pass.inputs.index.is_some() {
                self.sync_filter(ctx, pass, node);
            }
            let sheet_of = |s: &Self| s.sheets.get(id.index().unwrap()).cloned().flatten();
            let old_sheet = sheet_of(self);
            // (only the variables above changed, and none this node reads:
            // its style stays, its children get the new variables)
            let fast = match vars_only && !matching {
                true => self.pass_vars_on(ctx, pass, id, &inherited),
                false => None,
            };
            let (below, change) = match fast {
                Some(below) => (below, Inherit::Vars),
                None => self.style_node(ctx, pass, id, &inherited, !matching),
            };
            let changed = change != Inherit::Same;
            // `content-visibility`: what is inside a skipped node is styled
            // when it shows (skip_pass), all of it then
            // (a box that is a piece of a text is laid out by the text: not it)
            let piece = |s: &Self, k: NodeId| style_in(&s.layouts, k).is_none_or(|st| st.inline) || pass.types.text.is_some_and(|t| ctx.node(k).is_some_and(|x| ctx.registry().is_a(x.ty, t)));
            if !self.skips.is_empty() && !n.children.is_empty() && self.skips.skipped(id) && !piece(self, id) && n.parent.is_none_or(|p| !piece(self, p)) {
                self.style_deferred.insert(id);
                continue;
            }
            let undeferred = !self.style_deferred.is_empty() && self.style_deferred.remove(&id);
            let all = all || undeferred;
            // the children, or (when what they inherit is the same) the
            // ones that read a value this node declares (`inherit`)
            let all_children = all || changed;
            // (a child with `inherit` reads what this node declares for
            // some properties: from its sheet and its own properties, which
            // a transition or an animation that runs on it does not change)
            let new_sheet = sheet_of(self);
            let dirty = n.dirty != 0;
            let declared_same = |s: &Self, c: NodeId| match s.inheriting.get(&c) {
                None => true,
                Some(_) if dirty => false,
                Some(props) => match (&old_sheet, &new_sheet) {
                    (None, None) => true,
                    (Some(a), Some(b)) if Arc::ptr_eq(a, b) => true,
                    (Some(a), Some(b)) => props.as_deref().is_some_and(|props| props.iter().all(|&p| a.value(p) == b.value(p) && a.important_value(p) == b.important_value(p))),
                    _ => false,
                },
            };
            if all_children || (!self.inheriting.is_empty() && n.children.iter().any(|&c| !declared_same(self, c))) {
                pass.path.push(id);
                if pass.synced {
                    let el = El { ctx, id, env: &ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: None } };
                    let chain_id = match pass.last_chain {
                        (n, c) if n == id => c,
                        _ => pass.memo.chain(el, pass.chain_ids.last().copied().unwrap_or(TOP)).1,
                    };
                    pass.chain.push(id);
                    pass.chain_ids.push(chain_id);
                    pass.filter.push(el);
                }
                let vars_only = !all && change == Inherit::Vars;
                for &c in n.children.iter().rev() {
                    let same = declared_same(self, c);
                    if all_children || !same {
                        stack.push((c, below.clone(), all, depth + 1, vars_only && same));
                    }
                }
            }
        }
        // (the nodes above `node` stay: the next walk is often a sibling's)
        if pass.synced {
            while pass.chain.len() > pass.base {
                pass.chain.pop();
                pass.chain_ids.pop();
                pass.filter.pop();
            }
        }
        pass.synced = false;
    }

    /// Put the ancestors of the node being styled into the filter: those
    /// of the walk's first node `top`, then the walk's path. What is in
    /// it already from the walk before (the ancestors they share) stays.
    fn sync_filter(&self, ctx: &Context, pass: &mut StylePass, top: NodeId) {
        let mut want: Vec<NodeId> = std::iter::successors(ctx.node(top).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).collect();
        want.reverse();
        pass.base = want.len();
        want.extend_from_slice(&pass.path);
        let keep = pass.chain.iter().zip(&want).take_while(|(a, b)| a == b).count();
        while pass.chain.len() > keep {
            pass.chain.pop();
            pass.chain_ids.pop();
            pass.filter.pop();
        }
        let env = ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: None };
        for &a in &want[keep..] {
            let el = El { ctx, id: a, env: &env };
            let chain_id = pass.memo.chain(el, pass.chain_ids.last().copied().unwrap_or(TOP)).1;
            pass.chain_ids.push(chain_id);
            pass.filter.push(el);
        }
        pass.chain = want;
        pass.synced = true;
    }

    /// No update has styled `id` (it has no style yet): a new node.
    pub(crate) fn never_styled(&self, id: NodeId) -> bool {
        id.index().and_then(|i| self.layouts.get(i)).and_then(Option::as_ref).is_none_or(|l| l.id != id)
    }

    /// Mark the nodes an incremental update styles: the changed ones, and
    /// those the stylesheets' selectors can see a change from (see
    /// `rf_markup::Invalidation`): a class, id or attribute (from the
    /// tree's list of such changes, with the old values), a state (hover,
    /// focus...), a child list. `dirty`: nodes to match again with their
    /// subtrees; `states`: state bits that changed per node.
    #[allow(clippy::too_many_arguments)]
    fn mark_changes(&self, ctx: &Context, pass: &mut StylePass, root: NodeId, same_size: bool, dirty: &FastSet<NodeId>, states: &FastMap<NodeId, u32>, press: &[NodeId]) {
        use rf_core::tree::dirty::{CHILDREN, SELECTORS};
        let names = pass.names.clone();
        let env = ElEnv { type_names: &names.types, atom_names: &names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: None };
        let el = |id: NodeId| El { ctx, id, env: &env };
        let index = pass.inputs.index;
        // what each node's changes restyle
        let mut invs: FastMap<NodeId, Invalidation> = FastMap::default();
        let mut fits: Vec<bool> = Vec::new();
        let never_styled = |id: NodeId| self.never_styled(id);
        for &id in ctx.tree().changed() {
            let Some(n) = ctx.node(id).filter(|n| n.dirty != 0) else { continue };
            // values with attr() or sibling-index() (tree_values.rs)
            if !self.tree_nodes.is_empty() {
                if self.tree_nodes.contains(&id) {
                    *pass.marks.entry(id).or_insert(0) |= MATCH;
                }
                if n.dirty & CHILDREN != 0 {
                    for c in n.children.iter().filter(|c| self.tree_nodes.contains(c)) {
                        *pass.marks.entry(*c).or_insert(0) |= MATCH;
                    }
                }
            }
            if n.dirty & SELECTORS != 0 {
                *pass.marks.entry(id).or_insert(0) |= MATCH_ALL;
            } else {
                pass.todo.push(id);
            }
            // A `<show>` or a `<repeat>` in an anonymous text that got or
            // lost children: the text has something in it now, or nothing
            // (`anonymous_without_box`)
            if n.dirty & CHILDREN != 0
                && pass.types.anonymous.is_some()
                && el(id).is_structural(id)
            {
                let mut at = n.parent;
                while let Some(p) = at {
                    if is_kind(ctx, p, pass.types.anonymous) {
                        pass.todo.push(p);
                        break;
                    }
                    at = if el(p).is_structural(p) { ctx.node(p).and_then(|k| k.parent) } else { None };
                }
            }
            // A span that got or lost children: its text node has boxes
            // inside now, or has none any more (`boxed` in `style_node`).
            if n.dirty & CHILDREN != 0
                && is_kind(ctx, id, pass.types.span)
                && let Some(p) = n.parent
            {
                pass.todo.push(p);
            }
            // A span (HTML preset) that got or lost children, also in a
            // `<show>` or a `<repeat>` in it: it may hold only block boxes
            // now, or no longer (`span_holds_blocks`; a child that came is
            // styled after it and asks again then)
            if n.dirty & CHILDREN != 0 && pass.types.anonymous.is_some() {
                let mut at = Some(id);
                while let Some(s) = at {
                    if is_kind(ctx, s, pass.types.span) {
                        if self.layout_style(s).is_some_and(|ps| (span_display_unset(ps) || span_made_block(ps)) && span_made_block(ps) != self.span_holds_blocks(ctx, pass.types, s)) {
                            pass.todo.push(s);
                        }
                        break;
                    }
                    at = if el(s).is_structural(s) { ctx.node(s).and_then(|k| k.parent) } else { None };
                }
            }
            // A flex or grid text or span that got or lost children (also
            // through a `<show>` in it): its children may be one run of
            // text now, or items each (`holds_boxes`): they are styled
            // again, as pieces or as items
            if n.dirty & CHILDREN != 0 && pass.types.anonymous.is_some() {
                let mut at = Some(id);
                while let Some(p) = at.filter(|&p| el(p).is_structural(p)) {
                    at = ctx.node(p).and_then(|k| k.parent);
                }
                if let Some(p) = at
                    && self.layout_style(p).is_some_and(|s| s.items)
                    && (is_kind(ctx, p, pass.types.text) || is_kind(ctx, p, pass.types.span))
                {
                    let mut todo = vec![p];
                    while let Some(q) = todo.pop() {
                        for &c in ctx.node(q).map_or(&[][..], |k| &k.children) {
                            pass.todo.push(c);
                            if el(c).is_structural(c) {
                                todo.push(c);
                            }
                        }
                    }
                }
            }
            if n.dirty & CHILDREN != 0
                && let Some(index) = index
            {
                // A node that no update has styled (a new row and all in
                // it): no rule saw it or its children before. It is matched
                // whole with what is below it. What it changes for the
                // nodes around it is the work of the first node above it
                // that was there before: a child came to that one.
                let new_here = never_styled(id);
                if !new_here {
                    index.invalidation(el(id), Change::Children, invs.entry(id).or_default());
                }
                // the children of a `<show>` or a `<repeat>` are children of
                // the node above it for selectors (`El::seen_parent`): those
                // it sees are matched again (a show flips, rows come or go)
                // (not under a new node: the nodes it sees are all matched
                // whole, or the new node above looks at them)
                if !(new_here && n.parent.is_some_and(never_styled))
                    && el(id).is_structural(id)
                    && let Some(p) = el(id).seen_parent(id)
                {
                    let mut inv = Invalidation::default();
                    index.invalidation(el(p), Change::Children, &mut inv);
                    // (only when a rule reads the children)
                    if inv != Invalidation::default() {
                        let seen = el(p).seen_children(p).unwrap_or_default();
                        // Rows that came and none that went: the rules
                        // that count from the start (`:nth-child()`, `+`,
                        // `~`) see the children before the first new one
                        // as before. A row added at the end of a long
                        // list styles the row before it at most
                        // (`:last-child`), not the list.
                        let came_only = ctx.tree().removed_children().is_some_and(|list| !list.iter().any(|r| r.parent == id));
                        // (a child that came under `id`: itself, or in a
                        // new anonymous text of the HTML preset)
                        let came = |c: NodeId| {
                            let (mut new, mut at) = (false, Some(c));
                            while let Some(n) = at.filter(|&x| x != id && x != p).and_then(|x| ctx.node(x)) {
                                new |= n.dirty & SELECTORS != 0;
                                at = n.parent;
                            }
                            new && at == Some(id)
                        };
                        let new: Vec<bool> = seen.iter().map(|&c| came(c)).collect();
                        let news = new.iter().filter(|n| **n).count();
                        // (a child that went: its place is not known, but it
                        // was in this `<show>` or `<repeat>`: the children
                        // before that keep their places)
                        let (start, changes, added) = match new.iter().position(|n| *n) {
                            Some(i) if came_only => (i, news, true),
                            _ => (el(p).seen_before(p, id).min(seen.len()), 2, false),
                        };
                        // (the new children are matched whole as new nodes)
                        let left_fits = |r: &rf_markup::SiblingRule| self.changed_child_fits(ctx, &env, id, &mut seen.iter().zip(&new).filter(|(_, n)| **n).map(|(c, _)| *c), r);
                        self.mark_child_changes(ctx, index, &env, &mut pass.marks, &inv, &seen, start, changes, added, &left_fits);
                        // `:first-child`, `:last-child`: the child that was
                        // the first or the last before the new ones came;
                        // after a child went, the one that is it now
                        let edge = |it: &mut dyn Iterator<Item = usize>| match came_only {
                            true => { let mut found = None; for i in it { if !new[i] { found = Some(i); break; } } found },
                            false => it.next(),
                        };
                        let places = inv.places.as_deref().map_or(&[][..], |p| &p[..]);
                        for (place, i) in [(rf_markup::Place::First, edge(&mut (0..seen.len())).filter(|_| new.first().is_some_and(|n| *n || !came_only))), (rf_markup::Place::Last, edge(&mut (0..seen.len()).rev()).filter(|_| new.last().is_some_and(|n| *n || !came_only)))] {
                            let Some(i) = i else { continue };
                            for at in places.iter().filter(|r| r.place == place).flat_map(|r| r.fitting(el(seen[i]))) {
                                self.mark_invalidation(ctx, index, &env, &mut pass.marks, seen[i], at);
                            }
                        }
                        // (what the parent itself follows: `:empty`, `:has()`)
                        let own = Invalidation { places: None, later: None, ..inv };
                        self.mark_invalidation(ctx, index, &env, &mut pass.marks, p, &own);
                    }
                }
                // `:has()`: the arguments a child that came or went can match.
                // (A node that is restyled whole under a parent whose child
                // list changed too: that parent looks at all the nodes
                // below it, so here only the removed children count.)
                let rules = index.has_rules();
                // (a new node took no child out that a rule saw before)
                if !rules.is_empty() && !new_here {
                    let covered = n.dirty & SELECTORS != 0 && n.parent.and_then(|p| ctx.node(p)).is_some_and(|p| p.dirty & CHILDREN != 0);
                    self.has_rules_of_children(ctx, &env, rules, id, !covered, &mut fits);
                    if fits.iter().any(|fit| *fit) {
                        // the places among the children where one came
                        // (not known when one went: the places of the
                        // others are not what they were)
                        let came_only = ctx.tree().removed_children().is_some_and(|list| !list.iter().any(|r| r.parent == id));
                        let places: Option<Vec<usize>> = came_only.then(|| n.children.iter().enumerate().filter(|(_, c)| ctx.node(**c).is_some_and(|k| k.dirty & SELECTORS != 0)).map(|(i, _)| i).collect());
                        let places = places.as_deref();
                        for (rule, _) in rules.iter().zip(&fits).filter(|(_, fit)| **fit) {
                            self.mark_has(ctx, index, &env, &mut pass.marks, id, rule, Some(places));
                        }
                    }
                }
            }
        }
        if let Some(index) = index {
            // the first change of each property has the value the last update saw
            let mut seen: FastSet<(NodeId, Atom)> = FastSet::default();
            let shapes = index.has_shape_rules();
            for (node, prop, old) in ctx.tree().selector_changes() {
                let Some(n) = ctx.node(*node) else { continue };
                if !seen.insert((*node, *prop)) || n.dirty & SELECTORS != 0 {
                    continue;
                }
                selector_change(index, el(*node), *prop, old, n.get_set(*prop), invs.entry(*node).or_default());
                // the words of an anonymous piece came or went: what
                // `:empty` sees of the element it is in (`El::has_text`)
                let words = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|t| !t.is_empty());
                if *prop == atoms::TEXT
                    && index.reach().empty
                    && words(Some(old)) != words(n.get_set(*prop))
                    && el(*node).is_anonymous(*node)
                    && let Some(p) = el(*node).seen_parent(*node)
                {
                    index.invalidation(el(p), Change::Text, invs.entry(p).or_default());
                }
                // (an svg node's own class, attribute or state may change
                // what the rules for the shapes inside give: svg_shapes.rs)
                if shapes && is_kind(ctx, *node, pass.types.svg) {
                    *pass.marks.entry(*node).or_insert(0) |= MATCH;
                }
            }
            for (&node, &bits) in states {
                if ctx.node(node).is_some() {
                    index.invalidation(el(node), Change::State(bits), invs.entry(node).or_default());
                    if shapes && is_kind(ctx, node, pass.types.svg) {
                        *pass.marks.entry(node).or_insert(0) |= MATCH;
                    }
                }
            }
            for (node, inv) in &invs {
                self.mark_invalidation(ctx, index, &env, &mut pass.marks, *node, inv);
            }
        }
        for &id in dirty {
            *pass.marks.entry(id).or_insert(0) |= MATCH_ALL;
        }
        for &id in press {
            *pass.marks.entry(id).or_insert(0) |= MATCH;
        }
        if !same_size {
            pass.todo.push(root);
        }
        // (not the moving nodes that cannot be seen: see `sleep_pass`;
        // not the ones that stand still: keyframes that keep their end
        // (`forwards`, `both`) and paused ones. A node that moved in the
        // last pass is styled once more, so it shows its end.)
        let now = pass.inputs.now;
        let moving = |n: &NodeId| self.clock_moved || self.animator.moves(*n, now) || self.ran.binary_search(n).is_ok();
        match self.asleep.is_empty() {
            true => pass.todo.extend(self.animator.active().filter(moving)),
            false => pass.todo.extend(self.awake.iter().copied().filter(moving)), // (`list_awake`)
        }
    }

    /// Style the marked nodes of `pass` (`marks`, `todo`) with what is
    /// below them, parents first.
    fn walk_marked(&mut self, ctx: &Context, pass: &mut StylePass, root: NodeId, top: &Inherited) {
        // parents first, siblings next to each other (their walks share
        // the ancestors in the filter)
        let parent = |id: NodeId| ctx.node(id).and_then(|n| n.parent).unwrap_or(NodeId::NULL);
        // (a node under a node that no update styled yet is styled in the
        // walk of that node, or waits with it: a page of new rows is
        // one walk per row, and the rows under a skipped node none)
        let under_new = |id: NodeId| ctx.node(id).and_then(|n| n.parent).is_some_and(|p| self.never_styled(p));
        let mut list: Vec<(u32, NodeId, NodeId)> = pass.marks.keys().chain(&pass.todo).filter(|&&id| !under_new(id)).filter_map(|&id| Some((depth_under(ctx, root, id)?, parent(id), id))).collect();
        list.sort_unstable();
        list.dedup();
        for (_, _, id) in list {
            // styled already: in the walk of a node styled before
            if self.styled_at[id.index().unwrap()] == self.epoch {
                continue;
            }
            // inside a skipped node whose inside waits for its styles: styled when it shows
            if !self.style_deferred.is_empty() && std::iter::successors(ctx.node(id).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).any(|a| self.style_deferred.contains(&a)) {
                continue;
            }
            let inherited = match ctx.node(id).and_then(|n| n.parent) {
                None => Some(top.clone()),
                Some(p) => self.inherited(p),
            };
            if let Some(inherited) = inherited {
                self.style_walk(ctx, pass, id, inherited);
            }
        }
    }

    /// The first and the last child of `parent` as selectors count them
    /// (`::before` and `::after` nodes are not counted).
    fn edge_children(&self, parent: &rf_core::Node, ctx: &Context) -> (Option<NodeId>, Option<NodeId>) {
        let counted = |c: &&NodeId| self.generated == 0 || ctx.node(**c).is_none_or(|n| n.ty.0.wrapping_sub(self.generated) >= 2);
        (parent.children.iter().find(counted).copied(), parent.children.iter().rev().find(counted).copied())
    }

    /// Mark what `inv` (a change at `node`) restyles.
    fn mark_invalidation(&self, ctx: &Context, index: &StyleIndex, env: &ElEnv, marks: &mut FastMap<NodeId, u8>, node: NodeId, inv: &Invalidation) {
        let el = |id: NodeId| El { ctx, id, env };
        // (a rule for `::before` or `::after`: the generated nodes of each
        // element follow it)
        let generated = if inv.generated { self.generated } else { 0 };
        // what the children whose place changed restyle: done at the end
        let mut at_children: Vec<(NodeId, &Invalidation)> = Vec::new();
        let mut child_changes: Option<(usize, usize, bool)> = None;
        let mut edge_changed: Vec<NodeId> = Vec::new();
        let mut mark = |id: NodeId, bits: u8| {
            *marks.entry(id).or_insert(0) |= bits;
            if generated != 0 && bits & MATCH_ALL == 0 {
                let kids = ctx.node(id).map_or(&[][..], |n| &n.children);
                // (the first two children and the last one)
                fn edges(list: &[NodeId]) -> impl Iterator<Item = &NodeId> {
                    list.iter().take(2).chain(list.last().filter(|_| list.len() > 2))
                }
                for &c in kids {
                    if ctx.node(c).is_some_and(|k| k.ty.0.wrapping_sub(generated) < 2) {
                        *marks.entry(c).or_insert(0) |= MATCH;
                    }
                }
                // (on a page of the HTML preset an inline one may stand in
                // the anonymous text of the first or the last line: generated.rs)
                for &line in edges(kids).filter(|&&c| el(c).is_anonymous(c)) {
                    for &c in edges(ctx.node(line).map_or(&[][..], |n| &n.children)) {
                        if ctx.node(c).is_some_and(|k| k.ty.0.wrapping_sub(generated) < 2) {
                            *marks.entry(c).or_insert(0) |= MATCH;
                        }
                    }
                }
            }
        };
        let subtree_bits = |subtrees: bool| if subtrees { MATCH_ALL } else { MATCH };
        let parent = ctx.node(node).and_then(|n| n.parent).and_then(|p| ctx.node(p));
        if inv.subtree {
            mark(node, MATCH_ALL);
        }
        if inv.own {
            mark(node, MATCH);
        }
        if inv.parent
            && let Some(p) = ctx.node(node).and_then(|n| n.parent)
        {
            mark(p, MATCH);
        }
        // the nodes in `from`'s subtree, `depth` levels down at most, that `t` can match
        let below = |from: NodeId, t: &Targets, depth: u32, mark: &mut dyn FnMut(NodeId, u8)| {
            let mut stack = vec![(from, 0u32)];
            while let Some((id, d)) = stack.pop() {
                let Some(n) = ctx.node(id) else { continue };
                if d > 0 && t.matches(el(id)) {
                    mark(id, MATCH);
                }
                // (what is inside a node whose inside waits for its styles is all styled when it shows)
                if d < depth && (self.style_deferred.is_empty() || !self.style_deferred.contains(&id)) {
                    stack.extend(n.children.iter().map(|&c| (c, d + 1)));
                }
            }
        };
        if !inv.subtree {
            if let Some(t) = &inv.children {
                below(node, t, 1, &mut mark);
            }
            if let Some(t) = &inv.descendants {
                below(node, t, t.depth, &mut mark);
            }
        }
        if let Some(t) = &inv.siblings
            && let Some(p) = parent
        {
            for &sib in p.children.iter().skip_while(|&&c| c != node).skip(1) {
                if t.matches(el(sib)) {
                    mark(sib, MATCH);
                }
                if t.depth > 0 {
                    below(sib, t, t.depth, &mut mark);
                }
            }
        }
        if let Some(subtrees) = inv.all_siblings
            && let Some(p) = parent
        {
            p.children.iter().filter(|&&c| c != node).for_each(|&c| mark(c, subtree_bits(subtrees)));
        }
        if let Some(n) = ctx.node(node) {
            // a child list change: the children whose being first or last
            // differs from when they were styled, or all of them
            use rf_core::tree::dirty::SELECTORS;
            // the first place that changed, how many changes, and whether
            // the last one was a child that came
            let changed_at = || {
                // (`::before` and `::after` nodes are nobody's siblings)
                let counted = |ty: TypeId| self.generated == 0 || ty.0.wrapping_sub(self.generated) >= 2;
                let (mut start, mut changes, mut added) = (usize::MAX, 0usize, false);
                for (i, &c) in n.children.iter().enumerate() {
                    if ctx.node(c).is_some_and(|c| c.dirty & SELECTORS != 0 && counted(c.ty)) {
                        (start, changes, added) = (start.min(i), changes + 1, true);
                    }
                }
                match ctx.tree().removed_children() {
                    None => (start, changes) = (0, 2),
                    Some(list) => {
                        for r in list.iter().filter(|r| r.parent == node && counted(r.ty)) {
                            (start, changes, added) = (start.min(r.index as usize), changes + 1, false);
                        }
                    }
                }
                (start, changes, added)
            };
            // `:nth-child()`, the `-of-type` forms, `+` and `~`
            let places = inv.places.as_deref().map_or(&[][..], |p| &p[..]);
            let counted = places.iter().any(|r| matches!(r.place, rf_markup::Place::FromStart | rf_markup::Place::FromEnd));
            if counted || inv.later.is_some() {
                child_changes = Some(changed_at());
            }
            // (the places some rule asks for: first 1, last 2)
            let asked = places.iter().fold(0u8, |m, r| {
                m | match r.place {
                    rf_markup::Place::First => 1,
                    rf_markup::Place::Last => 2,
                    _ => 0,
                }
            });
            if asked != 0 {
                let (first, last) = self.edge_children(n, ctx);
                for &c in &n.children {
                    // (a new child is matched whole; a generated node is no child for selectors)
                    if ctx.node(c).is_none_or(|k| k.dirty & SELECTORS != 0 || (self.generated != 0 && k.ty.0.wrapping_sub(self.generated) < 2)) {
                        continue;
                    }
                    let was = c.index().and_then(|i| self.layouts.get(i)).and_then(Option::as_ref).filter(|l| l.id == c).map_or(!0, |l| l.edges);
                    let changed = was ^ edge_bits(Some(c) == first, Some(c) == last);
                    if changed & asked == 0 {
                        continue;
                    }
                    // (its own style again, with the rules it matched: the
                    // layout keeps what it is now, first or last)
                    edge_changed.push(c);
                    for r in places {
                        let bit = match r.place {
                            rf_markup::Place::First => 1,
                            rf_markup::Place::Last => 2,
                            _ => 0,
                        };
                        if changed & bit != 0 {
                            at_children.extend(r.fitting(el(c)).map(|at| (c, at)));
                        }
                    }
                }
            }
        }
        if let (Some((start, changes, added)), Some(n)) = (child_changes, ctx.node(node)) {
            let left_fits = |r: &rf_markup::SiblingRule| self.changed_child_fits(ctx, env, node, &mut n.children.iter().copied().filter(|&c| ctx.node(c).is_some_and(|k| k.dirty & rf_core::tree::dirty::SELECTORS != 0)), r);
            self.mark_child_changes(ctx, index, env, marks, inv, &n.children, start, changes, added, &left_fits);
        }
        for c in edge_changed {
            marks.entry(c).or_insert(0);
        }
        for (c, at) in at_children {
            self.mark_invalidation(ctx, index, env, marks, c, at);
        }
        // `:has()`: the subjects of the arguments that can see the change
        for &r in &inv.has {
            if let Some(rule) = index.has_rules().get(r as usize) {
                self.mark_has(ctx, index, env, marks, node, rule, None);
            }
        }
    }

    /// The child list `children` changed (as selectors see it): mark what
    /// the rules that count children (`:nth-child()`, the `-of-type`
    /// forms) and the rules with `+` and `~` restyle. `start`: the first
    /// place that changed; `changes`: how many places; `added`: the last
    /// change was a child that came; `left_fits`: can a child that came
    /// or went be the element left of the `+` or `~` of a rule.
    #[allow(clippy::too_many_arguments)]
    fn mark_child_changes(&self, ctx: &Context, index: &StyleIndex, env: &ElEnv, marks: &mut FastMap<NodeId, u8>, inv: &Invalidation, children: &[NodeId], start: usize, changes: usize, added: bool, left_fits: &dyn Fn(&rf_markup::SiblingRule) -> bool) {
        use rf_core::tree::dirty::SELECTORS;
        let el = |id: NodeId| El { ctx, id, env };
        // the children that were there before (a new child is matched
        // whole as a new node), with their places
        let old: Vec<(usize, NodeId)> = children.iter().copied().enumerate().filter(|&(_, c)| ctx.node(c).is_some_and(|c| c.dirty & SELECTORS == 0)).collect();
        if old.is_empty() {
            return;
        }
        // `:nth-child()` and the `-of-type` forms: the children such a
        // rule can match, and what the rule reaches from them. A rule that
        // counts from the start gives the children before the first change
        // the numbers they had: a row added at the end of a long list
        // styles no other row.
        for r in inv.places.as_deref().map_or(&[][..], |p| &p[..]) {
            let from = match r.place {
                rf_markup::Place::FromStart if changes > 0 => start,
                rf_markup::Place::FromStart | rf_markup::Place::FromEnd => 0,
                rf_markup::Place::First | rf_markup::Place::Last => continue,
            };
            for &(_, c) in old.iter().filter(|(i, _)| *i >= from) {
                for at in r.fitting(el(c)) {
                    self.mark_invalidation(ctx, index, env, marks, c, at);
                }
            }
        }
        // `+` and `~`: the children after the ones that came or went
        if changes == 0 {
            return;
        }
        for r in inv.later.as_deref().map_or(&[][..], |l| &l[..]) {
            // one change: the next ones only, as far as the rule reaches
            let (from, count) = match changes {
                1 => (start + added as usize, r.reach as usize),
                _ => (start, usize::MAX),
            };
            let mut later = old.iter().filter(|(i, _)| *i >= from && i - from < count).map(|&(_, c)| c).peekable();
            // a `~`: only a child that can be the element left of it
            if later.peek().is_none() || (!r.next && !left_fits(r)) {
                continue;
            }
            let own = Invalidation { own: true, generated: r.generated, ..Invalidation::default() };
            let below = r.below.as_ref().map(|t| Invalidation { descendants: Some(t.clone()), generated: r.generated, ..Invalidation::default() });
            for c in later {
                if r.own.as_ref().is_some_and(|t| t.matches(el(c))) {
                    self.mark_invalidation(ctx, index, env, marks, c, &own);
                }
                if let Some(below) = &below {
                    self.mark_invalidation(ctx, index, env, marks, c, below);
                }
            }
        }
    }

    /// Can a child that came to `parent` or went from it since the last
    /// update be the element left of the `+` or `~` of `rule`? `came`: the
    /// children that came.
    fn changed_child_fits(&self, ctx: &Context, env: &ElEnv, parent: NodeId, came: &mut dyn Iterator<Item = NodeId>, rule: &rf_markup::SiblingRule) -> bool {
        for c in came {
            if rule.left_fits(El { ctx, id: c, env }) {
                return true;
            }
        }
        let Some(list) = ctx.tree().removed_children() else { return true };
        let tag = |ty: TypeId| env.type_names.get(ty.0 as usize).map_or("", |s| &**s);
        list.iter().filter(|c| c.parent == parent).any(|c| {
            // (a `<show>` or a `<repeat>` that went: the children selectors saw were below it)
            let has = |name: &str| {
                let a = match name {
                    "class" => Some(atoms::CLASS),
                    "id" => Some(atoms::ID),
                    _ => ctx.lookup_atom(name),
                };
                a.is_some_and(|a| c.attrs & 1 << (a.0 % 64) != 0)
            };
            // (`<input type="date">` is a `date-picker` whose alias is `input`)
            let alias = (!c.alias.is_none()).then(|| env.atom_names.get(c.alias.0 as usize).map_or("", |s| &**s));
            c.changed
                || (c.deep && matches!(tag(c.ty), "show" | "repeat" | crate::html::ANONYMOUS))
                || rule.left_could_be(tag(c.ty), c.id.as_str(), c.class.as_str(), &has)
                || alias.is_some_and(|a| rule.left_could_be(a, c.id.as_str(), c.class.as_str(), &has))
        })
    }

    /// A change at `node` that the `:has()` argument `rule` can see: find
    /// the subjects, the nodes above (and before, with `+` or `~` in the
    /// argument) that the compound with the `:has()` fits, as far up as the
    /// argument reaches. Each one restyles what its rule reaches from it.
    /// `children`: the child list of `node` changed (None: `node` itself):
    /// children came at these places (None: some went too, anywhere).
    #[allow(clippy::too_many_arguments)]
    fn mark_has(&self, ctx: &Context, index: &StyleIndex, env: &ElEnv, marks: &mut FastMap<NodeId, u8>, node: NodeId, rule: &rf_markup::HasRule, children: Option<Option<&[usize]>>) {
        let el = |id: NodeId| El { ctx, id, env };
        let mut subjects: Vec<NodeId> = Vec::new();
        let mut subject = |s: NodeId| {
            self.names_in_use.tests.set(self.names_in_use.tests.get() + 1);
            if rule.is_subject(el(s)) {
                subjects.push(s);
            }
        };
        let mut up = rule.up;
        if let Some(places) = children {
            // the parent itself, and its children (one before the new
            // child can have `:has(+ ...)`)
            subject(node);
            if rule.siblings {
                let kids = ctx.node(node).map_or(&[][..], |n| &n.children);
                // Only the children before a place that changed, as far
                // as the argument reaches (`+`: the one before; `~`: all
                // before). A row that lands at the end of a long list asks
                // the row before it, not the list. (A `<show>` or a
                // `<repeat>` among them: its children stand in its place
                // for selectors, so all are asked.)
                let e = el(node);
                let near = places.filter(|_| rule.before != u32::MAX).and_then(|places| {
                    let mut near: Vec<NodeId> = Vec::new();
                    for &at in places {
                        let (mut k, mut left) = (at, rule.before);
                        while k > 0 && left > 0 {
                            k -= 1;
                            if e.is_structural(kids[k]) {
                                return None;
                            }
                            // (no sibling for selectors: `::before`, anonymous text)
                            if e.is_generated(kids[k]) || e.is_unseen(kids[k]) {
                                continue;
                            }
                            near.push(kids[k]);
                            left -= 1;
                        }
                    }
                    Some(near)
                });
                match near {
                    Some(near) => near.into_iter().for_each(&mut subject),
                    None => kids.iter().for_each(|&c| subject(c)),
                }
            }
            up = rule.up_from_parent();
        }
        // the levels above, `up` at most
        let (mut level, mut i) = (node, 0u32);
        loop {
            if rule.siblings
                && let Some(p) = ctx.node(level).and_then(|n| n.parent).and_then(|p| ctx.node(p))
            {
                p.children.iter().take_while(|&&c| c != level).for_each(|&c| subject(c));
            }
            if i >= up || i as usize >= rf_markup::MAX_DEPTH * 4 {
                break;
            }
            let Some(p) = ctx.node(level).and_then(|n| n.parent) else { break };
            subject(p);
            level = p;
            i += 1;
        }
        for s in subjects {
            self.mark_invalidation(ctx, index, env, marks, s, &rule.at_subject);
        }
    }

    /// The child list of `parent` changed: which `:has()` arguments
    /// (`rules`) can a child that was added or removed match? Only those
    /// can make a subject start or stop matching. `added`: look at the new
    /// children too (else only at the removed ones).
    fn has_rules_of_children(&self, ctx: &Context, env: &ElEnv, rules: &[rf_markup::HasRule], parent: NodeId, added: bool, fits: &mut Vec<bool>) {
        use rf_core::tree::dirty::SELECTORS;
        fits.clear();
        fits.resize(rules.len(), false);
        // the children taken out, as they were
        match ctx.tree().removed_children() {
            None => fits.fill(true),
            Some(list) => {
                let tag = |ty: TypeId| env.type_names.get(ty.0 as usize).map_or("", |s| &**s);
                let atom = |a: Atom| env.atom_names.get(a.0 as usize).map_or("", |s| &**s);
                // (what the bits of the properties say: see `rf_core::tree::attr_bits`)
                let has = |bits: u64| {
                    move |name: &str| {
                        let a = match name {
                            "class" => Some(atoms::CLASS),
                            "id" => Some(atoms::ID),
                            _ => ctx.lookup_atom(name),
                        };
                        a.is_some_and(|a| bits & 1 << (a.0 % 64) != 0)
                    }
                };
                for c in list.iter().filter(|c| c.parent == parent && (self.generated == 0 || c.ty.0.wrapping_sub(self.generated) >= 2)) {
                    for (rule, fit) in rules.iter().zip(fits.iter_mut()) {
                        // (below a child that had children: what it had
                        // there, or anything when that is not known)
                        *fit = *fit
                            || c.changed
                            || rule.could_match_with(tag(c.ty), c.id.as_str(), c.class.as_str(), &has(c.attrs))
                            || (!c.alias.is_none() && rule.could_match_with(atom(c.alias), c.id.as_str(), c.class.as_str(), &has(c.attrs)))
                            || (c.deep
                                && !rule.shallow
                                && c.below.as_ref().is_none_or(|below| below.iter().any(|b| rule.could_match_with(tag(b.ty), b.id.as_str(), b.class.as_str(), &has(b.attrs)) || (!b.alias.is_none() && rule.could_match_with(atom(b.alias), b.id.as_str(), b.class.as_str(), &has(b.attrs))))));
                    }
                }
            }
        }
        if !added {
            return;
        }
        // The new children. Only the rules whose argument names nothing
        // that the page does not have are asked: the names in use have
        // those of the new nodes already (`NamesInUse::follow`), and most
        // `:has()` rules of an app are for other screens. One look per
        // rule and update, not one per rule and kind of new node.
        let live: Vec<usize> = (0..rules.len()).filter(|&k| !fits[k] && rules[k].could_match_some(&|kind, name| self.names_in_use.may_have(ctx, env.type_names, env.atom_names, kind, name))).collect();
        self.names_in_use.tests.set(self.names_in_use.tests.get() + rules.len());
        if live.is_empty() {
            return;
        }
        let test = |id: NodeId, top: bool, fits: &mut Vec<bool>| {
            let e = El { ctx, id, env };
            let mut asked = 0;
            // (a rule that a node before this one fits is not asked again)
            for &k in &live {
                if fits[k] || !(top || !rules[k].shallow) {
                    continue;
                }
                asked += 1;
                let has = |name: &str| e.attr(name).is_some();
                fits[k] = rules[k].could_match_with(e.tag(), e.id(), e.attr("class"), &has) || e.tag_alias().is_some_and(|a| rules[k].could_match_with(a, e.id(), e.attr("class"), &has));
            }
            self.names_in_use.tests.set(self.names_in_use.tests.get() + asked);
        };
        // Alike nodes get the same answers: a rule asks for the tag, the
        // id, the classes and which properties are set. Of the rows of a
        // list that came, one of each kind is asked.
        let mut asked: FastMap<u64, Vec<(NodeId, bool)>> = FastMap::default();
        let named = |a: Atom| a == atoms::ID || a == atoms::CLASS;
        let unset = |v: &Value| *v == Value::Bool(false);
        let mut alike_asked = |id: NodeId, top: bool| {
            use std::hash::Hasher;
            let Some(n) = ctx.node(id) else { return true };
            let mut h = rf_util::FastHasher::default();
            h.write_u32(n.ty.0 << 1 | top as u32);
            h.write_u32(n.alias.0);
            for (a, v) in &n.props {
                h.write_u32(a.0 << 1 | unset(v) as u32);
                if named(*a)
                    && let Value::String(text) = v
                {
                    h.write(text.as_bytes());
                }
            }
            let same = |o: &rf_core::Node| o.ty == n.ty && o.alias == n.alias && o.props.len() == n.props.len() && o.props.iter().zip(&n.props).all(|(x, y)| x.0 == y.0 && if named(x.0) { x.1 == y.1 } else { unset(&x.1) == unset(&y.1) });
            let list = asked.entry(h.finish()).or_default();
            if list.iter().any(|&(o, o_top)| o_top == top && ctx.node(o).is_some_and(same)) {
                return true;
            }
            list.push((id, top));
            false
        };
        let mut stack: Vec<NodeId> = Vec::new();
        for &c in ctx.node(parent).iter().flat_map(|n| n.children.iter()) {
            if let Some(n) = ctx.node(c).filter(|n| n.dirty & SELECTORS != 0 && (self.generated == 0 || n.ty.0.wrapping_sub(self.generated) >= 2)) {
                if !alike_asked(c, true) {
                    test(c, true, fits);
                }
                stack.extend(n.children.iter().copied());
            }
        }
        // what is below them (the new nodes are styled anyway: a look at
        // each costs less than restyling what a rule that fits reaches)
        let all_known = |fits: &[bool]| live.iter().all(|&k| fits[k] || rules[k].shallow);
        let mut done = all_known(fits);
        while let Some(id) = stack.pop().filter(|_| !done) {
            if !alike_asked(id, false) {
                test(id, false, fits);
                done = all_known(fits);
            }
            stack.extend(ctx.node(id).iter().flat_map(|n| n.children.iter()));
        }
    }

    /// What the stylesheets give `node`: the cascade's winning values,
    /// converted to their property kinds, and the node's variables. Nodes
    /// of the same type that match the same rules under the same parent
    /// variables get the same sheet (a toolbar of buttons, the rows of a
    /// list): it is made once and shared.
    fn cascade<'a>(&mut self, ctx: &Context, pass: &mut StylePass<'a, '_>, index: &'a StyleIndex, node: NodeId, parent_vars: &Arc<Vars>, same_rules: Option<&[(u64, u32)]>) -> Arc<Sheet> {
        let ty = ctx.node(node).map_or(TypeId(0), |n| n.ty);
        let mut matched = std::mem::take(&mut pass.rules);
        match same_rules {
            // (only the variables above changed: the same rules match)
            Some(rules) => {
                matched.clear();
                matched.extend_from_slice(rules);
            }
            None => self.match_rules(ctx, pass, index, node, &mut matched),
        }
        self.make_sheet(ctx, pass, index, node, ty, parent_vars, matched)
    }

    /// The rules of the sheets that match `node`, in cascade order, into `matched`.
    fn match_rules<'a>(&mut self, ctx: &Context, pass: &mut StylePass<'a, '_>, index: &'a StyleIndex, node: NodeId, matched: &mut Vec<(u64, u32)>) {
        pass.matched += 1;
        let el = El { ctx, id: node, env: &ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: Some(&self.names_in_use) } };
        let filter = pass.synced.then_some(&pass.filter);
        {
            // (the stable rules once per chain of alike ancestors, see match_memo.rs)
            // (`below`: the chain that the nodes below this one hang on)
            let (chain, below) = match pass.synced {
                true => pass.memo.chain(el, pass.chain_ids.last().copied().unwrap_or(TOP)),
                false => (NO_CHAIN, NO_CHAIN),
            };
            pass.last_chain = (node, below);
            // (the other rules: only those that can match a node of this chain)
            let mut candidates = std::mem::take(&mut pass.candidates);
            let known = match pass.memo.get(chain) {
                Some((rules, can_match)) => {
                    pass.memo_hits += 1;
                    matched.clear();
                    matched.extend_from_slice(rules);
                    candidates.clear();
                    candidates.extend_from_slice(can_match);
                    #[cfg(test)]
                    {
                        // (the rules asked for this check do not count)
                        let counted = self.names_in_use.tests.get();
                        let mut fresh = Vec::new();
                        index.matching_stable_into(el, pass.viewport, filter, &mut fresh);
                        let mut fresh_candidates = Vec::new();
                        index.volatile_candidates(el, filter, &mut fresh_candidates);
                        self.names_in_use.tests.set(counted);
                        if fresh != *matched || fresh_candidates != candidates {
                            panic!("match memo: another result for node {node:?} chain {chain}: fresh {fresh:?} {fresh_candidates:?} kept {matched:?} {candidates:?}\n now: {}\n kept: {}", describe_chain(el), pass.memo.origin(chain));
                        }
                    }
                    true
                }
                None => {
                    index.matching_stable_into(el, pass.viewport, filter, matched);
                    if chain != NO_CHAIN {
                        index.volatile_candidates(el, filter, &mut candidates);
                        pass.memo.put(chain, matched, &candidates);
                        #[cfg(test)]
                        pass.memo.note_origin(chain, describe_chain(el));
                    }
                    chain != NO_CHAIN
                }
            };
            match known {
                true => {
                    // (tests: the candidates leave out no rule that matches)
                    #[cfg(test)]
                    let all = {
                        let counted = self.names_in_use.tests.get();
                        let mut all = matched.clone();
                        index.add_volatile(el, pass.viewport, filter, &mut all);
                        self.names_in_use.tests.set(counted);
                        all
                    };
                    index.add_candidates(el, pass.viewport, filter, &candidates, matched);
                    #[cfg(test)]
                    if all != *matched {
                        panic!("match memo: the candidates of node {node:?} chain {chain} leave out a rule: all {all:?} with candidates {matched:?}\n now: {}", describe_chain(el));
                    }
                }
                false => index.add_volatile(el, pass.viewport, filter, matched),
            }
            pass.candidates = candidates;
        }
        // (selectors match no anonymous text)
        if el.is_anonymous(node) {
            matched.clear();
        }
    }

    /// The sheet of `node` for the rules that match it (`matched`): one
    /// made before for the same rules under the same parent variables, or
    /// a new one.
    #[allow(clippy::too_many_arguments)]
    fn make_sheet<'a>(&mut self, ctx: &Context, pass: &mut StylePass<'a, '_>, index: &'a StyleIndex, node: NodeId, ty: TypeId, parent_vars: &Arc<Vars>, matched: Vec<(u64, u32)>) -> Arc<Sheet> {
        // (a sheet that reads `env(device-tilt-*)` is never shared: the
        // node reads it only when `convert_decl` makes it one now)
        if !self.tilt_nodes.is_empty() {
            self.tilt_nodes.remove(&node);
        }
        // (the declarations of the node's own style are part of the key:
        // the cards of a list that set the same `--rf-accent` share one sheet,
        // and so their subtrees share theirs)
        let press = match self.press.is_empty() {
            true => None,
            false => self.press.get(&node).cloned(),
        };
        // (`free_key`: without the variables, see below)
        let (key, free_key) = {
            use std::hash::Hasher;
            let mut h = rf_util::FastHasher::default();
            h.write_u32(ty.0);
            matched.iter().for_each(|m| h.write_u32(m.1));
            for d in press.iter().flat_map(|p| p.iter()) {
                h.write(d.name.as_bytes());
                h.write_u8(0xFF);
                h.write(d.value.as_bytes());
                h.write_u8(0xFE | d.important as u8);
            }
            let free = h.finish();
            h.write_usize(Arc::as_ptr(parent_vars) as usize);
            (h.finish(), free)
        };
        let same_own = |s: &Sheet| match (&s.own, &press) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || same_decls(a, b),
            _ => false,
        };
        let same = |s: &&Arc<Sheet>| s.ty == ty && Arc::ptr_eq(&s.parent_vars, parent_vars) && *s.rules == *matched && same_own(s);
        // Else a sheet made for the same rules under other variables,
        // when its values read none of them, or read the same values
        // (`Sheet::holds_for`): the insides of the cards of a feed, where
        // each card sets a color of its own. (Filed without the variables.)
        let free = |s: &&Arc<Sheet>| s.ty == ty && *s.rules == *matched && same_own(s) && s.holds_for(parent_vars);
        if let Some(sheet) = self.sheet_cache.get(&key).and_then(|list| list.iter().find(same)).or_else(|| self.sheet_cache.get(&free_key).and_then(|list| list.iter().find(free))) {
            let sheet = sheet.clone();
            pass.rules = matched;
            if !self.inheriting.is_empty() {
                self.inheriting.remove(&node);
            }
            return sheet;
        }
        // Else a sheet with values read from the nodes above (`font:
        // inherit` on every button of a web page) or from the node's
        // attributes (`attr()`: the `width` of every icon), made for a
        // node that read the same values.
        if let Some(found) = self.inherit_sheets.get(&free_key).and_then(|list| {
            list.iter().find(|e| free(&&e.sheet) && e.attrs.iter().all(|(a, value)| ctx.get_set(node, *a) == value.as_ref()) && e.reads.iter().all(|(prop, value)| self.inherit_value(ctx, node, *prop) == *value))
        }) {
            let sheet = found.sheet.clone();
            let props: Box<[Atom]> = found.reads.iter().map(|r| r.0).collect();
            // (a change of one of the attributes styles the node again)
            if !found.attrs.is_empty() {
                self.tree_nodes.insert(node);
            }
            pass.rules = matched;
            self.inheriting.insert(node, Some(props));
            return sheet;
        }
        self.totals.sheets += 1;
        let (own_vars, important, vals, mut inherits) = match &press {
            None => {
                let mut decls = std::mem::take(&mut pass.decls);
                let out = self.cascade_values(ctx, index, &matched, &[], parent_vars, node, ty, &mut pass.warnings, &mut decls);
                pass.decls = decls;
                out
            }
            Some(own) => self.cascade_values(ctx, index, &matched, own, parent_vars, node, ty, &mut pass.warnings, &mut Vec::new()),
        };
        let reads_above = inherits.reads();
        // (what each `inherit` and each `attr()` read, for the next node
        // like this one; not with the place among the siblings,
        // `sibling-index()`: that is this node's alone)
        let read: Option<InheritReads> = (reads_above && !inherits.any && !inherits.tilt).then(|| inherits.props.iter().map(|&prop| (prop, self.inherit_value(ctx, node, prop))).collect());
        let attrs: InheritReads = std::mem::take(&mut inherits.attrs).into_boxed_slice();
        if reads_above {
            self.inheriting.insert(node, (!inherits.any).then(|| inherits.props.into_boxed_slice()));
        } else if !self.inheriting.is_empty() {
            self.inheriting.remove(&node);
        }
        // a node without its own variables shares its parent's map
        let vars = own_vars.map_or_else(|| parent_vars.clone(), Arc::new);
        let reads = index.var_reads(&matched, press.as_deref().unwrap_or(&[]));
        let sheet = Arc::new(Sheet { rules: matched.as_slice().into(), reads, ty, values: vals.into(), important, parent_vars: parent_vars.clone(), vars, own: press });
        pass.rules = matched;
        if self.sheet_cache_len >= SHEET_CACHE_MAX {
            self.sheet_cache.clear();
            self.inherit_sheets.clear();
            self.sheet_cache_len = 0;
        }
        // (a sheet with a value read from a node above: kept with what it read)
        if let Some(reads) = read {
            let list = self.inherit_sheets.entry(free_key).or_default();
            if list.len() < FREE_SHEETS {
                list.push(InheritSheet { sheet: sheet.clone(), reads, attrs });
                self.sheet_cache_len += 1;
            }
        }
        if !reads_above && !inherits.tilt {
            self.sheet_cache.entry(key).or_default().push(sheet.clone());
            self.sheet_cache_len += 1;
            // (a few per kind of node: a value that each row sets anew fills no list)
            if sheet.reads != rf_markup::VarReads::All {
                let list = self.sheet_cache.entry(free_key).or_default();
                if list.len() < FREE_SHEETS {
                    list.push(sheet.clone());
                    self.sheet_cache_len += 1;
                }
            }
        }
        sheet
    }

    /// The starting style of `node`, a node that appears: its style with
    /// the rules of `@starting-style` blocks that match it (CSS
    /// Transitions 2). Its transitions start from there. None when no such
    /// rule matches it. Made only for a node with a transition that
    /// appears, in sheets that have such rules.
    fn starting_style(&mut self, ctx: &Context, pass: &mut StylePass, node: NodeId, parent: &Inherited, sheet: Option<&Sheet>) -> Option<ComputedStyle> {
        let index = pass.inputs.index?;
        let env = ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: node, names: None };
        let el = El { ctx, id: node, env: &env };
        let mut matched = Vec::new();
        index.matching_into(el, pass.viewport, None, &mut matched);
        // (the same rules as the node's own style: no starting rule matched)
        if sheet.is_some_and(|s| *s.rules == *matched) {
            return None;
        }
        let ty = ctx.node(node).map_or(TypeId(0), |n| n.ty);
        let mut decls = Vec::new();
        let own = self.press.get(&node).cloned();
        let (_, important, values, _) = self.cascade_values(ctx, index, &matched, own.as_deref().unwrap_or(&[]), &parent.vars, node, ty, &mut pass.warnings, &mut decls);
        let rem = if node == pass.root { f32::NAN } else { self.root_font };
        let mut env = self.len_env(0.0, rem, pass.viewport);
        env.dark = pass.inputs.dark;
        Some(style::compute_layered_split(ctx, node, &parent.text, &values, important, &env, &mut pass.warnings, &mut |_, _| {}))
    }

    /// `::first-line` and `::first-letter` (first_line.rs): the parts of
    /// the nodes styled in this update, then the text node each node with
    /// parts styles. A text node whose parts changed is laid out again.
    /// Also the `::placeholder` parts (placeholder.rs): a field below a
    /// node whose part changed is laid out again.
    fn sync_first_lines(&mut self, ctx: &Context, inputs: &StyleInputs, restyled: &[(NodeId, Option<bool>)], types: TextTypes, viewport: (f32, f32)) {
        use crate::first_line::{HostParts, TextPart};
        use rf_markup::Generated;
        let mut changed = false;
        let mut placeholders = Vec::new();
        match inputs.index.filter(|i| i.has_text_pseudo()) {
            None => {
                changed = true;
                self.first.hosts.clear();
                placeholders.extend(self.first.placeholders.drain().map(|(n, _)| n));
            }
            Some(index) => {
                // 1. the rules that fit each styled node
                // (node, its ::first-line rules, its ::first-letter rules,
                // its ::placeholder rules)
                type Found = (NodeId, [Vec<(u64, u32)>; 3]);
                let mut found: Vec<Found> = Vec::new();
                {
                    let names = self.names(ctx);
                    let env = ElEnv { type_names: &names.types, atom_names: &names.atoms, states: inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: NodeId::NULL, names: None };
                    for &(host, _) in restyled {
                        if ctx.node(host).is_none() {
                            continue;
                        }
                        let el = El { ctx, id: host, env: &env };
                        let mut all: [Vec<(u64, u32)>; 3] = Default::default();
                        for (k, which) in [Generated::FirstLine, Generated::FirstLetter, Generated::Placeholder].into_iter().enumerate() {
                            index.text_pseudo_matched(el, which, viewport, &mut all[k]);
                        }
                        if all.iter().any(|m| !m.is_empty()) || self.first.hosts.contains_key(&host) || self.first.placeholders.contains_key(&host) {
                            found.push((host, all));
                        }
                    }
                }
                // 2. their styles: as the style of a child of the node
                let mut warnings = Vec::new();
                let mut decls = Vec::new();
                for (host, [line, letter, placeholder]) in found {
                    let base = match self.layout_style(host) {
                        Some(cs) if [&line, &letter, &placeholder].iter().any(|m| !m.is_empty()) => cs.text,
                        _ => {
                            changed |= self.first.hosts.remove(&host).is_some();
                            if self.first.placeholders.remove(&host).is_some() {
                                placeholders.push(host);
                            }
                            continue;
                        }
                    };
                    let ty = ctx.node(host).map_or(TypeId(0), |n| n.ty);
                    let vars = self.vars_of(host).cloned().unwrap_or_default();
                    let mut env = self.len_env(base.font_size, self.root_font, viewport);
                    env.dark = inputs.dark;
                    // (the style, and whether the rules set the color)
                    let mut part = |frame: &mut FrameState, matched: &[(u64, u32)], parent: &TextStyle| {
                        if matched.is_empty() {
                            return None;
                        }
                        let (_, important, vals, _) = frame.cascade_values(ctx, index, matched, &[], &vars, host, ty, &mut warnings, &mut decls);
                        let color = vals.iter().any(|(a, _)| *a == atoms::COLOR);
                        Some((style::compute_layered_split(ctx, NodeId::NULL, parent, &vals, important, &env, &mut warnings, &mut |_, _| {}), color))
                    };
                    let text_part = |(cs, _): (ComputedStyle, bool)| TextPart { text: cs.text, background: cs.paint.background };
                    let line = part(self, &line, &base).map(text_part);
                    // (the first letter is inside the first line)
                    let letter = part(self, &letter, line.as_ref().map_or(&base, |l| &l.text)).map(text_part);
                    let ph = part(self, &placeholder, &base).map(|(cs, color)| crate::placeholder::Part { base, text: cs.text, color, opacity: cs.paint.opacity, background: cs.paint.background });
                    if self.first.placeholders.get(&host) != ph.as_ref() {
                        match ph {
                            Some(ph) => self.first.placeholders.insert(host, ph),
                            None => self.first.placeholders.remove(&host),
                        };
                        placeholders.push(host);
                    }
                    if line.is_none() && letter.is_none() {
                        changed |= self.first.hosts.remove(&host).is_some();
                        continue;
                    }
                    let parts = HostParts { base, line, letter };
                    if self.first.hosts.get(&host).is_none_or(|old| **old != parts) {
                        self.first.hosts.insert(host, Arc::new(parts));
                        changed = true;
                    }
                }
                for w in warnings {
                    self.warn(w);
                }
            }
        }
        // the fields at or below a node whose ::placeholder part changed
        // are laid out again
        if !placeholders.is_empty() {
            self.first.placeholders.retain(|&h, _| ctx.node(h).is_some());
            for h in placeholders {
                self.fields_below_dirty(ctx, types, h);
            }
        }
        // 3. the text node of each: found again when the tree or a style changed
        let version = ctx.structure_version();
        if !changed && version == self.first.structure && restyled.is_empty() {
            return;
        }
        self.first.structure = version;
        self.first.hosts.retain(|&h, _| ctx.node(h).is_some());
        let mut hosts: Vec<NodeId> = self.first.hosts.keys().copied().collect();
        // (outer nodes first: their parts apply first)
        rf_util::sort::sort_by_key(&mut hosts, |&h| std::iter::successors(Some(h), |&n| ctx.node(n)?.parent).count());
        let mut targets: FastMap<NodeId, Vec<Arc<crate::first_line::HostParts>>> = FastMap::default();
        for h in hosts {
            if let Some(t) = self.first_text(ctx, types, h) {
                targets.entry(t).or_default().push(self.first.hosts[&h].clone());
            }
        }
        let same = |a: Option<&Vec<Arc<HostParts>>>, b: Option<&Vec<Arc<HostParts>>>| match (a, b) {
            (Some(a), Some(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y)),
            (None, None) => true,
            _ => false,
        };
        let old = std::mem::take(&mut self.first.targets);
        for (&t, parts) in &targets {
            if !same(old.get(&t), Some(parts)) {
                self.layout_dirty.push(t);
            }
        }
        for &t in old.keys() {
            if !targets.contains_key(&t) && ctx.node(t).is_some() {
                self.layout_dirty.push(t);
            }
        }
        self.first.targets = targets;
        // a text with a first line, or a span in it, that was styled: the
        // colors of the first line are made with the text (a new color
        // alone does not lay a text out again)
        for &(n, _) in restyled {
            let mut at = n;
            for _ in 0..16 {
                if self.first.targets.contains_key(&at) {
                    self.layout_dirty.push(at);
                    break;
                }
                match ctx.node(at).and_then(|x| x.parent) {
                    Some(p) if self.layout_style(at).is_some_and(|s| s.inline) || is_kind(ctx, at, types.span) => at = p,
                    _ => break,
                }
            }
        }
    }

    /// Lay out again the text fields at and below `node` (the field of a
    /// widget is a few nodes down; a large subtree is not walked).
    fn fields_below_dirty(&mut self, ctx: &Context, types: TextTypes, node: NodeId) {
        let mut stack = vec![node];
        let mut seen = 0;
        while let Some(n) = stack.pop() {
            seen += 1;
            if seen > 64 {
                return;
            }
            if is_kind(ctx, n, types.input) {
                self.layout_dirty.push(n);
            }
            stack.extend(ctx.node(n).map_or(&[][..], |k| &k.children[..]).iter().rev());
        }
    }

    /// The text node whose first line is the first formatted line of
    /// `host`: `host` itself when it is a text node (not a field, not a
    /// piece of a text), else the first text in its flow, through boxes
    /// with `display: block` (as in CSS). None when the flow starts with
    /// something else (a picture, a flex box).
    fn first_text(&self, ctx: &Context, types: TextTypes, host: NodeId) -> Option<NodeId> {
        let cs = self.layout_style(host)?;
        if cs.layout.display == L::Display::None || cs.inline {
            return None;
        }
        if is_kind(ctx, host, types.text) {
            return (!is_kind(ctx, host, types.input) && !is_kind(ctx, host, types.span)).then_some(host);
        }
        if cs.layout.display != L::Display::Block {
            return None;
        }
        /// What the flow of a block starts with.
        enum Start {
            Text(NodeId),
            /// No line: look at the next child.
            Empty,
            /// Not a line of text.
            Other,
        }
        fn walk(frame: &FrameState, ctx: &Context, types: TextTypes, node: NodeId, depth: u32) -> Start {
            for &c in ctx.node(node).map_or(&[][..], |n| n.children.as_slice()) {
                let Some(cs) = frame.layout_style(c) else { continue };
                if cs.layout.display == L::Display::None || cs.layout.position.out_of_flow() {
                    continue;
                }
                if is_kind(ctx, c, types.text) {
                    return if is_kind(ctx, c, types.input) { Start::Other } else { Start::Text(c) };
                }
                if cs.layout.display != L::Display::Block || depth > 32 {
                    return Start::Other;
                }
                match walk(frame, ctx, types, c, depth + 1) {
                    Start::Empty => {}
                    other => return other,
                }
            }
            Start::Empty
        }
        match walk(self, ctx, types, host, 0) {
            Start::Text(t) => Some(t),
            _ => None,
        }
    }

    /// One declaration the cascade gave `node` (of type `ty`), converted to
    /// its property's kind and pushed to `vals`. `inherits` is set when the
    /// value is read from a node above.
    ///
    /// A value that `var()` gave (the cascade's value is owned then) or
    /// `attr()` gave and that its property cannot hold is invalid at
    /// computed-value time: the property is unset, with no warning, as in
    /// browsers (a page's `--accent: 0 156 171` is no mistake where it is
    /// read as a color). The log has it at the debug level.
    #[allow(clippy::too_many_arguments)]
    fn convert_decl(&mut self, ctx: &Context, node: NodeId, ty: TypeId, name: &str, value: Cow<str>, warnings: &mut Vec<String>, inherits: &mut Reads, vals: &mut Vec<(Atom, Value)>) {
        let mut substituted = matches!(value, Cow::Owned(_));
        if name == "all" {
            self.all_values(ctx, node, &value, warnings, inherits, vals);
            return;
        }
        // `attr()`, `sibling-index()`, `sibling-count()`: the value is this
        // node's alone (`content` reads attr() of its own, generated.rs)
        let value = if name != "content" && crate::tree_values::uses_tree(&value) {
            self.tree_nodes.insert(node);
            let mut reads = crate::tree_values::TreeReads::default();
            let generated = self.generated;
            let counted = |c: NodeId| generated == 0 || ctx.node(c).is_none_or(|n| n.ty.0.wrapping_sub(generated) >= 2);
            let put_in = crate::tree_values::substitute(ctx, node, &value, &counted, &mut reads);
            inherits.any |= reads.siblings;
            for r in reads.attrs {
                if !inherits.attrs.iter().any(|a| a.0 == r.0) {
                    inherits.attrs.push(r);
                }
            }
            substituted = true;
            match put_in {
                // a longhand of a shorthand that waited for them: split it now
                Some(v) if v.starts_with('\u{1}') => match rf_markup::resolve_pending(name, &v) {
                    Some(v) => Cow::Owned(v),
                    None => return,
                },
                Some(v) => Cow::Owned(v),
                None => return,
            }
        } else {
            value
        };
        // `env(device-tilt-x)` and `-y`: the tilt now (tilt.rs)
        let tilted = crate::tilt::reads_tilt(&value);
        let value = match tilted {
            true => {
                self.tilt_nodes.insert(node);
                inherits.tilt = true;
                substituted = true;
                Cow::Owned(crate::tilt::substitute(&value, self.tilt))
            }
            false => value,
        };
        let atom = match self.names.get(name) {
            Some(a) => *a,
            None => {
                // (a name that is an atom for another reason, an event or a
                // keyword, is no property: it is not kept, as a type with
                // the property may be registered later)
                let a = ctx.lookup_atom(name).filter(|a| ctx.registry().is_property_of_some_type(*a) || ctx.is_free_attribute(*a));
                if a.is_some() || ctx.lookup_atom(name).is_none() {
                    self.names.insert(name.to_string(), a);
                }
                a
            }
        };
        let Some(a) = atom else {
            warnings.push(format!("CSS: unknown property '{name}'"));
            return;
        };
        // inherit, initial, unset, revert
        if let Some(keyword) = css_wide(&value) {
            if let Some(v) = self.wide_value(ctx, node, a, keyword, inherits) {
                vals.push((a, v));
            }
            return;
        }
        let per_prop = self.converted.entry((ty, a)).or_default();
        let v = match per_prop.get(value.as_ref()) {
            Some(v) => v.clone(),
            None => {
                let v = match ctx.convert(node, a, &Value::from(value.as_ref())) {
                    Ok(v) => Some(Converted::One(v)),
                    Err(rf_core::Error::UnknownProperty { .. }) => None, // fine: the rule also matched other node types
                    // a shorthand with a value its own property cannot hold: its longhands
                    Err(e) => match split_shorthand(ctx, node, name, &value) {
                        Some(parts) if !substituted || parts.iter().all(|(a, v)| holds_late(*a, v)) => Some(Converted::Many(parts)),
                        _ if substituted => {
                            rf_util::log_debug!("css", "{name}: {value}: {e} (var() gave it: the property is unset)");
                            None
                        }
                        _ => {
                            warnings.push(format!("CSS: {name}: {value}: {e}"));
                            None
                        }
                    },
                };
                // (a value with the tilt in it changes 30 times a second: not kept)
                if !tilted {
                    if per_prop.len() > 1024 {
                        per_prop.clear();
                    }
                    per_prop.insert(value.into_owned(), v.clone());
                }
                v
            }
        };
        match v {
            Some(Converted::One(v)) => vals.push((a, v)),
            Some(Converted::Many(parts)) => vals.extend(parts.iter().cloned()),
            None => {}
        }
    }

    /// `all: <keyword>`: the keyword for every CSS property of the base
    /// `node` type (see `outside_all`). The declarations after it in the
    /// cascade's list win over these values.
    fn all_values(&mut self, ctx: &Context, node: NodeId, value: &str, warnings: &mut Vec<String>, inherits: &mut Reads, vals: &mut Vec<(Atom, Value)>) {
        let Some(keyword) = css_wide(value) else {
            warnings.push(format!("CSS: all: {value}: only inherit, initial, unset, revert and revert-layer"));
            return;
        };
        // revert: as if nothing were declared (the cascade has dropped what came before)
        if keyword == 3 {
            return;
        }
        let Some(base) = ctx.registry().node_type().and_then(|t| ctx.registry().get(t)) else { return };
        let names: Vec<Atom> = base.props.iter().map(|p| p.name).filter(|&a| ctx.atom_name(a).is_some_and(|n| !outside_all(&n))).collect();
        for a in names {
            if let Some(v) = self.wide_value(ctx, node, a, keyword, inherits) {
                vals.push((a, v));
            }
        }
    }

    /// Typed custom properties (`@property`) that move: in a transition of
    /// their own, or in keyframes that set them. Returns the node's values
    /// and variables with the moving values in place (the cascade again,
    /// with them as the strongest declarations), or `None` when none moves.
    #[allow(clippy::too_many_arguments)]
    fn move_vars(&mut self, ctx: &Context, pass: &mut StylePass, id: NodeId, parent: &Inherited, vars: &Arc<Vars>, transition: Option<&Arc<str>>, animation: Option<&Arc<str>>) -> Option<Moved> {
        if transition.is_none() && animation.is_none() {
            self.animator.clear_vars(id);
            return None;
        }
        let rem = if id == pass.root { parent.text.font_size } else { self.root_font };
        let env = self.len_env(parent.text.font_size, rem, pass.viewport);
        let inputs = crate::animate::VarInputs {
            vars,
            transition,
            animation,
            typed: &pass.inputs.registered.typed,
            keyframes: pass.inputs.keyframes,
            env: &env,
            now: pass.inputs.now,
        };
        let (moving, running) = self.animator.move_vars(id, &inputs, &mut pass.warnings);
        pass.any_running |= running;
        if running {
            pass.running.push(id);
        }
        if running || !moving.is_empty() {
            self.var_movers.insert(id);
        } else if !self.var_movers.is_empty() {
            self.var_movers.remove(&id);
        }
        if moving.is_empty() {
            return None;
        }
        let index = pass.inputs.index?;
        let strongest: Vec<Declaration> = moving.into_iter().map(|(name, value)| Declaration { name: name.to_string(), value, important: true, pos: Default::default() }).collect();
        let el = El { ctx, id, env: &ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: None } };
        let mut matched = Vec::new();
        index.matching_into(el, pass.viewport, None, &mut matched);
        let ty = ctx.node(id).map_or(TypeId(0), |n| n.ty);
        // (the press point first: the moving values are stronger)
        let strongest: Vec<Declaration> = self.press.get(&id).into_iter().flat_map(|p| p.iter().cloned()).chain(strongest).collect();
        let (own, important, vals, _) = self.cascade_values(ctx, index, &matched, &strongest, &parent.vars, id, ty, &mut pass.warnings, &mut Vec::new());
        Some((vals.into(), important, own.map_or_else(|| parent.vars.clone(), Arc::new)))
    }

    /// The cascade of the rules `matched` and the `inline` declarations
    /// for `node` (of type `ty`), converted: (the node's own variables,
    /// the values, whether a value is read from a node above). `decls` is
    /// scratch.
    #[allow(clippy::too_many_arguments)]
    fn cascade_values<'d>(
        &mut self,
        ctx: &Context,
        index: &'d StyleIndex,
        matched: &[(u64, u32)],
        inline: &'d [Declaration],
        parent_vars: &Vars,
        node: NodeId,
        ty: TypeId,
        warnings: &mut Vec<String>,
        decls: &mut Vec<rf_markup::Won<'d>>,
    ) -> (Option<Vars>, usize, Vec<(Atom, Value)>, Reads) {
        let own = index.cascade_matched(matched, inline, parent_vars, decls);
        let mut vals = Vec::with_capacity(decls.len());
        let mut inherits = Reads::default();
        // (the important ones come last: see `cascade_matched`)
        let mut important = usize::MAX;
        for (name, value, imp) in decls.drain(..) {
            if imp && important == usize::MAX {
                important = vals.len();
            }
            self.convert_decl(ctx, node, ty, name, value, warnings, &mut inherits, &mut vals);
        }
        (own, important.min(vals.len()), vals, inherits)
    }

    /// A press at the window point (x, y) on `node`: the nodes from it up
    /// whose `:active` state a rule reacts to (they are restyled for the
    /// press anyway) get `--rf-press-x` and `--rf-press-y`, the point in px from
    /// the top left corner of their border box, with the scrolling and the
    /// transforms undone. Their subtrees inherit the values. Call it after
    /// the press set the `:active` state (`invalidate_states`).
    pub(crate) fn press_point(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, x: f32, y: f32) {
        let mut cur = Some(node);
        while let Some(n) = cur {
            cur = ctx.node(n).and_then(|n| n.parent);
            if self.state_changes.get(&n).is_none_or(|bits| bits & rf_markup::state::ACTIVE == 0) {
                continue;
            }
            let (px, py) = self.point_in_box(ctx, scroll, n, x, y);
            // (two decimals: enough for a pixel, and short text)
            let (px, py) = (format!("{}px", (px * 100.0).round() / 100.0), format!("{}px", (py * 100.0).round() / 100.0));
            self.set_own_var(n, "--rf-press-x", Some(&px));
            self.set_own_var(n, "--rf-press-y", Some(&py));
        }
    }

    /// Set a custom property (`--name`) of the node's own style, or take
    /// it away (None). It is stronger than the rules of the sheets, the
    /// subtree inherits it, and `var()` reads it. Only the node and what is
    /// below it are styled again. A node with no own custom property costs
    /// nothing: the map has no entry for it.
    pub(crate) fn set_own_var(&mut self, node: NodeId, name: &str, value: Option<&str>) {
        self.set_own_decl(node, name, value, false);
    }

    /// Set a declaration of the node's own style (the `style` attribute)
    /// that goes through the cascade, or take it away (None): a custom
    /// property, a CSS-wide keyword (`color: inherit`), or an `!important`
    /// one, which wins over `!important` rules. Plain values are set on
    /// the node instead (`Ui::set_style`).
    pub(crate) fn set_own_decl(&mut self, node: NodeId, name: &str, value: Option<&str>, important: bool) {
        let old = self.press.get(&node);
        if old.is_none() && value.is_none() {
            return;
        }
        let mut decls: Vec<Declaration> = old.map(|d| d.iter().filter(|d| d.name != name).cloned().collect()).unwrap_or_default();
        if let Some(v) = value {
            decls.push(Declaration { name: name.into(), value: v.trim().to_string(), important, pos: Default::default() });
        }
        if old.is_some_and(|o| **o == *decls) {
            return;
        }
        match decls.is_empty() {
            true => self.press.remove(&node),
            false => self.press.insert(node, decls.into()),
        };
        self.press_dirty.push(node);
    }

    /// The value of `prop` at `node` as of the last update: an
    /// `!important` one of the sheets, else the one set on the node, else
    /// the sheets' (not the type's default).
    pub(crate) fn declared(&self, ctx: &Context, node: NodeId, prop: Atom) -> Option<Value> {
        let sheet = self.sheets.get(node.index()?).and_then(Option::as_ref).filter(|_| self.layout(node).is_some());
        sheet.and_then(|s| s.important_value(prop)).or_else(|| ctx.get_set(node, prop)).or_else(|| sheet.and_then(|s| s.value(prop))).cloned()
    }

    /// Some node has declarations of its own that go through the cascade.
    pub(crate) fn any_own_decls(&self) -> bool {
        !self.press.is_empty()
    }

    /// The node has declarations of its own that go through the cascade.
    pub(crate) fn has_own_decls(&self, node: NodeId) -> bool {
        !self.press.is_empty() && self.press.contains_key(&node)
    }

    /// The custom properties of the node's own style: (name, value).
    pub(crate) fn own_vars(&self, node: NodeId) -> Vec<(String, String)> {
        match self.press.is_empty() {
            true => Vec::new(),
            false => self.press.get(&node).map(|d| d.iter().filter(|d| d.name.starts_with("--")).map(|d| (d.name.clone(), d.value.clone())).collect()).unwrap_or_default(),
        }
    }

    /// The value a CSS-wide keyword (see `css_wide`) stands for at `node`.
    /// `None`: as if nothing were declared (`revert`: the type's default
    /// and what is inherited). `inherits` is set when the value was read
    /// from a node above.
    fn wide_value(&self, ctx: &Context, node: NodeId, prop: Atom, keyword: u8, inherits: &mut Reads) -> Option<Value> {
        // (a rule may match node types without the property)
        let info = ctx.type_info(node)?.property(prop)?;
        let inherited = info.flags & rf_core::flags::INHERITED != 0;
        // the default of the base type `node`: what CSS calls the initial value
        let initial = || {
            let base = ctx.registry().node_type().and_then(|t| ctx.registry().get(t)).and_then(|t| t.property(prop));
            Some(base.unwrap_or(info).default.clone())
        };
        match keyword {
            3 => None,
            1 => initial(),
            2 if !inherited => initial(),
            // the parent's computed value
            _ if style::inherits_computed(prop) => Some(Value::Null),
            // what the nearest node above declares, read again here
            _ => {
                inherits.props.push(prop);
                self.inherit_value(ctx, node, prop)
            }
        }
    }

    /// What `prop: inherit` gives `node`: what the nearest node above
    /// declares, else the initial value.
    fn inherit_value(&self, ctx: &Context, node: NodeId, prop: Atom) -> Option<Value> {
        let info = ctx.type_info(node)?.property(prop)?;
        let inherited = info.flags & rf_core::flags::INHERITED != 0;
        let initial = || {
            let base = ctx.registry().node_type().and_then(|t| ctx.registry().get(t)).and_then(|t| t.property(prop));
            Some(base.unwrap_or(info).default.clone())
        };
        let Some(parent) = ctx.node(node)?.parent else { return initial() };
        self.declared_above(ctx, parent, prop, inherited).or_else(initial)
    }

    /// The value `node` declares for `prop` (set on it, from the sheets, or
    /// its type's default); for an inherited property that it does not
    /// declare, what the nearest node above declares.
    ///
    /// A length in `em`, `ch` or `ex` is made px with the font size of the
    /// node that declares it: CSS inherits the computed value, so the
    /// font size of the node below does not count. (Percentages stay: in
    /// CSS too they are computed values.)
    fn declared_above(&self, ctx: &Context, mut node: NodeId, prop: Atom, inherited: bool) -> Option<Value> {
        let node_type = ctx.registry().node_type();
        loop {
            let sheet = node.index().and_then(|i| self.sheets.get(i)).and_then(Option::as_ref);
            if let Some(v) = sheet.and_then(|s| s.important_value(prop)).or_else(|| ctx.get_set(node, prop)).or_else(|| sheet.and_then(|s| s.value(prop))) {
                use rf_core::LengthUnit as U;
                if let Value::Length(l) = v
                    && matches!(l.unit, U::Em | U::Ch | U::Ex)
                    && let Some(font) = node.index().and_then(|i| self.layouts.get(i)?.as_ref()).filter(|l| l.id == node).map(|l| l.style.text.font_size)
                {
                    let per = if l.unit == U::Em { 1.0 } else { 0.5 };
                    return Some(Value::Length(rf_core::Length::px(l.value * per * font)));
                }
                return Some(v.clone());
            }
            if !inherited {
                return ctx.type_default(node, prop);
            }
            // a type that sets the inherited property itself
            if let Some(info) = ctx.type_info(node).and_then(|t| t.property(prop)).filter(|i| Some(i.declared_by) != node_type) {
                return Some(info.default.clone());
            }
            node = ctx.node(node)?.parent?;
        }
    }

    /// What lengths are measured against (`em` and `rem` as given; the
    /// root's line height, the window and `env()` of this frame).
    fn len_env(&self, em: f32, rem: f32, viewport: (f32, f32)) -> rf_core::LenEnv {
        let mut env = rf_core::LenEnv::new(em, rem, viewport);
        if self.root_lh > 0.0 {
            env.rlh = self.root_lh;
        }
        env.css_env = self.css_env;
        env.scale = self.line_scale();
        env
    }

    /// Device pixels per px for the widths of lines (1 before the target
    /// said).
    fn line_scale(&self) -> f32 {
        if self.pixel_scale > 0.0 { self.pixel_scale } else { 1.0 }
    }

    /// A new pixel scale: when a style has a border, an outline or a
    /// column rule, its width in device pixels may change, and every node
    /// is styled again (rare: a window moved to another screen).
    pub(crate) fn scale_changed(&mut self) {
        if self.units_used & rf_core::LenEnv::LINES != 0 {
            self.restyle = true;
        }
    }

    /// True when a sheet reads `env(device-tilt-*)`.
    pub(crate) fn reads_tilt(&self) -> bool {
        !self.tilt_nodes.is_empty()
    }

    /// Set what `env(device-tilt-*)` reads. Only the nodes whose sheets
    /// read it are matched again (their sheets are their own).
    pub(crate) fn set_tilt(&mut self, tilt: Option<[f32; 2]>) {
        if tilt == self.tilt {
            return;
        }
        self.tilt = tilt;
        self.press_dirty.extend(self.tilt_nodes.iter().copied());
    }

    /// True when a style reads `env()`.
    pub(crate) fn reads_env(&self) -> bool {
        !self.env_nodes.is_empty()
    }

    /// Set what CSS `env()` reads. Only the nodes whose styles read
    /// `env()` are styled again.
    pub(crate) fn set_css_env(&mut self, css_env: rf_core::CssEnv) {
        // (the tilt is not read by the length math: see `set_tilt`)
        let css_env = rf_core::CssEnv { device_tilt: None, ..css_env };
        if css_env == self.css_env {
            return;
        }
        self.css_env = css_env;
        if !self.env_nodes.is_empty() {
            // (the shared styles were measured with the old values)
            self.computed.clear();
            self.style_dirty.extend(self.env_nodes.iter().copied());
        }
    }

    /// The content box size of the nearest container above `id` (from the
    /// last layout; NaN where it is not known).
    fn container_of(&self, ctx: &Context, id: NodeId) -> Option<(f32, f32)> {
        let mut cur = ctx.node(id)?.parent;
        while let Some(p) = cur {
            if let Some(c) = self.containers.get(&p).filter(|c| !c.scroll) {
                return Some(c.size);
            }
            cur = ctx.node(p)?.parent;
        }
        None
    }

    /// Turn the page background of the HTML preset on (see `Canvas`).
    pub(crate) fn set_canvas_body(&mut self, body: Option<TypeId>) {
        self.canvas.body = body;
        self.restyle = true;
    }

    /// The page background of the HTML preset (see `Canvas`): the root
    /// takes the background of `body` (or white) when it has none, and
    /// `body` then has none. When the background of `body` changes, the
    /// root is styled again.
    fn canvas_style(&mut self, ctx: &Context, root: NodeId, id: NodeId, cs: &mut Arc<ComputedStyle>, window: (f32, f32)) {
        if id == root {
            self.canvas.own = cs.paint.background >> 24 != 0 || cs.paint.gradient_to != 0;
            if !self.canvas.own {
                Arc::make_mut(cs).paint.background = self.canvas.from_body.unwrap_or(CANVAS_DEFAULT);
            }
            let visible = is_viewport(cs, window);
            if visible != self.canvas.root_visible {
                // (body keeps its own overflow again, or gives it away)
                self.canvas.root_visible = visible;
                let body = self.canvas.body;
                for &c in ctx.node(root).map_or(&[][..], |n| &n.children[..]) {
                    if is_kind(ctx, c, body) {
                        // (its own style only: the rules it matches are the same)
                        self.own_dirty.push(c);
                    }
                }
            }
            return;
        }
        if !is_kind(ctx, id, self.canvas.body) || ctx.node(id).is_none_or(|n| n.parent != Some(root)) {
            return;
        }
        // the overflow of body goes to the viewport when the root has none
        let overflow = if self.canvas.root_visible { cs.own_overflow() } else { None };
        if overflow.is_some() {
            Arc::make_mut(cs).drop_overflow();
        }
        if overflow != self.canvas.overflow_from_body {
            self.canvas.overflow_from_body = overflow;
            self.own_dirty.push(root);
        }
        if !self.canvas.own {
            // (a gradient or an image stays on the body)
            let bg = (cs.paint.background >> 24 != 0 && cs.paint.gradient_to == 0).then_some(cs.paint.background);
            if bg.is_some() {
                Arc::make_mut(cs).paint.background = 0;
            }
            if bg != self.canvas.from_body {
                self.canvas.from_body = bg;
                // (the root takes it: its own style again, in one more
                // round; no rule matches another node for it)
                self.own_dirty.push(root);
            }
        }
    }

    /// After a layout: note the new sizes of the containers. True when a
    /// size changed what a `@container` rule says; the nodes inside such a
    /// container are then marked for a new style.
    fn settle_containers(&mut self, index: &StyleIndex) -> bool {
        let mut changed = false;
        for (&id, c) in self.containers.iter_mut() {
            let placed = id.index().and_then(|i| self.layouts.get(i)).and_then(Option::as_ref).filter(|l| l.id == id && l.placed);
            let size = match placed {
                Some(l) if c.inline_only => (l.content.width, f32::NAN),
                Some(l) => (l.content.width, l.content.height),
                None => (f32::NAN, f32::NAN),
            };
            let same = (size.0.to_bits(), size.1.to_bits()) == (c.size.0.to_bits(), c.size.1.to_bits());
            if same && c.state != u64::MAX {
                continue;
            }
            c.size = size;
            let state = index.container_state(&c.names, size);
            if state != c.state {
                c.state = state;
                self.style_dirty.insert(id);
                changed = true;
            }
        }
        changed
    }

    /// The `container-type: scroll-state` containers: the direction of
    /// their last scroll (`scroll-state(scrolled: ...)`) and the
    /// directions they can scroll to (`scrollable`), from the scroll
    /// offsets of now and the last layout. A container whose state changed
    /// has the nodes inside styled again; true when one did. A scroll that
    /// keeps its direction changes nothing: a scroll styles nothing again
    /// until it turns.
    fn settle_scroll_states(&mut self, scroll: &HashMap<NodeId, (f32, f32)>) -> bool {
        use rf_markup::ScrollState as S;
        if !self.containers.values().any(|c| c.scroll) {
            return false;
        }
        let mut changed = false;
        let ids: Vec<NodeId> = self.containers.iter().filter(|(_, c)| c.scroll).map(|(&id, _)| id).collect();
        for id in ids {
            let at = scroll.get(&id).copied().unwrap_or((0.0, 0.0));
            let (mx, my) = self.max_scroll(id);
            let Some(c) = self.containers.get_mut(&id) else { continue };
            let mut state = c.scroll_state;
            let (dx, dy) = (at.0 - c.scroll_at.0, at.1 - c.scroll_at.1);
            if dx != 0.0 || dy != 0.0 {
                let pick = |d: f32, less: u8, more: u8| if d > 0.0 { more } else if d < 0.0 { less } else { 0 };
                state.scrolled = pick(dx, S::LEFT, S::RIGHT) | pick(dy, S::TOP, S::BOTTOM);
                c.scroll_at = at;
            }
            // (half a pixel of slack: the scroll range is in whole pixels)
            let can = |on: bool, bit: u8| if on { bit } else { 0 };
            state.scrollable = can(at.1 > 0.5, S::TOP) | can(at.1 < my - 0.5, S::BOTTOM) | can(at.0 > 0.5, S::LEFT) | can(at.0 < mx - 0.5, S::RIGHT);
            if state != c.scroll_state {
                c.scroll_state = state;
                self.style_dirty.insert(id);
                changed = true;
            }
        }
        changed
    }

    /// Compute the style of one node from what its parent hands down.
    /// `unseen`: no selector can see what changed (a text, a color set on
    /// the node), so the node still matches the rules it matched before
    /// and the cascade's result is reused. Returns what its children
    /// inherit, and whether that changed (false: the children's styles
    /// stay what they are, unless something of their own changed).
    fn style_node(&mut self, ctx: &Context, pass: &mut StylePass, id: NodeId, parent: &Inherited, unseen: bool) -> (Inherited, Inherit) {
        let i = id.index().unwrap();
        let (sheet, mut vars) = match pass.inputs.index {
            Some(index) => {
                // (a node that inherits a declared value reads it again: its
                // sheet is made again, from the rules it matched before)
                let reads_above = !self.inheriting.is_empty() && self.inheriting.contains_key(&id);
                // Not matched again: the same rules match. A sheet whose
                // values read no variable is kept when the variables above
                // changed; one that reads them is made again from its rules
                // (unless a `style()` query reads the variables to match).
                let old = self.sheets[i].clone().filter(|_| unseen);
                let style_queries = index.has_style_queries();
                let kept = old.clone().filter(|s| !reads_above && (Arc::ptr_eq(&s.parent_vars, &parent.vars) || (!style_queries && s.holds_for(&parent.vars))));
                let sheet = match kept {
                    Some(s) => s,
                    None => {
                        let same_rules = old.as_ref().filter(|_| !style_queries).map(|s| &s.rules[..]);
                        let s = self.cascade(ctx, pass, index, id, &parent.vars, same_rules);
                        self.sheets[i] = Some(s.clone());
                        s
                    }
                };
                // (a sheet that reads no variable has none of its own: the
                // node has its parent's)
                let vars = if sheet.reads == rf_markup::VarReads::All { sheet.vars.clone() } else { parent.vars.clone() };
                (Some(sheet), vars)
            }
            None => (None, parent.vars.clone()),
        };
        // the same variables as before: keep the old map, so that the
        // sheets made with it below stay valid
        if let Some(Some(old)) = self.vars.get(i)
            && pass.same_vars(old, &vars)
        {
            vars = old.clone();
        }
        let first: &[(Atom, Value)] = sheet.as_deref().map_or(&[], |s| &s.values);
        let first_important = sheet.as_deref().map_or(0, |s| s.important);
        // The properties every node is asked for, found in one pass over
        // the sheet's values and one over the node's own (which win, but
        // for the sheet's `!important` ones); the type's defaults are kept
        // per type.
        let mut own: [Option<&Value>; OWN_PROPS.len()] = [None; OWN_PROPS.len()];
        let node_props = ctx.node(id).map_or(&[][..], |n| &n.props);
        for (a, v) in first[..first_important].iter().chain(node_props).chain(&first[first_important..]) {
            if let Some(k) = own_prop(*a) {
                own[k] = Some(v);
            }
        }
        // `aria-modal="true"` (an attribute: only on the node)
        let aria_modal = pass.aria_modal.is_some_and(|am| node_props.iter().any(|(a, v)| *a == am && matches!(v, Value::String(s) if &**s == "true")));
        let ty = ctx.node(id).map_or(TypeId(0), |n| n.ty);
        let defaults = match self.type_defaults.get(ty.0 as usize).and_then(Option::as_ref) {
            Some(d) => d.clone(),
            None => {
                let d: Arc<[Option<Value>; OWN_PROPS.len()]> = Arc::new(OWN_PROPS.map(|a| ctx.type_default(id, a)));
                if self.type_defaults.len() <= ty.0 as usize {
                    self.type_defaults.resize(ty.0 as usize + 1, None);
                }
                self.type_defaults[ty.0 as usize] = Some(d.clone());
                d
            }
        };
        // (set on the node, else CSS, else the type's default)
        let prop = |k: usize| own[k].or(defaults[k].as_ref());
        // (without the `animations` feature style changes jump, and the animator is left out)
        let animations = cfg!(feature = "animations");
        // (a longhand of them is set: nearly never)
        let transition = motion(true, prop(OWN_TRANSITION), own[OWN_TRANSITION_PARTS].is_some(), first, node_props).filter(|_| animations);
        let animation = motion(false, prop(OWN_ANIMATION), own[OWN_ANIMATION_PARTS].is_some(), first, node_props).filter(|_| animations);
        // (most apps register no typed custom property: nothing is done)
        let moved = match pass.inputs.registered.typed.is_empty() {
            true => None,
            false => self.move_vars(ctx, pass, id, parent, &vars, transition.as_ref(), animation.as_ref()),
        };
        if let Some((_, _, moved_vars)) = &moved {
            vars = moved_vars.clone();
        }
        let values: &[(Atom, Value)] = moved.as_ref().map_or(first, |(v, _, _)| v);
        let important = moved.as_ref().map_or(first_important, |m| m.1);
        let lookup = |a: Atom| values.iter().rev().find(|(x, _)| *x == a).map(|(_, v)| v.clone());
        // (the root's own font size is its `rem`: see `compute_layered`)
        let rem = if id == pass.root { f32::NAN } else { self.root_font };
        let mut env = self.len_env(0.0, rem, pass.viewport);
        env.dark = pass.inputs.dark;
        if !self.containers.is_empty() && pass.inputs.index.is_some_and(|i| i.has_container_queries()) {
            env.container = self.container_of(ctx, id).unwrap_or(pass.viewport);
        }
        // Alike nodes (the same type and sheet, the same inherited text, the
        // same style properties set on the node itself) get one shared
        // style: it is computed once (see `ComputeCache`).
        // (not a form control of a page made as a widget: its alias changes its style, see `rf_core::style::control_box`)
        let alike = moved.is_none() && transition.is_none() && animation.is_none() && id != pass.root && (self.contained.is_empty() || !self.contained.contains_key(&id)) && ctx.node(id).is_none_or(|n| n.alias.is_none());
        let found = match alike {
            true => self.computed.get(ty, sheet.as_ref(), node_props, &parent.text, &env),
            false => None,
        };
        let hit = found.is_some();
        let from_cache = found.as_ref().map_or(std::ptr::null(), |f| Arc::as_ptr(&f.0));
        let mut cs = match found {
            Some((style, used)) => {
                env.used.set(used);
                style
            }
            None => {
                self.totals.computed += 1;
                let warned = pass.warnings.len();
                let computed = &mut self.computed;
                let mut cs = Arc::new(style::compute_layered_split(ctx, id, &parent.text, values, important, &env, &mut pass.warnings, &mut |a, used| computed.learn(a, used)));
                // `ch`, `ex`, `cap` or `ic`: measured in the node's font, then
                // the style again with them (rare)
                if env.used.get() & rf_core::LenEnv::FONT != 0
                    && let Some(set) = &pass.font_set
                {
                    let units = font_units(pass.fonts, set, &cs.text);
                    if units != env.font {
                        env.font = units;
                        let mut again = Vec::new();
                        cs = Arc::new(style::compute_layered_split(ctx, id, &parent.text, values, important, &env, &mut again, &mut |_, _| {}));
                    }
                }
                // (the first node of a kind teaches which of its values are style properties)
                if alike && pass.warnings.len() == warned && self.computed.known(node_props) {
                    // (one copy: the style the last node of this kind got, when it is the same)
                    if let Some(c) = self.style_cache.get(&ComputeCache::key(ty, sheet.as_ref())).filter(|c| ***c == *cs) {
                        cs = c.clone();
                    }
                    self.computed.put(ty, sheet.as_ref(), node_props, &parent.text, &env, &cs);
                }
                cs
            }
        };
        self.units_used |= env.used.get();
        // (the nodes that read `env()`: a new `CssEnv` styles them again)
        if env.used.get() & rf_core::LenEnv::ENV != 0 {
            self.env_nodes.insert(id);
        } else if !self.env_nodes.is_empty() {
            self.env_nodes.remove(&id);
        }
        // (the nodes that read the window's size: a new size styles them again)
        if env.used.get() & VIEWPORT_UNITS != 0 {
            self.viewport_nodes.insert(id);
        } else if !self.viewport_nodes.is_empty() {
            self.viewport_nodes.remove(&id);
        }
        if id == pass.root {
            // A new `rem` or `rlh`: a node that uses it may sit below a node
            // whose children inherit the same as before, where this walk
            // stops. Style every node again in one more round (rare).
            let lh = cs.text.line_px();
            if (self.root_font.to_bits() != cs.text.font_size.to_bits() && self.units_used & rf_core::LenEnv::REM != 0) || (self.root_lh.to_bits() != lh.to_bits() && self.units_used & rf_core::LenEnv::RLH != 0) {
                self.style_dirty.insert(id);
            }
            self.root_font = cs.text.font_size;
            self.root_lh = lh;
        }
        if !self.contained.is_empty() && self.contained.contains_key(&id) {
            // the container of a sandboxed document: nothing of it is
            // drawn or hit outside this box, whatever the styles say, and
            // what sticks out of it is nothing a scroll container (the
            // viewport) around it can scroll to
            // (as `overflow: clip`)
            let cs = Arc::make_mut(&mut cs);
            cs.paint.clip = true;
            if cs.layout.overflow == L::Overflow::Visible {
                cs.layout.overflow = L::Overflow::Hidden;
                cs.scroll.axes = style::ScrollStyle::CLIPPED;
            }
        }
        if let Some(set) = &pass.font_set {
            remember_family(ctx, pass.fonts, set, &cs.text);
        }
        if self.canvas.body.is_some() {
            self.canvas_style(ctx, pass.root, id, &mut cs, pass.viewport);
        }
        if id == pass.root {
            // the root fills the viewport unless sized explicitly (like html, body { height: 100% })
            let viewport = is_viewport(&cs, pass.viewport);
            let cs = Arc::make_mut(&mut cs);
            // (the window is the border box, also of a content box: `body`
            // of a page of the HTML preset)
            let pb = if cs.layout.content_box { cs.layout.padding_border(Some(pass.viewport.0)) } else { L::Size { width: 0.0, height: 0.0 } };
            if cs.layout.size.width == L::Dimension::Auto {
                cs.layout.size.width = L::Dimension::Px((pass.viewport.0 - pb.width).max(0.0));
            }
            if cs.layout.size.height == L::Dimension::Auto {
                cs.layout.size.height = L::Dimension::Px((pass.viewport.1 - pb.height).max(0.0));
            }
            // the root is the viewport: it scrolls what does not fit, unless
            // the `overflow` of `body` is hidden or clip
            self.viewport = viewport.then_some(id);
            if viewport {
                cs.viewport_overflow(self.canvas.overflow_from_body.filter(|_| self.canvas.body.is_some()));
            }
            cs.layout.reorient();
        }
        // set on the node, else CSS, else the node type's own default
        let important_value = |a: Atom| values[important..].iter().rev().find(|(x, _)| *x == a).map(|(_, v)| v.clone());
        let explicit = |a: Atom| important_value(a).or_else(|| ctx.get_set(id, a).cloned()).or_else(|| lookup(a)).or_else(|| ctx.type_default(id, a));
        // named timelines (nearly no node declares one)
        if own[OWN_TIMELINES].is_some() || (!self.timelines.is_empty() && self.timelines.contains_key(&id)) {
            let text = |a: Atom| match explicit(a) {
                Some(Value::String(s)) if !s.trim().is_empty() => Some(s.to_string()),
                _ => None,
            };
            let declared = crate::timeline::Declared::parse(text, &mut pass.warnings);
            let old = self.timelines.get(&id);
            if old != Some(&declared) && !(old.is_none() && declared.is_empty()) {
                self.timelines_version += 1;
                if declared.is_empty() {
                    self.timelines.remove(&id);
                } else {
                    self.timelines.insert(id, declared);
                }
            }
        }
        let now = pass.inputs.now;
        let (mut transform_animating, mut origin_animated, mut layout_animating) = (false, false, false);
        let mut moves = crate::animate::Moves::Still;
        let mut waits_to_move = false;
        let no_transform = cs.paint.transform.is_none();
        // the sheets have `@starting-style` rules (few do)
        let starting = pass.inputs.index.is_some_and(|x| x.state_bits() & rf_markup::state::STARTING != 0);
        // Keyframe animations first, then transitions: the CSS cascade puts
        // running transitions above animations (see `Animator::apply`).
        // `cascaded`: the style without the animations, the transitions' target.
        let cascaded = (transition.is_some() && animation.is_some()).then(|| cs.clone());
        let mut animated = 0;
        // As on the web, a node that is not shown (`display: none`, or a
        // node above it is) runs no keyframe animation: they are
        // cancelled, and start anew when it shows again. (A transition of
        // `display` with `allow-discrete` may keep it shown: then it is
        // known below, after the transitions.)
        let not_shown = parent.hidden
            || (cs.layout.display == L::Display::None && !self.animator.is_held(id) && !transition.as_ref().is_some_and(|t| self.animator.holds_display(t, &mut pass.warnings)));
        match &animation {
            Some(_) if not_shown => self.animator.hide(id, now),
            Some(a) => {
                // (`em` in keyframes: the node's font size; for `font-size`, the parent's)
                let mut node_env = self.len_env(cs.text.font_size, self.root_font, pass.viewport);
                node_env.lh = cs.text.line_px();
                node_env.font = env.font;
                node_env.dark = if cs.text.rare != 0 { cs.text.rare().dark(pass.inputs.dark) } else { pass.inputs.dark };
                let mut font_env = self.len_env(parent.text.font_size, self.root_font, pass.viewport);
                font_env.lh = parent.text.line_px();
                let env = crate::animate::KeyframeEnv { node: &node_env, font_size: &font_env, vars: &vars };
                let r = self.animator.animate(id, Arc::make_mut(&mut cs), a, pass.inputs.keyframes, now, env, &mut pass.warnings);
                self.units_used |= node_env.used.get() | font_env.used.get();
                // (keyframes with `vh`: the node follows the window's size)
                if (node_env.used.get() | font_env.used.get()) & VIEWPORT_UNITS != 0 {
                    self.viewport_nodes.insert(id);
                }
                pass.any_running |= r.any;
                if r.any {
                    pass.running.push(id);
                }
                transform_animating |= r.transform;
                layout_animating |= r.layout;
                origin_animated = r.origin;
                animated = r.fields;
                moves = moves.and(r.moves);
                waits_to_move = r.waits_to_move;
            }
            _ => self.animator.stop_animations(id, now),
        }
        match &transition {
            Some(t) => {
                let specs = self.animator.specs(t, &mut pass.warnings);
                // A node that appears (it is new, or it or a node above it
                // was `display: none`) has no style to start from: its
                // starting style is that (CSS Transitions 2). A node that a
                // transition keeps shown (`allow-discrete`) does not appear.
                let shown_before = self.layouts[i].as_ref().or_else(|| self.before.get(i)?.as_ref()).filter(|l| l.id == id).map(|l| !l.hidden);
                let appears = (!parent.hidden && cs.layout.display != L::Display::None && shown_before != Some(true) && !self.animator.is_held(id)) || (!self.appearing.is_empty() && self.appearing.contains(&id));
                if appears && self.appeared.len() < APPEARED_MAX {
                    self.appeared.push(id);
                }
                let start = match appears && starting {
                    true => self.starting_style(ctx, pass, id, parent, sheet.as_deref()),
                    false => None,
                };
                // (a node with no transitions before: from the style it was shown with)
                let shown = self.layouts[i].as_ref().or_else(|| self.before.get(i)?.as_ref()).filter(|l| l.id == id && !l.hidden).map(|l| &*l.style);
                let before = if appears { crate::animate::Before::Starting(start.as_ref()) } else { crate::animate::Before::Last(shown) };
                // (the size in the box that `width` and `height` measure)
                let content_box = cs.layout.content_box;
                let last = self
                    .layout(id)
                    .or_else(|| self.before.get(i)?.as_ref().filter(|l| l.id == id && l.placed))
                    .map(|l| if content_box { (l.content.width, l.content.height) } else { (l.rect.width, l.rect.height) });
                let r = self.animator.apply(id, Arc::make_mut(&mut cs), cascaded.as_deref(), animated, parent.hidden, &specs, now, last, before);
                pass.any_running |= r.any;
                if r.any {
                    pass.running.push(id);
                }
                transform_animating |= r.transform;
                layout_animating |= r.layout;
                moves = moves.and(r.moves);
                let glide = crate::animate::layout_glide(&specs);
                // (the box a placed node has in its parent now)
                let placed = || {
                    let r = match self.layouts[i].as_ref() {
                        Some(l) => self.local.borrow().rects.get(i).copied().flatten().filter(|_| l.id == id && l.placed)?.rect,
                        // (styled again after `invalidate`: where it was before)
                        None => self.before.get(i)?.as_ref().filter(|l| l.id == id && l.placed).and(self.before_rects.get(i).copied().flatten())?.rect,
                    };
                    Some([r.x, r.y, r.width, r.height])
                };
                if self.glides.set(id, glide, placed) {
                    self.kept.touch(id);
                }
            }
            _ => {
                self.animator.clear(id, now);
                if self.glides.set(id, None, || None) {
                    self.kept.touch(id);
                }
            }
        }
        // (a width that moves in an animation or a transition is whole
        // device pixels too)
        if pass.running.last() == Some(&id) && Arc::make_mut(&mut cs).snap_line_widths(self.line_scale()) {
            self.units_used |= rf_core::LenEnv::LINES;
        }
        // CSS blockification: the anonymous text the HTML preset makes for
        // loose text and inline elements has no box in a flex or grid
        // container: its pieces are the container's items. A span among
        // boxes that holds only white space is left out, as CSS leaves out
        // white space between items.
        if let Some(display) = self.blockified(ctx, pass.types, id, &cs) {
            Arc::make_mut(&mut cs).layout.display = display;
        }
        // (after the transitions: one with `allow-discrete` may keep the node shown)
        let hidden = parent.hidden || cs.layout.display == L::Display::None;
        if hidden && animation.is_some() {
            self.animator.hide(id, now);
        }
        if cs.paint.transform.as_ref().is_some_and(|t| t.preserve_3d) {
            self.spaces = true;
        }
        if no_transform && !origin_animated && cs.paint.transform.is_some()
            && let Some(t) = &mut Arc::make_mut(&mut cs).paint.transform
        {
            // an animation brought a transform: now its origin matters
            // (unless the keyframes set the origin too)
            t.origin = style::transform_origin(explicit(atoms::TRANSFORM_ORIGIN), &mut pass.warnings);
        }
        if !transform_animating {
            // no CSS animation moves it: does the app, frame after frame?
            let before = self.layouts[i].as_ref().or_else(|| self.before.get(i)?.as_ref()).filter(|l| l.id == id).map(|l| &l.style.paint.transform);
            transform_animating = match before {
                Some(before) if *before != cs.paint.transform => self.code_moves.changed(id, now),
                _ => !self.code_moves.is_empty() && self.code_moves.is_moving(id, now),
            };
        }
        if waits_to_move {
            self.will_move.insert(id);
        } else if !self.will_move.is_empty() {
            self.will_move.remove(&id);
        }
        match moves {
            crate::animate::Moves::Within(reach) if transform_animating => {
                self.reaches.insert(id, reach);
            }
            _ if !self.reaches.is_empty() => {
                self.reaches.remove(&id);
            }
            _ => {}
        }
        // `content-visibility` on a box (nearly no node has it): what is
        // inside may be skipped. Text, pictures and native widgets have
        // nothing inside that the layout sees.
        if cs.content_visibility != style::ContentVisibility::Visible || !self.skips.is_empty() {
            let leaf = text_leaf(ctx, id, pass.types, &self.layouts) || is_kind(ctx, id, pass.types.svg) || is_kind(ctx, id, ctx.registry().find(atoms::IMAGE)) || pass.inputs.native.is_some_and(|n| n.borrow().has(id));
            let kind = if leaf { style::ContentVisibility::Visible } else { cs.content_visibility };
            if self.skips.set(ctx, id, kind) {
                self.layout_dirty.push(id);
            }
        }
        // a container for `@container` rules (nearly no node is one)
        if cs.layout.contain & style::CONTAIN_QUERY != 0 {
            let names = match explicit(atoms::CONTAINER_NAME) {
                Some(Value::String(s)) => s,
                _ => Arc::from(""),
            };
            let inline_only = cs.layout.contain & 0x02 == 0;
            // (no size bits: `container-type: scroll-state`)
            let scroll = cs.layout.contain & 0x03 == 0;
            match self.containers.get_mut(&id) {
                Some(c) if c.names == names && c.inline_only == inline_only && c.scroll == scroll => {}
                // (the next look at the sizes styles the nodes inside again)
                Some(c) => (c.names, c.inline_only, c.scroll, c.state) = (names, inline_only, scroll, u64::MAX),
                None => {
                    let unknown = (f32::NAN, f32::NAN);
                    // A node styled before that becomes a container: the
                    // nodes inside were matched against another container
                    // (or none), and this pass may not style them again.
                    // The next look at the sizes styles them again. (A new
                    // node's insides are styled after it, with this state.)
                    let styled_before = self.layouts[i].as_ref().is_some_and(|l| l.id == id);
                    let state = match pass.inputs.index {
                        Some(_) if styled_before => u64::MAX,
                        Some(index) => index.container_state(&names, unknown),
                        None => 0,
                    };
                    // (a scroll-state container starts where it is: no scroll yet)
                    let scroll_at = pass.inputs.scroll.get(&id).copied().unwrap_or((0.0, 0.0));
                    self.containers.insert(id, Container { names, inline_only, size: unknown, state, scroll, scroll_at, scroll_state: rf_markup::ScrollState::default() });
                }
            }
        } else if !self.containers.is_empty() && self.containers.remove(&id).is_some() && pass.inputs.index.is_some_and(|i| i.has_container_queries()) {
            // the rules that asked for it no longer hold for the nodes inside
            self.style_dirty.insert(id);
        }
        let cursor = match prop(OWN_CURSOR) {
            Some(Value::Atom(c)) => *c,
            _ => parent.cursor,
        };
        // (a node that leaves, `Ui::remove`, takes no input)
        let inert = parent.inert || matches!(prop(OWN_INERT), Some(Value::Bool(true))) || (pass.inputs.exiting && pass.inputs.states.get(&id).is_some_and(|s| s & rf_markup::state::EXITING != 0));
        // `pointer-events` is inherited, and a node can set `auto` again;
        // `disabled` and `inert` hold for everything below
        let mut pointer = parent.pointer;
        match own[OWN_POINTER_EVENTS] {
            Some(Value::Atom(atoms::NONE)) => pointer |= POINTER_NONE,
            Some(Value::Atom(_)) => pointer &= !POINTER_NONE,
            // (a type whose default is `none`)
            _ if parent.pointer & POINTER_NONE == 0 && matches!(defaults[OWN_POINTER_EVENTS], Some(Value::Atom(atoms::NONE))) => pointer |= POINTER_NONE,
            _ => {}
        }
        if inert || matches!(prop(OWN_DISABLED), Some(Value::Bool(true))) {
            pointer |= POINTER_OFF;
        }
        if matches!(prop(OWN_DISABLED), Some(Value::Bool(true))) && matches!(own[OWN_CURSOR], Some(Value::Atom(c)) if *c != atoms::AUTO) {
            pointer |= POINTER_DISABLED_CURSOR;
            self.disabled_cursors = true;
        }
        let ignores = pointer != 0;
        let text = cs.text;
        // drawn out of tree order, or moved by scrolling (nearly no node is)
        // (the root is where it is: it is the window)
        // the top layer: placed against the window whatever is above it
        // (a span has no box: it cannot be in it; a node of a sandboxed
        // document cannot be in it either: it would leave the container)
        let mut top = id != pass.root
            && matches!(prop(OWN_TOP_LAYER), Some(Value::Bool(true)))
            && !(flows(ctx, id, pass.types, (cs.inline, atomic(&cs), no_box(&cs))) && in_text_above(ctx, id, pass.types, &self.layouts))
            && !self.in_contained(ctx, id);
        // `transition: overlay ... allow-discrete`: a node that leaves the
        // top layer stays there until the transition ends
        if let Some(t) = &transition
            && (self.animator.is_held(id) || (!top && !self.top.is_empty() && self.top.contains_key(&id)))
        {
            let specs = self.animator.specs(t, &mut pass.warnings);
            top = self.animator.hold_overlay(id, &specs, self.top.contains_key(&id), top, now);
        }
        if top {
            if cs.layout.position != L::Position::Fixed {
                let cs = Arc::make_mut(&mut cs);
                cs.layout.position = L::Position::Fixed;
                cs.layout.reorient();
            }
            if !self.top.contains_key(&id) {
                self.top_next += 1;
                self.top.insert(id, self.top_next);
                self.top_joined.push(id);
            }
        } else if !self.top.is_empty() {
            self.top.remove(&id);
        }
        let declared_fixed = cs.layout.position == L::Position::Fixed && id != pass.root;
        // CSS: a transform above a fixed node is its containing block; it
        // is then placed and drawn like an absolute node (the walk up is
        // for fixed nodes only)
        // The same holds inside a sandboxed document: a fixed node is
        // drawn from the window's corner, above the page and past every
        // clip, so it would leave the document's container.
        if declared_fixed && !top && (self.under_transform(ctx, id) || self.in_contained(ctx, id)) {
            let cs = Arc::make_mut(&mut cs);
            cs.layout.position = L::Position::Absolute;
            cs.layout.reorient();
        }
        let fixed = cs.layout.position == L::Position::Fixed && id != pass.root;
        // an absolute box of a web page: its containing block may be above
        // its parent, and past a box that clips (`escapes`, gap 560)
        let abs_web = pass.types.anonymous.is_some() && id != pass.root && cs.layout.position == L::Position::Absolute && cs.layout.display != L::Display::None;
        if abs_web {
            if self.abs_web.insert(id) {
                self.abs_log.push(id);
            }
            // (placed by containing.rs: no part of its parent's scroll size)
            if !self.escapes.is_empty() && self.escapes.contains_key(&id) && !cs.layout.placed_later {
                Arc::make_mut(&mut cs).layout.placed_later = true;
            }
        } else if !self.abs_web.is_empty() && self.abs_web.remove(&id) {
            self.abs_log.push(id);
        }
        let has_transform = holds_fixed(&cs);
        // (a sticky node is drawn above what scrolls under it: it is lifted
        // too; so is a node that an anchor places, which moves with it)
        let anchored = id != pass.root && cs.layout.position.out_of_flow() && cs.anchor.as_ref().is_some_and(|a| a.places());
        if anchored || !self.anchors.is_empty() || cs.anchor.is_some() || !self.anchor_named.is_empty() {
            self.note_anchor(id, &cs, anchored);
        }
        // (on a web page an absolute node with an inset: its containing
        // block may be above its parent, containing.rs)
        let in_block = pass.types.anonymous.is_some() && !anchored && id != pass.root && cs.layout.position == L::Position::Absolute && cs.layout.display != L::Display::None && {
            let i = &cs.layout.inset;
            [i.left, i.right, i.top, i.bottom].iter().any(|d| *d != L::Dimension::Auto)
        };
        if in_block {
            // (a node new here was styled with a layout change: it is laid out)
            self.cb_nodes.insert(id);
        } else if !self.cb_nodes.is_empty() && self.cb_nodes.remove(&id) {
            self.cb_static.remove(&id);
        }
        let sticky = (cs.sticky || anchored) && id != pass.root;
        let stacked = fixed || sticky || (cs.z_index.is_some() && id != pass.root);
        // a positioned node without a z-index: drawn after the in-flow
        // boxes when an in-flow sibling follows it (`lift_positioned`).
        // CSS paints a node in the flow that is a stacking context by an
        // opacity below 1, a transform or an effect (filter,
        // backdrop-filter, the glass material, a mask, clip-path, a blend
        // mode, isolation) in the same layer, in tree order: so it is
        // drawn over a lifted absolute sibling before it (`contexts`).
        let shown = !stacked && id != pass.root && cs.layout.display != L::Display::None;
        let declared = cs.positioned || cs.layout.position.out_of_flow();
        let context = shown && !declared && (cs.paint.opacity < 1.0 || cs.paint.transform.is_some() || cs.paint.effects.is_some());
        let positioned = shown && (declared || context);
        // (what makes a node in-flow content for its positioned siblings)
        let flow_of = |s: &ComputedStyle| (s.layout.display == L::Display::None, s.layout.position.out_of_flow(), s.layout.display == L::Display::Contents, s.contents_box);
        let old_flow = self.layouts[i].as_ref().filter(|l| l.id == id).map(|l| flow_of(&l.style));
        let old_stacked = self.lifted.contains(&id) && !self.auto_lifted.contains(&id);
        if positioned != self.positioned.contains(&id) || (!self.positioned.is_empty() && (old_flow != Some(flow_of(&cs)) || old_stacked != stacked || context != self.contexts.contains(&id))) {
            self.positioned_dirty = true;
            self.lift_changed.push(id);
            if positioned {
                self.positioned.insert(id);
            } else {
                self.positioned.remove(&id);
                self.auto_lifted.remove(&id);
            }
            if context {
                self.contexts.insert(id);
            } else {
                self.contexts.remove(&id);
            }
        }
        let lifted = stacked || (positioned && self.auto_lifted.contains(&id));
        if lifted != self.lifted.contains(&id) {
            self.lift_log.push(id);
        }
        let attached = cs.paint.deco.as_ref().is_some_and(|d| !d.attach.is_empty());
        for (set, on) in [(&mut self.lifted, lifted), (&mut self.fixed, fixed), (&mut self.sticky, sticky), (&mut self.declared_fixed, declared_fixed), (&mut self.attached, attached)] {
            if on {
                set.insert(id);
            } else if !set.is_empty() {
                set.remove(&id);
            }
        }
        // a span in a text node (or a text node with `display: inline` in
        // one) has no box of its own: it is part of the text around it
        let span = flows(ctx, id, pass.types, (cs.inline, atomic(&cs), no_box(&cs))) && in_text_above(ctx, id, pass.types, &self.layouts);
        // the pointer can point at a piece of text that does something
        // (a link): one with a handler of its own
        let ignores = ignores || (span && !takes_pointer(ctx, id));
        // (a node of a sandboxed document cannot make the app around it inert)
        let sandboxed = ctx.node(id).is_some_and(|n| !n.host.is_null() && ctx.document_scope(n.host).is_some());
        let own_modal = matches!(prop(OWN_MODAL), Some(Value::Bool(true)));
        let modal = !span && !sandboxed && (own_modal || aria_modal);
        let aria_modal = modal && !own_modal;
        // `icon` (svg nodes): from the sheet, else the type's default
        let icon = match lookup(atoms::ICON).or_else(|| if is_kind(ctx, id, pass.types.svg) { ctx.type_default(id, atoms::ICON) } else { None }) {
            Some(Value::String(s)) => icon_source(&s),
            _ => None,
        };
        // the page's rules for the elements inside the picture of an svg node (svg_shapes.rs),
        // the values of its shapes that change: bound attributes and
        // `var()` in their style (html_elements.rs, `live_shape_values`),
        // and what moves them (animate/shapes.rs)
        let svg = is_kind(ctx, id, pass.types.svg);
        let live = if svg { ctx.get_set(id, ctx.intern("svg-shape-css")).and_then(Value::as_str) } else { None };
        let rules = pass.inputs.index.filter(|i| i.has_shape_rules());
        if svg && (rules.is_some() || live.is_some() || self.animator.has_shape_motion(id)) {
            let picture = match image_of(ctx, id, icon.as_deref(), pass.types.svg, pass.inputs.vectors, pass.inputs.images, None, None) {
                Some(Ok(Graphic::Vector(v))) => Some(v),
                _ => None,
            };
            let mut shapes = Vec::new();
            if let Some(v) = &picture {
                let mut len = self.len_env(cs.text.font_size, self.root_font, pass.viewport);
                len.dark = if cs.text.rare != 0 { cs.text.rare().dark(pass.inputs.dark) } else { pass.inputs.dark };
                // (with the names in use: the rules for the shapes that need
                // a name nowhere on the page or in the picture are passed over)
                let env = ElEnv { type_names: &pass.names.types, atom_names: &pass.names.atoms, states: pass.inputs.states, containers: &self.containers, vars: &self.vars, generated: self.generated, starting: rf_core::NodeId::NULL, names: Some(&self.names_in_use) };
                shapes = crate::svg_shapes::shape_declarations(rules, El { ctx, id, env: &env }, v.shapes(), live.unwrap_or(""), &vars, &len, pass.viewport);
                if self.animator.move_shapes(id, &mut shapes, v.shapes(), pass.inputs.keyframes, &vars, &len, pass.inputs.now, &mut pass.warnings) {
                    pass.any_running = true;
                    if pass.running.last() != Some(&id) {
                        pass.running.push(id);
                    }
                }
            }
            let decls: Vec<(u32, &str, &str)> = shapes.iter().map(|(i, n, v)| (*i, n.as_str(), v.as_str())).collect();
            if !decls.is_empty() || cs.text.svg_paint() != 0 {
                Arc::make_mut(&mut cs).text.set_svg_paint(|p| p.set_shapes(&decls));
            }
        }
        // the scroll bar of a scroll container: from the skin's variables
        let mut bar = if cs.layout.overflow == L::Overflow::Scroll && !vars.is_empty() { ScrollbarStyle::read(|n| vars.get(n).map(String::as_str), "", ScrollbarStyle::DEFAULT) } else { ScrollbarStyle::DEFAULT };
        // `scrollbar-width` and `scrollbar-color` (inherited: a text value)
        if cs.layout.overflow == L::Overflow::Scroll {
            let colors = if cs.text.rare != 0 { cs.text.rare().scrollbar_color() } else { None };
            if colors.is_some() || cs.scroll.bar_width != style::BarWidth::Auto {
                let thin = vars.get("--rf-scrollbar-thin-size").and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
                bar = bar.with_css(cs.scroll.bar_width, colors, thin);
            }
        }
        // `scrollbar-gutter`: the room of the bar is padding, so content never lies under it
        // (also with `overflow: hidden`, not with `clip`)
        let bars = cs.layout.overflow == L::Overflow::Scroll || (cs.layout.overflow == L::Overflow::Hidden && cs.scroll.axes & style::ScrollStyle::CLIPPED == 0);
        if cs.scroll.gutter != style::Gutter::Auto && bars {
            let t = bar.strip();
            if t > 0.0 {
                let more = |d: L::Dimension| match d {
                    L::Dimension::Px(p) => L::Dimension::Px(p + t),
                    L::Dimension::Percent(p) => L::Dimension::Calc(p, t),
                    L::Dimension::Calc(p, x) => L::Dimension::Calc(p, x + t),
                    other => other,
                };
                let both = cs.scroll.gutter == style::Gutter::Both;
                let c = Arc::make_mut(&mut cs);
                let rtl = c.text.rtl;
                let p = &mut c.layout.padding;
                if rtl || both {
                    p.left = more(p.left);
                }
                if !rtl || both {
                    p.right = more(p.right);
                }
            }
        }
        let key = (ctx.node(id).map_or(TypeId(0), |n| n.ty), sheet.as_ref().map_or(0, |s| Arc::as_ptr(s) as usize));
        // a native widget can use every text property for its size
        let whole_text = pass.inputs.native.is_some_and(|n| n.borrow().has(id));
        let edges = match ctx.node(id).and_then(|n| n.parent).and_then(|p| ctx.node(p)) {
            Some(p) => {
                let (first, last) = self.edge_children(p, ctx);
                edge_bits(first == Some(id), last == Some(id))
            }
            None => edge_bits(true, true),
        };
        // what the children inherit stays the same unless one of these
        // changed (the variables are looked at below)
        let kept = match &self.layouts[i] {
            // (a node that appears or goes: the nodes inside appear or go
            // too, which matters for `@starting-style` and transitions only:
            // a node that appears starts none)
            Some(l) if l.id == id && l.style.text == text && l.cursor == cursor && l.pointer == pointer && l.inert == inert && (l.hidden == hidden || !(starting || self.animator.has_transitions())) => match self.child_vars.get(&id) {
                Some((_, below)) => Some(below.clone()),
                None => self.vars[i].clone(),
            },
            _ => None,
        };
        // a text that starts or stops laying its children out as boxes:
        // they become texts of their own, or pieces (styled again below)
        // (or a text whose words came or went: see `boxes_held`)
        let flips = is_kind(ctx, id, pass.types.text) && {
            let (held, holds) = (self.boxes_held.contains(&id), holds_boxes(ctx, id, Some(&cs)));
            if holds && !held {
                // (nodes that went do not pile up)
                if self.boxes_held.len() >= 64 && self.boxes_held.len().is_power_of_two() {
                    self.boxes_held.retain(|n| ctx.node(*n).is_some());
                }
                self.boxes_held.insert(id);
            } else if held && !holds {
                self.boxes_held.remove(&id);
            }
            held != holds && self.layouts[i].as_ref().is_some_and(|l| l.id == id)
        };
        // a motion path (nearly no node has one): the matrix of the last
        // layout until `resolve_offsets` works out the new one
        if cs.paint.transform.as_ref().is_some_and(|t| t.path().is_some()) {
            let old = self.layouts[i].as_ref().filter(|l| l.id == id).and_then(|l| l.style.paint.transform.as_ref()?.path()).map(|o| o.resolved);
            if let Some(old) = old
                && let Some(o) = Arc::make_mut(&mut cs).paint.transform.as_mut().and_then(|t| t.offset.as_mut())
            {
                o.resolved = old;
            }
            self.offsets.insert(id);
        } else if !self.offsets.is_empty() {
            self.offsets.remove(&id);
        }
        // for the kept layer pictures: did the node's picture change, and
        // was it more than how the finished picture is shown? (see `touch`)
        let mut touched = None;
        if !self.chunks.is_empty() {
            let dirty = ctx.node(id).map_or(0, |n| n.dirty);
            touched = match self.layouts[i].as_ref().filter(|l| l.id == id) {
                None => Some(true),
                Some(l) => {
                    let same_look = l.icon() == icon.as_ref() && l.bar() == bar;
                    let (old, shown) = (&l.style, l.transform_animating == transform_animating && l.layout_animating == layout_animating && same_look);
                    let content = old.paint.same_content(&cs.paint) && old.layout == cs.layout && old.text == cs.text && old.vertical_align == cs.vertical_align && (old.z_index, old.sticky, &old.column_rule) == (cs.z_index, cs.sticky, &cs.column_rule);
                    // (a native widget draws itself off or on, and reads
                    // the variables: `PaintKey`)
                    let new_vars = whole_text && !self.vars[i].as_ref().is_some_and(|v| Arc::ptr_eq(v, &vars) || **v == *vars);
                    let own = dirty & !rf_core::tree::dirty::COMPOSITE != 0 || !content || !same_look || l.is_off() != (pointer & POINTER_OFF != 0) || new_vars;
                    (own || dirty != 0 || !shown || **old != *cs).then_some(own)
                }
            };
        }
        let had_transform = self.layouts[i].as_ref().filter(|l| l.id == id).map(|l| holds_fixed(&l.style));
        // the node starts or stops holding the absolute nodes below it
        // (`position`, a transform, `filter` ...): those nodes of a web page
        // whose way up to their containing block passes it are placed again
        // (containing.rs). The layout style may be the same (`static` and
        // `relative` lay out alike), so it is noted here, whatever made the
        // style change (gap 590: a `:has()` rule).
        if pass.types.anonymous.is_some() && self.layouts[i].as_ref().filter(|l| l.id == id).is_some_and(|l| holds_absolute_style(&l.style) != holds_absolute_style(&cs)) {
            self.cb_moved.push(id);
        }
        let was_box = self.layouts[i].as_ref().filter(|l| l.id == id).is_some_and(|l| blockified_box(&l.style));
        // how the node lays out its children changed: those that are
        // blockified, or pieces of its text, are styled again
        let boxes_of = |s: &ComputedStyle| (s.layout.display, s.items);
        if self.layouts[i].as_ref().filter(|l| l.id == id).is_some_and(|l| boxes_of(&l.style) != boxes_of(&cs)) {
            self.restyle_children(ctx, pass.types, id);
        }
        // pictures of `url()`s that are not there: the Ui loads them (only
        // nodes with backgrounds or effects get here, and only when styled)
        let mut lacks = false;
        if cs.paint.deco.is_some() || cs.paint.effects.is_some() {
            let known = crate::vectors::Pictures { pixels: pass.inputs.images, vectors: pass.inputs.vectors };
            let (missing, names, waiting) = (&mut self.css_missing, &mut self.css_names, &mut self.waiting);
            let mut want = |name: &str| {
                if !names.contains(name) {
                    names.insert(name.to_string());
                }
                if !known.has(name) {
                    lacks = true;
                    missing.push((id, name.to_string()));
                    wait_for(waiting, ctx, id, name);
                }
            };
            crate::deco::css_urls(&cs.paint, self.pixel_scale, &mut want);
            // (the SVG file of `filter: url(file.svg#id)`, the pictures of `feImage`)
            crate::svg_filters::urls(&cs.paint, &self.svg_filters, &mut want);
        }
        if lacks || !self.held_decos.is_empty() {
            self.hold_decos(ctx, id, lacks, pass.inputs.images, pass.inputs.vectors);
        }
        let old = match &mut self.layouts[i] {
            Some(l) if l.id == id => {
                // The picture of the node changes only with what the display
                // list reads: a node styled again to the same values (below
                // a hovered node, say) keeps its kept piece (kept.rs).
                let same_vars = self.vars[i].as_ref().is_some_and(|v| Arc::ptr_eq(v, &vars));
                let equal = Arc::ptr_eq(&l.style, &cs) || *l.style == *cs;
                // (a native widget draws itself off or on: `PaintKey::off`)
                let same_off = l.is_off() == (pointer & POINTER_OFF != 0);
                if !(same_vars && equal && same_off && l.bar() == bar && l.icon() == icon.as_ref() && l.transform_animating == transform_animating && l.layout_animating == layout_animating) {
                    self.kept.touch(id);
                }
                // the children stay in the node's 3D space or are flattened,
                // and the node's `perspective` is in their matrices: their
                // pieces hold that (`PushTransform3d`)
                if !equal && (crate::space3d::shares_style(&l.style.paint) != crate::space3d::shares_style(&cs.paint) || crate::space3d::eye(&l.style.paint) != crate::space3d::eye(&cs.paint)) {
                    for &c in ctx.node(id).map_or(&[][..], |n| &n.children) {
                        self.kept.touch(c);
                    }
                }
                l.edit_rare(bar == ScrollbarStyle::DEFAULT, |r| r.bar = bar);
                if l.icon() != icon.as_ref() {
                    // another graphic: another size, another picture
                    l.edit_rare(icon.is_none(), |r| r.icon = icon);
                    self.layout_dirty.push(id);
                }
                l.cursor = cursor;
                l.ignores_pointer = ignores;
                l.pointer = pointer;
                l.edges = edges;
                (l.inert, l.modal, l.aria_modal) = (inert, modal, aria_modal);
                // The layout counts a node with a transform where it is
                // drawn, in the scroll size of a scroll container above
                // (gap 531): see `transform_reach`.
                if !equal && l.style.paint.transform != cs.paint.transform {
                    self.moved_transforms.push((id, drawn_end(l, l.style.paint.transform.as_deref())));
                }
                l.transform_animating = transform_animating;
                l.layout_animating = layout_animating;
                if l.hidden != hidden && !starting {
                    self.hidden_flips.push(id);
                }
                l.hidden = hidden;
                // (what can be seen where: a transform, a clip, `visibility`, the paint order)
                if !equal && (l.style.paint.transform != cs.paint.transform || l.style.paint.clip != cs.paint.clip || l.style.text.hidden != cs.text.hidden || (l.style.z_index, l.style.sticky) != (cs.z_index, cs.sticky)) {
                    self.style_moved = true;
                    // (nodes asleep may show now; a moving node may be
                    // hidden now and go to sleep: not for a transform that
                    // moves by itself, every frame)
                    let moved_once = !transform_animating && l.style.paint.transform != cs.paint.transform;
                    if (!self.asleep_above.is_empty() && self.asleep_above.contains(&id)) || l.style.text.hidden != cs.text.hidden || moved_once {
                        self.sleep_moved = true;
                    }
                }
                // (a span with a background has a box made with its text's layout)
                let same = equal || (same_layout(&l.style, &cs, whole_text) && !(span && (l.style.paint.background >> 24 == 0) != (cs.paint.background >> 24 == 0)));
                if !equal {
                    repin(l.style.text.handles(), cs.text.handles());
                    match self.style_cache.get(&key).filter(|c| Arc::ptr_eq(c, &cs) || ***c == *cs) {
                        // the style of the last node like it
                        Some(c) => l.style = c.clone(),
                        None => l.style = cs,
                    }
                }
                Some(same)
            }
            slot => {
                self.kept.touch(id);
                self.count += slot.is_none() as usize;
                repin(slot.as_ref().map_or((0, 0), |old| old.style.text.handles()), cs.text.handles());
                let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
                // (a shared style that was changed for this node since
                // (blockification, a scroll bar's gutter) is a copy: it is
                // compared with the style of the last node of the kind,
                // so that such nodes share one copy too)
                let shared = hit && std::ptr::eq(Arc::as_ptr(&cs), from_cache);
                let mut l = NodeLayout {
                    id,
                    rect: zero,
                    content: zero,
                    content_size: (0.0, 0.0),
                    style: share_style(&mut self.style_cache, key, cs, shared),
                    text: None,
                    cursor,
                    ignores_pointer: ignores,
                    pointer,
                    edges,
                    inert,
                    modal,
                    aria_modal,
                    placeholder: false,
                    field: None,
                    decorations: None,
                    is_span: false,
                    transform_animating,
                    layout_animating,
                    placed: false,
                    hidden,
                    rare: None,
                };
                l.edit_rare(bar == ScrollbarStyle::DEFAULT && icon.is_none(), |r| (r.bar, r.icon) = (bar, icon));
                *slot = Some(l);
                None
            }
        };
        if let Some(own) = touched {
            self.touch(ctx, id, own);
        }
        // a piece of an anonymous text that is a box now, or no longer:
        // the text may have a box, or none (`anonymous_without_box`). It is
        // styled before its pieces, so it is styled again in this update.
        // (through nodes without a box: a `<show>` in the text)
        if pass.types.anonymous.is_some()
            && let Some(p) = std::iter::successors(ctx.node(id).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).take(16).find(|&p| is_kind(ctx, p, pass.types.anonymous) || !self.layout_style(p).is_some_and(no_box))
            && is_kind(ctx, p, pass.types.anonymous)
            && let Some(ps) = self.layout_style(p)
            && ps.layout.display != L::Display::None
            && !ps.layout.position.out_of_flow()
            // (only a box in a text with a box, or a piece that is no box
            // in one without, can change it: nearly never)
            && (ps.layout.display == L::Display::Contents) != self.layout_style(id).is_some_and(blockified_box)
            && (ps.layout.display == L::Display::Contents) != self.anonymous_without_box(ctx, pass.types, p)
        {
            // (its own style, from the rules it matched: the nodes below
            // follow when it lays them out another way, see `flips`)
            self.own_dirty.push(p);
        }
        // a child of a span that is a block box now, or no longer: the span
        // may be a block container, or no longer (`span_holds_blocks`).
        // It is styled before its children, so it is styled again in this
        // update.
        if pass.types.anonymous.is_some()
            && let Some(p) = ctx.node(id).and_then(|n| n.parent)
            && is_kind(ctx, p, pass.types.span)
            && let Some(ps) = self.layout_style(p)
            && (span_display_unset(ps) || span_made_block(ps))
            // (only a box that came or went, or any child of such a span:
            // a span of text with many pieces does not look at them all)
            && (was_box || span_made_block(ps) || self.layout_style(id).is_some_and(blockified_box))
            && span_made_block(ps) != self.span_holds_blocks(ctx, pass.types, p)
        {
            self.own_dirty.push(p);
        }
        // a transform came or went: the fixed nodes below have another
        // containing block (styled again in this update)
        if !self.declared_fixed.is_empty() && had_transform.is_some_and(|h| h != has_transform) {
            let below: Vec<NodeId> = self.declared_fixed.iter().copied().filter(|&f| f != id && is_under(ctx, f, id)).collect();
            self.style_dirty.extend(below);
        }
        if self.layouts[i].as_ref().is_some_and(|l| l.style.list_item) {
            self.list_items_seen.push(id);
        }
        if flips {
            self.restyle_children(ctx, pass.types, id);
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
        let boxed = ctx.node(id).is_some_and(|n| !n.children.is_empty() && text_leaf(ctx, id, types, &self.layouts) && !is(n.ty, types.input) && n.children.iter().any(|&c| !is_kind(ctx, c, types.span) || ctx.node(c).is_some_and(|c| !c.children.is_empty()) || self.layout_style(c).is_some_and(atomic)));
        if boxed {
            self.boxed.insert(id);
        } else if !self.boxed.is_empty() {
            self.boxed.remove(&id);
        }
        // an atomic span in a text: the text holds a box now (the text is
        // styled before it, with its old style)
        if self.layout_style(id).is_some_and(atomic) {
            let mut at = ctx.node(id).and_then(|n| n.parent);
            while let Some(p) = at.filter(|&p| is_kind(ctx, p, types.span) && !self.layout_style(p).is_some_and(atomic) && !text_leaf(ctx, p, types, &self.layouts)) {
                at = ctx.node(p).and_then(|n| n.parent);
            }
            if let Some(t) = at.filter(|&t| text_leaf(ctx, t, types, &self.layouts) && !is_kind(ctx, t, types.input)) {
                self.boxed.insert(t);
            }
        }
        // a native widget that places its children
        if pass.inputs.native.is_some_and(|n| n.borrow().places(id)) {
            self.placing.insert(id);
        } else if !self.placing.is_empty() {
            self.placing.remove(&id);
        }
        // registered properties that do not inherit go back to their
        // initial values for the children (only a node that sets one)
        let registered = pass.inputs.registered;
        let mut below = vars;
        let sets = |vars: &Vars| registered.no_inherit.iter().any(|(name, initial)| vars.get(name) != initial.as_ref());
        if !registered.no_inherit.is_empty() && !Arc::ptr_eq(&below, &parent.vars) && sets(&below) {
            below = match self.child_vars.get(&id) {
                Some((own, kept)) if Arc::ptr_eq(own, &below) => kept.clone(),
                _ => {
                    let mut map = (*below).clone();
                    for (name, initial) in &registered.no_inherit {
                        match initial {
                            Some(v) => map.insert(name.clone(), v.clone()),
                            None => map.remove(name),
                        };
                    }
                    let map = Arc::new(map);
                    self.child_vars.insert(id, (below, map.clone()));
                    map
                }
            };
        } else if !self.child_vars.is_empty() {
            self.child_vars.remove(&id);
        }
        let change = match kept {
            None => Inherit::All,
            Some(v) if !pass.same_vars(&v, &below) => Inherit::Vars,
            Some(_) => Inherit::Same,
        };
        (Inherited { text, vars: below, cursor, pointer, inert, hidden }, change)
    }

    /// The display that CSS blockification gives `id` (see `style_node`),
    /// if it is not the one of its style `cs`.
    fn blockified(&self, ctx: &Context, types: TextTypes, id: NodeId, cs: &ComputedStyle) -> Option<L::Display> {
        if cs.layout.display == L::Display::None || cs.layout.position.out_of_flow() {
            return None;
        }
        let n = ctx.node(id)?;
        let is = |k: Option<TypeId>| k.is_some_and(|k| ctx.registry().is_a(n.ty, k));
        if types.anonymous.is_some() && is(types.anonymous) {
            return self.anonymous_without_box(ctx, types, id).then_some(L::Display::Contents);
        }
        if is(types.span) && n.children.is_empty() && !atomic(cs) && !in_text_above(ctx, id, types, &self.layouts) && n.get_set(atoms::TEXT_KEY).is_none() {
            let blank = n.get_set(atoms::TEXT).and_then(Value::as_str).is_some_and(|t| !t.is_empty() && t.trim_ascii().is_empty());
            return blank.then_some(L::Display::None);
        }
        if types.anonymous.is_some() && span_display_unset(cs) && self.span_holds_blocks(ctx, types, id) {
            return Some(L::Display::Block);
        }
        None
    }

    /// Is `id` (HTML preset) a span that is no piece of a text (an item of
    /// a flex or grid container, blockified) and holds block-level boxes
    /// and no words: a grid span, a span with `display: block`? CSS makes
    /// it a block container then: its boxes stack and fill its width (a
    /// row of the type's default flex box would make them as wide as
    /// their content). Its children are styled after it: `style_node`
    /// styles it again when one of them changes this.
    fn span_holds_blocks(&self, ctx: &Context, types: TextTypes, id: NodeId) -> bool {
        let Some(n) = ctx.node(id) else { return false };
        if !is_kind(ctx, id, types.span) || n.children.is_empty() || n.get_set(atoms::TEXT).and_then(Value::as_str).is_some_and(|t| !t.is_empty()) {
            return false;
        }
        // (an in-flow block-level box among the children, through nodes
        // without a box: a `<show>`, a `<repeat>`)
        fn any_block(ctx: &Context, node: NodeId, layouts: &[Option<NodeLayout>], depth: usize) -> bool {
            ctx.node(node).is_some_and(|n| {
                n.children.iter().any(|&c| match style_in(layouts, c) {
                    Some(s) if no_box(s) && depth < 16 => any_block(ctx, c, layouts, depth + 1),
                    Some(s) => blockified_box(s) && !s.layout.position.out_of_flow(),
                    None => false,
                })
            })
        }
        any_block(ctx, id, &self.layouts, 0) && !span_words(ctx, id, types, &self.layouts) && !in_text_above(ctx, id, types, &self.layouts)
    }

    /// Has the anonymous text `id` (HTML preset) no box? In a flex or grid
    /// container its pieces are items. In a block it has none when all its
    /// pieces are boxes ([`blockified_box`]: a positioned span, a span with
    /// `display: flex` or `grid`) or white space: they are boxes of the
    /// block then, as CSS blockifies them. (Its pieces are styled after it:
    /// `style_node` styles it again when a piece changes that.)
    fn anonymous_without_box(&self, ctx: &Context, types: TextTypes, id: NodeId) -> bool {
        let Some(n) = ctx.node(id) else { return false };
        // the box around it, through nodes without a box (a `<show>`)
        let items = || {
            let mut at = n.parent?;
            let mut s = self.layout_style(at)?;
            for _ in 0..64 {
                if s.layout.display != L::Display::Contents || s.contents_box {
                    break;
                }
                at = ctx.node(at)?.parent?;
                s = self.layout_style(at)?;
            }
            // (a button whose flex row is its own, not set by the page, is
            // not such a container for its text: as in a browser, its
            // text and spans flow in one line, with the spaces between
            // them; `fit_in_block` marks a button, see rf-core's
            // button_box)
            let own_button = s.layout.fit_in_block && !s.items;
            Some(matches!(s.layout.display, L::Display::Flex | L::Display::Grid) && !own_button && !text_leaf(ctx, at, types, &self.layouts))
        };
        // (nothing in it: only `<show>` and `<repeat>` nodes that show
        // nothing now. It is no line, no item, and the margins around it
        // collapse)
        if !n.children.is_empty() && n.children.iter().all(|&c| holds_nothing(ctx, c)) && n.get_set(atoms::TEXT).and_then(Value::as_str).is_none_or(str::is_empty) {
            return true;
        }
        // (texts side by side are one item, as CSS makes one anonymous
        // item of a run of text: only a box among them splits them)
        if items().unwrap_or(false) {
            return pieces_are_items(ctx, id);
        }
        // (through the nodes without a box, a `<show>` that holds a
        // positioned button: its rows are pieces of the text too; one that
        // shows nothing now is no piece)
        fn only_boxes(s: &FrameState, ctx: &Context, kids: &[NodeId], boxes: &mut bool, depth: usize) -> bool {
            for &c in kids {
                if s.layout_style(c).is_some_and(blockified_box) {
                    *boxes = true;
                    continue;
                }
                if depth < 16 && s.layout_style(c).is_some_and(no_box) {
                    if !only_boxes(s, ctx, ctx.node(c).map_or(&[][..], |k| &k.children), boxes, depth + 1) {
                        return false;
                    }
                    continue;
                }
                let blank = ctx.node(c).is_some_and(|k| k.children.is_empty() && k.get_set(atoms::TEXT_KEY).is_none() && k.get_set(atoms::TEXT).and_then(Value::as_str).is_some_and(|t| !t.is_empty() && t.trim_ascii().is_empty()));
                if !blank && !holds_nothing(ctx, c) {
                    return false;
                }
            }
            true
        }
        let mut boxes = false;
        only_boxes(self, ctx, &n.children, &mut boxes, 0) && boxes
    }

    /// Style the children of `id` again, and the children of those without
    /// a box (`display: contents`) or anonymous, in the next round of this
    /// update.
    fn restyle_children(&mut self, ctx: &Context, types: TextTypes, id: NodeId) {
        let mut todo = vec![id];
        while let Some(n) = todo.pop() {
            for &c in ctx.node(n).map_or(&[][..], |n| &n.children) {
                // (a node never styled, in a part that is not shown, is styled when it shows)
                if self.layout_style(c).is_none() {
                    continue;
                }
                self.style_dirty.insert(c);
                if self.layout_style(c).is_some_and(|s| s.layout.display == L::Display::Contents) || is_kind(ctx, c, types.anonymous) {
                    todo.push(c);
                }
            }
        }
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
        let mut stats = self.update_once(ctx, fonts, font_set, inputs, width, height);
        // `@container` rules read sizes the layout made: when a container's
        // new size changes what a rule says, style and lay out again
        // (and a node styled once more: a fixed node whose containing block changed)
        let queries = inputs.index.filter(|i| i.has_container_queries());
        if queries.is_some() || !self.style_dirty.is_empty() || !self.own_dirty.is_empty() {
            for _ in 0..CONTAINER_PASSES {
                let changed = queries.is_some_and(|index| !self.containers.is_empty() && self.settle_containers(index));
                // (`scroll-state()`: a scroll that turned, or an end reached)
                let changed = changed | (queries.is_some() && !self.containers.is_empty() && self.settle_scroll_states(inputs.scroll));
                // (a node that stopped being a container also asks for it)
                if !changed && self.style_dirty.is_empty() && self.own_dirty.is_empty() {
                    break;
                }
                let more = self.update_once(ctx, fonts, font_set, inputs, width, height);
                stats = FrameStats {
                    layout_micros: stats.layout_micros + more.layout_micros,
                    style_micros: stats.style_micros + more.style_micros,
                    flex_micros: stats.flex_micros + more.flex_micros,
                    text_micros: stats.text_micros + more.text_micros,
                    relayout: stats.relayout || more.relayout,
                    styled: stats.styled + more.styled,
                    matched: stats.matched + more.matched,
                    memo_hits: stats.memo_hits + more.memo_hits,
                    passed: stats.passed + more.passed,
                    laid_out: stats.laid_out + more.laid_out,
                    measured: stats.measured + more.measured,
                    shaped: stats.shaped + more.shaped,
                    ..more
                };
            }
        }
        stats
    }

    /// One round of [`Frame::update`]: styles, then layout, then places.
    fn update_once(&mut self, ctx: &mut Context, fonts: &FontCollection, font_set: Option<FontSet>, inputs: &StyleInputs, width: f32, height: f32) -> FrameStats {
        let key = (ctx.layout_version(), width.to_bits(), height.to_bits());
        let same_tree = key == self.layout_key && !self.force;
        let paint_same = ctx.paint_version() == self.styled_paint;
        if same_tree && paint_same && !self.restyle && !self.animating && self.style_dirty.is_empty() && self.own_dirty.is_empty() && self.state_changes.is_empty() && self.press_dirty.is_empty() && self.layout_dirty.is_empty() && !self.anchor_again {
            // nothing to do: no node is styled, nothing is laid out
            self.stats.relayout = false;
            (self.stats.styled, self.stats.matched, self.stats.laid_out, self.stats.shaped, self.stats.measured) = (0, 0, 0, 0, 0);
            // (no time was spent: the times of the last update that did work are not this one's)
            (self.stats.layout_micros, self.stats.style_micros, self.stats.flex_micros, self.stats.text_micros) = (0, 0, 0, 0);
            return self.stats;
        }
        let t0 = Instant::now();
        rf_trace::zone!(_phase = "ui.style");
        self.style_passes += 1;
        let same_size = (key.1, key.2) == (self.layout_key.1, self.layout_key.2);
        let root = ctx.root();
        // `invalidate` or another root: start over
        let fresh = self.force || self.root != root || root.is_none();
        if fresh {
            // `invalidate` asks for every style and box to be made again.
            // It does not ask for another picture: what moves goes on from
            // where it is. So keep what the transitions, the layout glides,
            // the `@container` rules and the top layer (the order its nodes
            // joined it) know from the last frame.
            let again = (root.is_some() && self.root == root).then(|| (std::mem::take(&mut self.layouts), std::mem::take(&mut self.local.get_mut().rects), std::mem::take(&mut self.containers), std::mem::take(&mut self.glides), std::mem::take(&mut self.top), std::mem::take(&mut self.anchor_last)));
            self.forget();
            if let Some((before, rects, containers, glides, mut top, mut last)) = again {
                (self.before, self.before_rects, self.containers, self.glides) = (before, rects, containers, glides);
                // (the place an anchored node keeps: as the incremental update keeps it)
                if !last.is_empty() {
                    last.retain(|&n, _| ctx.node(n).is_some());
                    self.anchor_last = last;
                }
                if !top.is_empty() {
                    top.retain(|&n, _| ctx.node(n).is_some());
                    self.top = top;
                }
                // (the nodes that left the tree since: nothing else forgets
                // them now, their kept layouts are gone)
                if !self.glides.is_empty() {
                    let under_root = |n: NodeId| std::iter::successors(Some(n), |&n| ctx.node(n)?.parent).last() == root && ctx.node(n).is_some();
                    self.glides.keep(under_root);
                }
            }
        }
        // New stylesheets, or a new window size that changes what a media
        // query says, restyle every node. Else only the dirty ones: nodes
        // changed through the API, nodes whose state changed, running
        // animations; after a plain resize the root, which fills the window.
        // (the same sheets and the same size as in the last update: the
        // same answer, with no look at every rule)
        let size = (width.to_bits(), height.to_bits());
        let media = match !fresh && !self.restyle && self.media_size == Some(size) {
            true => self.media,
            false => inputs.index.map_or(0, |i| i.media_state((width, height))),
        };
        self.media_size = Some(size);
        let all = fresh || self.restyle || media != self.media;
        // A new size and styles that use vw, vh, vmin or vmax: only the
        // nodes with such a style are styled again (what their children
        // inherit follows as after any change). `height: 100vh` on the
        // root of a page does not make a resize style every node.
        // (They keep the rules they matched: see `own_dirty`.)
        if !same_size && !all && !self.viewport_nodes.is_empty() {
            self.own_dirty.extend(self.viewport_nodes.iter().copied());
        }
        if all {
            // every node is styled again: no piece of the display list holds
            self.kept.drop_all();
        }
        if all {
            // what the styles use is found again
            self.units_used = 0;
            // (a type may have been made again with other defaults)
            self.type_defaults.clear();
            self.sheet_cache.clear();
            self.inherit_sheets.clear();
            self.sheet_cache_len = 0;
            self.memo.clear();
            self.computed.clear();
            // (the sheets may be new: what the containers' sizes fit is asked again)
            if let Some(index) = inputs.index.filter(|_| !self.containers.is_empty()) {
                for c in self.containers.values_mut() {
                    c.state = index.container_state(&c.names, c.size);
                }
            }
        }
        self.media = media;
        // (the names in use: found again after a new sheet, a new root or
        // a new window size; else they follow the tree, see below)
        if all {
            self.names_in_use.forget();
        }
        let dirty = std::mem::take(&mut self.style_dirty);
        let own_dirty = std::mem::take(&mut self.own_dirty);
        let states = std::mem::take(&mut self.state_changes);
        let press = std::mem::take(&mut self.press_dirty);
        self.force = false;
        self.restyle = false;
        self.layout_key = key;
        self.styled_paint = ctx.paint_version();
        self.paint_key = (0, 0, 0);
        // Styles may change the picture (a :hover color) even when no
        // version above moved: make `paint_state` differ so the app redraws.
        self.visual_version += 1;
        let Some(root) = root else {
            self.tree_seen(ctx);
            ctx.clear_dirty();
            self.stats = FrameStats { relayout: true, ..Default::default() };
            return self.stats;
        };
        self.root = Some(root);
        self.epoch += 1;
        // transforms the app moved from code and that rest now: sharp again
        if !self.code_moves.is_empty() {
            let (layouts, kept) = (&mut self.layouts, &mut self.kept);
            let mut rested = Vec::new();
            self.code_moves.settle(inputs.now, |node| {
                if let Some(l) = node.index().and_then(|i| layouts.get_mut(i)).and_then(Option::as_mut).filter(|l| l.id == node) {
                    kept.touch(node);
                    l.transform_animating = false;
                    rested.push(node);
                }
            });
            for node in rested {
                self.touch(ctx, node, false);
                if self.lift_path.contains(&node) {
                    self.lift_touch.push(node);
                }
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
        // every changed node may show something else (a child list too)
        ctx.tree().changed().iter().for_each(|&n| self.kept.touch(n));

        // 1. cascade + styles, parents first. Inherited properties and CSS
        //    variables flow from parent to child.
        let mut pass = StylePass {
            inputs,
            names: self.names(ctx),
            aria_modal: ctx.lookup_atom("aria-modal"),
            types: TextTypes::of(ctx, self.generated),
            viewport: (width, height),
            root,
            fonts,
            font_set,
            marks: FastMap::default(),
            todo: Vec::new(),
            filter: std::mem::take(&mut self.filter),
            synced: false,
            path: Vec::new(),
            chain: Vec::new(),
            chain_ids: Vec::new(),
            last_chain: (NodeId::NULL, NO_CHAIN),
            memo: std::mem::take(&mut self.memo),
            base: 0,
            decls: Vec::new(),
            rules: Vec::new(),
            candidates: Vec::new(),
            warnings: Vec::new(),
            restyled: Vec::new(),
            any_running: false,
            running: {
                let mut r = std::mem::take(&mut self.ran_spare);
                r.clear();
                r
            },
            matched: 0,
            memo_hits: 0,
            passed: 0,
            vars_same: Vec::new(),
        };
        if let Some(index) = inputs.index {
            pass.memo.prepare(ctx, index, pass.viewport);
        }
        if !all {
            self.names_in_use.follow(ctx, &pass.names.types, &pass.names.atoms, self.count);
        }
        let top = Inherited { text: TextStyle::ROOT, vars: inputs.registered.top.clone(), cursor: atoms::AUTO, pointer: 0, inert: false, hidden: false };
        if all {
            pass.marks.insert(root, MATCH_ALL);
            self.style_walk(ctx, &mut pass, root, top.clone());
        } else {
            self.list_awake();
            { rf_trace::zone!("ui.style.mark"); self.mark_changes(ctx, &mut pass, root, same_size, &dirty, &states, &press); }
            pass.todo.extend(own_dirty.iter().copied().filter(|n| ctx.node(*n).is_some()));
            { rf_trace::zone!("ui.style.walk"); self.walk_marked(ctx, &mut pass, root, &top); }
        }
        // Nodes that asked for their style once more while they were
        // styled (the children of a node that lays them out another way
        // now, an anonymous text that got a box, the root after a new
        // overflow of `body`): in this pass, before the layout. One update
        // has one style pass and one layout for them.
        let mut rounds = 0;
        while (!self.style_dirty.is_empty() || !self.own_dirty.is_empty()) && rounds < STYLE_ROUNDS {
            rounds += 1;
            // (a node styled in the round before is styled again)
            self.epoch += 1;
            pass.marks.clear();
            pass.todo.clear();
            for id in std::mem::take(&mut self.style_dirty) {
                pass.marks.insert(id, MATCH_ALL);
            }
            pass.todo.extend(std::mem::take(&mut self.own_dirty).into_iter().filter(|n| ctx.node(*n).is_some()));
            self.walk_marked(ctx, &mut pass, root, &top);
        }
        pass.filter.clear();
        self.filter = std::mem::take(&mut pass.filter);
        self.memo = std::mem::take(&mut pass.memo);
        let StylePass { warnings, mut restyled, any_running, types, matched, memo_hits, passed, running, .. } = pass;
        let mut running = running;
        running.sort_unstable();
        self.ran_spare = std::mem::replace(&mut self.ran, running);
        self.clock_moved = false;
        for w in warnings {
            self.warn(w);
        }
        // (a transform moved from code needs one more frame once it rests;
        // a node that sleeps, styled again for another change, does not
        // keep the UI animating: see `sleep_pass`)
        let awake = any_running && (self.asleep.is_empty() || self.ran.iter().any(|n| !self.asleep.contains(n)));
        self.animating = awake || self.code_moves.any_moving();
        // a node that was hidden and shows now (or the other way): the nodes
        // below it that were not styled again get the flag (a transition of
        // one of them later must know that it was shown or hidden)
        while let Some(id) = self.hidden_flips.pop() {
            let mut stack: Vec<(NodeId, bool)> = match self.layout(id) {
                Some(l) => ctx.node(id).map_or(Vec::new(), |n| n.children.iter().map(|&c| (c, l.hidden)).collect()),
                None => Vec::new(),
            };
            while let Some((c, above)) = stack.pop() {
                let Some(l) = c.index().and_then(|i| self.layouts.get_mut(i)).and_then(|l| l.as_mut()).filter(|l| l.id == c) else { continue };
                let hidden = above || l.style.layout.display == L::Display::None;
                if l.hidden == hidden {
                    continue;
                }
                l.hidden = hidden;
                stack.extend(ctx.node(c).map_or(&[][..], |n| &n.children).iter().map(|&k| (k, hidden)));
                // (as on the web: its animations stop, and start anew when it shows)
                if hidden {
                    self.animator.hide(c, inputs.now);
                } else if self.animator.shown(c) {
                    self.style_dirty.insert(c);
                    self.animating = true;
                }
            }
        }
        // nodes that joined the top layer together: the later in tree order
        // is drawn on top (a full style pass and one of only what changed
        // style them in other orders)
        if self.top_joined.len() > 1 {
            let first = self.top_next - self.top_joined.len() as u64;
            let joined: Vec<NodeId> = self.top_joined.iter().copied().filter(|n| self.top.contains_key(n)).collect();
            for (k, n) in tree_order(ctx, joined.into_iter()).into_iter().enumerate() {
                self.top.insert(n, first + 1 + k as u64);
            }
        }
        self.top_joined.clear();
        // ::first-line and ::first-letter: their styles, and the text they style
        if !self.first.hosts.is_empty() || !self.first.placeholders.is_empty() || inputs.index.is_some_and(|i| i.has_text_pseudo()) {
            self.sync_first_lines(ctx, inputs, &restyled, types, (width, height));
        }
        // absolute boxes that a box with `overflow` between them and their
        // containing block does not clip (gap 560)
        if !self.abs_web.is_empty() || !self.escapes.is_empty() || !self.abs_path.is_empty() {
            self.find_escapes(ctx, &mut restyled);
        }
        // the focus scopes, in tree order
        if !self.modal_set.is_empty() || !self.modals.is_empty() {
            let mut modals = tree_order(ctx, self.modal_set.iter().copied());
            // (one in a newer top layer comes later: it is drawn on top)
            if !self.top.is_empty() {
                rf_util::sort::sort_by_key(&mut modals, |&m| self.top_of(ctx, m));
            }
            self.modals = modals;
        }
        let nodes = self.count;
        if self.animator.len() > 2 * nodes + 64 {
            self.animator.prune(|n| ctx.node(n).is_some());
        }
        if !self.timelines.is_empty() {
            let before = self.timelines.len();
            self.timelines.retain(|n, _| ctx.node(*n).is_some());
            if self.timelines.len() != before {
                self.timelines_version += 1;
            }
        }
        let viewport = L::Size { width: L::AvailableSpace::Definite(width), height: L::AvailableSpace::Definite(height) };
        // Which nodes need a new layout: new ones, ones with a changed
        // layout property or content, ones whose style changed in a way
        // layout can see.
        if !self.moved_transforms.is_empty() {
            self.transform_reach(ctx);
        }
        let mut relaid: Vec<NodeId> = std::mem::take(&mut self.layout_dirty);
        relaid.retain(|&id| self.layout(id).is_some());
        // `new_style[k]`: the node `relaid[k]` has another layout style or
        // is new. The others changed only in what is in them (a text, a
        // picture, the list of children): the layout checks whether they
        // kept their sizes (rf-layout).
        let mut new_style: Vec<bool> = vec![false; relaid.len()];
        for &(id, same) in &restyled {
            let Some(n) = ctx.node(id) else { continue };
            if !(same == Some(true) && n.dirty & rf_core::tree::dirty::LAYOUT == 0) {
                relaid.push(id);
                new_style.push(same != Some(true));
            }
        }
        // Sizes that slide to `auto` are measured with a layout on the side
        // (the kept layout is not touched): when the slide starts, and again
        // in each frame that lays out something else than the slides (new
        // content inside, a section that opens inside a section that
        // slides, a node around it, a new window size). So a slide follows
        // its content and its room, as `auto` does in CSS, and it does not
        // jump at its end. (The end depends on what is around the node too:
        // the frame cannot know which changes reach it.)
        let mut measure = self.animator.take_pending();
        let slides = self.animator.auto_slides();
        if !slides.is_empty() && (!same_size || relaid.iter().any(|n| !slides.contains(n))) {
            for a in slides {
                if !measure.contains(&a) {
                    measure.push(a);
                }
            }
        }
        while !measure.is_empty() {
            // the deepest first: a slide inside a slide is measured first,
            // and the outer one is measured with it as it is now
            let pass: Vec<NodeId> = measure.iter().copied().filter(|&n| !measure.iter().any(|&m| m != n && is_below(ctx, m, n))).collect();
            measure.retain(|n| !pass.contains(n));
            self.auto_measures += 1;
            // each node of the pass is measured with its own end style
            let mut now_styles: Vec<(usize, Arc<ComputedStyle>)> = Vec::new();
            for &id in &pass {
                if let Some(i) = id.index()
                    && let Some(end) = self.animator.end_style(id)
                    && let Some(Some(nl)) = self.layouts.get_mut(i)
                    && nl.id == id
                {
                    now_styles.push((i, std::mem::replace(&mut nl.style, Arc::new(end.clone()))));
                }
            }
            let side = RefCell::new(Local::default());
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.sheets, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &side, &self.scratch, (width, height), &self.skips, &self.first);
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
            for id in pass {
                let i = id.index().unwrap();
                if let (Some(Some(l)), Some(Some(nl))) = (side.rects.get(i), self.layouts.get_mut(i))
                    && nl.id == id
                {
                    self.kept.touch(id);
                    let size = nl.style.layout.size;
                    self.animator.resolve(id, (l.rect.width, l.rect.height), Arc::make_mut(&mut nl.style), inputs.now);
                    // the size the slide has now is a new layout style: also
                    // for a node that was not styled again in this update
                    if nl.style.layout.size != size {
                        relaid.push(id);
                        new_style.push(true);
                    }
                }
            }
        }
        let styled = restyled.len();
        if self.keep_styled {
            self.styled_nodes.extend(restyled.iter().map(|r| r.0));
        }
        // (the layers follow the styles of the lifted nodes and of the
        // nodes above them: a node styled elsewhere changes none)
        // (the lists of lifted nodes look at the nodes on their path that
        // were styled again; a node styled elsewhere changes none)
        if !self.lift_path.is_empty() {
            let path = &self.lift_path;
            self.lift_touch.extend(restyled.iter().map(|r| r.0).filter(|id| path.contains(id)));
        }
        let layers_touched = !self.lift_touch.is_empty();
        drop(restyled);
        // (every node has its style: the frame before is not looked at again)
        if !self.before.is_empty() {
            (self.before, self.before_rects) = (Vec::new(), Vec::new());
        }
        let t_style = t0.elapsed().as_micros();
        self.totals.updates += 1;
        self.totals.styled += styled as u64;
        self.totals.matched += matched as u64;
        self.totals.memo_hits += memo_hits as u64;
        self.totals.rule_tests += self.names_in_use.tests.take() as u64;
        self.totals.named += self.names_in_use.bits.get_mut().as_mut().map_or(0, |n| std::mem::take(&mut n.read)) as u64;
        // (a containing block that came or went places the absolute nodes
        // again that have it on their way up: only then is this a layout)
        let cb_moved = self.cb_moved_reaching(ctx);
        if relaid.is_empty() && same_size && cb_moved.is_empty() {
            // only paint changed: every box stays where it is (but for
            // anchored nodes whose anchors scrolled)
            if self.anchor_again {
                self.place_anchored(ctx, fonts, font_set, inputs, types, root);
                self.take_clips(ctx);
            }
            self.resolve_offsets(ctx);
            self.lift_positioned(ctx);
            if self.layers_wanted(ctx, layers_touched) {
                self.build_layers(ctx, root);
            }
            self.step_glides(inputs.now);
        self.step_glass(ctx, inputs.now, inputs.reduced_motion);
            self.tree_seen(ctx);
            ctx.clear_dirty();
            self.stats = FrameStats { nodes, layout_micros: t_style, style_micros: t_style, relayout: false, styled, matched, memo_hits, passed, ..Default::default() };
            self.note_update();
            return self.stats;
        }

        // 2. flexbox, block and grid: only what changed (see rf-layout)
        rf_trace::zone!(_phase => "ui.layout");
        let is_text = |id: NodeId| text_leaf(ctx, id, types, &self.layouts);
        self.local.get_mut().changed.clear();
        self.local.get_mut().dirty.clear();
        self.local.get_mut().window_moved = !same_size && !self.fixed.is_empty();
        self.scratch.get_mut().iter_mut().for_each(|c| c.clear());
        // text nodes whose boxes were laid out again, parents first
        let mut redo: Vec<NodeId> = Vec::new();
        let missing_boxed: Vec<NodeId>;
        let laid_before = self.cache.counters().laid_out;
        let measured_before = self.cache.counters().measured;
        let laid_out;
        let shaped_before = self.text_cache.borrow().stats.shaped;
        {
            let adapter = Adapter::new(ctx, &self.layouts, &self.vars, &self.sheets, &self.text_cache, self.pixel_scale, fonts, font_set, inputs, types, &self.local, &self.scratch, (width, height), &self.skips, &self.first);
            // (a node listed in both ways has another style: marked last)
            for (&n, _) in relaid.iter().zip(&new_style).filter(|e| !*e.1) {
                self.cache.mark_content(n.index().unwrap(), n);
            }
            for (&n, _) in relaid.iter().zip(&new_style).filter(|e| *e.1) {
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
            // (a text that became a piece of another text, or a box, holds no boxes)
            self.boxed.retain(|n| alive(n) && is_text(*n));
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
            // A changed node inside a node whose content is skipped: nothing
            // is laid out there, so the results of it and of the nodes up
            // to the skipped one are dropped (they are made when it shows).
            if !self.skips.is_empty() {
                let mut path = Vec::new();
                for &n in &relaid {
                    path.clear();
                    for a in std::iter::successors(Some(n), |&n| parent(n)) {
                        if a != n && self.skips.skipped(a) {
                            path.drain(..).for_each(|p: NodeId| self.cache.mark(p.index().unwrap()));
                            break;
                        }
                        path.push(a);
                    }
                }
            }
            for &n in &relaid {
                self.cache.propagate(&&adapter, n);
            }
            L::compute_layout_cached(&mut &adapter, root, viewport, &mut self.cache);
            laid_out = (self.cache.counters().laid_out - laid_before) as usize;
            // texts with a box laid out in this update that are not known
            // to hold boxes yet (one that became a text of its own while
            // its children kept their styles): they hold boxes now
            let missing: Vec<NodeId> = adapter.inline.borrow().keys().filter_map(|&c| std::iter::successors(parent(c), |&n| parent(n)).find(|&n| is_text(n))).filter(|t| !boxed.contains(t)).collect();
            if any || !missing.is_empty() {
                // Measuring laid the boxes in text out for some width. Now
                // every text node has its size: lay its boxes out for that.
                // Only text nodes that were measured, resized or changed
                // inside need it, and the ones inside those. Parents first,
                // because this can change the layout inside a box.
                let resized = |seeds: &mut FastSet<NodeId>| seeds.extend(self.local.borrow().changed.iter().filter(|c| c.1 && owner(&c.0)).map(|c| c.0));
                let inside = |seeds: &FastSet<NodeId>, n: &NodeId| std::iter::successors(Some(*n), |&n| parent(n)).any(|n| seeds.contains(&n));
                // (the text node of a box is not always its parent: the box
                // can be inside a span, or a span in a span)
                seeds.extend(adapter.inline.borrow().keys().filter_map(|&c| std::iter::successors(parent(c), |&n| parent(n)).find(|n| boxed.contains(n))));
                resized(&mut seeds);
                // (an absolute box in the anonymous text of a block is
                // stretched against the block: the text is finished again
                // when the block changed its size)
                if types.anonymous.is_some() {
                    let anonymous: Vec<NodeId> = self.local.borrow().changed.iter().filter(|c| c.1).flat_map(|c| ctx.node(c.0).map_or(&[][..], |n| &n.children).iter().copied()).filter(|&t| boxed.contains(&t) && is_kind(ctx, t, types.anonymous)).collect();
                    seeds.extend(anonymous);
                }
                seeds.extend(missing.iter().copied());
                // (a fixed node in a box in text is placed against the
                // window: the boxes are laid out again for a new window)
                if self.local.borrow().window_moved {
                    seeds.extend(boxed.iter().copied());
                }
                redo = by_depth(ctx, boxed.iter().chain(&missing).copied().filter(|n| inside(&seeds, n)));
                for &t in &redo {
                    adapter.final_text(t);
                }
                // The same for widgets that place their children: the ones
                // that changed, got another size or hold a changed node, and
                // the ones inside those.
                resized(&mut seeds);
                seeds.extend(self.local.borrow().unplaced.iter().copied());
                if self.local.borrow().window_moved {
                    seeds.extend(placing.iter().copied());
                }
                let placers = by_depth(ctx, placing.iter().copied().filter(|n| inside(&seeds, n)));
                redo.extend(adapter.place_all(&placers, boxed));
            }
            missing_boxed = missing;
            self.inline.extend(adapter.inline.into_inner());
        }
        self.boxed.extend(missing_boxed);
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
        // (the groups of `content-visibility` nodes follow the boxes and the child lists)
        if !self.skips.is_empty() {
            for &n in &relaid {
                self.skips.moved(n);
            }
            for &(n, _) in &changed {
                if let Some(p) = ctx.node(n).and_then(|n| n.parent) {
                    self.skips.moved(p);
                }
            }
        }
        // incremental layout: how many boxes this update changed
        rf_trace::counter!("new boxes", changed.len());
        // nodes to build again (the others only move)
        let mut rebuild: FastSet<NodeId> = relaid.iter().chain(&redo).copied().collect();
        rebuild.extend(changed.iter().filter(|c| c.1).map(|c| c.0));
        // (a fixed box in a text is placed against the window: when the
        // window changed, its text places it again)
        if !same_size {
            let texts: Vec<NodeId> = self.out_of_line.iter().filter_map(|&o| std::iter::successors(ctx.node(o).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).find(|&p| is_text(p))).collect();
            rebuild.extend(texts);
        }
        let mut todo: Vec<NodeId> = rebuild.iter().copied().collect();
        todo.extend(changed.iter().filter(|c| !c.1).map(|c| c.0));
        // a span or a box in text changed: its text node shows it (through
        // the spans around it; and a text that is a box in a text is shown
        // by that text in turn)
        let mut k = 0;
        while k < todo.len() {
            let mut p = ctx.node(todo[k]).and_then(|n| n.parent);
            while let Some(s) = p.filter(|&s| is_kind(ctx, s, types.span) && !is_text(s)) {
                p = ctx.node(s).and_then(|n| n.parent);
            }
            if let Some(p) = p.filter(|&p| is_text(p))
                && rebuild.insert(p)
            {
                todo.push(p);
            }
            k += 1;
        }
        // kept layer pictures: a node that is built again has a new picture;
        // one that only moved changes the pictures of the nodes above it
        if !self.chunks.is_empty() {
            for &id in &todo {
                self.touch(ctx, id, rebuild.contains(&id));
            }
        }
        let env = PlaceEnv { ctx, fonts, font_set, inputs, types, svg_type: ctx.registry().find(atoms::SVG) };
        {
            rf_trace::zone!("ui.text.place");
            self.place_nodes(&env, root, &todo, &mut rebuild);
        }
        rf_trace::zone!("ui.text.after");
        // absolute nodes of a web page whose containing block is above
        // their parent (containing.rs)
        if !self.cb_nodes.is_empty() || !self.cb_text.is_empty() {
            // (the boxes this update laid out or moved)
            let mut moved: FastSet<NodeId> = rebuild.iter().copied().collect();
            moved.extend(relaid.iter().copied());
            moved.extend(changed.iter().map(|c| c.0));
            moved.extend(self.local.get_mut().changed.iter().map(|c| c.0));
            moved.extend(cb_moved.iter().copied());
            self.place_in_containing_blocks(ctx, fonts, font_set, inputs, types, root, &moved);
        }
        // anchored nodes: placed next to their anchors, now that every
        // other box has its place (anchor_pos.rs)
        if !self.anchors.is_empty() {
            self.place_anchored(ctx, fonts, font_set, inputs, types, root);
        }
        self.take_clips(ctx);
        // a changed node that has no place (it is inside a span, say) gives
        // none to its children: one may have come here from a place it had
        for &id in &todo {
            if self.layout(id).is_none() {
                let children = ctx.node(id).map_or(&[][..], |n| &n.children);
                children.iter().for_each(|&c| self.unplace(ctx, c));
            }
        }
        self.resolve_offsets(ctx);
        self.lift_positioned(ctx);
        // (what a new layout changes that the layers read, which nodes have
        // a box, which are spans, which a widget places, is in
        // `lift_touch`: `place`, `unplace` and `take_clips` put the nodes
        // there. A picture that lands in a card of a long feed does not
        // make the layers again)
        let lift_touched = layers_touched || !self.lift_touch.is_empty();
        if self.layers_wanted(ctx, lift_touched) {
            self.build_layers(ctx, root);
        }
        self.step_glides(inputs.now);
        self.step_glass(ctx, inputs.now, inputs.reduced_motion);
        self.tree_seen(ctx);
        ctx.clear_dirty();
        let total = t0.elapsed().as_micros();
        if rf_trace::startup::on() {
            let us = |a: u128| a as u64 * 1000;
            rf_trace::startup::add("styles", us(total), us(t_style));
            rf_trace::startup::add("layout", us(total - t_style), us(t_flex - t_style));
            rf_trace::startup::add("text and places", us(total - t_flex), us(total - t_flex));
        }
        let shaped = (self.text_cache.borrow().stats.shaped - shaped_before) as usize;
        self.stats = FrameStats { nodes, layout_micros: total, style_micros: t_style, flex_micros: t_flex - t_style, text_micros: total - t_flex, relayout: true, styled, matched, memo_hits, passed, laid_out, measured: (self.cache.counters().measured - measured_before) as usize, shaped, ..Default::default() };
        self.note_update();
        self.stats
    }

    /// The work of a frame goes on: after the display list of the last
    /// frame, this starts the next one (its `work` and its causes).
    /// The display list of the last frame was made: the next work starts
    /// a new frame.
    pub(crate) fn work_closed(&self) -> bool {
        self.work_closed
    }

    /// True when a new frame started.
    pub(crate) fn open_work(&mut self) -> bool {
        if self.work_closed {
            self.causes.close(&self.work);
            self.work = FrameWork::default();
            self.work_closed = false;
            return true;
        }
        false
    }

    /// Add the update that `stats` is of to the work of the frame (`FrameWork`).
    fn note_update(&mut self) {
        self.open_work();
        let (s, w) = (self.stats, &mut self.work);
        w.updates += 1;
        if w.updates == 1 || s.layout_micros > w.largest.layout_micros {
            w.largest = s;
        }
        let sum = &mut w.sum;
        sum.nodes = s.nodes;
        sum.layout_micros += s.layout_micros;
        sum.style_micros += s.style_micros;
        sum.flex_micros += s.flex_micros;
        sum.text_micros += s.text_micros;
        sum.relayout |= s.relayout;
        sum.styled += s.styled;
        sum.matched += s.matched;
        sum.memo_hits += s.memo_hits;
        sum.passed += s.passed;
        sum.laid_out += s.laid_out;
        sum.measured += s.measured;
        sum.shaped += s.shaped;
    }

    /// Give each node of `todo` its place in the window (and what moves
    /// with it: its children). `rebuild`: the nodes to build again.
    fn place_nodes(&mut self, env: &PlaceEnv, root: NodeId, todo: &[NodeId], rebuild: &mut FastSet<NodeId>) {
        let ctx = env.ctx;
        if !self.glide_parents.is_empty() {
            self.glide_parents.clear();
            self.glide_shifted.clear();
        }
        // (node, the point its local box is measured from)
        let mut stack: Vec<(NodeId, f32, f32)> = Vec::new();
        for &id in todo {
            let origin = match ctx.node(id).and_then(|n| n.parent) {
                None if id == root => Some((0.0, 0.0)),
                None => None,
                // a text node places what is inside it
                Some(p) if text_leaf(ctx, p, env.types, &self.layouts) => None,
                // a fixed node: its box is measured from the window's corner
                // (when its parent has a place: else it has none either), on
                // an axis without insets from the parent's (its static
                // position, rf_layout::Style::fixed_static)
                Some(p) if !self.fixed.is_empty() && self.fixed.contains(&id) => self.layout(p).filter(|l| !l.is_span).map(|l| self.fixed_origin(id, (l.rect.x, l.rect.y))),
                // what is inside a node whose content is skipped has no place
                Some(p) if self.skips.skipped(p) => {
                    self.unplace(ctx, id);
                    None
                }
                // (a span has no box: nothing in it has a place)
                Some(p) => self.layout(p).filter(|l| !l.is_span).map(|l| (l.rect.x, l.rect.y)),
            };
            if let Some((x, y)) = origin {
                stack.push((id, x, y));
            }
            while let Some((id, x, y)) = stack.pop() {
                self.place(env, id, x, y, rebuild, &mut stack);
            }
        }
    }

    /// Where the local box of `c`, an absolute or fixed box in a text, is
    /// measured from. As every absolute box, it is placed against its
    /// parent's padding box: that of the text `text` (its box and style),
    /// or on a web page that of its containing block (`block`: the nearest
    /// positioned ancestor, containing.rs); a fixed box against the window. An axis without insets
    /// keeps the static position `corner` (where the box would be in the
    /// line). `None` when it has no box.
    fn out_of_line_origin(&self, c: NodeId, text: (Rect, &ComputedStyle), block: Option<NodeId>, corner: (f32, f32)) -> Option<(f32, f32)> {
        let cs = self.layout_style(c)?;
        let local = self.local.borrow().rects.get(c.index()?).copied().flatten()?;
        let (w, h) = (local.rect.width, local.rect.height);
        let l = &cs.layout;
        let padding_box = |r: Rect, s: &ComputedStyle| {
            let b = &s.layout.border;
            Rect::new(r.x + b.left, r.y + b.top, r.width - b.left - b.right, r.height - b.top - b.bottom)
        };
        let cb = match block.and_then(|b| self.layout(b)).filter(|b| !b.is_span) {
            _ if l.position == L::Position::Fixed => Rect::new(0.0, 0.0, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)),
            Some(b) => padding_box(b.rect, &b.style),
            None => padding_box(text.0, text.1),
        };
        let len = inset_len;
        // (margins in percent: of the width, on both axes)
        let px = |d: L::Dimension| len(d, cb.width).unwrap_or(0.0);
        // both insets and an auto margin: the margin takes the room left
        // (both: half each; with too little room, across the start keeps
        // its margin, CSS 2 10.3.7; down both stay equal, 10.6.4)
        let auto = |d: L::Dimension| d == L::Dimension::Auto;
        let share = |free: f32, s: bool, e: bool, across: bool| match (s, e) {
            (true, true) if across && free < 0.0 => if l.rtl { free } else { 0.0 },
            (true, true) => free / 2.0,
            (true, false) => free,
            _ => 0.0,
        };
        let x = match (len(l.inset.left, cb.width), len(l.inset.right, cb.width)) {
            (Some(left), Some(right)) if auto(l.margin.left) || auto(l.margin.right) => {
                let free = cb.width - left - right - w - px(l.margin.left) - px(l.margin.right);
                cb.x + left + px(l.margin.left) + share(free, auto(l.margin.left), auto(l.margin.right), true)
            }
            (Some(left), _) => cb.x + left + px(l.margin.left),
            (None, Some(right)) => cb.x + cb.width - right - px(l.margin.right) - w,
            (None, None) => corner.0 + local.rect.x,
        };
        let y = match (len(l.inset.top, cb.height), len(l.inset.bottom, cb.height)) {
            (Some(top), Some(bottom)) if auto(l.margin.top) || auto(l.margin.bottom) => {
                let free = cb.height - top - bottom - h - px(l.margin.top) - px(l.margin.bottom);
                cb.y + top + px(l.margin.top) + share(free, auto(l.margin.top), auto(l.margin.bottom), false)
            }
            (Some(top), _) => cb.y + top + px(l.margin.top),
            (None, Some(bottom)) => cb.y + cb.height - bottom - px(l.margin.bottom) - h,
            (None, None) => corner.1 + local.rect.y,
        };
        Some((x - local.rect.x, y - local.rect.y))
    }

    /// The clips and spaces native widgets gave the children they placed
    /// in this layout.
    fn take_clips(&mut self, ctx: &Context) {
        // the clips of children placed by native widgets in this layout
        for (id, clip, placing) in std::mem::take(&mut self.local.get_mut().clips) {
            if let Some(Some(l)) = self.layouts.get_mut(id.index().unwrap()).filter(|l| l.as_ref().is_some_and(|l| l.id == id)) {
                self.kept.touch(id);
                l.edit_rare(clip.is_none(), |r| r.clip = clip);
                // (most children: no placing before, none now)
                if l.placing() != placing.as_ref() {
                    l.set_placing(placing);
                    self.kept.touch(id);
                    if self.lift_path.contains(&id) {
                        self.lift_touch.push(id);
                    }
                    // the pictures of the layers above hold the old place
                    self.touch(ctx, id, false);
                }
            }
        }
        for (id, space) in std::mem::take(&mut self.local.get_mut().spaces) {
            if let Some(Some(l)) = self.layouts.get_mut(id.index().unwrap()).filter(|l| l.as_ref().is_some_and(|l| l.id == id)) {
                l.set_child_space(space);
                self.kept.touch(id);
                self.touch(ctx, id, true);
                if self.lift_path.contains(&id) {
                    self.lift_touch.push(id);
                }
            }
        }
    }

    /// Work out the matrix of each node on a motion path (`offset-path`)
    /// from the layout: the node's box and the box of its parent. A node
    /// whose matrix changed is drawn again. Nothing to do for apps
    /// without motion paths.
    fn resolve_offsets(&mut self, ctx: &Context) {
        if self.offsets.is_empty() {
            return;
        }
        let nodes: Vec<NodeId> = self.offsets.iter().copied().collect();
        for id in nodes {
            let Some(i) = id.index() else { continue };
            let Some(parent) = ctx.node(id).and_then(|n| n.parent) else { continue };
            let (Some(l), Some(p)) = (self.layouts.get(i).and_then(Option::as_ref).filter(|l| l.id == id), self.layout(parent)) else { continue };
            let Some(t) = l.style.paint.transform.as_deref() else { continue };
            let Some(o) = t.path() else { continue };
            // the parent's box the path is in
            let b = &p.style.layout.border;
            let area = match o.coord {
                rf_core::offset::CoordBox::Border => p.rect,
                rf_core::offset::CoordBox::Padding => Rect::new(p.rect.x + b.left, p.rect.y + b.top, (p.rect.width - b.left - b.right).max(0.0), (p.rect.height - b.top - b.bottom).max(0.0)),
                rf_core::offset::CoordBox::Content => p.content,
            };
            let (w, h) = (l.rect.width, l.rect.height);
            let origin = [t.origin.x + t.origin.x_percent * w / 100.0, t.origin.y + t.origin.y_percent * h / 100.0];
            let geo = rf_core::offset::Geometry { node: [l.rect.x - area.x, l.rect.y - area.y, w, h], area: [area.width, area.height], radius: p.style.paint.border_radius, origin };
            let m = o.resolve(&geo);
            if m == o.resolved {
                continue;
            }
            if let Some(Some(l)) = self.layouts.get_mut(i)
                && let Some(o) = Arc::make_mut(&mut l.style).paint.transform.as_mut().and_then(|t| t.offset.as_mut())
            {
                o.resolved = m;
            }
            // (a new place on the screen: as for a new transform)
            self.kept.touch(id);
            if !self.chunks.is_empty() {
                self.touch(ctx, id, false);
            }
            self.visual_version += 1;
            self.style_moved = true;
            self.layers_stale();
        }
    }

    /// Move the layout glides on to `now` (paint only: nothing is laid out).
    fn step_glides(&mut self, now: f64) {
        // A node with no place now does not glide. (`unplace` ends its
        // glide; after `invalidate` a node that got no place is not
        // unplaced: it has no layout from before.)
        let gone: Vec<NodeId> = self.glides.away().filter(|&n| self.layout(n).is_none()).collect();
        for n in gone {
            self.glides.unplaced(n);
        }
        let (kept, mut moved) = (&mut self.kept, false);
        self.animating |= self.glides.step(now, |n| {
            kept.touch(n);
            moved = true;
        });
        if moved {
            // (a node that glides is drawn at another place inside the
            // kept picture of a layer above it)
            self.layers_stale();
        }
    }

    /// The lifted nodes of every stacking context, in paint order. A node
    /// is a stacking context when it is lifted itself (it has a z-index or
    /// is fixed), has an opacity below 1, a transform or an effect (`filter`,
    /// `clip-path`, ...: its picture is one layer); the root is one.
    /// A node with a z-index belongs to the nearest context above it; a
    /// fixed node to the root; a sticky node without a z-index to its
    /// scroll container, if that comes first.
    /// The paint order of CSS for positioned nodes without a `z-index`: a
    /// positioned node is drawn after the in-flow boxes of its stacking
    /// context, in tree order with `z-index: 0`. Only a node that an in-flow
    /// sibling follows is lifted for that (the others are drawn in that
    /// order already), and it makes no stacking context. Worked out again
    /// when the tree's structure or the set of positioned nodes changed:
    /// one pass over the children of their parents.
    /// The parent of `node` that has a box: past the parents with
    /// `display: contents` (not `contents-box`), whose children are the
    /// children of the box around them.
    pub(crate) fn box_parent(&self, ctx: &Context, node: NodeId) -> Option<NodeId> {
        let mut p = ctx.node(node)?.parent?;
        while self.layout_style(p).is_some_and(|s| s.layout.display == L::Display::Contents && !s.contents_box) {
            p = ctx.node(p)?.parent?;
        }
        Some(p)
    }

    /// Does `id` pass the 3D space it is in on to its children, as CSS
    /// gives `preserve-3d` to the children of the element: a node without
    /// a box (`display: contents`, a `<show>`, a `<repeat>`), a span drawn
    /// by its text, or the anonymous text of the HTML preset (no element).
    pub(crate) fn passes_space(&self, ctx: &Context, id: NodeId, l: &NodeLayout) -> bool {
        no_box(&l.style) || l.is_span || (l.style.paint.transform.is_none() && ctx.node(id).is_some_and(|n| ctx.lookup_atom(crate::html::ANONYMOUS).and_then(|a| ctx.registry().find(a)).is_some_and(|t| ctx.registry().is_a(n.ty, t))))
    }

    /// The node whose 3D space `node` is in: its parent, past the nodes
    /// that pass their space on ([`Self::passes_space`]).
    pub(crate) fn space_parent(&self, ctx: &Context, node: NodeId) -> Option<NodeId> {
        let mut p = ctx.node(node)?.parent?;
        while self.layout(p).is_some_and(|l| self.passes_space(ctx, p, l)) {
            p = ctx.node(p)?.parent?;
        }
        Some(p)
    }

    /// The children of `node` with the children of its children without a
    /// box in their place (see [`Self::box_parent`]), in tree order.
    fn box_children(&self, ctx: &Context, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = ctx.node(node).map_or(Vec::new(), |n| n.children.iter().rev().copied().collect());
        while let Some(c) = stack.pop() {
            if self.layout_style(c).is_some_and(|s| s.layout.display == L::Display::Contents && !s.contents_box) {
                stack.extend(ctx.node(c).map_or(&[][..], |n| &n.children).iter().rev());
            } else {
                out.push(c);
            }
        }
        out
    }

    /// The positioned children of the box `parent` that are lifted (see
    /// `auto_lifted`), into `want`, and all its positioned children into
    /// `kids`. `text`, `anon`: the types of a text and of the anonymous
    /// text of the HTML preset.
    fn lift_in(&self, ctx: &Context, parent: NodeId, text: Option<TypeId>, anon: Option<TypeId>, kids: &mut Vec<NodeId>, want: &mut Vec<NodeId>) {
        kids.clear();
        want.clear();
        let is_anon = |n: NodeId| anon.is_some() && ctx.node(n).map(|x| x.ty) == anon;
        // (the positioned boxes of an anonymous text belong to the block
        // around it: see below)
        if is_anon(parent) {
            return;
        }
        let mut all = self.box_children(ctx, parent);
        // (a positioned box in the anonymous text of the HTML preset is one
        // of the block's positioned boxes, after that text: CSS paints it
        // with them, after a positioned sibling before the text; gap 361)
        if anon.is_some() && all.iter().any(|&c| is_anon(c)) {
            all = all.into_iter().flat_map(|c| std::iter::once(c).chain(if is_anon(c) { self.box_children(ctx, c) } else { Vec::new() }.into_iter().filter(|n| self.positioned.contains(n)))).collect();
        }
        kids.extend(all.iter().copied().filter(|c| self.positioned.contains(c)));
        // (a box that a box with `overflow` above it does not clip is drawn
        // from above that box: gap 560)
        let escapes = |c: &NodeId| !self.escapes.is_empty() && self.escapes.contains_key(c);
        // (the boxes in a text flow with it)
        if kids.is_empty() || text.is_some_and(|t| ctx.node(parent).is_some_and(|pn| ctx.registry().is_a(pn.ty, t))) {
            want.extend(kids.iter().copied().filter(escapes));
            return;
        }
        let mut flow_after = false;
        let context = |c: &NodeId| !self.contexts.is_empty() && self.contexts.contains(c);
        for &c in all.iter().rev() {
            if self.positioned.contains(&c) {
                // (a stacking context in the flow: only after a lifted
                // sibling, below; it is no in-flow box for the ones before)
                if !context(&c) && (flow_after || escapes(&c)) {
                    want.push(c);
                }
            } else if !self.lifted.contains(&c) {
                flow_after |= self.layout_style(c).is_some_and(|s| s.layout.display != L::Display::None && !s.layout.position.out_of_flow());
            }
        }
        // (the positioned siblings after a lifted one are drawn after it)
        let mut lifting = false;
        for &c in &all {
            if self.positioned.contains(&c) {
                if lifting && !want.contains(&c) {
                    want.push(c);
                }
                lifting |= want.contains(&c);
            }
        }
    }

    /// The box that the children of `node` are children of: `node`, or
    /// the box around it when it has none (`display: contents`).
    fn box_of(&self, ctx: &Context, node: NodeId) -> Option<NodeId> {
        match self.layout_style(node).is_some_and(|s| s.layout.display == L::Display::Contents && !s.contents_box) {
            true => self.box_parent(ctx, node),
            false => Some(node),
        }
    }

    /// `auto_lifted` follows the tree and the styles. Only the boxes with
    /// a change among their children are looked at: a box whose child
    /// list changed, and the box around a node that is positioned, in
    /// the flow or lifted in another way than before (`lift_changed`). A
    /// row that lands in a long feed of cards with badges costs its own
    /// boxes.
    fn lift_positioned(&mut self, ctx: &Context) {
        use rf_core::tree::dirty::CHILDREN;
        let version = ctx.structure_version();
        if !self.positioned_dirty && version == self.positioned_version {
            return;
        }
        let structure = version != self.positioned_version;
        (self.positioned_dirty, self.positioned_version) = (false, version);
        let changed = std::mem::take(&mut self.lift_changed);
        let all = std::mem::take(&mut self.lift_all);
        if self.positioned.is_empty() && self.auto_lifted.is_empty() {
            return;
        }
        let text = ctx.registry().find(atoms::TEXT);
        let anon = ctx.lookup_atom(crate::html::ANONYMOUS).and_then(|a| ctx.registry().find(a));
        // the boxes to look at
        let mut parents: Vec<NodeId> = Vec::new();
        // (nodes with no box around them: a root with `display: contents`)
        let mut loose: Vec<NodeId> = Vec::new();
        if all {
            parents.extend(self.positioned.iter().filter_map(|&n| self.box_parent(ctx, n)));
        } else {
            let mut look = |n: NodeId| match self.box_of(ctx, n) {
                Some(b) => parents.push(b),
                None => loose.push(n),
            };
            for &n in &changed {
                if ctx.node(n).is_some() {
                    // (the node itself too, when it has a box: its
                    // children may be its own now, or no longer)
                    look(n);
                    if let Some(p) = ctx.node(n).and_then(|x| x.parent) {
                        look(p);
                    }
                }
            }
            if structure {
                ctx.tree().changed().iter().filter(|&&n| ctx.node(n).is_some_and(|x| x.dirty & CHILDREN != 0)).for_each(|&n| look(n));
            }
        }
        // (the positioned boxes of an anonymous text: with the block around it)
        if anon.is_some() {
            let around: Vec<NodeId> = parents.iter().filter(|&&p| ctx.node(p).map(|x| x.ty) == anon).filter_map(|&p| self.box_parent(ctx, p)).collect();
            parents.extend(around);
        }
        parents.sort_unstable();
        parents.dedup();
        let (mut kids, mut want) = (Vec::new(), Vec::new());
        let mut moved = false;
        // (the children of no box are lifted by none)
        for n in loose {
            for c in self.box_children(ctx, n) {
                if self.auto_lifted.remove(&c) {
                    self.lifted.remove(&c);
                    self.lift_log.push(c);
                    moved = true;
                }
            }
        }
        // (a node that has no box now, `display: contents`, is no child of a box)
        for &n in &changed {
            if self.box_of(ctx, n) != Some(n) && self.auto_lifted.remove(&n) {
                self.lifted.remove(&n);
                self.lift_log.push(n);
                moved = true;
            }
        }
        for p in parents {
            self.lift_in(ctx, p, text, anon, &mut kids, &mut want);
            for &c in &kids {
                if want.contains(&c) {
                    if self.auto_lifted.insert(c) {
                        self.lifted.insert(c);
                        self.lift_log.push(c);
                        moved = true;
                    }
                } else if self.auto_lifted.remove(&c) {
                    self.lifted.remove(&c);
                    self.lift_log.push(c);
                    moved = true;
                }
            }
        }
        // (tests: the same as from all the boxes)
        #[cfg(test)]
        {
            let mut parents: Vec<NodeId> = self.positioned.iter().filter_map(|&n| self.box_parent(ctx, n)).collect();
            let around: Vec<NodeId> = parents.iter().filter(|&&p| anon.is_some() && ctx.node(p).map(|x| x.ty) == anon).filter_map(|&p| self.box_parent(ctx, p)).collect();
            parents.extend(around);
            let mut full: FastSet<NodeId> = FastSet::default();
            for p in parents {
                self.lift_in(ctx, p, text, anon, &mut kids, &mut want);
                full.extend(want.iter().copied());
            }
            assert!(full == self.auto_lifted, "lift_positioned: the boxes with a change gave {:?}, all the boxes give {full:?}", self.auto_lifted);
        }
        if !moved {
            return;
        }
        // (another paint order: no kept piece holds)
        self.kept.drop_all();
        self.style_moved = true;
    }

    /// Must `build_layers` run? Not when nothing it reads changed: the
    /// tree's structure, the sets of lifted and top layer nodes, the
    /// escapes, the styles of the nodes on `lift_path` and the layout
    /// (`touched`: such a node was styled again, or laid out). A page with
    /// hundreds of positioned boxes (a feed of cards) then pays nothing
    /// for them when one label changes.
    fn layers_wanted(&mut self, ctx: &Context, touched: bool) -> bool {
        if self.lifted.is_empty() && self.layers.is_empty() {
            // (nothing is lifted: what is kept for the lists goes, and the
            // next list is made from all lifted nodes)
            if !self.lift_at.is_empty() || !self.lift_path.is_empty() {
                self.lift_full = true;
            }
            self.lift_log.clear();
            self.lift_touch.clear();
            self.escapes_changed.clear();
            return false;
        }
        let key = Some((ctx.structure_version(), self.lifted.len(), self.auto_lifted.len(), self.top.len()));
        if !touched && key == self.layers_key && self.lift_log.is_empty() && self.escapes_changed.is_empty() && self.top == self.layers_top && !self.lift_full {
            return false;
        }
        self.layers_key = key;
        true
    }

    /// Before the tree's changes are forgotten (`clear_dirty`): when the
    /// lists of lifted nodes did not see a change of the structure, the
    /// next update makes them from all lifted nodes.
    fn tree_seen(&mut self, ctx: &Context) {
        if self.lift_tree != ctx.structure_version() && (!self.lift_path.is_empty() || !self.lift_at.is_empty()) {
            self.lift_full = true;
        }
        // (and `escapes`, the same)
        if self.escapes_tree != ctx.structure_version() && !self.abs_path.is_empty() {
            self.abs_full = true;
        }
    }

    /// Is `node` the root as the viewport ([`is_viewport`])? It scrolls,
    /// but the window is its clip: it cuts nothing of what it holds.
    pub(crate) fn is_viewport(&self, node: NodeId) -> bool {
        self.viewport == Some(node)
    }

    /// Is `node` placed against the window (`position: fixed`, not under a transform)?
    pub(crate) fn is_fixed(&self, node: NodeId) -> bool {
        !self.fixed.is_empty() && self.fixed.contains(&node)
    }

    /// Is `node` a sticky box (or one that follows an anchor)?
    pub(crate) fn is_sticky(&self, node: NodeId) -> bool {
        !self.sticky.is_empty() && self.sticky.contains(&node)
    }

    /// Is `node` in the top layer (`top-layer`, last update)?
    pub(crate) fn in_top_layer(&self, node: NodeId) -> bool {
        !self.top.is_empty() && self.top.contains_key(&node)
    }

    /// When the top layer at or above `node` was joined (0: none).
    fn top_of(&self, ctx: &Context, node: NodeId) -> u64 {
        std::iter::successors(Some(node), |&n| ctx.node(n).and_then(|x| x.parent)).find_map(|n| self.top.get(&n).copied()).unwrap_or(0)
    }

    /// How far the sticky nodes at and above `node` move it now, from its
    /// place in the layout (nothing when there are none).
    pub(crate) fn sticky_shift(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId) -> (f32, f32) {
        if self.sticky.is_empty() {
            return (0.0, 0.0);
        }
        let mut shift = (0.0, 0.0);
        for n in std::iter::successors(Some(node), |&n| ctx.node(n).and_then(|x| x.parent)) {
            if self.sticky.contains(&n)
                && let Some(l) = self.layout(n)
            {
                let off = self.sticky_off(ctx, scroll, n, l, (0.0, 0.0));
                shift = (shift.0 - off.0, shift.1 - off.1);
            }
        }
        shift
    }

    /// Is `id` inside the container of a sandboxed document?
    fn in_contained(&self, ctx: &Context, id: NodeId) -> bool {
        !self.contained.is_empty() && std::iter::successors(ctx.node(id).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).any(|p| self.contained.contains_key(&p))
    }

    /// Is there a node above `id` that holds the fixed nodes inside it (a
    /// transform, `contain: layout` or `paint`)?
    fn under_transform(&self, ctx: &Context, id: NodeId) -> bool {
        std::iter::successors(ctx.node(id).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent)).any(|p| self.layout_style(p).is_some_and(holds_fixed))
    }

    /// The offset `off` of a sticky node's box (see `display_list`) after
    /// the move that keeps it in view: the node stays at its `top` (or
    /// `bottom`, `left`, `right`) distance from the edge of the nearest
    /// scroll container's view while that scrolls, but never leaves its
    /// parent's content box.
    pub(crate) fn sticky_off(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32)) -> (f32, f32) {
        // (an anchored node moves with its anchor: anchor_pos.rs)
        if !self.anchors.is_empty()
            && let Some(a) = self.anchors.get(&id)
        {
            return self.anchor_off(ctx, scroll, id, a, off);
        }
        let Some(mut parent) = ctx.node(id).and_then(|n| n.parent) else { return off };
        // (a box with no box of its own, `display: contents` or a `<show>`,
        // is no containing block: the one above it is)
        while self.layout(parent).is_some_and(|pl| pl.style.layout.display == L::Display::Contents)
            && let Some(up) = ctx.node(parent).and_then(|n| n.parent)
        {
            parent = up;
        }
        let Some(pl) = self.layout(parent) else { return off };
        // the nearest scroll container above (`overflow` scroll, auto or
        // hidden; the page). A box that only clips (`overflow: clip`,
        // `contain: paint`) is none: CSS looks past it. (The container of a
        // sandboxed document holds what is in it.)
        let scrolls = |c: NodeId, cl: &NodeLayout| {
            cl.style.paint.clip
                && (cl.style.layout.overflow == L::Overflow::Scroll
                    || (cl.style.layout.overflow == L::Overflow::Hidden && cl.style.scroll.axes & style::ScrollStyle::CLIPPED == 0)
                    || (!self.contained.is_empty() && self.contained.contains_key(&c)))
        };
        let mut cur = Some(parent);
        let (sc, sl) = loop {
            let Some(c) = cur else { return off };
            match self.layout(c) {
                Some(cl) if scrolls(c, cl) => break (c, cl),
                Some(_) => cur = ctx.node(c).and_then(|n| n.parent),
                None => return off,
            }
        };
        let s = scroll.get(&sc).copied().unwrap_or((0.0, 0.0));
        let b = &sl.style.layout.border;
        // the view, in layout coordinates (the padding box, scrolled)
        let view = Rect::new(sl.rect.x + b.left + s.0, sl.rect.y + b.top + s.1, sl.rect.width - b.left - b.right, sl.rect.height - b.top - b.bottom);
        // the box the node stays in: its parent's content box (for the
        // scroll container itself: all it scrolls over)
        let hold = if parent == sc {
            Rect::new(sl.rect.x, sl.rect.y, sl.rect.width.max(sl.content_size.0), sl.rect.height.max(sl.content_size.1))
        } else {
            pl.content
        };
        let inset = |d: L::Dimension, whole: f32| d.linear().map(|(percent, px)| percent / 100.0 * whole + px);
        // the move along one direction: (start of the node, its size, start
        // and size of the view, start and size of the holding box)
        let along = |start: Option<f32>, end: Option<f32>, at: f32, size: f32, v: (f32, f32), h: (f32, f32)| -> f32 {
            if let Some(start) = start {
                let want = v.0 + start;
                if at < want {
                    return (want - at).min(h.0 + h.1 - (at + size)).max(0.0);
                }
            } else if let Some(end) = end {
                let want = v.0 + v.1 - end - size;
                if at > want {
                    return (want - at).max(h.0 - at).min(0.0);
                }
            }
            0.0
        };
        let i = &l.style.layout.inset;
        let dx = along(inset(i.left, view.width), inset(i.right, view.width), l.rect.x, l.rect.width, (view.x, view.width), (hold.x, hold.width));
        let dy = along(inset(i.top, view.height), inset(i.bottom, view.height), l.rect.y, l.rect.height, (view.y, view.height), (hold.y, hold.height));
        (off.0 - dx, off.1 - dy)
    }

    /// How far the place of `id` in its parent moves only because the
    /// parent grew or shrank at its top or left side (the parent kept its
    /// bottom or right edge where it was: a stack held at the bottom of
    /// the window): for a layout glide, the place is measured from the edge
    /// that stayed. So a child of such a stack glides when it moves on
    /// screen, and stays still when only its offset from the top changed.
    fn glide_shift(&mut self, ctx: &Context, id: NodeId) -> (f32, f32) {
        let Some((was, now)) = ctx.node(id).and_then(|n| n.parent).and_then(|p| self.glide_parents.get(&p)) else { return (0.0, 0.0) };
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        // (kept the end edge, moved the start one: the size change is at the start)
        let shift = |s0: f32, e0: f32, s1: f32, e1: f32| if !near(s0, s1) && near(e0, e1) { (e1 - s1) - (e0 - s0) } else { 0.0 };
        let d = (shift(was.x, was.x + was.width, now.x, now.x + now.width), shift(was.y, was.y + was.height, now.y, now.y + now.height));
        if d == (0.0, 0.0) || !self.glide_shifted.insert(id) {
            return (0.0, 0.0);
        }
        d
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
        let rect = Rect::new(px + l.rect.x, py + l.rect.y, l.rect.width, l.rect.height);        // (a node that was a span in a text has nothing of a box yet)
        // (a text that is a box now, its spans pieces of no text: its old
        // lines go)
        let full = rebuild.remove(&id) || !nl.placed || nl.is_span || (nl.text.is_some() && !text_leaf_styled(ctx, id, types, &self.layouts, Some(&nl.style)));
        let moved = !nl.placed || (rect.x, rect.y) != (nl.rect.x, nl.rect.y);
        // the clip a widget gave the node goes when the node has left that
        // widget (also when its box stays where it was: a hidden node at 0, 0)
        let old_clip = nl.clip().is_some() && !ctx.node(id).and_then(|n| n.parent).is_some_and(|p| self.placing.contains(&p));
        if old_clip {
            self.kept.touch(id);
            nl.edit_rare(true, |r| r.clip = None);
        }
        // (a node with `transition: layout`: a new place in its parent starts a glide)
        if !self.glides.is_empty() && {
            let flow = !matches!(nl.style.layout.position, L::Position::Absolute | L::Position::Fixed);
            let shift = self.glide_shift(ctx, id);
            if nl.placed && (rect.width, rect.height) != (nl.rect.width, nl.rect.height) {
                self.glide_parents.insert(id, (nl.rect, rect));
            }
            self.glides.moved(id, [l.rect.x, l.rect.y, l.rect.width, l.rect.height], shift, flow, inputs.now, inputs.reduced_motion)
        } {
            self.kept.touch(id);
        }
        if !full && !moved {
            self.layouts[i] = Some(nl);
            return;
        }
        self.kept.touch(id);
        // the node's `perspective` is in the matrices of its children, from
        // its box: their pieces hold the old box
        if crate::space3d::eye(&nl.style.paint).is_some() && (rect.width, rect.height) != (nl.rect.width, nl.rect.height) {
            for &c in ctx.node(id).map_or(&[][..], |n| &n.children) {
                self.kept.touch(c);
            }
        }
        let content = content_box(rect, &nl.style.layout);
        // (a node placed now, or a box now: the lists of lifted nodes look at it again)
        if (!nl.placed || nl.is_span) && self.lift_path.contains(&id) {
            self.lift_touch.push(id);
        }
        if nl.is_span && self.abs_path.contains(&id) {
            self.abs_touch.push(id);
        }
        (nl.rect, nl.content, nl.placed, nl.is_span) = (rect, content, true, false);
        let is_text = text_leaf_styled(ctx, id, types, &self.layouts, Some(&nl.style));
        if full {
            let mut placeholder = false;
            let mut spans = Vec::new();
            let mut inlines = Vec::new();
            let mut field = None;
            let mut decorated: Vec<(usize, NodeId, TextStyle)> = Vec::new();
            let mut decorations = None;
            let mut first = None;
            let mut look = None;
            let text = match font_set {
                Some(set) if is_text => {
                    let own = nl.style.text;
                    let style_of = |n: NodeId| if n == id { Some(PieceStyle { text: own, inline: false, atomic: false, block_box: false, block: false, edges: [0.0; 2], boxed: false, items_gap: items_gap(&nl.style), out_of_flow: false, contents: false }) } else { self.layout_style(n).and_then(piece_style) };
                    let mut p = pieces(ctx, id, inputs.language, types, &style_of);
                    placeholder = p.placeholder;
                    // ::placeholder (placeholder.rs): the placeholder in its own style
                    let ph_part = crate::placeholder::part_of(&self.first.placeholders, ctx, id).copied();
                    look = placeholder_pieces(&mut p, ph_part.as_ref(), &own, !is_kind(ctx, id, types.textarea));
                    // (the style of the paragraph: the placeholder's, when it shows)
                    let para = look.map_or(own, |l| TextStyle { rise: 0.0, ..l.text });
                    let mut end = 0;
                    for p in p.list.iter().filter(|p| p.node != id) {
                        end += p.text.len();
                        spans.push((end, p.node));
                    }
                    // (vertical text: horizontal lines along the height of the box, drawn turned)
                    let w = final_widths(ctx, id, types, &para, line_room(content, &own));
                    // ::first-line and ::first-letter (first_line.rs): the
                    // text laid out with their styles
                    let parts = if is_kind(ctx, id, types.input) { None } else { self.first.of(id) };
                    let boxes = boxes_at(&p.inlines, &p.gaps, |c| self.inline.get(&c).map(|b| along_line(b.bx, &own)));
                    let laid = parts.map(|parts| crate::first_line::lay_parts(&mut self.text_cache.borrow_mut(), fonts, &set, &p.list, &boxes, &own, w, parts));
                    if let (Some(l), Some(parts)) = (&laid, parts) {
                        first = Some(Arc::new(crate::first_line::paint_of(l, parts)));
                    }
                    let list = laid.as_ref().map_or(&p.list[..], |l| &l.pieces[..]);
                    // (end byte, node, style) of the pieces with a text-decoration
                    if list.iter().any(|p| p.style.bits & TextStyle::DECORATION != 0) {
                        let mut end = 0;
                        for p in list {
                            end += p.text.len();
                            decorated.push((end, p.node, p.style));
                        }
                    }
                    if is_kind(ctx, id, types.textarea) {
                        // drop the old block first: the field then changes it in place
                        nl.field = None;
                        if let Some(piece) = p.list.first() {
                            let (block, shows_placeholder) = self.fields.layout(ctx, fonts, &set, id, piece, p.placeholder, &para, w);
                            if shows_placeholder && !decorated.is_empty()
                                && let Some(para) = block.paragraphs_from(0).next()
                            {
                                decorations = Some(self::decorations(fonts, &set, &para.layout, &decorated, usize::MAX, &mut self.skip_ink.borrow_mut()).into_boxed_slice()).filter(|d| !d.is_empty());
                            }
                            field = Some(block);
                            placeholder = shows_placeholder;
                        }
                        None
                    } else {
                        let mut tl = match &laid {
                            Some(l) => l.layout.clone(),
                            None => self.text_cache.borrow_mut().layout(fonts, &set, &p.list, &boxes, &para, w),
                        };
                        if is_kind(ctx, id, types.input) {
                            // the lines of the placeholder's text-decoration (in its color)
                            if look.is_some() && !decorated.is_empty() {
                                decorations = Some(self::decorations(fonts, &set, &tl, &decorated, usize::MAX, &mut self.skip_ink.borrow_mut()).into_boxed_slice()).filter(|d| !d.is_empty());
                            }
                            field = Some(Arc::new(rf_text::TextBlock::single(tl.clone())));
                        } else {
                            // text-overflow: ellipsis, for one line that is cut at the box
                            if own.bits & TextStyle::ELLIPSIS != 0 && w.wrap.is_none() && nl.style.paint.clip
                                && let Some(cut) = self.text_cache.borrow_mut().ellipsized(fonts, &set, list, &boxes, &own, w, &tl, line_room(content, &own))
                            {
                                tl = cut;
                            }
                            // a text broken across columns: its later lines move
                            if let Some(pieces) = self.pieces_of(ctx, &types, id) {
                                tl = Arc::new(tl.fragmented(&pieces));
                            }
                            if own.writing_mode() == 2 && tl.lines.len() > 1 {
                                tl = Arc::new(lines_reversed(&tl, content.width));
                            }
                            if !decorated.is_empty() || !p.boxed.is_empty() {
                                let mut all = self::decorations(fonts, &set, &tl, &decorated, first.as_ref().map_or(0, |f| f.end), &mut self.skip_ink.borrow_mut());
                                // the boxes of spans, behind the text (box-decoration-break)
                                let boxes: Vec<NodeId> = p.inlines.iter().map(|&(_, c)| c).collect();
                                for &(node, a, z) in &p.boxed {
                                    if let Some(s) = self.layout_style(node) {
                                        span_boxes(ctx, fonts, &set, &tl, &boxes, node, s, a, z, &mut all);
                                    }
                                }
                                decorations = Some(all.into_boxed_slice()).filter(|d| !d.is_empty());
                            }
                        }
                        inlines = p.inlines.clone();
                        Some(tl)
                    }
                }
                _ => None,
            };
            let icon = nl.icon().cloned();
            let mut pixels = false;
            let image = match image_of(ctx, id, icon.as_deref(), svg_type, inputs.vectors, inputs.images, Some(inputs.standing), shown_before(Some(&nl), inputs.states)) {
                Some(Ok(img)) => {
                    pixels = matches!(img, Graphic::Pixels(_));
                    Some(img)
                }
                Some(Err(NoImage::Bad(e))) => {
                    self.warn(e);
                    None
                }
                Some(Err(NoImage::Missing { src, placeholder, decoding: true, .. })) => {
                    // the image cache decodes it again (the node is one of
                    // its image nodes): the node is laid out when it is
                    // there (`picture_decoded`)
                    self.wait_for(ctx, id, &src);
                    pixels = true;
                    placeholder
                }
                Some(Err(NoImage::Missing { src, svg, placeholder, decoding: false })) => {
                    // the Ui loads it from its assets or warns (assets/mod.rs).
                    // Not for a node its widget hid: it asks when it shows.
                    // (a placeholder that is not there either)
                    if placeholder.is_none()
                        && let Some(name) = ctx.get_set(id, atoms::PLACEHOLDER).and_then(Value::as_str).filter(|n| !n.is_empty())
                    {
                        self.wait_for(ctx, id, name);
                    }
                    self.wait_for(ctx, id, &src);
                    if !self.local.get_mut().hidden.contains(&id) {
                        self.missing.push((id, src, svg));
                        pixels = !svg;
                    }
                    placeholder
                }
                None => None,
            };
            if pixels {
                self.image_nodes_changed |= self.image_nodes.insert(id);
                self.image_touched.push(id);
            } else if !self.image_nodes.is_empty() {
                self.image_nodes_changed |= self.image_nodes.remove(&id);
            }
            if let (Some(Graphic::Vector(v)), Some(set)) = (&image, &font_set) {
                v.prepare_text(fonts, set, nl.style.text.svg_paint());
            }
            // a field scrolls over its text (plus room for the caret)
            nl.content_size = match &field {
                Some(b) => (rect.width - content.width + b.width + 2.0, rect.height - content.height + b.height),
                None => (l.content_size.width, l.content_size.height),
            };
            (nl.text, nl.placeholder, nl.field) = (text, placeholder, field);
            // (the look of a placeholder with ::placeholder rules; without
            // them it is made from the style when it is drawn)
            let look = look.filter(|_| placeholder && crate::placeholder::part_of(&self.first.placeholders, ctx, id).is_some()).map(Box::new);
            nl.edit_rare(image.is_none() && spans.is_empty() && inlines.is_empty() && first.is_none() && look.is_none(), |r| (r.image, r.spans, r.inlines, r.first, r.placeholder) = (image, spans, inlines, first, look));
            nl.decorations = decorations;
        }
        // the line of an input sits in the middle of its content box, as
        // in browsers: a box lower than the line cuts it at the top and the
        // bottom alike, not only at the bottom
        // (an input has a field and a text; a textarea, also a kind of
        // input, has only the field)
        let (content, item) = match (&nl.field, &nl.text) {
            (Some(b), Some(_)) => (field_line(content, b.height), false),
            // the text of a flex or grid text node: an anonymous item
            (None, Some(tl)) if is_text && nl.style.items && !nl.style.text.vertical() => (anonymous_item(content, tl, &nl.style.layout), true),
            _ => (content, false),
        };
        nl.content = content;
        if is_text {
            // span children: no box, but they keep their style (live colors).
            // (In a text with `display: none` they have no place: what is
            // inside is not styled, and an old style holds no more.)
            if nl.style.layout.display == L::Display::None {
                for k in 0..nl.spans().len() {
                    self.unplace(ctx, nl.spans()[k].1);
                }
            }
            // (each piece's box: the box around its run of letters and
            // those of the pieces inside it, on all its lines, as
            // getBoundingClientRect gives)
            // (a line of a web page with nothing in it, only empty spans,
            // is no line (`measure_text`): its pieces have no size, at its
            // start, as in Chromium)
            let no_line = content.height == 0.0 && is_kind(ctx, id, types.anonymous) && nl.inlines().is_empty();
            let runs = match font_set {
                Some(_) if no_line => vec![Some(Rect::new(content.x, content.y, 0.0, 0.0)); nl.spans().len()],
                Some(set) if nl.style.layout.display != L::Display::None => {
                    let style = |n: NodeId| self.layout_style(n).map(piece_room);
                    // (the boxes in the flow of the text: atomic inlines)
                    let boxes: Vec<TextBox> = match &nl.text {
                        Some(tl) => nl
                            .inlines()
                            .iter()
                            .zip(&tl.inlines)
                            .filter(|((_, c), _)| *c != NodeId::NULL && self.layout_style(*c).is_some_and(|s| !s.layout.position.out_of_flow()))
                            .filter_map(|(&(offset, node), at)| Some(TextBox { offset, node, line: at.line, x: at.x, width: self.inline.get(&node)?.bx.width }))
                            .collect(),
                        None => Vec::new(),
                    };
                    piece_boxes(ctx, id, fonts, &set, &style, nl.spans(), &boxes, nl.text.as_deref(), &nl.style.text, content)
                }
                _ => Vec::new(),
            };
            for (k, &(_, sp)) in nl.spans().iter().enumerate().filter(|_| nl.style.layout.display != L::Display::None) {
                // (a piece with a line break after it has a second entry:
                // its box is the one of the first)
                if nl.spans()[..k].iter().any(|&(_, n)| n == sp) {
                    continue;
                }
                if let Some(s) = self.layouts.get_mut(sp.index().unwrap()).and_then(|s| s.as_mut()).filter(|s| s.id == sp) {
                    self.kept.touch(sp);
                    let run = runs.get(k).copied().flatten().unwrap_or(rect);
                    // (a node that is a span now: the lists of lifted nodes look at it again)
                    if !(s.placed && s.is_span) && self.lift_path.contains(&sp) {
                        self.lift_touch.push(sp);
                    }
                    if !s.is_span && self.abs_path.contains(&sp) {
                        self.abs_touch.push(sp);
                    }
                    (s.rect, s.content, s.placed, s.is_span) = (run, run, true, true);
                    // nothing of a box (it may have been one, elsewhere).
                    // (`transform_animating` and `layout_animating` stay:
                    // they come from the style, which a placed text does not
                    // make again. A padding that moves in a span moves the
                    // text: the span does not sleep, also when it is hidden.)
                    (s.content_size, s.text, s.placeholder, s.field, s.decorations) = ((0.0, 0.0), None, false, None, None);
                    s.edit_rare(true, |r| {
                        r.image = None;
                        r.spans.clear();
                        r.inlines.clear();
                        r.first = None;
                        r.clip = None;
                    });
                }
            }
            // the boxes in the text go where the text layout put them
            // (on whole pixels, so text inside a box stays sharp)
            // (the boxes in a text with `display: none` have no place, as
            // nothing inside a node with `display: none` has: they were not
            // laid out, and an old place of theirs holds no more)
            let none = nl.style.layout.display == L::Display::None;
            if none {
                for k in 0..nl.inlines().len() {
                    let c = nl.inlines()[k].1;
                    if c != NodeId::NULL {
                        self.unplace(ctx, c);
                    }
                }
            }
            if let Some(tl) = &nl.text {
                for (&(_, c), at) in nl.inlines().iter().zip(&tl.inlines).filter(|(c, _)| c.1 != NodeId::NULL && !none) {
                    let (x, y) = inline_corner(content, &nl.style.text, at, self.inline.get(&c), item);
                    // an absolute box: against its containing block
                    if self.layout_style(c).is_some_and(|s| s.layout.position.out_of_flow()) {
                        self.out_of_line.insert(c);
                        // (on a web page: the containing block, the nearest
                        // positioned ancestor, containing.rs)
                        let block = self.text_block(ctx, id, &nl.style, types);
                        if types.anonymous.is_some() {
                            let at = block.and_then(|b| self.layout(b)).map(|l| l.rect);
                            self.cb_text.insert(c, (id, block, at));
                        }
                        match self.out_of_line_origin(c, (rect, &nl.style), block, (x, y)) {
                            Some((x, y)) => stack.push((c, x, y)),
                            None => self.unplace(ctx, c),
                        }
                        continue;
                    }
                    if !self.out_of_line.is_empty() {
                        self.out_of_line.remove(&c);
                    }
                    let x = match (self.layout_style(c), self.inline.get(&c)) {
                        (Some(s), Some(b)) if block_box(s) && !nl.style.text.vertical() => block_in_line_x(content, s, b, x),
                        _ => x,
                    };
                    stack.push((c, x, y));
                }
            }
            if full && let Some(n) = ctx.node(id) {
                // what is in a text node but neither a piece of its text nor
                // a box in it has no place (the children of a text field)
                let mut below: Vec<NodeId> = Vec::new();
                for &c in &n.children {
                    if nl.spans().iter().any(|s| s.1 == c) {
                        below.extend(ctx.node(c).map_or(&[][..], |n| &n.children));
                    } else if !nl.inlines().iter().any(|i| i.1 == c) {
                        self.unplace(ctx, c);
                    }
                }
                // (the pieces inside pieces: nested spans, links)
                while let Some(c) = below.pop() {
                    if nl.spans().iter().any(|s| s.1 == c) {
                        below.extend(ctx.node(c).map_or(&[][..], |n| &n.children));
                    } else if !nl.inlines().iter().any(|i| i.1 == c) {
                        self.unplace(ctx, c);
                    }
                }
            }
        } else if self.skips.skipped(id) {
            // its content is skipped: what is inside has no place
            for k in 0..ctx.node(id).map_or(0, |n| n.children.len()) {
                self.unplace(ctx, ctx.node(id).unwrap().children[k]);
            }
        } else if let Some(n) = ctx.node(id) {
            // An absolute box in an anonymous text is placed against this
            // box: when this box moved or changed, that text places it again.
            if !self.out_of_line.is_empty() {
                for &o in &self.out_of_line {
                    let text = std::iter::successors(ctx.node(o).and_then(|n| n.parent), |&p| ctx.node(p).and_then(|n| n.parent).filter(|_| is_kind(ctx, p, types.span))).find(|&p| !is_kind(ctx, p, types.span));
                    if let Some(t) = text.filter(|&t| ctx.node(t).and_then(|n| n.parent) == Some(id) && is_kind(ctx, t, types.anonymous)) {
                        rebuild.insert(t);
                    }
                }
            }
            // The children follow a move. After a rebuild they are looked at
            // too: one may be new here with the box it had elsewhere.
            for &c in n.children.iter().rev() {
                if !self.fixed.is_empty() && self.fixed.contains(&c) {
                    let (x, y) = self.fixed_origin(c, (rect.x, rect.y));
                    stack.push((c, x, y));
                } else {
                    stack.push((c, rect.x, rect.y));
                }
            }
        }
        self.layouts[i] = Some(nl);
    }

    /// The pieces of a text node that its parent's columns broke, as moves
    /// of its lines (None: it is whole).
    fn pieces_of(&self, ctx: &Context, types: &TextTypes, id: NodeId) -> Option<Vec<rf_text::TextPiece>> {
        let frags = self.local.borrow();
        let frags = frags.frags.get(&id)?;
        // (pieces from a parent it has left, or that has no columns now, are
        // old; so are they in a text (also in a span in one: the span is a
        // piece of the text's lines, not a box with columns) or a widget
        // that places its children, which lay out what is inside them
        // themselves, columns or not)
        let parent = ctx.node(id)?.parent?;
        let ps = &self.layout_style(parent)?.layout;
        if ps.display != L::Display::Block || !ps.columns.any() || in_text(ctx, id, *types, &self.layouts) || self.placing.contains(&parent) {
            return None;
        }
        Some(frags.iter().map(|f| rf_text::TextPiece { line: f.line as usize, dx: f.dx, dy: f.dy }).collect())
    }

    /// The point a fixed node's box is measured from: the window's corner,
    /// or on an axis without insets its parent's corner (`parent`: the
    /// parent's place), where its static position is.
    fn fixed_origin(&self, node: NodeId, parent: (f32, f32)) -> (f32, f32) {
        let (sx, sy) = self.layout_style(node).map_or((false, false), |s| s.layout.fixed_static());
        (if sx { parent.0 } else { 0.0 }, if sy { parent.1 } else { 0.0 })
    }

    /// `node` and its subtree have no place in the layout any more.
    fn unplace(&mut self, ctx: &Context, node: NodeId) {
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            // (its local box stays: the layout cache may still stand for it,
            // and gives it back when the node gets a place again)
            let Some(l) = n.index().and_then(|i| self.layouts.get_mut(i)).and_then(|l| l.as_mut()).filter(|l| l.id == n && l.placed) else { continue };
            l.placed = false;
            self.kept.touch(n);
            self.glides.unplaced(n);
            if self.lift_path.contains(&n) {
                self.lift_touch.push(n);
            }
            if let Some(n) = ctx.node(n) {
                stack.extend(n.children.iter().copied());
            }
        }
    }

    /// The style of a node, placed or not.
    fn layout_style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.layouts.get(node.index()?)?.as_ref().filter(|l| l.id == node).map(|l| &*l.style)
    }

    /// The computed style of `node` after the last update.
    pub(crate) fn computed_style(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.layout_style(node)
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
        // (the content box of an input, not the box of its line: see `field_line`)
        let (b, at) = (l.rect, l.content);
        let c = if l.field.is_some() && l.text.is_some() { content_box(b, s) } else { at };
        let padding = Rect::new(b.x + border_widths[3], b.y + border_widths[0], b.width - border_widths[1] - border_widths[3], b.height - border_widths[0] - border_widths[2]);
        let padding_widths = [c.y - padding.y, padding.x + padding.width - c.x - c.width, padding.y + padding.height - c.y - c.height, c.x - padding.x];
        let margin = Rect::new(b.x - margin_widths[3], b.y - margin_widths[0], b.width + margin_widths[1] + margin_widths[3], b.height + margin_widths[0] + margin_widths[2]);
        // `rect_out` takes rectangles from the content box's corner
        let out = |r: Rect| self.rect_out(ctx, scroll, node, Rect::new(r.x - at.x, r.y - at.y, r.width, r.height));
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
            .filter(|&&c| self.layout(c).is_some_and(|l| l.style.layout.display != L::Display::None && !l.style.layout.position.out_of_flow() && !l.is_span))
            .filter_map(|&c| self.box_model(ctx, scroll, c).map(|b| b.border))
            .collect();
        // the free room: cut the content box into the rows and columns the
        // items' edges make, and tint the cells that no item covers
        let mut xs: Vec<f32> = items.iter().flat_map(|r| [r.x, r.x + r.width]).chain([content.x, content.x + content.width]).collect();
        let mut ys: Vec<f32> = items.iter().flat_map(|r| [r.y, r.y + r.height]).chain([content.y, content.y + content.height]).collect();
        for v in [&mut xs, &mut ys] {
            rf_util::sort::sort_by(v, f32::total_cmp);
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

    /// `node` tinted and outlined where it is drawn: scrolled, and turned
    /// and scaled by the transforms at and above it. Nothing for a node
    /// that is not laid out.
    fn node_outline(&self, dl: &mut DisplayList, ctx: &Context, node: NodeId, scroll: &HashMap<NodeId, (f32, f32)>, tint: u32, line: u32) {
        let Some(l) = self.layout(node) else { return };
        let m = self.node_to_screen(ctx, scroll, node);
        let shape = if rf_render::only_moves(&m) { rf_render::map_rect(&m, &l.rect) } else { l.rect };
        let turned = !rf_render::only_moves(&m);
        if turned {
            dl.push_transform(m, false);
        }
        dl.rect(shape, 0.0, Fill::Solid(tint));
        dl.border(shape, 0.0, 1.0, line);
        if turned {
            dl.pop_transform();
        }
    }

    /// The debug overlay and the inspector's highlight: `node` marked
    /// where it is on screen, and a label with its type, id, classes and size.
    #[allow(clippy::too_many_arguments)]
    fn debug_outline(&self, dl: &mut DisplayList, ctx: &Context, node: NodeId, look: Option<Highlight>, part_label: Option<&str>, set: FontSet, fonts: &FontCollection, scroll: &HashMap<NodeId, (f32, f32)>) {
        if let Some(r) = look.and_then(|h| h.part) {
            // a part inside a widget: its rectangle, and a label with its kind and size
            dl.rect(r, 0.0, Fill::Solid(0x664A_8CFF));
            dl.border(r, 0.0, 1.0, 0xFF4A_8CFF);
            let text = format!("{}  {} x {}", part_label.unwrap_or("part"), r.width.round(), r.height.round());
            self.plate(dl, text, node, set, fonts, |_, h| (r.x.max(0.0), if r.y >= h { r.y - h } else { r.y + r.height }));
            return;
        }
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
            _ => self.node_outline(dl, ctx, node, scroll, 0x224A_8CFF, 0xFF4A_8CFF),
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
    /// As in Chromium, sizes snap to whole pixels first: an overflow that
    /// rounds to nothing (0.3 px) gives no scroll range and no scroll bar.
    pub fn max_scroll(&self, node: NodeId) -> (f32, f32) {
        match self.layout(node) {
            Some(l) => {
                // (an axis with `overflow: hidden` in a box that scrolls: not along it)
                let fixed = |bit: u8| l.style.scroll.axes & bit != 0;
                let x = if fixed(style::ScrollStyle::FIXED_X) { 0.0 } else { scroll_range(l.content_size.0, l.rect.width) };
                let y = if fixed(style::ScrollStyle::FIXED_Y) { 0.0 } else { scroll_range(l.content_size.1, l.rect.height) };
                // (the room under a field that the keyboard covers)
                let room = self.keyboard_room.filter(|r| r.0 == node).map_or(0.0, |r| r.1);
                (x, y + room)
            }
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
    /// How a run of text is drawn. `moving`: the text is off the pixel
    /// grid (it moves or grows, or a transform turns or scales it): no
    /// hinting, and no snapping of the baseline to a pixel row, so it moves
    /// smoothly with its boxes. (A transform that stays and only scales
    /// still gets a snapped baseline from the renderer.)
    pub(crate) fn text_render(&self, t: &TextStyle, color: u32, moving: bool) -> rf_render::TextRender {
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
        rf_render::TextRender { smoothing, hint: !moving && t.rendering != TextRendering::GeometricPrecision, snap: !moving, contrast: self.text_contrast.unwrap_or(rf_render::TextRender::CONTRAST) }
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
        images: crate::vectors::Pictures,
        drawings: &HashMap<String, crate::canvas::Prepared>,
        native: Option<crate::native::PaintHook>,
    ) -> DisplayList {
        let (frame_list, stats, key) = (std::mem::take(&mut self.display_list), self.stats, self.paint_key);
        self.paint_root = Some(node);
        // the kept list is empty now, so this paints
        self.display_list(ctx, scroll, edit, images, drawings, native);
        self.paint_root = None;
        // (the frame's list is the one of that key)
        (self.stats, self.paint_key) = (stats, key);
        std::mem::replace(&mut self.display_list, frame_list)
    }

    /// The frame's display list built in one piece from nothing: what the
    /// list of kept pieces must be equal to. The frame's own list and its
    /// pieces are kept.
    #[cfg(test)]
    pub(crate) fn flat_list(
        &mut self,
        ctx: &Context,
        scroll: &HashMap<NodeId, (f32, f32)>,
        edit: Option<EditView>,
        images: crate::vectors::Pictures,
        drawings: &HashMap<String, crate::canvas::Prepared>,
        native: Option<crate::native::PaintHook>,
    ) -> DisplayList {
        let (frame_list, stats, key) = (std::mem::take(&mut self.display_list), self.stats, self.paint_key);
        let was = std::mem::replace(&mut self.flat, true);
        self.paint_key = (0, 0, 0);
        // (with ink bounds made from nothing too: the kept ones are checked
        // by this list, not used for it)
        self.ink_sync(ctx);
        let ink = std::mem::take(self.ink.get_mut());
        self.display_list(ctx, scroll, edit, images, drawings, native);
        *self.ink.get_mut() = ink;
        self.flat = was;
        (self.stats, self.paint_key) = (stats, key);
        std::mem::replace(&mut self.display_list, frame_list)
    }

    /// Make kept pieces of subtrees from this weight on (for tests).
    #[cfg(test)]
    pub(crate) fn keep_from(&mut self, weight: usize) {
        self.kept.set_min_weight(weight);
    }

    /// Keep runs of children as pieces (on by default; for tests).
    #[cfg(test)]
    pub(crate) fn keep_runs(&mut self, on: bool) {
        self.kept.set_runs(on);
    }

    /// Use runs again at an offset (on by default; for tests).
    #[cfg(test)]
    pub(crate) fn keep_moves(&mut self, on: bool) {
        self.kept.set_moves(on);
    }

    /// How many pieces of the display list are kept (for tests).
    #[cfg(test)]
    pub(crate) fn kept_pieces(&self) -> usize {
        self.kept.len()
    }

    /// True when nothing of the subtree of `id` can be seen in the window
    /// (for a pass that works per frame: it can leave the subtree alone).
    /// That is: a node at or above `id` is `display: none`, or `id` is
    /// `visibility: hidden` and no node inside it is `visible`,
    /// or all the subtree draws is outside the window or outside a box
    /// above it that clips (a scroll container). The last test is the one
    /// the display list culls with (`ink_of`, `outside`), walked up from
    /// the node (`outside_through`): a 2D transform at rest, one that moves
    /// within a known reach, a filter and a sticky box move what is inside
    /// in a known way. Where that is not known, the answer is false: below
    /// a 3D space, a fixed box or a node placed by a widget (unless a box
    /// that clips below it hides all), and for a node with a lifted node
    /// inside that a box above does not clip.
    pub(crate) fn unseen(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId) -> bool {
        // (the tree changed since the last update: not known)
        if !self.tree_fresh(ctx) {
            return false;
        }
        self.ink_sync(ctx);
        let mut ink = std::mem::take(&mut self.ink.get_mut().at);
        let unseen = self.unseen_with(ctx, scroll, &mut ink, id);
        self.ink.get_mut().at = ink;
        unseen
    }

    fn unseen_with(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, ink: &mut Vec<(u32, Bounds)>, id: NodeId) -> bool {
        // the nodes above, from `id` up
        let mut path: Vec<NodeId> = Vec::new();
        let mut cur = ctx.node(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            path.push(p);
            cur = ctx.node(p).and_then(|n| n.parent);
        }
        if self.root.is_none() || path.last().copied().unwrap_or(id) != self.root.unwrap_or(NodeId::NULL) {
            return true; // not in the tree that shows
        }
        let none = |n: NodeId| self.layout(n).is_some_and(|l| l.style.layout.display == L::Display::None);
        if none(id) || path.iter().any(|&p| none(p)) {
            return true;
        }
        // (inside a node whose content is skipped: nothing of it is drawn)
        if !self.skips.is_empty() && path.iter().any(|&p| self.skips.skipped(p)) {
            return true;
        }
        // (a node that has no box yet, and is not below `display: none`: not known)
        let Some(l) = self.layout(id) else { return false };
        if path.iter().any(|&p| self.layout(p).is_none()) {
            return false;
        }
        if l.style.text.hidden && self.all_hidden(ctx, id) {
            return true;
        }
        // a span has no box: its glyphs are drawn by the text node it is in
        // (with the span's color), so it shows where that node shows
        if l.is_span
            && let Some(&text) = path.iter().find(|&&p| self.layout(p).is_some_and(|l| !l.is_span))
        {
            return self.unseen_with(ctx, scroll, ink, text);
        }
        // (the node itself is culled by its ink, which is `ALL` when it is drawn
        // somewhere else than its box: `own_ink`)
        // A lifted node at or below `id` (a badge with a `z-index`) is drawn
        // from its stacking context, but at its layout place and inside the
        // clips above it (`lifted_far`), so the ink of `id` holds it. Not so
        // for one that a box above does not clip (gap 560), nor for a fixed
        // node, which is drawn from the window's corner.
        if self.lift_path.contains(&id) && ((!self.skip_path.is_empty() && self.skip_path.contains(&id)) || self.fixed_below(ctx, id)) {
            return false;
        }
        let r = self.ink_of(ctx, ink, id);
        self.outside_through(ctx, scroll, &path, self.clip_skips(ctx, id), r)
    }

    /// Is all of `r` (what a node draws, in layout coordinates) out of
    /// view, seen through the nodes of `path` (the nodes above the node,
    /// from its parent up)? Going up, each box that clips cuts `r` (after
    /// its scroll offset), and a transform moves what is left with it: one
    /// at rest, 2D or a 3D one that makes its subtree flat (`turn_of`), or
    /// one that moves within a known
    /// reach (`reach_of`); a filter spreads it, a sticky box moves it by
    /// what it sticks now. Where a box is drawn elsewhere in a way that is
    /// not known (a 3D space, a fixed box, a node placed by a widget),
    /// false: unless a box below it clipped all of `r` away. `skips`: the
    /// boxes that do not clip the node (`clip_skips`).
    fn outside_through(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, path: &[NodeId], skips: &[NodeId], mut r: Bounds) -> bool {
        for &p in path {
            if r == ALL {
                return false;
            }
            let Some(pl) = self.layout(p) else { return false };
            let ps = &pl.style.paint;
            if ps.clip && !skips.contains(&p) {
                if let Some(s) = scroll.get(&p) {
                    r = [r[0] - s.0, r[1] - s.1, r[2] - s.0, r[3] - s.1];
                }
                let c = bounds_of(pl.rect);
                if outside(r, (0.0, 0.0), c) {
                    return true;
                }
                // (with the room `outside` gives: what is left is not empty)
                r = intersection(r, [c[0] - CULL_MARGIN, c[1] - CULL_MARGIN, c[2] + CULL_MARGIN, c[3] + CULL_MARGIN]);
            }
            // (the box's clip moves with it: it was applied first)
            if let Some(e) = ps.effects.as_deref()
                && !e.filter.is_none()
            {
                // a blur or a shadow spreads what is inside; the other
                // filters change only its colors
                let spread = e.filter.0.iter().fold(0.0f32, |s, f| match *f {
                    rf_core::effects::FilterFn::Blur(b) => s + 3.0 * b.abs(),
                    rf_core::effects::FilterFn::DropShadow { dx, dy, blur, .. } => s + dx.abs().max(dy.abs()) + 3.0 * blur.abs(),
                    _ => s,
                });
                r = [r[0] - spread, r[1] - spread, r[2] + spread, r[3] + spread];
                // an SVG filter can put what is inside anywhere in its
                // region (an offset, a tile, a displacement map)
                if e.filter.0.iter().any(|f| matches!(f, rf_core::effects::FilterFn::Url(_))) {
                    let size = (pl.rect.width, pl.rect.height);
                    let b = self.svg_filters.bounds(&e.filter, [0.0, 0.0, size.0, size.1], size, self.window_size());
                    r = [r[0].min(pl.rect.x + b[0]), r[1].min(pl.rect.y + b[1]), r[2].max(pl.rect.x + b[2]), r[3].max(pl.rect.y + b[3])];
                }
            }
            if self.moved_unknown(p, pl) {
                return false;
            }
            if !self.sticky.is_empty() && self.sticky.contains(&p) {
                // where it sticks now (`sleep_pass` looks again after each scroll)
                let (x, y) = self.sticky_off(ctx, scroll, p, pl, (0.0, 0.0));
                r = [r[0] - x, r[1] - y, r[2] - x, r[3] - y];
            }
            if ps.transform.is_some() || pl.transform_animating {
                r = match self.turn_of(ctx, p, pl) {
                    // (a corner behind the eye: not known)
                    Some(turn) => {
                        let b = turn.around(r);
                        if b == ALL {
                            return false;
                        }
                        b
                    }
                    None => match self.reach_of(p, pl) {
                        Some(reach) => reach_square(r, reach),
                        None => return false,
                    },
                };
            }
        }
        outside(r, (0.0, 0.0), [0.0, 0.0, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)])
    }

    /// The boxes inside `p` may be drawn elsewhere than their layout place
    /// in a way that is not a transform, a filter or a sticky box (see
    /// `clip_of`).
    fn moved_unknown(&self, p: NodeId, pl: &NodeLayout) -> bool {
        pl.layout_animating || pl.placing().is_some() || pl.child_space().is_some() || self.fixed.contains(&p) || self.glides.offset(p).is_some() || (!self.poses.is_empty() && self.poses.contains_key(&p))
    }

    /// For a node whose `transform` list moves within a known reach
    /// (`reaches`): (a, b, x, y), where (x, y) is the transform's origin
    /// and a point at a distance `d` from it is, in every frame, at most
    /// `a * d + b` from it (`Reach::factors`). `None` when that is not
    /// known: the node also moves by a single `translate`, `rotate` or
    /// `scale`, a motion path, in 3D, or by its layout.
    fn reach_of(&self, id: NodeId, l: &NodeLayout) -> Option<[f32; 4]> {
        if self.reaches.is_empty() || !l.transform_animating || l.layout_animating || l.placing().is_some() || (!self.poses.is_empty() && self.poses.contains_key(&id)) {
            return None;
        }
        let reach = self.reaches.get(&id)?;
        let t = l.style.paint.transform.as_deref()?;
        if t.single != [rf_core::style::TransformFn::None; 3] || t.path().is_some() || t.is_3d() || t.preserve_3d || t.content_box || l.child_space().is_some() {
            return None;
        }
        let (w, h) = (l.rect.width, l.rect.height);
        let (a, b) = reach.factors(w, h);
        let o = &t.origin;
        Some([a, b, l.rect.x + o.x + o.x_percent * w / 100.0, l.rect.y + o.y + o.y_percent * h / 100.0])
    }

    /// Nothing of the subtree of `id` (which is `visibility: hidden`) is
    /// `visible`: each node is hidden or not shown. False for a large
    /// subtree (not worth the walk), or where a node has no box yet.
    fn all_hidden(&self, ctx: &Context, id: NodeId) -> bool {
        const MOST: usize = 64;
        let Some(n) = ctx.node(id) else { return true };
        let mut todo: Vec<NodeId> = n.children.to_vec();
        let mut seen = 0;
        while let Some(c) = todo.pop() {
            seen += 1;
            if seen > MOST {
                return false;
            }
            let Some(l) = self.layout(c) else { return false };
            if l.style.layout.display == L::Display::None {
                continue;
            }
            if !l.style.text.hidden {
                return false;
            }
            todo.extend(ctx.node(c).map_or(&[][..], |x| &x.children).iter().copied());
        }
        true
    }

    /// A `position: fixed` node is at or below `id`. True when that is not
    /// known cheaply (many fixed nodes).
    fn fixed_below(&self, ctx: &Context, id: NodeId) -> bool {
        if self.fixed.is_empty() {
            return false;
        }
        if self.fixed.len() > 8 {
            return true;
        }
        self.fixed.iter().any(|&f| std::iter::successors(Some(f), |&n| ctx.node(n).and_then(|x| x.parent)).any(|n| n == id))
    }

    /// For intersection observers (observe.rs): what of the inside of
    /// `parent` can be in the view of `root` (`None`: the window), with the
    /// view grown by `grow` (left, top, right, bottom, in pixels; negative
    /// shrinks) and the box of each scroll container in between grown by
    /// `scroll_grow` (its size, in that order; the `scrollMargin` of the web). Like `clip_of`, but only geometry counts (opacity and
    /// effects do not move boxes), and the boxes that clip above the root
    /// do not cut its view, as on the web. Transforms (2D, 3D, at rest or
    /// moving), sticky boxes and, with the window as the root, fixed boxes
    /// are followed (`Inside::Turned` below a transform). `Inside::All`
    /// where it is not known (a box that moves on its own, a plane that
    /// passes the eye, a transform above the root).
    ///
    /// `memo` keeps what the nodes above give, per node, for the other
    /// parents of the same pass (same `root`, `grow` and `scroll_grow`):
    /// a feed of cards with an observed node each costs one step per card,
    /// not a walk to the root per card.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn observer_view(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, parent: NodeId, root: Option<NodeId>, grow: Bounds, scroll_grow: &dyn Fn((f32, f32)) -> Bounds, memo: &mut FastMap<NodeId, ViewStep>) -> crate::skip::Inside {
        use crate::skip::Inside;
        let Some(top) = self.root else { return Inside::Nothing };
        // the nodes from `parent` up to the first one in the memo (or the top)
        let mut path: Vec<NodeId> = Vec::new();
        let mut cur = parent;
        let mut state = loop {
            if let Some(s) = memo.get(&cur) {
                break *s;
            }
            path.push(cur);
            match ctx.node(cur).and_then(|n| n.parent) {
                Some(p) => cur = p,
                // (not in the tree that shows)
                None if cur != top => break ViewStep { nothing: true, ..ViewStep::START },
                None => {
                    let (w, h) = (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2));
                    let clip = match root {
                        None => [-grow[0], -grow[1], w + grow[2], h + grow[3]],
                        Some(_) => [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY],
                    };
                    break ViewStep { clip, inside_root: root.is_none(), ..ViewStep::START };
                }
            }
        };
        for &p in path.iter().rev() {
            state = self.view_step(ctx, scroll, state, p, root, grow, scroll_grow);
            memo.insert(p, state);
        }
        if state.nothing || (root.is_some() && !state.inside_root) {
            return Inside::Nothing; // (not shown, or not inside the root)
        }
        if state.above_moves {
            return Inside::All;
        }
        let Some(origin) = self.layout(parent).map(|l| (l.rect.x, l.rect.y)) else { return Inside::Nothing };
        // (a lifted node inside is drawn at its place and cut by the clips
        // above it, unless one of them does not clip it: gap 560)
        if (!self.skip_path.is_empty() && self.skip_path.contains(&parent)) || state.moves {
            return Inside::All;
        }
        match state.turn {
            None => Inside::Clip { clip: state.clip, off: state.off, origin },
            Some(turn) => Inside::Turned { clip: state.clip, off: state.off, origin, turn },
        }
    }

    /// For observers: the box `b` of a child (from the corner `origin` of
    /// its parent) is all outside what `Inside::Turned` leaves to see. The
    /// box in the window is the one a measure makes (`rect_to_screen`: the
    /// box around the four corners). Half a pixel of room: the measure
    /// multiplies the matrices in another order. False when not known.
    pub(crate) fn far_turned(turn: &rf_render::effect::Homography, b: Bounds, origin: (f32, f32), off: (f32, f32), clip: Bounds) -> bool {
        b[0] <= b[2] && b[1] <= b[3] && outside_turned(turn, [b[0] + origin.0, b[1] + origin.1, b[2] + origin.0, b[3] + origin.1], off, clip, 0.5)
    }

    /// One node of the way down, for the walks of the observers: where the
    /// boxes inside `p` are. A box at the layout place `b` is in the
    /// window at `b` less `off`, seen through `turn` (`None`: as it is).
    /// These are the steps of `to_screen` and `node_homography`, which
    /// measure a node: a fixed box starts from the window's corner, a
    /// sticky box is moved by its stick, a transform is applied as it is
    /// now. `space`: the 3D space of the node above; it becomes the one
    /// of `p`. The scroll offset of `p` is the caller's.
    #[allow(clippy::too_many_arguments)]
    fn sight_step(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, p: NodeId, pl: &NodeLayout, off: &mut (f32, f32), turn: &mut Option<rf_render::effect::Homography>, space: &mut Option<SightSpace>) {
        use rf_render::effect as fx;
        if !self.fixed.is_empty() && self.fixed.contains(&p) {
            (*off, *turn, *space) = ((0.0, 0.0), None, None);
        }
        if !self.sticky.is_empty() && self.sticky.contains(&p) {
            *off = self.sticky_off(ctx, scroll, p, pl, *off);
        }
        let mut inner = None;
        match self.placement(ctx, scroll, p, pl, *off) {
            None => {}
            Some(Placement::Offset(moved)) => *off = moved,
            Some(Placement::Matrix(m)) => {
                let h = fx::homography_from_2d(&m);
                *turn = Some(turn.map_or(h, |t| fx::mul_homography(&t, &h)));
            }
            Some(Placement::Space { matrix, flatten, .. }) => {
                let (total, base) = match &*space {
                    Some((m, base)) if !flatten => (rf_core::transform3d::mul(m, &matrix), *base),
                    _ => (matrix, turn.unwrap_or(fx::homography_from_2d(&rf_render::IDENTITY))),
                };
                *turn = Some(fx::mul_homography(&base, &fx::homography(&total)));
                if crate::space3d::shares(pl) {
                    inner = Some((total, base));
                }
            }
        }
        if !self.passes_space(ctx, p, pl) {
            *space = inner;
        }
    }

    /// For intersection observers with the window as the root: the nodes
    /// for which `want` is true whose subtree draws inside `view` (window
    /// coordinates, grown by the observer's margin), with each scroll
    /// container's box grown by `scroll_grow` as `observer_view` grows it.
    /// A subtree whose ink (`ink_of`) is all outside is not entered. A
    /// transform (2D or 3D, at rest or moving), a sticky and a fixed box
    /// are followed: below them the ink is tested where it is in the
    /// window (`sight_step`, `outside_turned`). Below a box that moves on
    /// its own (a glide, a motion, a widget that places it) and below a
    /// plane that passes the eye nothing is left out. False when that is
    /// not known (the tree changed since the update): then nothing was
    /// found.
    pub(crate) fn near_nodes(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, view: Bounds, scroll_grow: &dyn Fn((f32, f32)) -> Bounds, want: &dyn Fn(NodeId) -> bool, out: &mut Vec<NodeId>) -> bool {
        let Some(root) = self.root else { return false };
        if !self.tree_fresh(ctx) {
            return false;
        }
        self.ink_sync(ctx);
        let mut ink = std::mem::take(&mut self.ink.get_mut().at);
        let mut groups = std::mem::take(&mut self.ink.get_mut().groups);
        let mut place = std::mem::take(&mut self.ink.get_mut().place);
        // (node, scroll offset above, the clip in the window, something is
        // left out below, the transforms above: an index into `sights`)
        const PLAIN: u32 = u32::MAX;
        let mut stack: Vec<SightNode> = vec![(root, (0.0, 0.0), view, true, PLAIN)];
        // the transforms met, with the 3D space of the node (`sight_step`)
        let mut sights: Vec<Sight> = Vec::new();
        while let Some((id, mut off, mut clip, mut cull, mut sight)) = stack.pop() {
            if want(id) {
                out.push(id);
            }
            let Some(n) = ctx.node(id).filter(|n| !n.children.is_empty()) else { continue };
            let Some(l) = self.layout(id) else { continue };
            let ps = &l.style.paint;
            // a fixed box is drawn from the window's corner, cut by no box
            // above it: the walk goes on from there
            let fixed = !self.fixed.is_empty() && self.fixed.contains(&id);
            if fixed {
                (off, clip, cull, sight) = ((0.0, 0.0), view, true, PLAIN);
            }
            // (a box with a `z-index` or an absolute one drawn after its
            // siblings is drawn at its layout place: it does not count)
            // (nor a box that a box above does not clip: gap 560)
            if l.layout_animating || l.placing().is_some() || l.child_space().is_some() || self.glides.offset(id).is_some() || (!self.poses.is_empty() && self.poses.contains_key(&id)) || (!self.lift_skips.is_empty() && self.lift_skips.contains_key(&id)) {
                cull = false;
            }
            // the transforms at and above the node, and its stick
            let mut turn = None;
            if cull {
                let before = sights.get(sight as usize).copied().unwrap_or((None, None));
                let (mut t, mut space) = before;
                if t.is_some() || space.is_some() || ps.transform.is_some() || l.transform_animating || fixed || (!self.sticky.is_empty() && self.sticky.contains(&id)) {
                    self.sight_step(ctx, scroll, id, l, &mut off, &mut t, &mut space);
                    if (t, space) != before {
                        sight = if t.is_none() && space.is_none() {
                            PLAIN
                        } else {
                            sights.push((t, space));
                            sights.len() as u32 - 1
                        };
                    }
                }
                turn = t;
            }
            if ps.clip {
                if cull && self.viewport != Some(id) {
                    let b = l.style.layout.border;
                    let pad = [l.rect.x + b.left - off.0, l.rect.y + b.top - off.1, l.rect.x + l.rect.width - b.right - off.0, l.rect.y + l.rect.height - b.bottom - off.1];
                    let g = scroll_grow((pad[2] - pad[0], pad[3] - pad[1]));
                    let grown = [pad[0] - g[0], pad[1] - g[1], pad[2] + g[2], pad[3] + g[3]];
                    match &turn {
                        None => clip = intersection(clip, grown),
                        // (the box in the window, as a measure cuts with it)
                        Some(h) => match project(h, grown) {
                            Some(b) => clip = intersection(clip, b),
                            None => cull = false,
                        },
                    }
                }
                if let Some(s) = scroll.get(&id) {
                    off = (off.0 + s.0, off.1 + s.1);
                }
            }
            let far = |b: Bounds| match &turn {
                None => outside(b, off, clip),
                Some(h) => outside_turned(h, b, off, clip, CULL_MARGIN),
            };
            // (many children, a feed's cards: a group of them at a time,
            // so a scroll frame does not look at every card)
            let kids = &n.children;
            let grouped = (cull && kids.len() >= NEAR_GROUPED).then(|| {
                let kept = groups.remove(&id);
                self.ink_groups(ctx, &mut ink, &mut place, kept, kids)
            });
            // (the way down to a box that a box above does not clip is
            // never left out: gap 560)
            let escape = |c: &NodeId| !self.skip_path.is_empty() && self.skip_path.contains(c);
            // (a fixed box is not where its layout puts it: never left out)
            let pinned = |c: &NodeId| !self.fixed.is_empty() && self.fixed.contains(c);
            for (k, chunk) in kids.chunks(GROUP).enumerate().rev() {
                if grouped.as_ref().is_some_and(|g| far(g.bounds[k].unwrap_or(ALL))) {
                    stack.extend(chunk.iter().rev().filter(|c| escape(c) || pinned(c)).map(|&c| (c, off, clip, cull, sight)));
                    continue;
                }
                for &c in chunk.iter().rev() {
                    if cull && !escape(&c) && !pinned(&c) && far(self.ink_of(ctx, &mut ink, c)) {
                        continue;
                    }
                    stack.push((c, off, clip, cull, sight));
                }
            }
            if let Some(g) = grouped {
                groups.insert(id, g);
            }
        }
        let kept = self.ink.get_mut();
        (kept.at, kept.groups, kept.place) = (ink, groups, place);
        true
    }

    /// One node of the way down to an observed node: what it adds to the
    /// view of the nodes inside it (`observer_view`).
    #[allow(clippy::too_many_arguments)]
    fn view_step(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, mut s: ViewStep, p: NodeId, root: Option<NodeId>, grow: Bounds, scroll_grow: &dyn Fn((f32, f32)) -> Bounds) -> ViewStep {
        if self.layout_style(p).is_none_or(|st| st.layout.display == L::Display::None) || (!self.skips.is_empty() && self.skips.skipped(p)) {
            s.nothing = true;
        }
        let Some(pl) = self.layout(p) else {
            s.moves = true;
            return s;
        };
        let ps = &pl.style.paint;
        let moving = ps.transform.is_some() || pl.transform_animating;
        let fixed = !self.fixed.is_empty() && self.fixed.contains(&p);
        // (the nodes above the root move the root and the nodes inside alike)
        if root.is_some() && !s.inside_root && Some(p) != root && (fixed || moving) {
            s.above_moves = true;
        }
        // A box that moves on its own: not known. (A lifted box is drawn
        // at its place, clipped by the boxes above it, unless one of them
        // does not clip it: gap 560. A transform and a sticky box are
        // followed below; so is a fixed box with the window as the root.)
        if s.inside_root && (pl.layout_animating || pl.placing().is_some() || pl.child_space().is_some() || (!self.lift_skips.is_empty() && self.lift_skips.contains_key(&p)) || (fixed && root.is_some()) || self.glides.offset(p).is_some() || (!self.poses.is_empty() && self.poses.contains_key(&p))) {
            s.moves = true;
        }
        if fixed && root.is_none() {
            // drawn from the window's corner, cut by no box above it
            s.clip = [-grow[0], -grow[1], f32::from_bits(self.layout_key.1) + grow[2], f32::from_bits(self.layout_key.2) + grow[3]];
        }
        self.sight_step(ctx, scroll, p, pl, &mut s.off, &mut s.turn, &mut s.space);
        let off = s.off;
        let b = pl.style.layout.border;
        let pad = [pl.rect.x + b.left - off.0, pl.rect.y + b.top - off.1, pl.rect.x + pl.rect.width - b.right - off.0, pl.rect.y + pl.rect.height - b.bottom - off.1];
        // (below a transform: the box in the window, as a measure makes it)
        let window = |b: Bounds| match &s.turn {
            None => Some(b),
            Some(h) => project(h, b),
        };
        if Some(p) == root {
            match window(pad) {
                Some(w) => s.clip = [w[0] - grow[0], w[1] - grow[1], w[2] + grow[2], w[3] + grow[3]],
                None => s.moves = true,
            }
            s.inside_root = true;
        } else if s.inside_root && ps.clip && !(root.is_none() && self.viewport == Some(p)) {
            // (the window is the clip of the viewport: the margin grows it, so it cuts nothing here)
            let g = scroll_grow((pad[2] - pad[0], pad[3] - pad[1]));
            match window([pad[0] - g[0], pad[1] - g[1], pad[2] + g[2], pad[3] + g[3]]) {
                Some(w) => s.clip = intersection(s.clip, w),
                None => s.moves = true,
            }
        }
        if ps.clip
            && let Some(sc) = scroll.get(&p)
        {
            s.off = (off.0 + sc.0, off.1 + sc.1);
        }
        s
    }

    /// For observers: the border box of `node` from its parent's corner
    /// (left, top, right, bottom), as the last layout placed it. `None`:
    /// no box, or a box that may be drawn elsewhere (a transform, a motion,
    /// position fixed or sticky, a lifted box that a box above does not
    /// clip: gap 560): look at the node itself.
    pub(crate) fn rect_in_parent(&self, node: NodeId) -> Option<Bounds> {
        let l = self.layout(node)?;
        if l.style.paint.transform.is_some() || l.transform_animating || l.layout_animating || self.fixed.contains(&node) || self.sticky.contains(&node) || (!self.lift_skips.is_empty() && self.lift_skips.contains_key(&node)) || (!self.poses.is_empty() && self.poses.contains_key(&node)) {
            return None;
        }
        let local = self.local.borrow();
        local.rects.get(node.index()?)?.map(|l| [l.rect.x, l.rect.y, l.rect.x + l.rect.width, l.rect.y + l.rect.height])
    }

    /// For observers: a node is inside a node whose content is skipped
    /// (`content-visibility`), so it has no box that shows.
    pub(crate) fn in_skipped(&self, ctx: &Context, node: NodeId) -> bool {
        !self.skips.is_empty() && std::iter::successors(ctx.node(node).and_then(|n| n.parent), |&n| ctx.node(n).and_then(|n| n.parent)).any(|p| self.skips.skipped(p))
    }

    /// Gap 560: the boxes above the lifted node `node` that clip but do not
    /// clip it, from the nearest up. CSS: a box clips the boxes whose
    /// containing block chain it is on. Going up, an absolute box that a box
    /// between it and its containing block does not clip (`escapes`) leaves
    /// out the boxes up to that block; the block and the boxes above it
    /// clip again, until the next such box. Above a fixed box nothing
    /// clips (it is drawn from the window's corner).
    fn skips_above(&self, ctx: &Context, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut cur = Some(node);
        while let Some(n) = cur {
            if n != node && self.fixed.contains(&n) {
                break;
            }
            match self.escapes.get(&n) {
                // (on from its containing block: the boxes between are not
                // on its containing block chain)
                Some((block, clippers)) => {
                    out.extend_from_slice(clippers);
                    cur = Some(*block);
                }
                None => cur = ctx.node(n).and_then(|x| x.parent),
            }
        }
        out
    }

    /// The clip chain of `node` (gap 560): the boxes above it that clip but
    /// do not clip it, nor move it when they scroll. Every walk that
    /// applies the clips and the scroll offsets of the boxes above a node
    /// leaves these out: the display list and the hit test (on the way to
    /// a lifted node), `to_screen`, `clip_of`, the image cache and the
    /// intersection observers. Empty in nearly every page: then this is
    /// one test. (A fixed node is clipped by none of the boxes above it:
    /// the walks know that on their own.)
    pub(crate) fn clip_skips(&self, ctx: &Context, node: NodeId) -> &[NodeId] {
        if self.lift_skips.is_empty() {
            return &[];
        }
        // (the nearest lifted node at or above: only lifted nodes leave a
        // clip out, and the list of one holds the ones above it)
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.lifted.contains(&n) {
                return self.lift_skips.get(&n).map_or(&[], Vec::as_slice);
            }
            cur = ctx.node(n).and_then(|x| x.parent);
        }
        &[]
    }

    /// Does the clip of `node` hold for what is drawn on the way to the
    /// lifted node `target` (`Visit::Toward`)? See `clip_skips`.
    #[inline]
    fn clips_toward(&self, target: NodeId, node: NodeId) -> bool {
        self.lift_skips.is_empty() || self.lift_skips.get(&target).is_none_or(|s| !s.contains(&node))
    }

    /// What the nodes of `path` (a node and the nodes above it, up to the
    /// root) leave to see of what is inside the first: the window cut by
    /// every node of the path that clips, and the scroll offsets of those
    /// nodes. A box inside shows where it is inside `clip` once it is
    /// moved back by `off`. `None`: not known, because the display list
    /// does not cull there (see `unseen`) or a node has no box. `skips`:
    /// the boxes that do not clip it (`clip_skips`).
    fn clip_of(&self, scroll: &HashMap<NodeId, (f32, f32)>, path: &[NodeId], skips: &[NodeId]) -> Option<(Bounds, (f32, f32))> {
        let mut clip: Bounds = [0.0, 0.0, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)];
        let mut off = (0.0f32, 0.0f32);
        for &p in path.iter().rev() {
            let pl = self.layout(p)?;
            let ps = &pl.style.paint;
            // where the boxes inside may be drawn elsewhere, or past the
            // clip: a transform, a motion, a filter (a blur or a shadow
            // spreads), a fixed or sticky box. Opacity, a mask, a clip
            // path, a blend and a backdrop draw nothing outside the boxes,
            // so they do not count. Nor does a `z-index`: such a box is
            // drawn at its layout place, inside the clips above it, as the
            // display list draws it (`lifted_far`).
            if ps.transform.is_some() || pl.transform_animating || ps.effects.as_ref().is_some_and(|e| !e.filter.is_none()) || self.sticky.contains(&p) || self.moved_unknown(p, pl) {
                return None;
            }
            if ps.clip && !skips.contains(&p) {
                let r = pl.rect;
                clip = intersection(clip, [r.x - off.0, r.y - off.1, r.x + r.width - off.0, r.y + r.height - off.1]);
                if let Some(s) = scroll.get(&p) {
                    off = (off.0 + s.0, off.1 + s.1);
                }
            }
        }
        Some((clip, off))
    }

    /// `content-visibility` (skip.rs): show the nodes that came near the
    /// view or hold the focus, skip the ones that went far out of view.
    /// `view` changes with the window, the scroll offsets and the focus.
    /// True: a node changed its state, update again now.
    pub(crate) fn skip_pass(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, focused: Option<NodeId>, view: u64, relayout: bool) -> bool {
        let mut skips = std::mem::take(&mut self.skips);
        // The parents on `lift_path` whose lifted nodes below are not all
        // held by a `content-visibility` child (which contains their paint
        // and their place): what is inside such a parent may be drawn
        // anywhere. A feed of cards with positioned parts (a badge, a
        // caption on a picture) has a lifted node below the feed in every
        // card, and each card holds its own.
        let key = Some((self.layers_key, skips.len()));
        if self.skip_open.0 != key {
            self.skip_open = (key, FastMap::default());
        }
        if !self.lift_path.is_empty() {
            for p in skips.parents() {
                if !self.lift_path.contains(&p) || self.skip_open.1.contains_key(&p) {
                    continue;
                }
                let open = self.lifted.iter().any(|&lifted| {
                    // (the lifted node itself may be one of ours: its own place counts)
                    let mut n = Some(lifted);
                    let mut first = true;
                    while let Some(a) = n {
                        if a == p {
                            return true;
                        }
                        if !first && skips.has(a) {
                            return false;
                        }
                        first = false;
                        n = ctx.node(a).and_then(|x| x.parent);
                    }
                    false
                });
                self.skip_open.1.insert(p, open);
            }
        }
        let flipped = {
            let local = self.local.borrow();
            // what can be seen of the inside of a parent
            let mut inside = |p: NodeId| {
                use crate::skip::Inside;
                let path: Vec<NodeId> = std::iter::successors(Some(p), |&n| ctx.node(n).and_then(|n| n.parent)).collect();
                if self.root.is_none() || path.last().copied() != self.root {
                    return Inside::Nothing; // not in the tree that shows
                }
                if path.iter().any(|&n| self.layout_style(n).is_none_or(|s| s.layout.display == L::Display::None)) {
                    return Inside::Nothing;
                }
                // (inside a node whose content is skipped: no boxes there)
                let Some(l) = self.layout(p) else { return Inside::Nothing };
                if self.lift_path.contains(&p) && self.skip_open.1.get(&p).copied().unwrap_or(true) {
                    return Inside::All;
                }
                match self.clip_of(scroll, &path, self.clip_skips(ctx, p)) {
                    Some((clip, off)) => Inside::Clip { clip, off, origin: (l.rect.x, l.rect.y) },
                    None => Inside::All,
                }
            };
            let rect = |n: NodeId| local.rects.get(n.index()?)?.map(|l| [l.rect.x, l.rect.y, l.rect.x + l.rect.width, l.rect.y + l.rect.height]);
            let content = |n: NodeId| self.layout(n).map(|l| (l.content.width, l.content.height));
            skips.pass(ctx, focused, view, relayout, &mut inside, &rect, &content)
        };
        self.skips = skips;
        for &n in &flipped {
            self.layout_dirty.push(n);
            self.kept.touch(n);
            // (what is inside gets its styles now)
            if !self.style_deferred.is_empty() && self.style_deferred.contains(&n) && !self.skips.skipped(n) {
                self.style_dirty.insert(n);
            }
        }
        !flipped.is_empty()
    }

    /// Put the moving nodes to sleep that cannot be seen, and wake those
    /// that can be seen again. A node asleep is not styled in every frame
    /// (`mark_changes`), and it does not keep `is_animating` true. Its
    /// clock runs on: the values come from the time alone, so the first
    /// frame after it woke has the values of that time.
    ///
    /// A node sleeps only when its motion cannot bring it into view: a
    /// transform moves only within a known reach (`reach_of`), no layout
    /// property and no custom property moves (they change where things
    /// are), or a node above it is `display: none` or skipped
    /// (`content-visibility`).
    ///
    /// `view_changed`: something moved on screen since the last call (a
    /// layout, a scroll offset, the window size; a transform, a clip or a
    /// `visibility` at or above a node asleep: `sleep_moved`). Without it, and without a node that began to move,
    /// the call costs nothing. True: a node woke, update again now.
    pub(crate) fn sleep_pass(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, view_changed: bool) -> bool {
        let started = self.animator.started();
        if !view_changed && started == self.sleep_seen {
            return false;
        }
        self.sleep_seen = started;
        if self.asleep.is_empty() && self.animator.is_idle() {
            return false;
        }
        self.ink_sync(ctx);
        let mut ink = std::mem::take(&mut self.ink.get_mut().at);
        let mut woke = false;
        let mut asleep = std::mem::take(&mut self.asleep);
        let mut woken = Vec::new();
        asleep.retain(|&id| {
            if !self.animator.is_active(id) {
                return false; // (it ended some other way, or the node is gone)
            }
            let sleeps = self.may_sleep(ctx, scroll, &mut ink, id);
            if !sleeps {
                woken.push(id);
            }
            woke |= !sleeps;
            sleeps
        });
        // (one whose animation ended while it slept still shows the values
        // of when it went to sleep: the next pass styles it)
        self.own_dirty.extend(woken);
        let awake: Vec<NodeId> = self.animator.active().filter(|n| !asleep.contains(n)).collect();
        for id in awake {
            if self.may_sleep(ctx, scroll, &mut ink, id) {
                asleep.insert(id);
            }
        }
        self.asleep_above.clear();
        for &id in &asleep {
            let mut cur = Some(id);
            while let Some(n) = cur {
                if !self.asleep_above.insert(n) {
                    break; // (the nodes above it are in the set)
                }
                cur = ctx.node(n).and_then(|x| x.parent);
            }
        }
        self.asleep = asleep;
        self.asleep_changes += 1;
        self.ink.get_mut().at = ink;
        if woke {
            // (the next update styles the nodes that woke)
            self.animating = true;
        } else if self.animating && !self.asleep.is_empty() {
            // a node that went to sleep does not keep the UI animating
            self.animating = self.ran.iter().any(|n| !self.asleep.contains(n)) || self.code_moves.any_moving();
        }
        woke
    }

    /// See `sleep_pass`.
    fn may_sleep(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, ink: &mut Vec<(u32, Bounds)>, id: NodeId) -> bool {
        if ctx.node(id).is_none() {
            return false;
        }
        if let Some(l) = self.layout(id) {
            let above_none = || {
                let mut cur = ctx.node(id).and_then(|n| n.parent);
                while let Some(p) = cur {
                    if self.layout(p).is_none_or(|l| l.style.layout.display == L::Display::None) {
                        return true;
                    }
                    cur = ctx.node(p).and_then(|n| n.parent);
                }
                false
            };
            // (a node that is `display: none` itself cannot be seen either)
            let none = l.style.layout.display == L::Display::None;
            // A moving transform may sleep: its ink is all that it can
            // reach in any frame (`reach_of`), or `ALL` when that is not
            // known. A layout that moves can push the boxes around it, and
            // custom properties can change anything below: those run on,
            // unless nothing of them is laid out (`display: none`, or
            // inside a box whose content is skipped).
            let skipped = || !self.skips.is_empty() && std::iter::successors(ctx.node(id).and_then(|n| n.parent), |&n| ctx.node(n).and_then(|n| n.parent)).any(|p| self.skips.skipped(p));
            if (l.layout_animating || self.var_movers.contains(&id) || (!self.will_move.is_empty() && self.will_move.contains(&id))) && !none && !above_none() && !skipped() {
                return false;
            }
        }
        self.unseen_with(ctx, scroll, ink, id)
    }

    /// Bring `awake` up to date (for `mark_changes`).
    fn list_awake(&mut self) {
        if self.asleep.is_empty() {
            return;
        }
        let key = (self.animator.signature(), self.asleep_changes);
        if key != self.awake_key {
            self.awake_key = key;
            self.awake.clear();
            self.awake.extend(self.animator.active().filter(|n| !self.asleep.contains(n)));
        }
    }

    /// (tests) `node` moves and sleeps: its style is the one of the last
    /// time it was styled, not the one of now.
    #[cfg(test)]
    pub(crate) fn is_asleep(&self, node: NodeId) -> bool {
        self.asleep.contains(&node)
    }

    /// A call of `sleep_pass` may have work without a change on screen:
    /// a node began to move.
    pub(crate) fn sleep_wanted(&self) -> bool {
        self.animator.started() != self.sleep_seen
    }

    /// `sleep_pass` has nodes to look at when the view changes.
    pub(crate) fn sleep_used(&self) -> bool {
        !self.asleep.is_empty() || !self.animator.is_idle()
    }

    /// What the subtree of `id` can draw, in layout coordinates
    /// (scrolling not applied): its boxes and its text. `ALL` when that is
    /// not known (a transform, a shadow, an effect inside). Kept in `ink`
    /// from update to update: `ink_sync` drops the bounds of the nodes
    /// that changed and of the nodes above them.
    fn ink_of(&self, ctx: &Context, ink: &mut Vec<(u32, Bounds)>, id: NodeId) -> Bounds {
        let get = |ink: &Vec<(u32, Bounds)>, n: NodeId| n.index().and_then(|i| ink.get(i)).filter(|e| e.0 == INK_VALID).map(|e| e.1);
        if let Some(b) = get(ink, id) {
            return b;
        }
        let canvas = ctx.registry().find(atoms::CANVAS);
        // (children first: (node, its children are done); the stack of the
        // last call when it is free, so a frame allocates nothing here)
        let mut todo = self.ink_todo.try_borrow_mut().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
        todo.clear();
        todo.push((id, false));
        while let Some((n, done)) = todo.pop() {
            let Some(i) = n.index() else { continue };
            if get(ink, n).is_some() {
                continue;
            }
            let l = self.layout(n);
            // (a clipping node's children draw inside its box; a piece of
            // text draws nothing itself, but a box inside it does, also
            // when the piece has `overflow`: it has no box to clip with)
            // (nor one that does not clip a node inside: gap 560)
            let below = l.is_some_and(|l| l.style.layout.display != L::Display::None && (!l.style.paint.clip || l.is_span || (!self.skip_clippers.is_empty() && self.skip_clippers.contains(&n))));
            let children = ctx.node(n).map_or(&[][..], |x| &x.children);
            if !done && below && children.iter().any(|&c| get(ink, c).is_none()) {
                todo.push((n, true));
                todo.extend(children.iter().map(|&c| (c, false)));
                continue;
            }
            // (a node turned or moved by a transform at rest: what it and
            // its subtree draw, turned with it; with a 3D transform the box
            // around the corners of that, seen through the matrix)
            let turn = l.and_then(|l| self.turn_of(ctx, n, l));
            // (a transform that moves within a known reach: all it can
            // reach in any frame)
            let reach = if turn.is_none() { l.and_then(|l| self.reach_of(n, l)) } else { None };
            let mut b = match l {
                None => NO_INK,
                Some(l) if l.style.layout.display == L::Display::None || l.is_span => NO_INK,
                Some(l) => self.own_ink(ctx, n, l, canvas, turn.is_some() || reach.is_some()),
            };
            if below && b != ALL {
                for &c in children {
                    b = union(b, get(ink, c).unwrap_or(ALL));
                }
            }
            if let Some(reach) = reach
                && b != ALL
                && b[0] <= b[2]
            {
                b = reach_square(b, reach);
            }
            if let Some(turn) = turn
                && b != ALL
                && b[0] <= b[2]
            {
                // (a corner behind the eye: not known)
                b = turn.around(b);
            }
            if ink.len() <= i {
                ink.resize(i + 1, (0, NO_INK));
            }
            ink[i] = (INK_VALID, b);
        }
        if let Ok(mut t) = self.ink_todo.try_borrow_mut() {
            *t = todo;
        }
        get(ink, id).unwrap_or(ALL)
    }

    /// Bring the kept ink bounds (`ink_of`) up to date: drop the bounds of
    /// every node that changed since the last call (`Kept::touch`) and of
    /// the nodes above it. Costs the changed nodes and their paths to the
    /// root, not the tree.
    fn ink_sync(&mut self, ctx: &Context) {
        let ink = self.ink.get_mut();
        let (all, changed) = self.kept.ink_changes();
        if std::mem::take(all) || changed.len() > ctx.tree().len() {
            ink.groups.clear();
            ink.at.clear();
            changed.clear();
            ink.stale.clear();
            Self::lift_ink_all(&self.layers);
            return;
        }
        if changed.is_empty() {
            return;
        }
        // an entry's stamp: `INK_VALID`, or the round that dropped it
        // together with every node above it
        ink.round += 1;
        if ink.round == INK_VALID {
            ink.at.iter_mut().filter(|e| e.0 != INK_VALID).for_each(|e| e.0 = 0);
            ink.round = 1;
        }
        let round = ink.round;
        for &node in changed.iter() {
            // (the node itself changed: its children may be others)
            if !ink.groups.is_empty() {
                ink.groups.remove(&node);
            }
            let mut at = Some(node);
            while let Some(n) = at {
                let Some(i) = n.index() else { break };
                match ink.at.get_mut(i) {
                    // done in this round, with every node above
                    Some(e) if e.0 == round => break,
                    Some(e) => e.0 = round,
                    // (no bounds yet; a node above may have some)
                    None => {}
                }
                // (the ink of a chunk of lifted nodes with it)
                if !self.lift_at.is_empty() {
                    Self::lift_ink_dropped(&self.lift_at, &mut ink.stale, n);
                }
                at = ctx.node(n).and_then(|n| n.parent);
                // the group of `n` among its parent's children holds no more
                if !ink.groups.is_empty()
                    && let Some(parent) = at
                    && let Some(groups) = ink.groups.get_mut(&parent)
                {
                    // (a search through the children counts: after many
                    // of them, the groups are made again instead)
                    let place = ctx.node(parent).and_then(|p| {
                        let hint = n.index().and_then(|i| ink.place.get(i)).map_or(usize::MAX, |&k| k as usize);
                        if p.children.get(hint) == Some(&n) {
                            Some(hint)
                        } else {
                            groups.dropped += 1;
                            p.children.iter().position(|&c| c == n)
                        }
                    });
                    match place.and_then(|k| groups.bounds.get_mut(k / GROUP)) {
                        Some(group) if groups.dropped <= GROUPS_DROPPED => {
                            // (with every group dropped, the groups go: the
                            // next changes need not look for them)
                            if group.take().is_some() {
                                groups.made -= 1;
                                if groups.made == 0 {
                                    ink.groups.remove(&parent);
                                }
                            }
                        }
                        _ => {
                            ink.groups.remove(&parent);
                        }
                    }
                }
            }
        }
        changed.clear();
    }

    /// The groups of the children `kids` of `id` (in tree order), all made:
    /// `groups` is what was kept of them, if anything. The caller puts the
    /// result back into `Ink::groups`.
    fn ink_groups(&self, ctx: &Context, at: &mut Vec<(u32, Bounds)>, place: &mut Vec<u32>, groups: Option<InkGroups>, kids: &[NodeId]) -> InkGroups {
        let mut groups = groups.filter(|g| g.children == kids.len()).unwrap_or_else(|| {
            // (new groups: note where each child is, for `ink_sync`)
            for (k, c) in kids.iter().enumerate() {
                if let Some(i) = c.index() {
                    if place.len() <= i {
                        place.resize(i + 1, u32::MAX);
                    }
                    place[i] = k as u32;
                }
            }
            InkGroups { bounds: vec![None; kids.len().div_ceil(GROUP)], children: kids.len(), dropped: 0, made: 0 }
        });
        for (group, chunk) in groups.bounds.iter_mut().zip(kids.chunks(GROUP)) {
            if group.is_none() {
                *group = Some(chunk.iter().fold(NO_INK, |b, &c| union(b, self.ink_of(ctx, at, c))));
            }
        }
        groups.dropped = 0;
        groups.made = groups.bounds.len() as u32;
        groups
    }

    /// True when the tree is the one the last update saw: the layouts and
    /// the ink bounds stand for it.
    #[inline]
    fn tree_fresh(&self, ctx: &Context) -> bool {
        ctx.paint_version() == self.styled_paint && ctx.layout_version() == self.layout_key.0
    }

    /// For tests: every kept ink bound is equal to one made from nothing.
    #[cfg(test)]
    pub(crate) fn ink_check(&mut self, ctx: &Context, what: &str) {
        if !self.tree_fresh(ctx) {
            return;
        }
        self.ink_sync(ctx);
        let kept = self.ink.get_mut().at.clone();
        let mut fresh = Vec::new();
        for n in ctx.tree().iter() {
            let Some(e) = n.id.index().and_then(|i| kept.get(i)).filter(|e| e.0 == INK_VALID) else { continue };
            let b = self.ink_of(ctx, &mut fresh, n.id);
            assert!(e.1 == b, "{what}: the kept ink bounds of {:?} are {:?}, made new they are {b:?}", n.id, e.1);
        }
        // the groups of children: each kept box is the box of its children made new
        let groups: Vec<(NodeId, Vec<Option<Bounds>>, usize)> = self.ink.get_mut().groups.iter().map(|(n, g)| (*n, g.bounds.clone(), g.children)).collect();
        for (node, bounds, children) in groups {
            let kids = ctx.node(node).map_or(&[][..], |n| &n.children[..]);
            assert!(kids.len() == children, "{what}: the groups of {node:?} are for {children} children, it has {}", kids.len());
            for (k, (kept, chunk)) in bounds.iter().zip(kids.chunks(GROUP)).enumerate() {
                let made = chunk.iter().fold(NO_INK, |b, &c| union(b, self.ink_of(ctx, &mut fresh, c)));
                assert!(kept.is_none_or(|kept| kept == made), "{what}: group {k} of the children of {node:?} has the bounds {kept:?}, made new they are {made:?}");
            }
        }
    }

    /// The clip of the children of `id`, a node whose transform moves from
    /// frame to frame: `turned` is the clip around the node seen from
    /// inside it in this frame. The clip of each frame would make every
    /// kept piece below the node again in each frame (a piece holds for
    /// one clip: `kept::Above`). So the children get a larger clip that
    /// stays: `turned` grown by its size, kept while `turned` is inside it
    /// and it is not much too large (as a layer does, `Chunk::view`). What
    /// shows is inside it, so the picture is the same.
    fn steady_clip(&self, id: NodeId, turned: Bounds) -> Bounds {
        let clock = self.paint_clock;
        let mut views = self.turn_views.borrow_mut();
        let (w, h) = (turned[2] - turned[0], turned[3] - turned[1]);
        if let Some((kept, used)) = views.get_mut(&id)
            && kept[0] <= turned[0]
            && kept[1] <= turned[1]
            && kept[2] >= turned[2]
            && kept[3] >= turned[3]
            && kept[2] - kept[0] <= 8.0 * w.max(1.0)
            && kept[3] - kept[1] <= 8.0 * h.max(1.0)
        {
            *used = clock;
            return *kept;
        }
        let grown = grow(turned, 1.0);
        views.insert(id, (grown, clock));
        grown
    }

    /// False in a test that wants the hit test to visit every node.
    #[inline]
    fn hit_prunes(&self) -> bool {
        #[cfg(test)]
        let all = self.hit_all;
        #[cfg(not(test))]
        let all = false;
        !all
    }

    /// An empty glyph list for the text of the display list being built:
    /// one of the last list, when there is one (`spare_glyphs`).
    #[inline]
    pub(crate) fn spare_glyphs(&self) -> Vec<rf_render::GlyphInstance> {
        self.spare_glyphs.borrow_mut().pop().unwrap_or_default()
    }

    /// For tests: the box that holds what `node` itself draws (x0, y0,
    /// x1, y1 in px), `None` when it is not known.
    #[cfg(test)]
    pub(crate) fn own_ink_for_tests(&self, ctx: &Context, node: NodeId) -> Option<[f32; 4]> {
        let l = self.layout(node)?;
        Some(self.own_ink(ctx, node, l, ctx.registry().find(atoms::CANVAS), false)).filter(|b| *b != ALL)
    }

    /// The matrix of a node with a transform at rest, in layout
    /// coordinates (for its ink: `ink_of`). A 2D transform, or a 3D one
    /// that makes its subtree flat (`translateZ(0)`, `perspective()` and a
    /// turn): then the matrix of the node's plane. `None` without one, and
    /// where it is not known from the node alone: it moves from frame to
    /// frame, a widget placed it, a pose, it is in the 3D space of its
    /// parent, or the `perspective` of its parent is in its matrix (that
    /// follows the parent's box and scroll offset). A `preserve-3d` node
    /// has the matrix of its own plane: a child that stays in its 3D
    /// space has no bounds, so the node has bounds only when all that is
    /// inside it is in its plane.
    fn turn_of(&self, ctx: &Context, id: NodeId, l: &NodeLayout) -> Option<Turn> {
        let t = l.style.paint.transform.as_deref()?;
        if l.transform_animating || l.layout_animating || l.placing().is_some() || t.backface_hidden || (!self.poses.is_empty() && self.poses.contains_key(&id)) {
            return None;
        }
        match self.placement(ctx, &HashMap::new(), id, l, (0.0, 0.0))? {
            Placement::Offset((x, y)) => Some(Turn::Flat([1.0, 0.0, 0.0, 1.0, -x, -y])),
            Placement::Matrix(m) => Some(Turn::Flat(m)),
            Placement::Space { matrix, flatten: true, backface_hidden: false } => {
                let seen = self.space_parent(ctx, id).and_then(|p| self.layout(p)).is_some_and(|pl| crate::space3d::eye(&pl.style.paint).is_some());
                (!seen).then(|| Turn::Plane(rf_render::effect::homography(&matrix)))
            }
            Placement::Space { .. } => None,
        }
    }

    /// What node `id` itself can draw (see `ink_of`).
    /// `turned`: the node's transform is applied by the caller (`turn_of`).
    fn own_ink(&self, ctx: &Context, id: NodeId, l: &NodeLayout, canvas: Option<TypeId>, turned: bool) -> Bounds {
        let ps = &l.style.paint;
        // drawn somewhere else than its box, or past it
        if l.placing().is_some()
            || (ps.transform.is_some() && !turned)
            || ps.effects.is_some()
            || l.clip().is_some()
            || l.child_space().is_some()
            || l.layout_animating
            || (l.transform_animating && !turned)
            || self.glides.offset(id).is_some()
            || (!self.poses.is_empty() && self.poses.contains_key(&id))
            || (!self.sticky.is_empty() && self.sticky.contains(&id))
            || (canvas.is_some() && is_kind(ctx, id, canvas))
        {
            return ALL;
        }
        let mut b = bounds_of(l.rect);
        // decorations (deco.rs): outer shadows and the outline draw past
        // the border box, by a known length; all else stays inside it
        if let Some(d) = ps.deco.as_deref() {
            let Some([left, top, right, bottom]) = deco_reach(d) else { return ALL };
            b = [b[0] - left, b[1] - top, b[2] + right, b[3] + bottom];
        }
        if let Some(t) = &l.text {
            // text may stick out of its box, on either side (centered),
            // and a glyph out of its line
            let c = l.content;
            let m = l.style.text.font_size * 0.5;
            // (vertical text: its lines run down the box)
            let (tw, th) = if l.style.text.vertical() { (t.height, t.width) } else { (t.width, t.height) };
            let (ex, ey) = ((tw - c.width).max(0.0) + m, (th - c.height).max(0.0) + m);
            b = union(b, [c.x - ex, c.y - ey, c.x + c.width + ex, c.y + c.height + ey]);
            // a text broken across columns: its other pieces are moved
            for p in &t.pieces {
                b = union(b, [c.x + p.dx - ex, c.y + p.dy.min(0.0) - ey, c.x + p.dx + c.width + ex, c.y + c.height + p.dy.max(0.0) + ey]);
            }
        }
        b
    }

    /// The node's `clip-path` in px, with the corner of its border box at
    /// 0,0. `None` without one, and for a `url()` that names no SVG
    /// `clipPath` (CSS: then the node is not clipped).
    pub(crate) fn clip_shape(&self, l: &NodeLayout) -> Option<rf_core::effects::ClipShape> {
        let clip = l.style.paint.effects.as_deref()?.clip_path.as_ref()?;
        let m = &l.style.layout.margin;
        let boxes = crate::layers::clip_boxes(&l.style.paint, &l.rect, &l.content, [px(m.top), px(m.right), px(m.bottom), px(m.left)]);
        if let Some(shape) = clip.geometry_in(&boxes) {
            return Some(shape);
        }
        let url = clip.url()?;
        let key = (url.to_string(), [l.rect.width.to_bits(), l.rect.height.to_bits()]);
        if let Some(found) = self.clip_urls.borrow().get(&key) {
            return found.clone();
        }
        let (name, id) = url.split_once('#').unwrap_or(("", url));
        let bbox = [0.0, 0.0, l.rect.width, l.rect.height];
        let parts = if name.is_empty() {
            // `url(#id)`: the SVG documents that have an element with that id
            self.clip_svgs.values().filter(|src| src.contains(&format!("id=\"{id}\"")) || src.contains(&format!("id='{id}'"))).find_map(|src| rf_svg::clip_path(src, id, bbox))
        } else {
            self.clip_svgs.get(name).and_then(|src| rf_svg::clip_path(src, id, bbox))
        };
        let shape = parts.map(|parts| rf_core::effects::ClipShape::Path(parts.into_iter().map(|(cmds, even_odd)| rf_core::effects::ClipPart { cmds, even_odd }).collect()));
        let mut cache = self.clip_urls.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, shape.clone());
        shape
    }

    /// The size of the window in px (what the last layout was made for).
    pub(crate) fn window_size(&self) -> (f32, f32) {
        (f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2))
    }

    /// The filter of the layer of a node and the layer's bounds: `bounds`
    /// is the box around what the node draws (x0, y0, x1, y1 from the
    /// corner of its border box). With an SVG filter (`filter: url(#id)`)
    /// the bounds hold the filter's region too, and the filter's graph is
    /// in coordinates from their corner (svg_filters.rs).
    pub(crate) fn layer_filter(&self, l: &NodeLayout, bounds: [f32; 4], images: crate::vectors::Pictures) -> (Option<rf_render::Filter>, [f32; 4]) {
        let Some(e) = l.style.paint.effects.as_deref().filter(|e| !e.filter.is_none()) else { return (None, bounds) };
        if !e.filter.0.iter().any(|f| matches!(f, rf_core::effects::FilterFn::Url(_))) {
            return (Some(crate::svg_filters::plain_filter(&e.filter)), bounds);
        }
        let (size, viewport) = ((l.rect.width, l.rect.height), self.window_size());
        let b = self.svg_filters.bounds(&e.filter, bounds, size, viewport);
        let filter = self.svg_filters.filter(&e.filter, [-b[0], -b[1], size.0, size.1], viewport, l.style.text.color, images, self.pixel_scale);
        ((!filter.is_empty()).then_some(filter), b)
    }

    /// The `backdrop-filter` of a node with the border box `l.rect`.
    pub(crate) fn backdrop_filter(&self, l: &NodeLayout, e: &rf_core::effects::NodeEffects, images: crate::vectors::Pictures) -> rf_render::Filter {
        if !e.backdrop.0.iter().any(|f| matches!(f, rf_core::effects::FilterFn::Url(_))) {
            return crate::svg_filters::plain_filter(&e.backdrop);
        }
        self.svg_filters.filter(&e.backdrop, [0.0, 0.0, l.rect.width, l.rect.height], self.window_size(), l.style.text.color, images, self.pixel_scale)
    }

    /// An SVG document named `name` that has a `<filter>` element (for
    /// `filter: url()` and `backdrop-filter: url()`): the nodes are drawn
    /// again when it is new.
    pub(crate) fn add_filter_svg(&mut self, name: &str, source: &str) {
        if self.svg_filters.add_source(name, source) {
            self.invalidate();
        }
    }

    /// An SVG document named `name` that has a `clipPath` (for
    /// `clip-path: url()`).
    pub(crate) fn add_clip_svg(&mut self, name: &str, source: &str) {
        self.clip_svgs.insert(name.to_string(), source.into());
        self.clip_urls.get_mut().clear();
    }

    pub fn display_list(
        &mut self,
        ctx: &Context,
        scroll: &HashMap<NodeId, (f32, f32)>,
        edit: Option<EditView>,
        images: crate::vectors::Pictures,
        drawings: &HashMap<String, crate::canvas::Prepared>,
        native: Option<crate::native::PaintHook>,
    ) -> &DisplayList {
        if let Some(n) = &native {
            n.frame_shown();
        }
        // (the work of the frame ends with its list; a list with no
        // update before it is a frame of its own)
        if self.work_closed {
            self.causes.close(&self.work);
            self.work = FrameWork::default();
        }
        self.work_closed = true;
        let key = (ctx.paint_version(), self.layout_key.0, self.visual_version);
        if key == self.paint_key && !self.display_list.is_empty() {
            return &self.display_list;
        }
        let t0 = Instant::now();
        rf_trace::zone!("ui.display_list");
        self.paint_key = key;
        let mut dl = std::mem::take(&mut self.display_list);
        {
            // (the glyph lists of the last list, for the text of this one, in
            // the order they were made: the same text takes the same list)
            let spare = self.spare_glyphs.get_mut();
            for c in dl.cmds.iter_mut().rev() {
                if spare.len() >= SPARE_GLYPHS {
                    break;
                }
                if let rf_render::Cmd::Glyphs { glyphs, .. } = c {
                    let mut glyphs = std::mem::take(glyphs);
                    glyphs.clear();
                    spare.push(glyphs);
                }
            }
        }
        dl.clear();
        // layers (layers.rs): the kept pictures, and the nodes being recorded
        self.paint_clock += 1;
        let clock = self.paint_clock;
        let mut chunks = std::mem::take(&mut self.chunks);
        let mut open: Vec<OpenChunk> = Vec::new();
        // the open round scroll containers: where their inner clip is in `dl`
        // (`ROUND_SCROLL`)
        let mut round_scrolls: Vec<usize> = Vec::new();
        let mut versions = self.chunk_versions;
        // the open `preserve-3d` nodes with their matrix in the 3D space
        // (space3d.rs). Empty in a frame without one.
        // With each: the clip around the space (in the coordinates the
        // matrix leads to), and whether the matrix moves from frame to frame.
        let mut spaces: Vec<(NodeId, rf_render::Matrix3d, Bounds, bool)> = Vec::new();
        // the open nodes whose children are drawn in parts (space3d.rs):
        // nearly always empty
        let mut parted: Vec<Parted> = Vec::new();
        // The frame's list is built from kept pieces (kept.rs); the list of
        // a subtree (a render target) is not.
        let mut keep = self.paint_root.is_none() && !self.flat;
        let fresh = self.tree_fresh(ctx);
        // (before the kept pieces are taken out: they hold the changed nodes)
        self.ink_sync(ctx);
        let mut kept = std::mem::take(&mut self.kept);
        let mut ink = std::mem::take(&mut self.ink.get_mut().at);
        let (mut painted, mut reused) = (0usize, 0usize);
        if !fresh {
            // the tree changed after the last update: nothing says where
            ink.clear();
        }
        if keep {
            // Recorded for every list: the edited field and the container
            // whose scroll bar the pointer is on (their looks are not in the
            // tree), and sticky nodes (where one is drawn follows the
            // scrolling and the boxes around it).
            let always = edit.map(|e| e.node).into_iter().chain(self.bar.map(|b| b.node)).chain(self.sticky.iter().copied()).chain(self.attached.iter().copied());
            keep = kept.begin(ctx, scroll, always, fresh);
        }
        if let Some(root) = self.paint_root.or(ctx.root()) {
            // a subtree is painted with its top left corner at 0,0
            let origin = self.paint_root.and_then(|n| self.layout(n)).map_or((0.0f32, 0.0f32), |l| (l.rect.x, l.rect.y));
            // (node, opacity, offset applied to this node (scrolling and moves),
            //  what to pop when leaving (0 = entering), snap boxes to pixels?)
            // The last field: the lifted node an entry with PASS leads to.
            // nodes drawn out of tree order (z-index, fixed): none in most apps
            let layered = !self.lifted.is_empty();
            // (the lists of lifted nodes stand for the tree as it is: their
            // chunks can be tested as one; see `lift_unsettled`)
            let lift_fresh = layered && ctx.structure_version() == self.lift_tree && !self.lift_full;
            let unsettled = if lift_fresh { self.lift_unsettled(ctx, scroll) } else { FastSet::default() };
            // (a subtree is painted from its top node also when that is a lifted one)
            let first = if layered && self.lifted.contains(&root) { LIFTED } else { 0 };
            // The field after it, `quiet`: nothing is kept of the node or
            // looked up for it (kept.rs: it moves, or the list is built in
            // one piece): `QUIET_SCROLL`, `QUIET_MOVED` or 0.
            // The last field, `clip`: the clip around the node, in the
            // list's coordinates. A node whose subtree draws only outside
            // it is not visited (a long list in a scroll container costs
            // what shows). Not for a subtree's list. Nodes drawn out of
            // tree order and the nodes above them are always visited
            // (`lift_path`); inside a transform, a layer or a lifted node
            // nothing is culled (the clip there is `ALL`).
            let cull = self.paint_root.is_none() && !self.no_cull;
            let view = if cull { [0.0, 0.0, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)] } else { ALL };
            let mut stack = std::mem::take(&mut self.walk);
            stack.clear();
            stack.push((root, 1.0f32, origin, first, true, NodeId::NULL, if keep { 0 } else { QUIET_MOVED }, view));
            // (tests: a walk that goes round fails at once)
            #[cfg(test)]
            let (mut steps, most) = (0usize, 64 * ctx.tree().capacity() + 4096);
            while let Some((id, parent_opacity, mut off, leave, mut snapping, target, mut quiet, clip)) = stack.pop() {
                #[cfg(test)]
                {
                    steps += 1;
                    assert!(steps < most, "the display list walk takes more than {most} steps");
                }
                if let Some(p) = parted.last_mut() {
                    if leave == CLOSE_PARTS {
                        // all children of `id` are in the list: now their parts, in paint order
                        parted.pop().expect("it is the last one").close(&mut dl);
                        continue;
                    }
                    // a child of the node is entered: its commands start here
                    if leave == 0 && p.children.get(p.starts.len()) == Some(&id) {
                        p.starts.push(dl.cmds.len());
                    }
                }
                if leave & (RUN_OPEN | RUN_CLOSE | RUN_PIECE) != 0 {
                    match leave & (RUN_OPEN | RUN_CLOSE | RUN_PIECE) {
                        RUN_OPEN => kept.open_run(id, target, dl.cmds.len(), crate::kept::Above { opacity: parent_opacity, off, snapping, clip }, [leave & RUN_WHOLE_X != 0, leave & RUN_WHOLE_Y != 0]),
                        RUN_CLOSE => kept.close(&mut dl),
                        _ => {
                            if let Some(piece) = kept.held() {
                                dl.cmds.push(piece);
                                reused += 1;
                            }
                        }
                    }
                    continue;
                }
                // (also on the way to a lifted node, and the lifted node
                // itself: the clip there is the one of the nodes between)
                if (leave == 0 || leave == PASS || leave == LIFTED) && clip != ALL && outside(self.ink_of(ctx, &mut ink, id), off, clip) {
                    continue;
                }
                // A node entered in tree order: its kept piece, if it holds.
                // (A lifted node is drawn from its layer, never from a piece
                // of its own: it is part of the piece of the layer's node.)
                let above = crate::kept::Above { opacity: parent_opacity, off, snapping, clip };
                if leave == 0 && quiet == 0 && !(layered && self.lifted.contains(&id)) {
                    match kept.reuse(id, above) {
                        crate::kept::Reuse::Piece(piece) => {
                            dl.cmds.push(piece);
                            reused += 1;
                            continue;
                        }
                        crate::kept::Reuse::Moved => quiet = QUIET_MOVED,
                        crate::kept::Reuse::Record => {}
                    }
                }
                let Some(l) = self.layout(id) else { continue };
                if leave & (POPS | CLOSE_KEPT) != 0 {
                    if leave & POP_CLIP != 0 {
                        // leaving a clipping node: draw its scrollbar on top, then pop the clip
                        // (not for a node passed on the way to a lifted one: it has drawn them)
                        if leave & PASS == 0 {
                            self.scrollbar(&mut dl, id, off, scroll);
                            if !self.contained.is_empty()
                                && let Some(Some(badge)) = self.contained.get(&id)
                            {
                                // the box the children are clipped to, as on entry
                                let r = if snapping { snap_off(l.rect, off, self.pixel_scale) } else { Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height) };
                                let (clip, radii) = crate::deco::child_clip(&l.style.paint, &r);
                                badge.draw(&mut dl, clip, radii);
                            }
                        }
                        if leave & ROUND_SCROLL != 0 {
                            close_round_scroll(&mut dl, round_scrolls.pop().expect("pushed on entry"));
                        }
                        if l.style.paint.clip {
                            dl.pop_clip_radii(crate::deco::clip_is_layer(&l.style.paint, &l.rect));
                        } else {
                            // a clip along one axis (`axis_clip`) is a plain
                            // clip, also in a box whose corners differ
                            dl.pop_clip();
                        }
                    }
                    if leave & POP_LAYER != 0 {
                        // the node's subtree is recorded: add it as a layer
                        let OpenChunk { parent, at, phase, opacity, view } = open.pop().expect("opened when the node was entered");
                        let list = std::mem::replace(&mut dl, parent);
                        let ps = &l.style.paint;
                        let effects = ps.effects.as_deref();
                        let shape = self.clip_shape(l);
                        if let Some(bounds) = rf_render::bounds_of(&list.cmds) {
                            let key = effects.and_then(|e| crate::layers::mask_key(e, shape, crate::layers::mask_boxes(ps, &l.rect, &l.content), bounds, images, self.pixel_scale));
                            // the mask of the last recording, when it is the same
                            let kept = chunks.remove(&id).and_then(|c| c.mask).filter(|(k, _)| Some(k) == key.as_ref());
                            let mask = key.map(|key| kept.unwrap_or_else(|| {
                                let list = Arc::new(crate::layers::mask_list(&key, images));
                                (key, list)
                            }));
                            versions += 1;
                            let grid = snapping.then_some(self.pixel_scale);
                            let chunk = crate::layers::Chunk { list: Arc::new(list), bounds, mask, version: versions, recorded: clock, used: clock, grid, phase, view };
                            crate::layers::emit(&mut dl, id, &chunk, at, ps, opacity, self.layer_filter(l, chunk.bounds, images));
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
                        if spaces.last().is_some_and(|s| s.0 == id) {
                            spaces.pop();
                        }
                    }
                    if leave & CLOSE_KEPT != 0 {
                        kept.close(&mut dl);
                    }
                    continue;
                }
                if l.style.layout.display == L::Display::None {
                    continue;
                }
                // a named node of a view transition: its part draws it
                if !self.vt.hidden.is_empty() && leave & PASS == 0 && self.paint_root != Some(id) && self.vt.hidden.contains(&id) {
                    if let Some(order) = &self.vt.order {
                        order.borrow_mut().push(id);
                    }
                    continue;
                }
                if l.is_span {
                    // on the way to a lifted node (a span, or a node with no
                    // box, between a text and a positioned box with a
                    // z-index): on toward it, as the hit test goes
                    // (the span holds no layer: it fades what it holds here)
                    if leave & PASS != 0 {
                        let (next, op) = (child_toward(ctx, id, target), parent_opacity * l.style.paint.opacity);
                        stack.push(if next == target { (target, op, off, LIFTED, snapping, NodeId::NULL, quiet, clip) } else { (next, op, off, PASS, snapping, target, quiet, clip) });
                        continue;
                    }
                    // a piece of text is drawn by its text node; a box in it
                    // (an icon in a link) is drawn here, in tree order, faded
                    // with the span
                    if let Some(n) = ctx.node(id).filter(|n| !n.children.is_empty()) {
                        let op = parent_opacity * l.style.paint.opacity;
                        stack.extend(n.children.iter().rev().map(|&c| (c, op, off, 0, snapping, NodeId::NULL, quiet, clip)));
                    }
                    continue;
                }
                // a lifted node waits for its layer
                let pass = leave & PASS != 0;
                if layered && leave == 0 && self.lifted.contains(&id) {
                    continue;
                }
                let ps = &l.style.paint;
                // the node's opacity, and whether its transform changes from
                // frame to frame: from CSS, or from the widget that placed
                // it (placing.rs)
                let (mut own_opacity, mut animating, mut moving) = match l.placing() {
                    None => (ps.opacity, l.transform_animating, false),
                    Some(p) => {
                        let moving = self.placed_animating(ctx, id);
                        (ps.opacity * p.opacity, l.transform_animating || moving, moving)
                    }
                };
                // a pose of motion values (motion.rs): moved like a placed child
                if !self.poses.is_empty()
                    && let Some(p) = self.poses.get(&id)
                {
                    own_opacity *= p.opacity();
                    animating |= p.moving;
                    moving |= p.moving;
                }
                // (a node with a layer is drawn as it is; the layer fades)
                let mut op = parent_opacity * own_opacity;
                if op <= 0.0 {
                    continue;
                }
                // (`position-visibility`: an anchored node that is hidden now)
                if !pass && !self.anchors.is_empty() && self.anchor_hidden(ctx, scroll, id) {
                    continue;
                }
                // a hidden node with nothing inside draws nothing, not even
                // a clip (whatever its opacity: a moving node that sleeps
                // out of sight keeps an old one)
                if !pass && l.style.text.hidden && ctx.node(id).is_none_or(|n| n.children.is_empty()) {
                    continue;
                }
                let mut leave = if pass { PASS } else { 0 };
                painted += 1;
                // A node entered in tree order may become a kept piece: its
                // commands and the ones of its subtree, from here on.
                // (The root's commands are the frame's list itself; a lifted
                // node is part of the piece of its layer's node.)
                let piece = quiet == 0 && !pass && id != root && !(layered && self.lifted.contains(&id));
                let start = dl.cmds.len();
                if !self.sticky.is_empty() && self.sticky.contains(&id) {
                    off = self.sticky_off(ctx, scroll, id, l, off);
                }
                // a layout glide: drawn this far from its place (animate.rs)
                // (the top of a subtree list stays at 0,0)
                if let Some(g) = self.glides.offset(id).filter(|_| self.paint_root != Some(id)) {
                    off = (off.0 - g.0, off.1 - g.1);
                }
                // the clip of the children below a transform: the clip
                // around the node seen from inside it (`ALL`: not known)
                let mut turned_clip = ALL;
                // the part of a layer that is recorded (`Chunk::view`)
                let mut layer_view = ALL;
                match self.placement(ctx, scroll, id, l, off) {
                    None => {}
                    Some(Placement::Offset(moved)) => off = moved,
                    Some(Placement::Matrix(m)) => {
                        if clip != ALL && let Some(inv) = rf_render::invert(&m) {
                            let r = rf_render::map_rect(&inv, &Rect::new(clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]));
                            turned_clip = bounds_of(r);
                            // (a transform that moves from frame to frame:
                            // a clip that stays, so the kept pieces hold)
                            if animating {
                                turned_clip = self.steady_clip(id, turned_clip);
                            }
                        }
                        dl.push_transform(m, animating);
                        leave |= POP_TRANSFORM;
                        kept.unmovable();
                        // turned or scaled: there is no pixel grid to snap to
                        snapping = false;
                    }
                    Some(Placement::Space { matrix, flatten, backface_hidden }) => {
                        dl.push_transform3d(matrix, flatten, backface_hidden, animating);
                        leave |= POP_TRANSFORM;
                        kept.unmovable();
                        snapping = false;
                        // The clip seen from the node's plane. A node that
                        // stays in the 3D space of its parent is drawn
                        // through both matrices: the clip is the one around
                        // the space. (A node that should be in a space that
                        // is not open: not known.)
                        let outer = if flatten { None } else { spaces.last().filter(|s| self.space_parent(ctx, id) == Some(s.0)).copied() };
                        let (total, base, moves) = match outer {
                            Some((_, m, base, moves)) => (rf_core::transform3d::mul(&m, &matrix), base, moves || animating),
                            None => (matrix, if flatten { clip } else { ALL }, animating),
                        };
                        if base != ALL {
                            turned_clip = clip_in_plane(&rf_render::effect::homography(&total), base, CULL_MARGIN);
                            if moves && turned_clip != ALL {
                                turned_clip = self.steady_clip(id, turned_clip);
                            }
                        }
                        // a `preserve-3d` node: its children are sorted by depth
                        if crate::space3d::shares(l) {
                            spaces.push((id, total, base, moves));
                        }
                    }
                }
                if l.layout_animating {
                    // moving or growing: off the pixel grid, so it moves smoothly
                    snapping = false;
                }
                let snapped = |r: Rect| if snapping { snap(r, self.pixel_scale) } else { r };
                let mut r = if snapping { snap_off(l.rect, off, self.pixel_scale) } else { Rect::new(l.rect.x - off.0, l.rect.y - off.1, l.rect.width, l.rect.height) };
                // a clip from the native widget that placed the node
                if let Some(c) = l.clip() {
                    dl.push_clip(Rect::new(r.x + c.x, r.y + c.y, c.width, c.height), 0.0);
                    leave |= POP_OWN_CLIP;
                }
                // nearly no node: an effect, or a fade (a node that is only
                // passed on the way to a lifted one draws nothing)
                if !pass && (own_opacity < 1.0 || ps.effects.is_some() || moving) {
                    // the node's `clip-path` in px (nearly no node has one)
                    let shape = ps.effects.as_deref().and_then(|e| e.clip_path.as_ref()).and_then(|_| self.clip_shape(l));
                    if let Some(e) = ps.effects.as_deref() {
                        if let Some(g) = e.glass_on().filter(|_| !l.style.text.hidden) {
                            // the glass material (glass.rs): its filter is the
                            // `backdrop-filter`. A child of a glass group is
                            // drawn by the group. A glass that is not there
                            // (`glass-presence: 0`) draws nothing.
                            if !self.in_glass_group(ctx, id) && g.presence > 0.0 {
                                let shape = crate::glass::shape(r, ps.radii_in(r.width, r.height), 1.0);
                                let mut glass = crate::glass::glass_of(g, e, l.style.text.color, vec![shape], 0.0, id.0);
                                self.looked(&mut glass, g, id, r.width.min(r.height));
                                glass.glow = self.glow_of(ctx, scroll, id, l, r, g);
                                dl.glass(glass);
                                kept.unmovable();
                            }
                        } else if !e.backdrop.is_none() && !l.style.text.hidden {
                            // the node names the backdrop: a GPU keeps its picture while nothing behind it changes
                            let filter = self.backdrop_filter(l, e, images);
                            if !filter.is_empty() {
                                dl.backdrop(r, crate::deco::radii(ps, &r), filter, Some(id.0));
                            }
                            kept.unmovable();
                        }
                        // a glass group: the glass of its children, as one
                        if let Some(merge) = e.glass_merge().filter(|_| !l.style.text.hidden) {
                            // (the children scroll with the node's content)
                            let s = if ps.clip { scroll.get(&id).map_or((0.0, 0.0), |s| if snapping { self.on_grid(*s) } else { *s }) } else { (0.0, 0.0) };
                            if let Some(glass) = self.glass_group(ctx, scroll, id, (off.0 + s.0, off.1 + s.1), merge) {
                                dl.glass(glass);
                                kept.unmovable();
                            }
                        }
                        // inset() and circle() are rounded clips
                        if let Some(rf_core::effects::ClipShape::Round { rect: [x0, y0, x1, y1], radius }) = shape {
                            dl.push_clip(Rect::new(r.x + x0, r.y + y0, x1 - x0, y1 - y0), radius);
                            leave |= POP_SHAPE;
                        }
                    }
                    // group opacity: with more than one child that is drawn,
                    // the children fade as one picture
                    let group = own_opacity < 1.0 && ctx.node(id).is_some_and(|n| n.children.iter().filter(|c| self.layout(**c).is_some_and(|c| !c.is_span && c.style.layout.display != L::Display::None && c.style.paint.opacity > 0.0)).nth(1).is_some());
                    // (a child its widget moves: the kept picture is moved)
                    // (`will-change` asks for a layer as a hint only: not
                    // where a 3D space is, which a layer would flatten)
                    let layer = |e: &rf_core::effects::NodeEffects| if self.spaces && e.only_hint() { false } else { crate::layers::effect_layer(e, shape.as_ref()) || (e.clip_path.is_some() && shape.is_none()) };
                    if group || moving || ps.effects.as_deref().is_some_and(layer) {
                        let at = (r.x, r.y);
                        let grid = snapping.then_some(self.pixel_scale);
                        // where the node's true corner is inside its pixel
                        let phase = (l.rect.x - off.0 - at.0, l.rect.y - off.1 - at.1);
                        let same_phase = |c: &crate::layers::Chunk| animating || ((c.phase.0 - phase.0).abs() < 1e-3 && (c.phase.1 - phase.1).abs() < 1e-3);
                        let changed = self.content_at.get(id.index().unwrap_or(usize::MAX)).copied().unwrap_or(u64::MAX).max(self.content_all);
                        // (where a sticky node inside is drawn follows boxes
                        // outside the layer and the scrolling: recorded every time)
                        let sticky_inside = || (!self.sticky.is_empty() && self.sticky.iter().any(|&s| is_under(ctx, s, id))) || (!self.attached.is_empty() && self.attached.iter().any(|&s| is_under(ctx, s, id)));
                        // the view around the layer, in its coordinates
                        // (a layer with a transform of its own keeps all of its
                        // subtree: a new transform then uses the picture again)
                        let base = if leave & POP_TRANSFORM != 0 { ALL } else { clip };
                        let outer = if base == ALL { ALL } else { [base[0] - at.0, base[1] - at.1, base[2] - at.0, base[3] - at.1] };
                        let holds = |c: &crate::layers::Chunk| c.view == ALL || (outer != ALL && c.view[0] <= outer[0] && c.view[1] <= outer[1] && c.view[2] >= outer[2] && c.view[3] >= outer[3]);
                        if let Some(chunk) = chunks.get_mut(&id).filter(|c| c.recorded >= changed && c.grid == grid && same_phase(c) && holds(c) && !sticky_inside()) {
                            // nothing inside changed: the kept picture, and the
                            // subtree is not visited
                            chunk.used = clock;
                            crate::layers::emit(&mut dl, id, chunk, at, ps, op, self.layer_filter(l, chunk.bounds, images));
                            kept.unmovable();
                            // (the layer's commands can be part of a kept piece)
                            if piece {
                                kept.open(id, start, above);
                                leave |= CLOSE_KEPT;
                            }
                            if leave & (POPS | CLOSE_KEPT) != 0 {
                                stack.push((id, op, off, leave, snapping, NodeId::NULL, quiet, ALL));
                            }
                            continue;
                        }
                        // record the subtree with this node's corner at 0,0
                        // (the recording is a list of its own; kept pieces of the
                        // nodes inside it are parts of that list)
                        // (what is far from the view is left out: a layer
                        // that fits in the view grown by its size holds all)
                        // (a node that clips draws inside its box)
                        let ink_at = if ps.clip { bounds_of(l.rect) } else { self.ink_of(ctx, &mut ink, id) };
                        let view = if outer == ALL {
                            ALL
                        } else {
                            let g = grow(outer, 1.0);
                            let i = [ink_at[0] - off.0 - at.0, ink_at[1] - off.1 - at.1, ink_at[2] - off.0 - at.0, ink_at[3] - off.1 - at.1];
                            if i[0] >= g[0] && i[1] >= g[1] && i[2] <= g[2] && i[3] <= g[3] { ALL } else { g }
                        };
                        layer_view = view;
                        open.push(OpenChunk { parent: std::mem::take(&mut dl), at, phase, opacity: op, view });
                        leave |= POP_LAYER;
                        kept.unmovable();
                        op = 1.0;
                        off = (off.0 + at.0, off.1 + at.1);
                        r = Rect::new(r.x - at.0, r.y - at.1, r.width, r.height);
                    }
                }
                // (a node that was a layer and is none now)
                if leave & POP_LAYER == 0 && !pass && !chunks.is_empty() {
                    chunks.remove(&id);
                }
                // the node's own picture: not when it is hidden (visibility)
                // or only passed on the way to a lifted node
                if !pass && !l.style.text.hidden {
                    // (a new `url()` picture on its way: the old backgrounds)
                    let ps = match self.held_decos.get(&id) {
                        Some(held) => &held.paint,
                        None => ps,
                    };
                    // nearly no node: shadows, background images, corners and
                    // sides that differ, an outline (deco.rs)
                    match ps.deco.as_deref() {
                        Some(d) => {
                            let content = Rect::new(l.content.x - off.0, l.content.y - off.1, l.content.width, l.content.height);
                            let text_mask = crate::deco::wants_text(d).then(|| self.text_mask(l, scroll, crate::textfield::TextAt { at: (l.content.x, l.content.y), off }, !snapping)).flatten();
                            // (`background-attachment`: the window and the scrolled content, only when a layer needs them)
                            let (mut viewport, mut scrolled) = (None, None);
                            if !d.attach.is_empty() {
                                let corner = open.iter().fold((0.0, 0.0), |c, o| (c.0 + o.at.0, c.1 + o.at.1));
                                viewport = Some(Rect::new(-corner.0, -corner.1, f32::from_bits(self.layout_key.1), f32::from_bits(self.layout_key.2)));
                                scrolled = Some((scroll.get(&id).copied().unwrap_or((0.0, 0.0)), l.content_size));
                            }
                            // glass: a deeper shadow for a larger glass
                            let glass = ps.effects.as_deref().and_then(|e| e.glass_on());
                            let shadow = glass.map_or([1.0, 1.0], |g| [crate::glass::depth(g, r.width.min(r.height)), self.glass_shadow(g, id) * g.presence]);
                            // (the colour next to a large glass spills onto its shadow)
                            let shadow_tint = glass.map_or(0, |g| self.glass_spill(g, id, r.width.min(r.height)));
                            let args = crate::deco::BoxArgs { rect: r, opacity: op, text_color: l.style.text.color, images, scale: if snapping { self.pixel_scale } else { 0.0 }, content, text_mask, viewport, scrolled, pixel_scale: self.pixel_scale, shadow, shadow_tint };
                            if crate::deco::is_styled(d) {
                                crate::deco::paint(&mut dl, ps, d, &args);
                            } else {
                                // only shadows or an outline: the plain box between them
                                crate::deco::outer_shadows(&mut dl, ps, d, &args);
                                plain_box(&mut dl, ps, r, op);
                                crate::deco::inset_shadows(&mut dl, ps, d, &args);
                                crate::deco::paint_outline(&mut dl, ps, d, &args);
                            }
                        }
                        None => plain_box(&mut dl, ps, r, op),
                    }
                    if let Some(rule) = &l.style.column_rule {
                        self.column_rules(&mut dl, ctx, id, l, off, with_opacity(rule.color, op), rule.width, rule.line);
                    }
                    // text, and the selection, composition and caret of the edited field
                    // (an HTML element of a web page cuts its own text by its
                    // `overflow`, as the content of any box: a `<p>` or a block
                    // span with `overflow: hidden`. Only lines that run out of
                    // the content box are cut: a text that fits keeps the ink
                    // of its glyphs at its edges, and one line higher than its
                    // box is not cut either. The text nodes of widgets keep
                    // their text as before: their own parts cut it)
                    let runs_out = l.text.as_ref().filter(|_| !l.is_span && l.style.paint.clip | (l.style.scroll.axes != 0)).is_some_and(|t| {
                        let (w, h) = if l.style.text.vertical() { (t.height, t.width) } else { (t.width, t.height) };
                        w > l.content.width + 0.5 || (t.lines.len() > 1 && h > l.content.height + 0.5)
                    }) && ctx.node(id).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).is_some_and(|n| crate::html::is_element(&n) && &*n != "text");
                    let own_clip = match runs_out && l.style.paint.clip {
                        true => {
                            let (clip, radii) = crate::deco::child_clip(ps, &r);
                            Some(dl.push_clip_radii(clip, &radii))
                        }
                        false => axis_clip(l, &r).filter(|_| runs_out).map(|c| {
                            dl.push_clip(c, 0.0);
                            false
                        }),
                    };
                    if l.text.is_some() && l.style.text.vertical() {
                        // vertical text: its horizontal lines, turned into the box
                        let c = l.content;
                        dl.push_transform(text_turn(Rect::new(c.x - off.0, c.y - off.1, c.width, c.height), &l.style.text), false);
                        crate::textfield::paint_text(self, &mut dl, l, None, scroll, crate::textfield::TextAt { at: (0.0, 0.0), off: (0.0, 0.0) }, op, true);
                        dl.pop_transform();
                    } else {
                        crate::textfield::paint_text(self, &mut dl, l, edit.filter(|e| e.node == id), scroll, crate::textfield::TextAt { at: (l.content.x, l.content.y), off }, op, !snapping);
                    }
                    if let Some(layered) = own_clip {
                        dl.pop_clip_radii(layered);
                    }
                    // a canvas: the app's drawing, in its content box
                    if !drawings.is_empty()
                        && let Some(Value::String(name)) = ctx.get_set(id, atoms::SRC)
                        && let Some(d) = drawings.get(name.as_ref() as &str)
                        && is_kind(ctx, id, ctx.registry().find(atoms::CANVAS))
                    {
                        let c = l.content;
                        d.draw(&mut dl, Rect::new(c.x - off.0, c.y - off.1, c.width, c.height), op);
                        kept.shows_outside(id);
                    }
                    // a native widget (native.rs): its own drawing, cached per node
                    if let Some(n) = &native {
                        n.paint(&mut dl, crate::native::PaintArgs { ctx, layout: l, rect: r, off, opacity: op, scale: self.pixel_scale, cache: &self.text_cache, vars: self.vars_of(id), sheet: self.sheet_of(id), images: images.pixels, frame: self });
                    }
                    // a part of a view transition: a picture of a node
                    if !self.vt.pictures.is_empty()
                        && let Some(p) = self.vt.pictures.get(&id)
                    {
                        // (an old picture under the new one of its pair: their opacities add up)
                        let op = match p.pair.and_then(|n| self.layout(n)) {
                            Some(new) => op / own_opacity.max(1e-6) * crate::view_transition::old_opacity(own_opacity, new.style.paint.opacity),
                            None => op,
                        };
                        crate::view_transition::draw(&mut dl, p, r, op);
                        kept.unmovable();
                        kept.shows_outside(id);
                    }
                    // (a content box with no area shows no picture: not even
                    // one that `object-fit: cover` makes larger than it, in
                    // no renderer and no frame; gap 607)
                    if let Some(img) = l.image().filter(|_| l.content.width > 0.0 && l.content.height > 0.0) {
                        let c = l.content;
                        let content = Rect::new(c.x - off.0, c.y - off.1, c.width, c.height);
                        // `border-radius` rounds the picture too, with no overflow: the
                        // curves of the content box (the corners less border and padding)
                        let corners = crate::deco::radii(ps, &r).clamped(r.width, r.height);
                        let round = corners.0.iter().any(|c| c[0] > 0.0 && c[1] > 0.0);
                        let layered = round && {
                            let lr = l.rect;
                            let edges = [c.y - lr.y, lr.x + lr.width - c.x - c.width, lr.y + lr.height - c.y - c.height, c.x - lr.x];
                            dl.push_clip_radii(content, &corners.inset(edges.map(|e| e.max(0.0))))
                        };
                        match img {
                            Graphic::Vector(v) => {
                                // `var()` in the SVG reads the node's custom properties
                                let vars = self.vars_of(id);
                                let var = |name: &str| vars.and_then(|v| v.get(name)).map(|s| s.to_string());
                                let env = rf_render::svg::DrawEnv { current_color: l.style.text.color, opacity: op, var: &var };
                                if is_kind(ctx, id, ctx.registry().find(atoms::IMAGE)) {
                                    // an SVG as a picture (`<img src="x.svg">`): sized and placed
                                    // like pixels (object-fit, object-position), and nothing of
                                    // it shows outside its own viewport or the box
                                    let place = ps.object.as_deref();
                                    let fit = crate::vectors::object_fit(ctx, id, place);
                                    let r = fit_rect(content, v.width, v.height, fit, place.unwrap_or(&style::ObjectPlace::DEFAULT));
                                    let (x0, y0) = (r.x.max(content.x), r.y.max(content.y));
                                    let (x1, y1) = ((r.x + r.width).min(content.x + content.width), (r.y + r.height).min(content.y + content.height));
                                    dl.push_clip(Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)), 0.0);
                                    v.draw_styled(&mut dl, r, &env, l.style.text.svg_paint());
                                    dl.pop_clip();
                                } else {
                                    v.draw_styled(&mut dl, content, &env, l.style.text.svg_paint());
                                }
                            }
                            Graphic::Pixels(p) => {
                                // the newest pixels (an image can change without a new layout),
                                // of the same picture: a node that keeps its old picture while
                                // its new `src` loads or decodes shows the old one, not what
                                // the new name has meanwhile (a preview, a clear pixel)
                                kept.shows_outside(id);
                                let p = ctx.get_set(id, atoms::SRC).and_then(Value::as_str).and_then(|s| images.get(s)).filter(|n| n.id() == p.id()).unwrap_or(p);
                                // CSS `object-fit` and `object-position`, else the `fit` attribute
                                let place = ps.object.as_deref();
                                let fit = crate::vectors::object_fit(ctx, id, place);
                                let (nw, nh) = p.natural_size();
                                let r = fit_rect(content, nw as f32, nh as f32, fit, place.unwrap_or(&style::ObjectPlace::DEFAULT));
                                let cut = r.x < content.x - 0.01 || r.y < content.y - 0.01 || r.x + r.width > content.x + content.width + 0.01 || r.y + r.height > content.y + content.height + 0.01;
                                if cut {
                                    dl.push_clip(content, 0.0);
                                }
                                // app pixels and render targets take the node's opacity too
                                let sampling = if l.style.text.bits & style::TextStyle::PIXELATED != 0 { rf_render::Sampling::Nearest } else { rf_render::Sampling::Smooth };
                                dl.image_keyed(snapped(r), p.clone(), op, sampling, id.0);
                                if cut {
                                    dl.pop_clip();
                                }
                            }
                        }
                        if round {
                            dl.pop_clip_radii(layered);
                        }
                    }
                }
                let mut child_off = off;
                // (on the way to a node whose containing block is above this
                // node, this node neither clips nor scrolls it: gap 560)
                let clips = !pass || self.clips_toward(target, id);
                // a clip along one axis, or one with a margin (`overflow-clip-margin`)
                if clips && !ps.clip && let Some(c) = axis_clip(l, &r) {
                    dl.push_clip(c, 0.0);
                    leave |= POP_CLIP;
                }
                if ps.clip && clips {
                    // (the viewport's clip is the window: it clips, and
                    // draws its scroll bar, only when it can scroll)
                    let scrolls = scroll_range(l.content_size.0, l.rect.width) > 0.0 || scroll_range(l.content_size.1, l.rect.height) > 0.0;
                    if self.viewport != Some(id) || scrolls {
                        // (corners that differ: a layer with the shape as its mask)
                        let (clip, radii) = crate::deco::child_clip(ps, &r);
                        let layered = dl.push_clip_radii(clip, &radii);
                        leave |= POP_CLIP;
                        // a scroll container with round corners: a plain clip
                        // inside, which becomes a layer when the content
                        // overlaps in a corner (`ROUND_SCROLL`)
                        if scrolls && !layered && radii.0.iter().any(|c| c[0] > 0.0 && c[1] > 0.0) {
                            round_scrolls.push(dl.cmds.len());
                            dl.push_clip(clip, 0.0);
                            leave |= ROUND_SCROLL;
                        }
                    }
                    if let Some(s) = scroll.get(&id) {
                        // (painted on the device pixel grid, as browsers do:
                        // a fling between pixels then moves every box by
                        // whole pixels, and kept pieces and layers hold)
                        let (sx, sy) = if snapping { self.on_grid(*s) } else { *s };
                        child_off = (off.0 + sx, off.1 + sy);
                    }
                }
                if piece {
                    // nothing comes after its own commands: the piece ends here
                    if leave == 0 && ctx.node(id).is_none_or(|n| n.children.is_empty()) && !(layered && self.layers.contains_key(&id)) {
                        kept.leaf(&mut dl, id, start, above);
                        continue;
                    }
                    kept.open(id, start, above);
                    leave |= CLOSE_KEPT;
                }
                if leave & (POPS | CLOSE_KEPT) != 0 {
                    stack.push((id, op, off, leave, snapping, NodeId::NULL, quiet, ALL));
                }
                // the clip of the children: below a transform the clip
                // around the node seen from inside it (the box around the
                // turned clip; below a 3D one the box around the part of
                // the node's plane that shows in the clip, `clip_in_plane`;
                // below one that moves a box that stays for some frames,
                // `steady_clip`). A layer's picture is kept while the clips above
                // it move, so it holds the part of its subtree near the view
                // (`Chunk::view`; all of it when that fits), and the layer
                // node's own clip moves with it (`r` is at its corner now):
                // what is outside that box is never seen, and is not
                // recorded (as without the layer: a node asleep out there
                // must not be drawn with old values when its parent becomes
                // a layer).
                let clip = if self.no_cull {
                    ALL
                } else if leave & POP_LAYER != 0 {
                    if ps.clip { intersection(bounds_of(r), layer_view) } else { layer_view }
                } else if leave & POP_TRANSFORM != 0 {
                    if ps.clip && turned_clip != ALL { intersection(turned_clip, bounds_of(r)) } else { turned_clip }
                } else if ps.clip && clips {
                    intersection(clip, bounds_of(r))
                } else {
                    clip
                };
                // what is below a scroll container that scrolled moves (a
                // run of its children may move as a whole: see below)
                let above_quiet = quiet;
                let quiet = if ps.clip && kept.scrolled(id) { quiet.max(QUIET_SCROLL) } else { quiet };
                // a lifted node below `id`: straight to it when it is a
                // child, else through the nodes between
                let toward = |to: NodeId| {
                    let next = child_toward(ctx, id, to);
                    if next == to { (to, op, child_off, LIFTED, snapping, NodeId::NULL, quiet, clip) } else { (next, op, child_off, PASS, snapping, to, quiet, clip) }
                };
                if pass {
                    stack.push(toward(target));
                    continue;
                }
                let Some(n) = ctx.node(id) else { continue };
                let layer = if layered { self.layers.get(&id) } else { None };
                // (a node at a fixed place does not scroll with the rest)
                if layer.is_some_and(|l| l.fixed > 0) {
                    kept.unmovable();
                }
                // (the stack gives back the last entry first)
                let lifted = |e: &Lifted| if e.fixed { (e.node, e.opacity * op, origin, LIFTED, true, NodeId::NULL, quiet, ALL) } else { toward(e.node) };
                // The layers are the ones of the last update. A list made
                // after a node moved, before the update, leaves out a lifted
                // node that is not below the layer's node any more (or, for
                // a fixed one, that is above it now): else the walk could go
                // from the layer to the node and back to the layer for ever.
                // (with the tree of the last update every entry holds)
                let tree = ctx.tree();
                let holds = |e: &&Lifted| lift_fresh || if e.fixed { !tree.is_ancestor(e.node, id) } else { e.node != id && tree.is_ancestor(id, e.node) };
                // (a lifted node that draws only outside the clip of the
                // nodes between: not entered, see `lifted_far`; nor a
                // chunk of them, see `chunk_far`)
                let mut between: Between = (FastMap::default(), Vec::new());
                let mut far_chunks: Vec<bool> = Vec::new();
                if let Some(layer) = layer {
                    if clip != ALL && lift_fresh {
                        far_chunks.extend(layer.chunks.iter().map(|c| self.chunk_far(ctx, scroll, id, child_off, clip, c, &mut between, &mut ink, &unsettled)));
                    }
                    for (k, c) in layer.chunks.iter().enumerate().rev() {
                        if far_chunks.get(k) == Some(&true) {
                            continue;
                        }
                        stack.extend(c.entries.iter().rev().filter(|e| e.z >= 0).filter(holds).filter(|e| e.fixed || clip == ALL || !self.lifted_far(ctx, scroll, id, child_off, clip, e.node, &mut between, &mut ink)).map(lifted));
                    }
                }
                // the order of the children: the one their widget asked for,
                // in a 3D space from back to front, else the tree's
                let ordered = self.paint_order(ctx, scroll, id, l, child_off, spaces.last().filter(|s| s.0 == id).map(|s| &s.1));
                if let Some(parts) = ordered.as_ref().and_then(|o| o.parts()) {
                    // Children that cross in 3D: each child is recorded
                    // once, and the entry below puts the parts in order.
                    let children = ordered.as_ref().map_or(&[][..], |o| &o.order[..]);
                    parted.push(Parted { children: children.to_vec(), starts: Vec::with_capacity(children.len()), parts: parts.map(|(child, cut)| (child, cut.map(|c| Box::new(*c)))).collect() });
                    stack.push((id, op, child_off, CLOSE_PARTS, snapping, NodeId::NULL, quiet, ALL));
                }
                // A child that draws only outside the clip is not put on
                // the stack: the test of the loop's start, made here, so
                // that a long list costs little for the rows out of view.
                // (Not for children drawn in parts: each one notes where
                // its commands start when it is taken from the stack.)
                let cull = clip != ALL && !ordered.as_ref().is_some_and(|o| o.parts().is_some());
                let kids = ordered.as_ref().map_or(&n.children[..], |o| &o.order[..]);
                // Many children in tree order (a long list): the test is
                // made for a group of them at a time (`InkGroups`). Not
                // when a child must be visited whatever it draws.
                let groups = (cull && ordered.is_none() && kids.len() >= GROUPED).then(|| {
                    let (kept, mut place) = {
                        let mut i = self.ink.borrow_mut();
                        (i.groups.remove(&id), std::mem::take(&mut i.place))
                    };
                    let groups = self.ink_groups(ctx, &mut ink, &mut place, kept, kids);
                    self.ink.borrow_mut().place = place;
                    groups
                });
                // Many children in tree order: in runs, each of which may be
                // a kept piece (kept.rs). Not where nothing is kept, nor on
                // the way to a lifted node.
                // (below a scroll container that scrolled, a run is used
                // again only when runs may move: else every run moves)
                let runs = !(if kept.moves() { above_quiet == QUIET_MOVED } else { quiet != 0 }) && kept.runs() && ordered.is_none() && kids.len() >= crate::kept::RUN_MIN && !(layered && self.lift_path.contains(&id));
                let run_len = if runs { crate::kept::RUN } else { GROUP };
                let run_above = crate::kept::Above { opacity: op, off: child_off, snapping, clip };
                for (k, chunk) in kids.chunks(GROUP).enumerate().rev() {
                    if groups.as_ref().is_some_and(|g| outside(g.bounds[k].unwrap_or(ALL), child_off, clip)) {
                        continue;
                    }
                    for run in chunk.chunks(run_len).rev() {
                        let mut run_quiet = quiet;
                        // (every child of the run all in view: a kept run
                        // recorded so can be moved by whole pixels, as in a
                        // list that scrolls; asked only for a run that moved.
                        // A child only partly in view may have parts left
                        // out of the list for the clip.)
                        let whole = |ink: &mut Vec<(u32, Bounds)>| match cull {
                            true => run.iter().fold([true; 2], |w, &c| {
                                let i = inside(self.ink_of(ctx, ink, c), child_off, clip);
                                [w[0] && i[0], w[1] && i[1]]
                            }),
                            false => [true; 2],
                        };
                        let marks = runs
                            && match kept.reuse_run(id, run, run_above, || whole(&mut ink), self.pixel_scale) {
                                crate::kept::Reuse::Piece(piece) => {
                                    kept.hold(piece);
                                    stack.push((run[0], op, child_off, RUN_PIECE, snapping, NodeId::NULL, quiet, clip));
                                    continue;
                                }
                                // (it moves, with everything in it)
                                crate::kept::Reuse::Moved => {
                                    run_quiet = QUIET_MOVED;
                                    false
                                }
                                crate::kept::Reuse::Record => true,
                            };
                        let below = stack.len();
                        if marks {
                            stack.push((run[0], op, child_off, RUN_CLOSE, snapping, NodeId::NULL, quiet, clip));
                        }
                        for &c in run.iter().rev() {
                            if cull && outside(self.ink_of(ctx, &mut ink, c), child_off, clip) {
                                continue;
                            }
                            stack.push((c, op, child_off, 0, snapping, NodeId::NULL, run_quiet, clip));
                        }
                        if marks {
                            if stack.len() == below + 1 {
                                // nothing of it in view
                                stack.pop();
                            } else {
                                // (whether every child is drawn and in the clip)
                                let w = if stack.len() == below + 1 + run.len() { whole(&mut ink) } else { [false; 2] };
                                let open = RUN_OPEN | if w[0] { RUN_WHOLE_X } else { 0 } | if w[1] { RUN_WHOLE_Y } else { 0 };
                                stack.push((run[0], op, child_off, open, snapping, run[run.len() - 1], quiet, clip));
                            }
                        }
                    }
                }
                if let Some(groups) = groups {
                    self.ink.borrow_mut().groups.insert(id, groups);
                }
                if let Some(layer) = layer {
                    for (k, c) in layer.chunks.iter().enumerate().rev() {
                        if far_chunks.get(k) == Some(&true) {
                            continue;
                        }
                        stack.extend(c.entries.iter().rev().filter(|e| e.z < 0).filter(holds).filter(|e| e.fixed || clip == ALL || !self.lifted_far(ctx, scroll, id, child_off, clip, e.node, &mut between, &mut ink)).map(lifted));
                    }
                }
            }
            self.walk = stack;
        }
        self.ink.get_mut().at = ink;
        if self.ghost.is_some() {
            self.draw_ghost(&mut dl);
        }
        for overlay in [&self.debug, &self.highlight] {
            if let Some((node, look, font_set, fonts)) = overlay.as_ref().and_then(|d| Some((d.node?, d.look, d.font_set?, d.fonts.clone()?))) {
                let label = overlay.as_ref().and_then(|d| d.label.as_deref());
                self.debug_outline(&mut dl, ctx, node, look, label, font_set, &fonts, scroll);
            }
        }
        for &node in &self.highlight_nodes {
            self.node_outline(&mut dl, ctx, node, scroll, 0x3367_C23A, 0xFF67_C23A);
        }
        // Forget the pictures of nodes that are layers no more. (A layer
        // inside a kept piece that was used again was not visited: its
        // picture is still shown, and holds while its node is there.)
        if !chunks.is_empty() {
            chunks.retain(|id, c| c.used == clock || (keep && ctx.node(*id).is_some()));
        }
        // (the same for the clips below the transforms that move)
        let views = self.turn_views.get_mut();
        if !views.is_empty() {
            views.retain(|id, v| v.1 == clock || (keep && clock - v.1 < 600 && ctx.node(*id).is_some()));
        }
        self.chunks = chunks;
        self.chunk_versions = versions;
        if !self.marks.is_empty() {
            self.draw_marks(&mut dl, ctx.root());
        }
        self.stats.commands = dl.len() + kept.nested();
        (self.stats.painted, self.stats.reused) = (painted, reused);
        self.kept = kept;
        self.stats.display_list_micros = t0.elapsed().as_micros();
        let sum = &mut self.work.sum;
        (sum.commands, sum.painted, sum.reused, sum.display_list_micros) = (self.stats.commands, self.stats.painted, self.stats.reused, self.stats.display_list_micros);
        self.display_list = dl;
        &self.display_list
    }

    /// The list the last `display_list` made.
    pub(crate) fn last_list(&self) -> &DisplayList {
        &self.display_list
    }

    /// The lines between the columns of a box with columns (`column-rule`):
    /// one in the middle of each gap that has a column with content on
    /// both sides, as tall as the row of columns. Where the columns are is
    /// read from the places of the children.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn column_rules(&self, dl: &mut DisplayList, ctx: &Context, id: NodeId, l: &NodeLayout, off: (f32, f32), color: u32, width: f32, line: rf_core::deco::Line) {
        let s = &l.style.layout;
        let gap = s.gap.width;
        let (_, col_w) = s.columns.resolve(l.content.width, gap);
        let step = col_w + gap;
        if step <= 0.0 || color >> 24 == 0 {
            return;
        }
        // one row of columns: (top, bottom, the last column with content,
        // the number of pieces in the row). Each column holds at least one
        // piece (a child, or a part of a broken leaf), so a row has no more
        // columns than pieces. The x position alone is no bound: a child
        // with a large margin is far to the side of its column.
        let local = self.local.borrow();
        let mut row: Option<(f32, f32, usize, usize)> = None;
        let mut flush = |row: &mut Option<(f32, f32, usize, usize)>| {
            let Some((top, bottom, last, pieces)) = row.take() else { return };
            for k in 1..=last.min(pieces - 1) {
                // the middle of the gap before column k (from the right with rtl)
                let middle = k as f32 * step - gap * 0.5;
                let x = if s.rtl { l.content.x + l.content.width - middle } else { l.content.x + middle };
                column_rule(dl, x - width * 0.5 - off.0, top - off.1, width, bottom - top, color, line);
            }
        };
        for &c in ctx.node(id).map_or(&[][..], |n| &n.children) {
            let Some(cl) = self.layout(c) else { continue };
            let cs = &cl.style.layout;
            if cs.display == L::Display::None || cs.position.out_of_flow() {
                continue;
            }
            if cs.column_span {
                flush(&mut row);
                continue;
            }
            let from_start = if s.rtl { l.content.x + l.content.width - (cl.rect.x + cl.rect.width) } else { cl.rect.x - l.content.x };
            let column = ((from_start + 0.5) / step).floor().max(0.0) as usize;
            let (top, bottom) = (cl.rect.y, cl.rect.y + cl.rect.height);
            let pieces = 1 + local.frags.get(&c).map_or(0, |f| f.len());
            row = Some(match row {
                Some((t, b, last, n)) => (t.min(top), b.max(bottom), last.max(column), n + pieces),
                None => (top, bottom, column, pieces),
            });
        }
        flush(&mut row);
    }

    /// Draw the scroll bars of a scroll container (on top of its content).
    fn scrollbar(&self, dl: &mut DisplayList, id: NodeId, off: (f32, f32), scroll: &HashMap<NodeId, (f32, f32)>) {
        let Some(l) = self.layout(id) else { return };
        let pos = scroll.get(&id).copied().unwrap_or((0.0, 0.0));
        for g in self.bars(l, pos).into_iter().flatten() {
            let state = self.bar.filter(|b| b.node == id && b.axis == g.axis).map_or(Scrollbar::default(), |b| b.bar);
            for (r, radius, color) in state.paint(&g, &l.bar()).rects() {
                dl.rect(Rect::new(l.rect.x - off.0 + r.x, l.rect.y - off.1 + r.y, r.width, r.height), radius, Fill::Solid(color));
            }
        }
    }

    /// The scroll bars of a scroll container, vertical then horizontal,
    /// in the coordinates of its border box (0, 0 is its top left corner).
    /// `pos`: its scroll offset. None for a bar that does not show (no
    /// overflow that way, `--rf-scrollbar-size: 0`, not a scroll container).
    pub(crate) fn bars(&self, l: &NodeLayout, pos: (f32, f32)) -> [Option<BarGeom>; 2] {
        let t = l.bar().strip();
        if l.style.layout.overflow != L::Overflow::Scroll || t <= 0.0 {
            return [None, None];
        }
        let (mx, my) = (scroll_range(l.content_size.0, l.rect.width), scroll_range(l.content_size.1, l.rect.height));
        let (w, h, rtl) = (l.rect.width, l.rect.height, l.style.text.rtl);
        let (has_v, has_h) = (my > 0.5, mx > 0.5);
        // with both bars, each stops at the corner where the other one runs
        let corner = |other: bool| if other { t } else { 0.0 };
        // at the end of the lines: the left edge in a right-to-left node
        let v = has_v.then(|| BarGeom::new(Axis::Vertical, Rect::new(if rtl { 0.0 } else { w - t }, 0.0, t, h - corner(has_h)), rtl, h as f64, my as f64, pos.1 as f64)).flatten();
        let hx = if rtl { corner(has_v) } else { 0.0 };
        let hb = has_h.then(|| BarGeom::new(Axis::Horizontal, Rect::new(hx, h - t, w - corner(has_v), t), false, w as f64, mx as f64, pos.0 as f64)).flatten();
        [v, hb]
    }

    /// The scroll bar of a scroll container at (x, y), a point in the
    /// coordinates of its border box (only the place counts, not the
    /// scroll offset).
    pub(crate) fn bar_at(&self, l: &NodeLayout, x: f32, y: f32) -> Option<Axis> {
        // (cheap: most nodes are not scroll containers)
        if l.style.layout.overflow != L::Overflow::Scroll {
            return None;
        }
        self.bars(l, (0.0, 0.0)).into_iter().flatten().find(|g| g.contains(x, y)).map(|g| g.axis)
    }

    /// The topmost node under (x, y) that takes pointer input.
    pub fn hit_test(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, x: f32, y: f32) -> Option<NodeId> {
        let root = ctx.root()?;
        self.hit_dead.borrow_mut().next();
        self.hit(ctx, scroll, root, x, y, (0.0, 0.0), false, Visit::Tree, None)
    }

    /// The topmost node under (x, y), also one that takes no pointer input
    /// (`pointer-events: none`, disabled, inert): what an inspector picks.
    pub(crate) fn pick(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, x: f32, y: f32) -> Option<NodeId> {
        let root = ctx.root()?;
        self.hit_dead.borrow_mut().next();
        self.hit(ctx, scroll, root, x, y, (0.0, 0.0), true, Visit::Tree, None)
    }

    /// The `cursor` of the disabled node under (x, y), when it has one of
    /// its own (see `POINTER_DISABLED_CURSOR`). A disabled node takes no
    /// pointer input, so the usual lookup (the hovered node) does not see it.
    pub(crate) fn disabled_cursor_at(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, x: f32, y: f32) -> Option<Atom> {
        if !self.disabled_cursors {
            return None;
        }
        // up to the disabled node itself: the parts below it may have other cursors
        let marked = |n: NodeId| self.layout(n).is_some_and(|l| l.pointer & POINTER_DISABLED_CURSOR != 0);
        let mut node = self.pick(ctx, scroll, x, y).filter(|&n| marked(n))?;
        while let Some(p) = ctx.node(node).and_then(|n| n.parent).filter(|&p| marked(p)) {
            node = p;
        }
        Some(self.layout(node)?.cursor)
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
        // (a box that does not clip the node does not scroll it: gap 560)
        let skips = self.clip_skips(ctx, node);
        for &id in chain.iter().rev() {
            let Some(l) = self.layout(id) else { continue };
            // a fixed node is drawn from the window's corner, whatever is above it
            if !self.fixed.is_empty() && self.fixed.contains(&id) {
                (off, turns) = ((0.0, 0.0), rf_render::IDENTITY);
            }
            if !self.sticky.is_empty() && self.sticky.contains(&id) {
                off = self.sticky_off(ctx, scroll, id, l, off);
            }
            // a layout glide: drawn this far from its place (as `display_list`)
            if !self.glides.is_empty() && let Some(g) = self.glides.offset(id) {
                off = (off.0 - g.0, off.1 - g.1);
            }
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
                && !skips.contains(&id)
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
        let (bx, by) = self.point_in_box(ctx, scroll, node, x, y);
        self.layout(node).map_or((x, y), |l| (bx + l.rect.x - l.content.x, by + l.rect.y - l.content.y))
    }

    /// `point_in`, from the top left corner of the border box.
    pub(crate) fn point_in_box(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, x: f32, y: f32) -> (f32, f32) {
        let Some(l) = self.layout(node) else { return (x, y) };
        // (a node squashed to nothing cannot be hit: any answer will do)
        let (x, y) = self.point_to_node(ctx, scroll, node, x, y).unwrap_or((x, y));
        (x - l.rect.x, y - l.rect.y)
    }

    /// The names of the images that `image` nodes show on screen (inside
    /// the `viewport`, after scrolling) without `playing="false"`. Animated
    /// images not in this set wait.
    pub(crate) fn playing_images(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, viewport: (f32, f32)) -> HashSet<String> {
        let mut out = HashSet::new();
        // (the nodes that show pixels, not every node of the page)
        for l in self.image_nodes.iter().filter_map(|&n| self.layout(n)) {
            if !matches!(l.image(), Some(Graphic::Pixels(_))) || ctx.get(l.id, atoms::PLAYING) == Ok(Value::Bool(false)) {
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

    /// For the display list: is all that the lifted node `target` draws
    /// outside the clip, when it is drawn from the layer of `from`? `off`
    /// and `clip` are those of the children of `from`; the nodes between
    /// add their scroll offsets and clips, as the walk toward `target`
    /// does (`between` keeps them per parent of a target, for the other
    /// targets of the layer). False when that is not known: a node
    /// between is drawn elsewhere than its layout place, or fades. So a
    /// feed of cards with a positioned badge each costs the cards in view,
    /// not a walk toward every badge.
    #[allow(clippy::too_many_arguments)]
    fn lifted_far(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, from: NodeId, off: (f32, f32), clip: Bounds, target: NodeId, between: &mut Between, ink: &mut Vec<(u32, Bounds)>) -> bool {
        let Some(parent) = ctx.node(target).and_then(|n| n.parent) else { return false };
        self.far_tests.set(self.far_tests.get() + 1);
        // (a node that boxes between do not clip, gap 560: their clips and
        // scroll offsets are left out, as the walk toward it does)
        let skips = if self.lift_skips.is_empty() { None } else { self.lift_skips.get(&target) };
        let at = match skips {
            None => self.between_at(ctx, scroll, from, off, clip, parent, between),
            Some(skips) => self.between_skipping(ctx, scroll, from, off, clip, parent, skips, between),
        };
        let Some((off, clip)) = at else { return false };
        outside(self.ink_of(ctx, ink, target), off, clip)
    }

    /// `between_at` for the parent of a lifted node that the boxes of
    /// `skips` do not clip nor scroll (gap 560; the last is the one at
    /// the top). The way down to the box above the last is the one the
    /// other nodes of the layer share; below it each node of the way is
    /// worked out for this node alone.
    #[allow(clippy::too_many_arguments)]
    fn between_skipping(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, from: NodeId, off: (f32, f32), clip: Bounds, parent: NodeId, skips: &[NodeId], between: &mut Between) -> Option<((f32, f32), Bounds)> {
        let top = *skips.last()?;
        let above = ctx.node(top)?.parent?;
        // the nodes from `parent` up to `top` (none of them is `from`)
        let mut way: Vec<NodeId> = Vec::new();
        let mut cur = parent;
        loop {
            if cur == from {
                return None;
            }
            way.push(cur);
            if cur == top {
                break;
            }
            cur = ctx.node(cur)?.parent?;
        }
        let mut at = self.between_at(ctx, scroll, from, off, clip, above, between)?;
        for &p in way.iter().rev() {
            at = self.between_step(ctx, scroll, p, at, !skips.contains(&p))?;
        }
        Some(at)
    }

    /// The scroll offset and the clip of the children of `node`, drawn
    /// from the layer of `from` (`off` and `clip`: those of the children
    /// of `from`): the nodes from `from` down to `node` add their scroll
    /// offsets and clips. None when that is not known (see `lifted_far`).
    /// `between` keeps what each node gives, for the other nodes of the layer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn between_at(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, from: NodeId, off: (f32, f32), clip: Bounds, node: NodeId, between: &mut Between) -> Option<((f32, f32), Bounds)> {
        // (each node between is worked out once per layer: the cards of a
        // feed share all but their own)
        let (between, path) = (&mut between.0, &mut between.1);
        path.clear();
        let mut cur = node;
        let mut at = loop {
            if cur == from {
                break Some((off, clip));
            }
            if let Some(&known) = between.get(&cur) {
                break known;
            }
            path.push(cur);
            cur = ctx.node(cur).and_then(|n| n.parent)?;
        };
        for &p in path.iter().rev() {
            at = at.and_then(|at| self.between_step(ctx, scroll, p, at, true));
            between.insert(p, at);
        }
        at
    }

    /// One node of the way of `between_at`: the scroll offset and the clip
    /// of the children of `p`, from those of `p`. `clips`: false for a box
    /// that neither clips nor scrolls the node walked to (gap 560).
    fn between_step(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, p: NodeId, (mut off, mut clip): ((f32, f32), Bounds), clips: bool) -> Option<((f32, f32), Bounds)> {
        let pl = self.layout(p)?;
        // (a span between is passed on the way: it neither moves nor clips
        // what is drawn from a layer above it, as the walks toward a
        // lifted node do)
        if pl.is_span {
            return Some((off, clip));
        }
        let ps = &pl.style.paint;
        // (a lifted node between is drawn at its layout place: it
        // moves nothing)
        if pl.transform_animating || pl.layout_animating || ps.opacity < 1.0 || ps.effects.is_some() || pl.placing().is_some() || pl.child_space().is_some() || self.fixed.contains(&p) || self.sticky.contains(&p) || self.glides.offset(p).is_some() || (!self.poses.is_empty() && self.poses.contains_key(&p)) {
            return None;
        }
        // a transform between: the clip seen from inside it
        if ps.transform.is_some() {
            match self.placement(ctx, scroll, p, pl, off)? {
                Placement::Offset(moved) => off = moved,
                Placement::Matrix(m) => {
                    let inv = rf_render::invert(&m)?;
                    if clip != ALL {
                        clip = bounds_of(rf_render::map_rect(&inv, &Rect::new(clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1])));
                    }
                }
                Placement::Space { .. } => return None,
            }
        }
        if !ps.clip || !clips {
            return Some((off, clip));
        }
        let r = pl.rect;
        let clip = intersection(clip, [r.x - off.0, r.y - off.1, r.x + r.width - off.0, r.y + r.height - off.1]);
        let off = scroll.get(&p).map_or(off, |s| (off.0 + s.0, off.1 + s.1));
        Some((off, clip))
    }

    /// For the image cache (image_cache.rs): the `image` nodes that are on
    /// screen or near it, found by a walk down the tree that does not go
    /// into a subtree whose ink (`ink_of`) is all far from the view. A
    /// box that clips (a scroll container, a card with `overflow:
    /// hidden`) and the window count as near up to `prefetch` times their
    /// own size around them. `f(node, content box on screen, seen)` for
    /// each node the walk meets. A 2D transform, a fixed and a sticky box
    /// are followed: the walk goes on from where they are drawn. So is a
    /// 3D transform: the near area and the view are the boxes around the
    /// parts of the node's plane that show in them (`clip_in_plane`). The
    /// nodes below a box that moves on its own (a motion, a glide, a
    /// widget that places it), a plane that passes the eye in the view
    /// and a lifted box that a box above does not clip (gap 560) go to
    /// `slow`: `image_boxes` places them one by one. A frame costs the nodes near the view, not the
    /// length of the page, nor what is in a fixed or sticky box or below
    /// a positioned one. False when that is not known (the tree changed
    /// since the update): then nothing was called.
    pub(crate) fn near_images(&mut self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, window: (f32, f32), prefetch: f32, slow: &mut Vec<NodeId>, mut f: impl FnMut(NodeId, Rect, ImageSeen)) -> bool {
        let Some(root) = self.root else { return false };
        if !self.tree_fresh(ctx) {
            return false;
        }
        self.ink_sync(ctx);
        let mut ink = std::mem::take(&mut self.ink.get_mut().at);
        let win: Bounds = [0.0, 0.0, window.0, window.1];
        // (node, scroll offset above, the near area, the view, the view
        // is not empty, the transforms above: the area and the view are
        // seen from inside them, as boxes around the turned ones; the 3D
        // space of the node above)
        const NO_SPACE: u32 = u32::MAX;
        let mut stack: Vec<NearStep> = vec![(root, (0.0, 0.0), grow(win, prefetch), win, true, Turn::No, NO_SPACE)];
        // the `preserve-3d` nodes met (none in nearly every page)
        let mut spaces: Vec<NearSpace> = Vec::new();
        let turned = |m: &Transform, b: Bounds| -> Bounds {
            match rf_render::invert(m) {
                Some(inv) => bounds_of(rf_render::map_rect(&inv, &Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]))),
                None => NO_INK,
            }
        };
        while let Some((id, mut off, mut near, mut view, mut open, mut turns, mut space)) = stack.pop() {
            let Some(l) = self.layout(id) else { continue };
            if l.style.layout.display == L::Display::None {
                continue;
            }
            let ps = &l.style.paint;
            // a fixed box is drawn from the window's corner, cut by no box
            // above it (gap 535); a sticky one is moved by its stick. The
            // walk goes on from there, as `display_list` draws them.
            let fixed = !self.fixed.is_empty() && self.fixed.contains(&id);
            if fixed {
                (off, near, view, open, turns, space) = ((0.0, 0.0), grow(win, prefetch), win, true, Turn::No, NO_SPACE);
            } else if !self.sticky.is_empty() && self.sticky.contains(&id) {
                off = self.sticky_off(ctx, scroll, id, l, off);
            }
            // (a lifted box is drawn at its place too, but for one that a
            // box above does not clip: gap 560)
            if l.layout_animating || l.placing().is_some() || l.child_space().is_some() || (!fixed && !self.lift_skips.is_empty() && self.lift_skips.contains_key(&id)) || self.glides.offset(id).is_some() || (!self.poses.is_empty() && self.poses.contains_key(&id)) {
                self.images_below(ctx, id, slow);
                continue;
            }
            if ps.transform.is_some() || l.transform_animating {
                match self.placement(ctx, scroll, id, l, off) {
                    None => {}
                    Some(Placement::Offset(moved)) => off = moved,
                    Some(Placement::Matrix(m)) => {
                        near = turned(&m, near);
                        view = turned(&m, view);
                        turns = turns.flat(&m);
                    }
                    Some(Placement::Space { matrix, flatten, .. }) => {
                        // (a node that stays in the 3D space of its parent
                        // is drawn through both matrices, from the place
                        // around the space)
                        let outer = if flatten { None } else { spaces.get(space as usize).filter(|s| self.space_parent(ctx, id) == Some(s.node)) };
                        let around = match outer {
                            Some(s) => Some((rf_core::transform3d::mul(&s.total, &matrix), s.near, s.view, s.turns)),
                            None if flatten => Some((matrix, near, view, turns)),
                            None => None,
                        };
                        let inside = around.and_then(|(total, n, v, t)| {
                            let h = rf_render::effect::homography(&total);
                            let (near, view) = (clip_in_plane(&h, n, 0.0), clip_in_plane(&h, v, 0.0));
                            (near != ALL && view != ALL).then_some((total, n, v, t, h, near, view))
                        });
                        // (not known: the plane passes the eye in the view)
                        let Some((total, n, v, t, h, near_in, view_in)) = inside else {
                            self.images_below(ctx, id, slow);
                            continue;
                        };
                        (near, view, turns) = (near_in, view_in, t.plane(&h));
                        if crate::space3d::shares(l) {
                            space = spaces.len() as u32;
                            spaces.push(NearSpace { node: id, total, near: n, view: v, turns: t });
                        }
                    }
                }
            }
            if self.image_nodes.contains(&id) {
                let c = l.content;
                let local = Rect::new(c.x - off.0, c.y - off.1, c.width, c.height);
                let seen = ImageSeen::of(local, view, near, open);
                let on_screen = match turns {
                    Turn::No => local,
                    Turn::Flat(t) => rf_render::map_rect(&t, &local),
                    Turn::Plane(h) => match project(&h, bounds_of(local)) {
                        Some(b) => Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]),
                        None => self.rect_to_screen(ctx, scroll, id, c),
                    },
                };
                f(id, on_screen, seen);
            }
            let kids = match ctx.node(id) {
                Some(n) if !n.children.is_empty() && !(!self.skips.is_empty() && self.skips.skipped(id)) => &n.children[..],
                _ => continue,
            };
            let (mut near, mut view, mut open, mut off) = (near, view, open, off);
            if ps.clip {
                let r = l.rect;
                let b = [r.x - off.0, r.y - off.1, r.x + r.width - off.0, r.y + r.height - off.1];
                near = intersection(near, grow(b, prefetch));
                let v = intersection(view, b);
                if v[0] < v[2] && v[1] < v[3] {
                    view = v;
                } else {
                    open = false;
                }
                if let Some(s) = scroll.get(&id) {
                    off = (off.0 + s.0, off.1 + s.1);
                }
            }
            // (a long list: a group of children at a time, when the display
            // list made the groups)
            let groups = self.ink.get_mut().groups.get(&id).filter(|g| g.children == kids.len()).map(|g| g.bounds.clone());
            // (a fixed or sticky box is not where its layout and the scroll
            // offsets put it: it is never left out here, the walk places it
            // where it is drawn. Gap 535: a fixed picture in a scroll box
            // that scrolled far was left out as far away, and dropped while
            // on screen.)
            let pinned = |c: &NodeId| (!self.fixed.is_empty() && self.fixed.contains(c)) || (!self.sticky.is_empty() && self.sticky.contains(c));
            // (nor is the way down to a box that a box above does not clip:
            // gap 560; that box is lifted, so it goes to `slow`)
            let escape = |c: &NodeId| !self.skip_path.is_empty() && self.skip_path.contains(c);
            for (k, chunk) in kids.chunks(GROUP).enumerate().rev() {
                if groups.as_ref().and_then(|g| g.get(k).copied().flatten()).is_some_and(|b| outside(b, off, near)) {
                    stack.extend(chunk.iter().rev().filter(|c| pinned(c) || escape(c)).map(|&c| (c, off, near, view, open, turns, space)));
                    continue;
                }
                for &c in chunk.iter().rev() {
                    if outside(self.ink_of(ctx, &mut ink, c), off, near) && !pinned(&c) && !escape(&c) {
                        continue;
                    }
                    stack.push((c, off, near, view, open, turns, space));
                }
            }
        }
        self.ink.get_mut().at = ink;
        true
    }

    /// The `image` nodes at and below `id` (a subtree the walk of
    /// `near_images` does not place).
    fn images_below(&self, ctx: &Context, id: NodeId, out: &mut Vec<NodeId>) {
        let mut todo = vec![id];
        while let Some(n) = todo.pop() {
            // (as `near_images`: nothing below a `display: none` box or a
            // box whose content is skipped shows)
            if self.layout(n).is_some_and(|l| l.style.layout.display == L::Display::None) {
                continue;
            }
            if self.image_nodes.contains(&n) {
                out.push(n);
            }
            if !self.skips.is_empty() && self.skips.skipped(n) {
                continue;
            }
            if let Some(node) = ctx.node(n) {
                todo.extend(node.children.iter().copied());
            }
        }
    }

    /// Where `image` nodes are on screen, one at a time (for the image
    /// cache: the nodes `near_images` does not place, the nodes laid out
    /// since the last pass, and all of them where the walk is not known).
    /// `f(node, content box on screen, seen)`, with what is near as in
    /// `near_images`.
    pub(crate) fn image_boxes(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, nodes: impl Iterator<Item = NodeId>, window: (f32, f32), prefetch: f32, mut f: impl FnMut(NodeId, Rect, ImageSeen)) {
        let win: Bounds = [0.0, 0.0, window.0, window.1];
        // per parent: the boxes that clip at and above it, from the outside in
        let mut parents: HashMap<NodeId, (Bounds, Bounds, bool)> = HashMap::new();
        for id in nodes {
            let Some(l) = self.layout(id) else { continue };
            let Some(p) = ctx.node(id).and_then(|n| n.parent) else { continue };
            // (the boxes above that do not clip it: gap 560. Those of a
            // lifted or fixed node are its own, not its parent's)
            let skips = self.clip_skips(ctx, id);
            let own = self.fixed.contains(&id) || (!self.lift_skips.is_empty() && self.lifted.contains(&id));
            let place = || {
                let mut clips = Vec::new();
                // (a fixed box is not cut by the boxes above it, and does
                // not scroll with them: gap 535)
                let mut cur = (!self.fixed.contains(&id)).then_some(p);
                while let Some(c) = cur {
                    if let Some(cl) = self.layout(c).filter(|cl| cl.style.paint.clip && self.viewport != Some(c) && !skips.contains(&c)) {
                        let r = self.rect_to_screen(ctx, scroll, c, cl.rect);
                        clips.push([r.x, r.y, r.x + r.width, r.y + r.height]);
                    }
                    cur = ctx.node(c).and_then(|n| n.parent).filter(|_| !self.fixed.contains(&c));
                }
                let (mut near, mut view, mut open) = (grow(win, prefetch), win, true);
                for b in clips.iter().rev() {
                    near = intersection(near, grow(*b, prefetch));
                    let v = intersection(view, *b);
                    if v[0] < v[2] && v[1] < v[3] && open {
                        view = v;
                    } else {
                        open = false;
                    }
                }
                (near, view, open)
            };
            let (near, view, open) = if own { place() } else { *parents.entry(p).or_insert_with(place) };
            let r = self.rect_to_screen(ctx, scroll, id, l.content);
            f(id, r, ImageSeen::of(r, view, near, open));
        }
    }

    /// Hook for native widgets (native.rs): the other way of `point_in`.
    /// The box in the window around `r`, a rectangle in the content box of
    /// `node`, with the scrolling and the transforms at and above the node.
    pub(crate) fn rect_out(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, node: NodeId, r: Rect) -> Rect {
        let origin = self.layout(node).map_or((0.0, 0.0), |l| (l.content.x, l.content.y));
        self.rect_to_screen(ctx, scroll, node, Rect::new(origin.0 + r.x, origin.1 + r.y, r.width, r.height))
    }

    /// The children of `id` in paint order, when that is not the tree's:
    /// the order the widget that placed them asked for, or in a 3D space
    /// from back to front (`space`: the node's matrix in that space).
    #[inline]
    fn paint_order(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, l: &NodeLayout, off: (f32, f32), space: Option<&rf_render::Matrix3d>) -> Option<crate::space3d::ChildOrder> {
        if l.child_space().is_some()
            && let Some(order) = self.placed_order(ctx, scroll, id, l, off)
        {
            return Some(order);
        }
        let space = space?;
        let n = ctx.node(id)?;
        // No child has a transform of its own: all are in the node's
        // plane, at the same depth, so their order is the tree's. A look
        // at each child, and nothing is made: a long list in a 3D space is
        // not sorted again in each frame that scrolls it.
        let in_plane = |c: &NodeId| self.layout(*c).is_none_or(|cl| cl.style.paint.transform.is_none() && cl.placing().is_none() && !no_box(&cl.style)) && (self.poses.is_empty() || !self.poses.contains_key(c));
        if n.children.iter().all(in_plane) {
            return None;
        }
        // (the children of a child without a box, a `<show>`, are in the
        // space as children of their own: sorted with the others)
        let flat;
        let children: &[NodeId] = if n.children.iter().any(|&c| self.layout_style(c).is_some_and(no_box)) {
            flat = self.box_children(ctx, id);
            &flat
        } else {
            &n.children
        };
        if children.len() < 2 {
            return None;
        }
        let found = self.depth_order(ctx, scroll, id, children, space, off);
        Some(crate::space3d::ChildOrder { order: found.order.iter().map(|&i| children[i as usize]).collect(), sorted: children.len(), space: Some(found), placed: false })
    }

    /// `all`: nodes that ignore the pointer count too. The walk is the
    /// display list's, backwards: what is drawn last is hit first.
    #[allow(clippy::too_many_arguments)]
    /// `space`: the 3D space of the parent, when it is `preserve-3d`.
    fn hit(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, id: NodeId, x: f32, y: f32, off: (f32, f32), all: bool, visit: Visit, space: Option<&crate::space3d::Space>) -> Option<NodeId> {
        #[cfg(test)]
        self.hit_visits.set(self.hit_visits.get() + 1);
        let l = self.layout(id)?;
        if l.style.layout.display == L::Display::None {
            return None;
        }
        if l.is_span {
            // a piece of text is found by its text node (`piece_at`); a box
            // in it (an icon in a link) is hit like any child
            if let Visit::Toward(to) = visit {
                let next = child_toward(ctx, id, to);
                return self.hit(ctx, scroll, next, x, y, off, all, if next == to { Visit::Lifted } else { Visit::Toward(to) }, space);
            }
            return ctx.node(id)?.children.iter().rev().find_map(|&c| self.hit(ctx, scroll, c, x, y, off, all, Visit::Tree, space));
        }
        // a child its widget placed with opacity 0 is not there
        if l.placing().is_some_and(|p| p.opacity <= 0.0) {
            return None;
        }
        // nodes drawn out of tree order (z-index, fixed): none in most apps
        let layered = !self.lifted.is_empty();
        if layered && visit == Visit::Tree && self.lifted.contains(&id) {
            return None;
        }
        // a transformed node is hit by the shape it is drawn with: look at
        // the point from inside the transform
        let (mut x, mut y, mut off) = (x, y, off);
        // the 3D space this node gives its children (one without a box,
        // `display: contents`, passes on the space it is in)
        let mut inner = space.copied().filter(|_| self.passes_space(ctx, id, l));
        if !self.sticky.is_empty() && self.sticky.contains(&id) {
            // (`position-visibility`: an anchored node that is hidden now)
            if !self.anchors.is_empty() && self.anchor_hidden(ctx, scroll, id) {
                return None;
            }
            off = self.sticky_off(ctx, scroll, id, l, off);
        }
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
        let mut inside = x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height;
        // a text broken across columns: its other pieces count too
        if !inside && let Some(t) = l.text.as_ref().filter(|t| !t.pieces.is_empty()) {
            let top = l.content.y - l.rect.y;
            inside = (0..t.pieces.len()).any(|k| {
                let (p, end) = (&t.pieces[k], t.pieces.get(k + 1).map_or(t.lines.len(), |n| n.line));
                let (Some(a), Some(b)) = (t.lines.get(p.line), t.lines.get(end.saturating_sub(1))) else { return false };
                let (x0, y0, y1) = (r.x + p.dx, r.y + top + a.top, r.y + top + b.top + b.height);
                x >= x0 && x < x0 + r.width && y >= y0 && y < y1
            });
        }
        // (on the way to a node whose containing block is above this node,
        // this node neither clips nor scrolls it: gap 560)
        let clips = match visit {
            Visit::Toward(to) => self.clips_toward(to, id),
            _ => true,
        };
        // (outside a clip: nothing below is hit, also not a lifted node
        // that a walk from its layer comes to through this node)
        if clips && l.style.paint.clip && !inside && self.viewport != Some(id) {
            self.hit_dead.borrow_mut().mark(id);
            return None;
        }
        if clips
            && let Some(c) = axis_clip(l, &r)
            && !(x >= c.x && y >= c.y && x < c.x + c.width && y < c.y + c.height)
        {
            self.hit_dead.borrow_mut().mark(id);
            return None;
        }
        // outside the node's `clip-path` nothing of it is drawn or hit
        if l.style.paint.effects.as_deref().is_some_and(|e| e.clip_path.is_some())
            && let Some(shape) = self.clip_shape(l)
            && !shape.contains(x - r.x, y - r.y)
        {
            return None;
        }
        // the clip of a node placed by a native widget: nothing outside it is hit
        if let Some(c) = l.clip()
            && !(x >= r.x + c.x && y >= r.y + c.y && x < r.x + c.x + c.width && y < r.y + c.y + c.height)
        {
            return None;
        }
        // a scroll bar is on top of the content under it
        if inside && (all || !l.ignores_pointer) && self.bar_at(l, x - r.x, y - r.y).is_some() {
            return Some(id);
        }
        let mut child_off = off;
        if l.style.paint.clip
            && clips
            && let Some(s) = scroll.get(&id) {
                child_off = (off.0 + s.0, off.1 + s.1);
            }
        // A child whose subtree draws nowhere near the point is not
        // visited (the ink bounds are in layout coordinates; they hold the
        // nodes drawn out of tree order too). Also inside a 3D space: the
        // point is in this node's plane, where the children without a
        // transform are; a child that is hit through a matrix of its own
        // has no bounds (`turn_of`), so it is always visited. Not while a
        // change waits for `ink_sync`.
        let prune = self.kept.ink_clean() && self.tree_fresh(ctx) && self.hit_prunes();
        let at = (x + child_off.0, y + child_off.1);
        let away = |b: Bounds| at.0 < b[0] - CULL_MARGIN || at.0 > b[2] + CULL_MARGIN || at.1 < b[1] - CULL_MARGIN || at.1 > b[3] + CULL_MARGIN;
        // a lifted node below `id`: straight to it when it is a child,
        // else through the nodes between (not when what is on the way
        // draws nowhere near the point: a feed of cards with a badge each)
        let toward = |to: NodeId| {
            let next = child_toward(ctx, id, to);
            if prune && away(self.ink_of(ctx, &mut self.ink.borrow_mut().at, next)) {
                self.hit_dead.borrow_mut().mark(next);
                return None;
            }
            self.hit(ctx, scroll, next, x, y, child_off, all, if next == to { Visit::Lifted } else { Visit::Toward(to) }, inner.as_ref())
        };
        if let Visit::Toward(to) = visit {
            return toward(to);
        }
        let layer = if layered { self.layers.get(&id) } else { None };
        // (the chunks of the layer whose ink is far from the point are not
        // walked to, nor a lifted node whose ink is: as in the display
        // list, `chunk_far` and `lifted_far` with the point as the clip.
        // Boxes that escape a clip to a place far off the page cost
        // nothing. Each node of a chunk that is not far is tested too: what
        // is walked to does not hang on where the chunks were cut)
        let point: Bounds = [x, y, x, y];
        let between: RefCell<Between> = RefCell::new((FastMap::default(), Vec::new()));
        let far_chunks: Vec<bool> = match layer {
            Some(layer) if prune && ctx.structure_version() == self.lift_tree && !self.lift_full => {
                if self.hit_dead.borrow().unsettled.is_none() {
                    let unsettled = self.lift_unsettled(ctx, scroll);
                    self.hit_dead.borrow_mut().unsettled = Some(unsettled);
                }
                let dead = self.hit_dead.borrow();
                let unsettled = dead.unsettled.as_ref().expect("made above");
                let mut ink = std::mem::take(&mut self.ink.borrow_mut().at);
                let far = layer.chunks.iter().map(|c| self.chunk_far(ctx, scroll, id, child_off, point, c, &mut between.borrow_mut(), &mut ink, unsettled)).collect();
                self.ink.borrow_mut().at = ink;
                far
            }
            _ => Vec::new(),
        };
        let far_one = |e: &Lifted| {
            let mut ink = std::mem::take(&mut self.ink.borrow_mut().at);
            let far = self.lifted_far(ctx, scroll, id, child_off, point, e.node, &mut between.borrow_mut(), &mut ink);
            self.ink.borrow_mut().at = ink;
            far
        };
        // (a lifted node below a node this hit test found it cannot hit
        // is not walked to: a feed of cards with a badge each costs one
        // walk to each card near the point, not one to each badge)
        let lifted = |e: &Lifted| match e.fixed {
            true => self.hit(ctx, scroll, e.node, x, y, (0.0, 0.0), all, Visit::Lifted, None),
            // (a box between that does not clip the node: its mark does not count, gap 560)
            false if prune && (self.lift_skips.is_empty() || !self.lift_skips.contains_key(&e.node)) && self.hit_dead.borrow().below(ctx, e.node, id) => None,
            false if prune && far_one(e) => None,
            false => toward(e.node),
        };
        // (as in the display list: a lifted node moved since the last update
        // is left out where its layer no longer holds)
        let tree = ctx.tree();
        let lifted = |e: &Lifted| if (e.fixed && tree.is_ancestor(e.node, id)) || (!e.fixed && (e.node == id || !tree.is_ancestor(id, e.node))) { None } else { lifted(e) };
        // (the entries of the chunks that are not far, last first)
        let entries = || layer.into_iter().flat_map(|layer| layer.chunks.iter().enumerate().rev().filter(|(k, _)| far_chunks.get(*k) != Some(&true)).flat_map(|(_, c)| c.entries.iter().rev()));
        if let Some(h) = entries().filter(|e| e.z >= 0).find_map(lifted) {
            return Some(h);
        }
        // children paint after their parent, so the last child is on top
        // (the order: their widget's, in a 3D space the front child last)
        let ordered = self.paint_order(ctx, scroll, id, l, child_off, inner.as_ref().map(|s| &s.matrix));
        let children = ordered.as_ref().map_or(&ctx.node(id)?.children[..], |o| &o.order[..]);
        // Children that cross in 3D have no one order: under the pointer
        // the one nearest to the eye is hit (after the ones painted over them).
        let crossing = ordered.as_ref().filter(|o| o.crossing()).map_or(0, |o| o.sorted);
        // (many children in tree order: a group of them at a time, see `InkGroups`)
        let groups = (prune && ordered.is_none() && children.len() >= GROUPED).then(|| {
            let mut ink = self.ink.borrow_mut();
            let kept = ink.groups.remove(&id);
            let Ink { at, place, .. } = &mut *ink;
            self.ink_groups(ctx, at, place, kept, children)
        });
        let mut found = None;
        'children: for (k, chunk) in children[crossing..].chunks(GROUP).enumerate().rev() {
            if groups.as_ref().is_some_and(|g| away(g.bounds[k].unwrap_or(ALL))) {
                continue;
            }
            for &c in chunk.iter().rev() {
                if prune && away(self.ink_of(ctx, &mut self.ink.borrow_mut().at, c)) {
                    self.hit_dead.borrow_mut().mark(c);
                    continue;
                }
                if let Some(h) = self.hit(ctx, scroll, c, x, y, child_off, all, Visit::Tree, inner.as_ref()) {
                    found = Some(h);
                    break 'children;
                }
            }
        }
        if let Some(groups) = groups {
            self.ink.borrow_mut().groups.insert(id, groups);
        }
        if found.is_some() {
            return found;
        }
        if crossing > 0 {
            // the 3D space of the children, and the pointer in it
            let (space, point) = inner.as_ref().filter(|_| !ordered.as_ref().is_some_and(|o| o.placed)).map_or((rf_render::effect::IDENTITY3D, (x, y)), |s| (s.matrix, s.point));
            let mut nearest: Option<(f32, NodeId)> = None;
            for &c in &children[..crossing] {
                if let Some(h) = self.hit(ctx, scroll, c, x, y, child_off, all, Visit::Tree, inner.as_ref()) {
                    let depth = self.depth_under(ctx, scroll, c, &space, child_off, point);
                    // (at the same depth the one painted later)
                    if nearest.is_none_or(|n| depth >= n.0) {
                        nearest = Some((depth, h));
                    }
                }
            }
            if let Some((_, h)) = nearest {
                return Some(h);
            }
        }
        if let Some(h) = entries().filter(|e| e.z < 0).find_map(lifted) {
            return Some(h);
        }
        // (a hidden node, `visibility`, has a box but nothing to hit; a
        // node with `display: contents` has no box: only its children are
        // hit; a text with it shows its text, which is hit)
        if !inside || l.style.text.hidden || (l.style.layout.display == L::Display::Contents && !l.style.contents_box && l.text.is_none()) {
            return None;
        }
        // a piece of the text that takes the pointer (a link)
        if !l.spans().is_empty()
            && let Some(p) = self.piece_at(ctx, id, l, x - r.x, y - r.y)
        {
            return Some(p);
        }
        (all || !l.ignores_pointer).then_some(id)
    }

    /// The piece of text node `id` under (x, y), a point in its border box,
    /// when that piece or one around it inside the text takes the pointer
    /// (see `takes_pointer`): the innermost piece there. Only a point on
    /// the letters counts, not the space after the end of a line.
    fn piece_at(&self, ctx: &Context, id: NodeId, l: &NodeLayout, x: f32, y: f32) -> Option<NodeId> {
        let takes = |s: NodeId| self.layout(s).is_some_and(|s| !s.ignores_pointer);
        // (most rich text has no such piece)
        if !l.spans().iter().any(|&(_, s)| takes(s)) {
            return None;
        }
        let t = l.text.as_ref()?;
        // (the margin of a piece is outside its box: a point there is not on it)
        let (px0, py0) = (x, y);
        let on = |n: NodeId| self.layout(n).is_none_or(|b| !b.is_span || (px0 >= b.rect.x - l.rect.x && px0 <= b.rect.x - l.rect.x + b.rect.width && py0 >= b.rect.y - l.rect.y && py0 <= b.rect.y - l.rect.y + b.rect.height));
        let (x, y) = (x - (l.content.x - l.rect.x), y - (l.content.y - l.rect.y));
        let (x, y) = text_point((l.content.width, l.content.height), &l.style.text, x, y);
        let li = t.lines.iter().position(|ln| y >= ln.top && y < ln.top + ln.height)?;
        let line = &t.lines[li];
        if x < line.x || x > line.x + line.width {
            return None;
        }
        // a box in the line under the point (its margin box): the piece it
        // is in (a point in the margin of an svg in a link is on the link)
        let in_box = l.inlines().iter().zip(&t.inlines).find(|((_, c), at)| *c != NodeId::NULL && at.line == li && self.inline.get(c).is_some_and(|b| x >= at.x && x < at.x + b.bx.width)).map(|((_, c), _)| *c);
        let piece = match in_box {
            Some(c) => {
                let mut p = ctx.node(c)?.parent?;
                while !l.spans().iter().any(|&(_, s)| s == p) {
                    if p == id {
                        return None;
                    }
                    p = ctx.node(p)?.parent?;
                }
                p
            }
            None => {
                // the letter under the point: the last one that starts before it
                let glyphs = t.glyphs.get(line.glyph_start..line.glyph_end)?;
                let at = glyphs.iter().filter(|g| g.x <= x).max_by(|a, b| a.x.total_cmp(&b.x))?.cluster;
                l.spans().iter().find(|&&(end, _)| end > at)?.1
            }
        };
        // it, or a piece around it (a link around a bold word)
        let mut n = piece;
        while n != id {
            if takes(n) {
                return on(n).then_some(piece);
            }
            n = ctx.node(n)?.parent?;
        }
        None
    }

    /// The elements of the picture of an inline `<svg>` node, for
    /// [`Frame::dump`]: one line each, under the node, with the tag, id,
    /// classes and the box in page coordinates (after the viewBox and
    /// the transforms). They start with `~`: they are not nodes (the
    /// picture is one node; page CSS reaches its elements through shape
    /// rules, svg_shapes.rs). Only elements that are drawn are listed. An
    /// svg with `src` shows a file, as an `<img>` does: no lines. `moved`:
    /// the node is under a transform, so the boxes go through it (the
    /// upright box around each, as the node's own); else `stuck` moves
    /// them (see [`Frame::dump`]). `web`: a page of the HTML preset; an
    /// element that is not drawn (`display: none` on it or around it,
    /// inside `defs`, a `clipPath`, a `mask`, a gradient's `stop`) has the
    /// box [0 0 0x0] there, as getBoundingClientRect gives in a browser
    /// (else it has no line). `fonts`: the `text` elements are measured as
    /// they are drawn.
    #[allow(clippy::too_many_arguments)]
    fn dump_svg_elements(&self, out: &mut String, ctx: &Context, id: NodeId, depth: usize, moved: bool, stuck: (f32, f32), web: bool, fonts: Option<(&rf_text::FontCollection, &crate::FontSet)>) {
        let Some(Value::String(src)) = ctx.get_set(id, atoms::SRC) else { return };
        if !src.starts_with("inline-svg:") && !src.starts_with("document-svg:") {
            return;
        }
        let Some(l) = self.layout(id) else { return };
        let Some(Graphic::Vector(v)) = l.image() else { return };
        let shapes = v.shapes();
        // (the depth of an element in the picture: the root is the node)
        let level = |mut i: usize| {
            let mut d = 0usize;
            while let Some(p) = shapes.get(i).and_then(|s| s.parent) {
                d += 1;
                i = p as usize;
            }
            d
        };
        let round = |v: f32| (v * 100.0).round() / 100.0;
        for (i, b) in v.element_boxes(l.content, l.style.text.svg_paint(), fonts) {
            let Some(s) = shapes.get(i) else { continue };
            // (the runs of a text have no boxes of their own here: no line)
            if b.is_none() && (!web || s.name == "tspan") {
                continue;
            }
            let _ = write!(out, "{}~ {}", "  ".repeat(depth + level(i).saturating_sub(1)), s.name);
            if let Some(v) = s.attr("id").map(str::trim).filter(|v| !v.is_empty()) {
                let _ = write!(out, " #{v}");
            }
            for c in s.attr("class").unwrap_or("").split_whitespace() {
                let _ = write!(out, " .{c}");
            }
            let r = match b {
                Some(b) if moved => self.rect_to_screen(ctx, &HashMap::new(), id, Rect::new(b[0], b[1], b[2], b[3])),
                Some(b) => Rect::new(b[0] + stuck.0, b[1] + stuck.1, b[2], b[3]),
                None => Rect::new(0.0, 0.0, 0.0, 0.0),
            };
            let _ = writeln!(out, " [{} {} {}x{}]", round(r.x), round(r.y), round(r.width), round(r.height));
        }
    }

    /// The tree dump of [`crate::Ui::dump_tree`]. `web`: a page of the
    /// HTML preset.
    #[allow(clippy::too_many_arguments)]
    pub fn dump(&self, ctx: &Context, scroll: &HashMap<NodeId, (f32, f32)>, language: Option<crate::lang::ActiveLang<'_>>, web: bool, fonts: Option<(&rf_text::FontCollection, &crate::FontSet)>) -> String {
        let mut out = String::new();
        let Some(root) = ctx.root() else { return "(no root)\n".into() };
        // (on a web page a node with `display: none`, and every node
        // inside it, has the box [0 0 0x0], as getBoundingClientRect gives
        // in a browser; so has a node with `display: contents`. A node under
        // a transform (its own or one above it, 3D too) has the upright box
        // around its border box as drawn, without the scroll offsets, as the
        // dump has them; the corners of a box partly behind the eye go
        // through the nearest 2D transform, and a box with a hidden back
        // keeps its box, as in a browser. A sticky node, and what is in it,
        // is where it sticks at the scroll offsets of now, with the offsets
        // themselves left out)
        let still = HashMap::new();
        let mut stack = vec![(root, 0usize, false, false, (0.0f32, 0.0f32))];
        while let Some((id, depth, hidden, mut moved, mut stuck)) = stack.pop() {
            let Some(n) = ctx.node(id) else { continue };
            let hidden = web && (hidden || self.layout_style(id).is_some_and(|s| s.layout.display == L::Display::None));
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
            // (and a node with `display: contents` has no box of its own:
            // the boxes of its children are where they are)
            let contents = web && self.layout_style(id).is_some_and(|s| s.layout.display == L::Display::Contents && !s.contents_box);
            if hidden || contents {
                out.push_str(" [0 0 0x0]");
            } else if let Some(l) = self.layout(id) {
                moved = web && (moved || self.placement(ctx, &still, id, l, (0.0, 0.0)).is_some());
                if web && l.style.sticky && self.sticky.contains(&id) && !self.anchors.contains_key(&id) {
                    let off = self.sticky_off(ctx, scroll, id, l, (0.0, 0.0));
                    stuck = (stuck.0 - off.0, stuck.1 - off.1);
                }
                let r = if moved {
                    self.rect_to_screen(ctx, &still, id, l.rect)
                } else {
                    Rect::new(l.rect.x + stuck.0, l.rect.y + stuck.1, l.rect.width, l.rect.height)
                };
                let _ = write!(out, " [{} {} {}x{}]", r.x, r.y, r.width, r.height);
            }
            // sorted by name, so the dump does not change when atom ids do
            let mut props: Vec<(Arc<str>, Atom, &Value)> = n
                .props
                .iter()
                // (`size-text` is a widget's copy of its options: long, and
                // not what the node shows)
                .filter(|(a, _)| *a != atoms::ID && *a != atoms::CLASS && *a != atoms::SIZE_TEXT)
                .map(|(a, v)| (ctx.atom_name(*a).unwrap_or_default(), *a, v))
                .collect();
            rf_util::sort::sort_by(&mut props, |x, y| x.0.cmp(&y.0));
            let password = is_password(ctx, id);
            for (name, atom, v) in props {
                // (the text of a password field: dots)
                let v = if password && atom == atoms::TEXT { &crate::signals::masked(v) } else { v };
                let _ = write!(out, " {name}={}", fmt_value(ctx, v));
            }
            if n.get_set(atoms::TEXT_KEY).is_some() {
                let _ = write!(out, " shown={:?}", resolve_text(ctx, id, language));
            }
            out.push('\n');
            self.dump_svg_elements(&mut out, ctx, id, depth + 1, moved, stuck, web, fonts);
            for &c in n.children.iter().rev() {
                stack.push((c, depth + 1, hidden, moved, stuck));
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
    /// A frame along the inside of `r` and the label in its top right
    /// corner, over the document's own drawing. `r` and `radii` are the
    /// clip of the container's children (its padding box, with the inner
    /// radii of its corners): the frame follows the round corners of the
    /// clip, so it is as wide in a corner as along a side.
    fn draw(&self, dl: &mut DisplayList, r: Rect, radii: rf_render::styled::Radii) {
        use rf_render::styled::{BorderSide, BoxFill, StyledBox};
        const COLOR: u32 = 0xFFD9_7706;
        dl.styled_box(StyledBox { rect: r, radii, fill: BoxFill::None, border: [BorderSide::solid(2.0, COLOR); 4] });
        let (w, h) = (self.size.0 + 10.0, self.size.1 + 4.0);
        let bg = Rect::new(r.x + r.width - w, r.y, w, h);
        dl.rect(bg, 0.0, Fill::Solid(COLOR));
        let glyphs = self.glyphs.iter().map(|g| GlyphInstance { x: bg.x + 5.0 + g.x, y: bg.y + 2.0 + g.y, ..*g }).collect();
        dl.glyphs(0xFFFF_FFFF, glyphs);
    }
}

/// One line between two columns: a rect `w` wide at `x`, from `y` down
/// `h`, in the style `line`. Dashes are 3 widths long with gaps of 2
/// widths, dots are round with a gap of one width, a double line is two
/// lines of a third of the width. A line of more than 4000 pieces is solid.
fn column_rule(dl: &mut DisplayList, x: f32, y: f32, w: f32, h: f32, color: u32, line: rf_core::deco::Line) {
    use rf_core::deco::Line;
    let pieces = |len: f32, gap: f32| {
        let step = len + gap;
        // as many as fit, spread so the line starts and ends with a piece
        let n = ((h + gap) / step).floor().max(1.0);
        let gap = if n > 1.0 { (h - n * len) / (n - 1.0) } else { 0.0 };
        (n as usize, len.min(h), gap.max(0.0))
    };
    match line {
        Line::Double if w >= 3.0 => {
            let third = w / 3.0;
            dl.rect(Rect::new(x, y, third, h), 0.0, Fill::Solid(color));
            dl.rect(Rect::new(x + w - third, y, third, h), 0.0, Fill::Solid(color));
        }
        Line::Dashed | Line::Dotted => {
            let dotted = line == Line::Dotted;
            let (n, len, gap) = if dotted { pieces(w, w) } else { pieces(w * 3.0, w * 2.0) };
            if n > 4000 {
                dl.rect(Rect::new(x, y, w, h), 0.0, Fill::Solid(color));
                return;
            }
            for k in 0..n {
                let at = y + k as f32 * (len + gap);
                dl.rect(Rect::new(x, at, w, len), if dotted { w * 0.5 } else { 0.0 }, Fill::Solid(color));
            }
        }
        _ => dl.rect(Rect::new(x, y, w, h), 0.0, Fill::Solid(color)),
    }
}

/// The clip of a node that clips along one axis only (`overflow-x: clip`
/// with `overflow-y: visible`), or with a margin (`overflow-clip-margin`):
/// its padding box grown by the margin, and endless along an axis that
/// does not clip. `None` for every other node.
fn axis_clip(l: &NodeLayout, r: &Rect) -> Option<Rect> {
    let sc = &l.style.scroll;
    let (cx, cy) = (sc.axes & style::ScrollStyle::CLIP_X != 0, sc.axes & style::ScrollStyle::CLIP_Y != 0);
    if !cx && !cy {
        return None;
    }
    let (pb, _) = crate::deco::child_clip(&l.style.paint, r);
    let m = sc.clip_margin;
    const FAR: f32 = 1.0e7;
    let (x, w) = if cx { (pb.x - m, pb.width + 2.0 * m) } else { (-FAR, 2.0 * FAR) };
    let (y, h) = if cy { (pb.y - m, pb.height + 2.0 * m) } else { (-FAR, 2.0 * FAR) };
    Some(Rect::new(x, y, w, h))
}

/// Note in `content_at` (see `FrameState::touch`) that the picture of
/// `first` and of every node above it changed for the list with the clock
/// `stamp`.
fn stamp_above(content_at: &mut [u64], ctx: &Context, first: Option<NodeId>, stamp: u64) {
    let mut next = first;
    while let Some(id) = next {
        let Some(at) = id.index().and_then(|i| content_at.get_mut(i)) else { break };
        // noted already: so are the nodes above
        if *at == stamp {
            break;
        }
        *at = stamp;
        next = ctx.node(id).and_then(|n| n.parent);
    }
}

/// How far the decorations of a box can draw outside its border box, in
/// px: left, top, right, bottom. These are the lengths `deco::paint` uses:
/// an outer shadow is the box moved by its offset and grown by its spread
/// and by the reach of its blur, and the outline is a ring that ends
/// `offset + width` outside. Backgrounds, borders and inset shadows stay
/// inside the box. One px more is added on each side. `None`: not known
/// (a border image can be set out from the box).
pub(crate) fn deco_reach(d: &rf_core::deco::BoxDeco) -> Option<[f32; 4]> {
    if d.border_image.is_some() {
        return None;
    }
    let ring = (d.outline.offset + d.outline.width).max(0.0);
    let mut reach = [ring; 4];
    for s in d.shadows.iter().filter(|s| !s.inset) {
        let grow = s.spread + rf_render::shadow::reach(rf_render::shadow::sigma(s.blur));
        for (side, far) in reach.iter_mut().zip([grow - s.dx, grow - s.dy, grow + s.dx, grow + s.dy]) {
            *side = side.max(far);
        }
    }
    // (a number that is not one: nothing is known)
    reach.iter().all(|v| v.is_finite()).then(|| reach.map(|v| v + 1.0))
}


#[cfg(test)]
mod plane_tests {
    use super::*;
    use rf_render::effect as fx;

    /// `clip_in_plane` is exact for what shows: a point of the plane
    /// outside the box it gives is drawn outside the clip, or is behind
    /// the eye. Random planes (turned about x, y and z, moved, with and
    /// without perspective) and random clips.
    #[test]
    fn a_point_outside_the_clip_in_a_plane_does_not_show_in_the_clip() {
        let mut r = rf_util::Rng::new(rf_util::env::number("RF_SEED").unwrap_or(0x3D_C11F));
        let (mut boxes, mut unknown) = (0, 0);
        for case in 0..4000 {
            let mut num = |lo: f32, hi: f32| lo + (hi - lo) * (r.below(10_001) as f32 / 10_000.0);
            let (cx, cy) = (num(-200.0, 900.0), num(-200.0, 900.0));
            let mut m = fx::mul3d(&fx::rotate3d(1.0, 0.0, 0.0, num(-85.0, 85.0)), &fx::rotate3d(0.0, 1.0, 0.0, num(-85.0, 85.0)));
            m = fx::mul3d(&m, &fx::rotate3d(0.0, 0.0, 1.0, num(-180.0, 180.0)));
            m = fx::mul3d(&fx::translate3d(num(-300.0, 300.0), num(-300.0, 300.0), num(-400.0, 200.0)), &m);
            if case % 3 != 0 {
                m = fx::mul3d(&fx::perspective3d(num(150.0, 1500.0)), &m);
            }
            let m = fx::mul3d(&fx::translate3d(cx, cy, 0.0), &fx::mul3d(&m, &fx::translate3d(-cx, -cy, 0.0)));
            let h = fx::homography(&m);
            let (x0, y0) = (num(-100.0, 400.0), num(-100.0, 600.0));
            let clip = [x0, y0, x0 + num(1.0, 500.0), y0 + num(1.0, 700.0)];
            let b = clip_in_plane(&h, clip, 0.0);
            if b == ALL {
                unknown += 1;
                continue;
            }
            boxes += 1;
            assert!(b[0] <= b[2] && b[1] <= b[3], "case {case}: {b:?}");
            // points of the plane: around the box, and far from it
            for k in 0..200 {
                let far = if k % 2 == 0 { 0.5 } else { 20.0 };
                let (w, hh) = ((b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0));
                let (x, y) = (num(b[0] - far * w, b[2] + far * w), num(b[1] - far * hh, b[3] + far * hh));
                // (a little room for the rounding of the numbers)
                let room = 1e-3 * (w + hh);
                if x >= b[0] - room && x <= b[2] + room && y >= b[1] - room && y <= b[3] + room {
                    continue;
                }
                let (px, py, pw) = fx::homography_point(&h, x, y);
                if pw <= 0.0 {
                    continue; // behind the eye: not drawn
                }
                let (sx, sy) = (px / pw, py / pw);
                assert!(!(sx > clip[0] && sx < clip[2] && sy > clip[1] && sy < clip[3]), "case {case}: the point {x} {y} of the plane is outside {b:?} and shows at {sx} {sy}, in the clip {clip:?}");
            }
            // the corners of the clip come from points in the box
            if let Some(back) = fx::invert_homography(&h) {
                for (x, y) in [(clip[0], clip[1]), (clip[2], clip[1]), (clip[2], clip[3]), (clip[0], clip[3])] {
                    let (px, py) = fx::map_point3d(&back, x, y).expect("the box is known: the corner is in front of the eye");
                    let room = 1e-3 * (b[2] - b[0] + b[3] - b[1]).max(1.0);
                    assert!(px >= b[0] - room && px <= b[2] + room && py >= b[1] - room && py <= b[3] + room, "case {case}: the corner {x} {y} of the clip shows the point {px} {py} of the plane, outside {b:?}");
                }
            }
        }
        assert!(boxes > 1000 && unknown > 10, "{boxes} boxes, {unknown} not known");
    }

    /// A plane that passes the eye inside the clip has no box: nothing is
    /// left out there.
    #[test]
    fn a_plane_through_the_eye_in_the_clip_has_no_box() {
        // turned 80 degrees about the x axis at the middle of the clip,
        // seen from 100 px: its top edge comes to the eye and past it
        let m = fx::mul3d(&fx::perspective3d(100.0), &fx::rotate3d(1.0, 0.0, 0.0, 80.0));
        let m = fx::mul3d(&fx::translate3d(200.0, 300.0, 0.0), &fx::mul3d(&m, &fx::translate3d(-200.0, -300.0, 0.0)));
        assert_eq!(clip_in_plane(&fx::homography(&m), [0.0, 0.0, 400.0, 600.0], 0.0), ALL);
        // a clip with no end, and a plane squashed to a line
        assert_eq!(clip_in_plane(&fx::homography(&fx::IDENTITY3D), ALL, 0.0), ALL);
        assert_eq!(clip_in_plane(&fx::homography(&fx::scale3d(0.0, 1.0, 1.0)), [0.0, 0.0, 400.0, 600.0], 0.0), ALL);
        // flat: the clip itself
        assert_eq!(clip_in_plane(&fx::homography(&fx::IDENTITY3D), [0.0, 0.0, 400.0, 600.0], 0.0), [0.0, 0.0, 400.0, 600.0]);
    }
}
