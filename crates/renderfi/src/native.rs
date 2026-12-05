//! Native widgets: one node that measures, paints, handles input and
//! describes itself to screen readers in native code.
//!
//! Some widgets are too complex for boxes and CSS: a node-graph editor, a
//! spreadsheet with a million cells, a code editor, an oscilloscope. Such a
//! widget is a normal node type (`<node-graph zoom="1.5"/>` in markup, with
//! reflected properties, CSS, data bindings), but an instance of a
//! [`NativeWidget`] lives with every node of the type and does the work.
//!
//! ```no_run
//! use renderfi::{Ui, native::*};
//! struct Meter;
//! impl NativeWidget for Meter {
//!     fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
//!         let s = cx.size();
//!         p.rect(Rect::new(0.0, 0.0, s.width * cx.prop_f32("value"), s.height), 0xFF40C060);
//!     }
//! }
//! let mut ui = Ui::new();
//! let props = vec![prop("value", renderfi::Kind::Float, 0.0)];
//! ui.register_native("meter", "box", props, &[], |_| Box::new(Meter)).unwrap();
//! ```
//!
//! # What the engine does for every widget
//!
//! A native widget is a node, so the rules of nodes hold for it, and the
//! engine applies them before the widget sees an event. A widget cannot
//! forget them, and it must not do them again:
//!
//! - **Disabled, inert, focus scopes.** A widget whose node is `disabled`
//!   or `inert` (or is below such a node, or outside the open modal) gets
//!   no pointer, wheel, key, text or drop events, no edit commands, no
//!   paste and no focus. CSS dims it (`:disabled`) and gives it the cursor
//!   (`cursor: not-allowed`). [`WidgetCx::is_disabled`] says so for `paint`.
//! - **`pointer-events: none`** takes the pointer away, as for any node.
//! - **Focus.** A press gives the focus to a widget that Tab stops at
//!   (`focusable`, or an `on-click` or `on-key` handler), and Tab reaches
//!   it: the widget does not ask for the focus on a press.
//!   [`WidgetCx::focus`] is for other moments (an inner editor closed).
//!   The widget is painted again when it gets or loses the focus. CSS draws the ring around the node
//!   (`:focus-visible`); [`WidgetCx::focus_ring`] draws it around a part.
//! - **The edit keys.** Copy, cut, paste, select all, undo and redo come
//!   as [`NativeWidget::command`], from the keys of the platform, the edit
//!   menu and screen readers alike. A widget does not map these keys.
//! - **Selection and copy.** A widget says what it offers
//!   ([`NativeWidget::selectable`]). The engine decides from `user-select`
//!   whether a press selects, keeps the selection with that of the text
//!   around the widget, paints it and copies it.
//! - **The cursor** is the node's `cursor` unless
//!   [`NativeWidget::cursor`] names one for a position.
//! - **Drops.** `on-drop` and `drop-accept` on the node make it a drop
//!   target; the widget is told where the drag is ([`Event::DropOver`]).
//!
//! # Rules
//!
//! - **Coordinates** are local: logical pixels from the top left of the
//!   node's content box, for painting, events and accessibility bounds.
//! - **Caching.** Paint output is kept per node as a piece of display list
//!   and reused until the widget calls [`WidgetCx::request_repaint`], or its
//!   size, pixel scale, opacity, inherited text style, CSS variables or
//!   properties change. A widget that only moved (scrolling) is shifted, not
//!   painted again. Measure results are kept the same way until a property
//!   changes or [`WidgetCx::request_layout`]. An idle widget costs nothing.
//! - **Requests, not calls.** A widget never changes the UI while it runs.
//!   What it asks for through [`WidgetCx`] (repaint, layout, focus, actions,
//!   property changes) is applied right after the callback returns.
//! - **Threads.** Instances live on the owner thread and every callback runs
//!   there. Other threads change a widget through its properties
//!   (`Remote`/`Transaction`, `DataSender`): the changes land at the next
//!   `update` and arrive as [`NativeWidget::props_changed`]. Instances must
//!   be `Send`, because the whole `Ui` can move to another thread.
//! - **Children.** A native widget may have normal child nodes. The engine
//!   lays them out by the node's own `display` and paints them over the
//!   widget's drawing; they get their own input. The widget's `measure` is
//!   then not used. A widget that says [`NativeWidget::places_children`]
//!   places them itself in [`NativeWidget::layout`] (a dock, a graph of
//!   real nodes, a masonry grid); its `measure` is used and may ask the
//!   children for their sizes.
//! - **Transforms.** [`Painter::push_transform`] maps what the widget draws
//!   (pan, zoom, rotation). Moving and scaling cost nothing: the painter
//!   maps the coordinates itself. Turned drawing goes through the display
//!   list's transform commands. A CSS `transform` on the node or above it
//!   works too; events arrive in the widget's own coordinates.

use crate::canvas::{Drawing, Prepared};
use crate::frame::{NodeLayout, TextCache};
use crate::regions::Region;
pub use crate::regions::{InspectBuilder, RegionPath};
use crate::clipboard::EditEnv;
use crate::{AccessNode, Action, Clip, ClipboardRequest, EditCommand, FontSet, Input, Key, Modifiers, PointerButton, Ui};
use rf_core::style::{ComputedStyle, TextStyle};
use rf_core::{Atom, Context, Error, NodeId, PropDesc, TypeId, Value};
use rf_layout as L;
use rf_markup::Vars;
use rf_render::{DisplayList, Fill, FillRule, GlyphInstance, IDENTITY, Image, Matrix3d, Path, PathVerb, Transform, mul, with_opacity};
use rf_text::{FontCollection, FontId, GlyphId};
use std::any::Any;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub use rf_render::Rect;
/// The style of a stroke ([`Painter::stroke_path`]) and what paints it.
pub use rf_render::{LineCap, LineJoin, Paint, StrokeStyle};
pub use crate::links::{LinkShape, Side};
pub use crate::viewport::Viewport;
/// 4 x 4 matrices for [`Children::place_with`]: `translate`, `scale`,
/// `rotate` (around an axis, in degrees), `perspective`, `mul` (the second
/// one is applied first) and `from_2d`.
pub use rf_core::transform3d as matrix;

/// A width and a height in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub fn new(width: f32, height: f32) -> Size {
        Size { width, height }
    }
}

/// Did the widget use the event? An unused wheel, key or text event goes on
/// to the engine (scrolling, Tab, `on-key`). A used pointer press captures
/// the pointer: moves and the release go to the widget until all buttons
/// are up, also outside its box. A press that is not used keeps no drag:
/// a finger that starts on the widget scrolls the page around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handled {
    Yes,
    No,
}

/// What happened to a widget. Positions are local (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerDown { x: f32, y: f32, button: PointerButton, mods: Modifiers },
    /// `buttons`: the buttons held, bit 0 primary, bit 1 secondary, bit 2 middle.
    PointerMove { x: f32, y: f32, buttons: u32, mods: Modifiers },
    PointerUp { x: f32, y: f32, button: PointerButton, mods: Modifiers },
    PointerEnter,
    PointerLeave,
    /// Positive `dy` scrolls content up (wheel towards the user).
    Wheel { x: f32, y: f32, dx: f32, dy: f32, mods: Modifiers },
    /// Sent while the widget has the focus.
    Key { key: Key, pressed: bool, mods: Modifiers },
    /// Committed text (typing, an input method), while focused.
    Text(String),
    /// An input method's composition, not committed yet (empty clears it).
    ImePreedit(String),
    FocusIn,
    FocusOut,
    /// A drag from outside the window is over the widget, and the node
    /// takes it (`on-drop`, `drop-accept`): show where a drop would land.
    /// Sent for every move until [`Event::DropLeave`] or [`Event::Drop`].
    DropOver { x: f32, y: f32 },
    /// The drag left, or the node no longer takes it.
    DropLeave,
    /// The data was dropped here. The app gets the `on-drop` action as for
    /// any node; the widget can say which of its parts was hit
    /// ([`WidgetCx::emit`]).
    Drop { x: f32, y: f32, mime: Arc<str>, data: Arc<[u8]> },
    /// The frame asked for with [`WidgetCx::request_frame`]; `time` in seconds.
    Frame { time: f64 },
    /// A screen reader or a test ran `action` on the virtual node `id`
    /// (see [`AccessBuilder`] and `Ui::access_action`).
    AccessAction { id: u64, action: String },
    /// A screen reader set the number of the virtual node `id` (one with
    /// [`AccessBuilder::range`], such as a scroll bar: scroll there). See
    /// `Ui::access_set_value`.
    AccessSetValue { id: u64, value: f64 },
}

impl Event {
    /// Input of the user: what a disabled or inert widget does not get.
    /// (A release is not in the list: it ends a drag that was running.)
    fn is_input(&self) -> bool {
        !matches!(self, Event::PointerUp { .. } | Event::PointerEnter | Event::PointerLeave | Event::FocusIn | Event::FocusOut | Event::DropLeave | Event::Frame { .. })
    }
}

/// What a widget offers the user to select and copy
/// ([`NativeWidget::selectable`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Selectable<'a> {
    /// Nothing can be selected (the default).
    #[default]
    None,
    /// The widget is selected as a whole, like an image in text: a
    /// formula, a chip. `user-select` on the node or above it decides
    /// whether the user may select it. [`NativeWidget::copy`] gives it
    /// (asked with the range 0..1).
    Whole,
    /// The widget shows this text, and the user selects ranges of it like
    /// the text of a text node. `user-select` decides.
    /// [`NativeWidget::select_at`] and [`NativeWidget::select_rects`] say
    /// where the text is.
    Text(Cow<'a, str>),
    /// The widget keeps a selection of its own, like a text field: an
    /// editor, a grid of cells. `user-select` does not apply.
    /// [`NativeWidget::copy`] gives the selected part (asked with 0..0).
    Own,
}

/// A widget written in native code. One instance per node, made by the
/// factory given to [`Ui::register_native`] and dropped with the node.
/// Only `paint` is required.
pub trait NativeWidget: Any + Send {
    /// The size the content wants. `available` is the room offered
    /// (`f32::INFINITY`: as much as wanted; 0: as little as possible).
    /// CSS `width`/`height` win over the result. `None`: no size of its own.
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let _ = (cx, available);
        None
    }

    /// Draw the widget in local coordinates. Called only when needed (see
    /// the module docs); do not count on a call per frame.
    fn paint(&mut self, cx: &mut WidgetCx, painter: &mut Painter);

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let _ = (cx, event);
        Handled::No
    }

    /// The mouse cursor at a local position (a `cursor` keyword such as
    /// "grab"). `None`: the node's `cursor` property.
    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        let _ = (x, y);
        None
    }

    /// Properties of the node changed (markup attributes, data bindings,
    /// `set` from any thread). The widget is painted again after this.
    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        let _ = (cx, changed);
    }

    /// The bytes the widget holds outside its own struct (its rows, its
    /// text, its caches), for memory reports (`Ui::memory_usage`). Called
    /// only when someone asks, never in a frame. The default, 0, counts
    /// only the struct itself.
    fn heap_bytes(&self) -> usize {
        0
    }

    /// Describe the parts inside the widget (cells, graph nodes) to screen
    /// readers and tests. Describe what is visible, not a million cells.
    fn access(&self, cx: &WidgetCx, builder: &mut AccessBuilder) {
        let _ = (cx, builder);
    }

    /// Describe the parts inside the widget for tools: the inspector,
    /// `rf-inspect` and tests (see [`crate::regions`]). Called only when a
    /// tool asks, never in a frame. Rectangles are local, as for painting.
    /// Describe what is in view, not a million rows. The default gives the
    /// nodes of [`NativeWidget::access`] as parts, so a widget that
    /// describes itself for screen readers can be inspected at once.
    fn inspect(&self, cx: &WidgetCx, builder: &mut InspectBuilder) {
        access_regions(self, cx, builder);
    }

    /// A tool changes a property that [`NativeWidget::inspect`] gave with
    /// [`InspectBuilder::edit`] or [`InspectBuilder::choice`]. `value` has
    /// the type the property was given with. Change the data the way the
    /// user would (send the same actions, so the app's undo sees it) and
    /// ask for a repaint. `Err` says why it cannot be done.
    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let _ = (cx, value);
        Err(format!("the widget does not change '{name}' of '{part}'"))
    }

    /// True: this widget places its child nodes itself, in
    /// [`NativeWidget::layout`]. Asked once, when the instance is made.
    fn places_children(&self) -> bool {
        false
    }

    /// Place the child nodes (only called when `places_children` is true).
    /// `size` is the widget's content box. Ask a child for the size it wants
    /// with [`Children::measure`], then give it a rectangle in local
    /// coordinates with [`Children::place`]. The engine lays out what is
    /// inside each child for the size given; painting, hit testing, focus
    /// and accessibility follow. A child that is not placed is hidden.
    /// Runs when the layout of the widget is computed again: do not count
    /// on a call per frame.
    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        let _ = (cx, size, children);
    }

    /// True: pointer events over the widget's child nodes come to the
    /// widget too (after the child handled them), and the widget counts as
    /// under the pointer while a child is: for gestures over the children,
    /// like the swipe of a carousel. Asked once, when the instance is made.
    fn sees_child_pointers(&self) -> bool {
        false
    }

    /// True: the widget takes typed text, like a code editor, a terminal
    /// or a grid that starts an edit when the user types. While it has the
    /// focus, [`Ui::takes_text`](crate::Ui::takes_text) is true: app loops
    /// pass typed text to it and turn the input method on, and its keys are
    /// not shortcuts of the app. False (the default) for a viewport, a graph
    /// or a chart: letters and digits stay shortcuts. Asked when the
    /// instance is made and after its properties change (a property may
    /// turn editing on, like `editable` on `math`).
    fn takes_text(&self) -> bool {
        false
    }

    /// For a widget inside a `text`: how far below the top of its content
    /// box the baseline of the text goes (a formula, a chip with a label).
    /// Asked after `measure`. `None`: the bottom of the box sits on the
    /// baseline (or what `vertical-align` says).
    fn baseline(&self) -> Option<f32> {
        None
    }

    /// Run an edit command (copy, cut, paste, select all, undo, redo). It
    /// comes from the edit keys of the platform while the widget has the
    /// focus (the engine maps them: Ctrl+C, Cmd+C, Ctrl+Insert ...), from
    /// rf-widgets' edit menu, a screen reader or `Ui::edit_command`. Copy
    /// and cut give the text with [`WidgetCx::copy_to_clipboard`], paste
    /// asks with [`WidgetCx::request_paste`]. A key whose command is not
    /// used comes as [`Event::Key`] after it. A widget that only copies
    /// needs no code here: the engine copies what [`NativeWidget::copy`]
    /// gives.
    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        let _ = (cx, command);
        Handled::No
    }

    /// Pasted text arrived (the answer to [`WidgetCx::request_paste`], or
    /// `Ui::paste` while this widget has the focus). Default: the same as
    /// typed text ([`Event::Text`]).
    fn paste(&mut self, cx: &mut WidgetCx, text: &str) -> Handled {
        self.event(cx, &Event::Text(text.to_string()))
    }

    /// What the widget offers the user to select and copy. The engine does
    /// the rest: it reads `user-select`, starts the selection on a press,
    /// extends it over the text around the widget, paints it behind the
    /// widget's drawing and copies it (Ctrl+C, the edit menu, Select All,
    /// the primary selection on Linux). Cheap: asked often.
    fn selectable(&self) -> Selectable<'_> {
        Selectable::None
    }

    /// For [`Selectable::Text`]: the byte offset in the text at a local
    /// position (the place between two characters nearest to it).
    fn select_at(&self, cx: &WidgetCx, x: f32, y: f32) -> usize {
        let _ = (cx, x, y);
        0
    }

    /// For [`Selectable::Text`]: where the bytes `start..end` of the text
    /// are, as local rectangles (one per line). The engine paints the
    /// selection there. The default is the whole content box.
    fn select_rects(&self, cx: &WidgetCx, start: usize, end: usize) -> Vec<Rect> {
        let _ = (start, end);
        vec![Rect::new(0.0, 0.0, cx.size().width, cx.size().height)]
    }

    /// The content for the clipboard: the text, and HTML when there is a
    /// richer form. `range` is the selected part: 0..1 for
    /// [`Selectable::Whole`], bytes of the text for [`Selectable::Text`]
    /// (the default gives them), 0..0 for the selection of a
    /// [`Selectable::Own`] widget. `None`: nothing to copy.
    fn copy(&self, cx: &WidgetCx, range: std::ops::Range<usize>) -> Option<Clip> {
        let _ = cx;
        match self.selectable() {
            Selectable::Text(t) => t.get(range).filter(|t| !t.is_empty()).map(|t| Clip { text: t.to_string(), html: None }),
            _ => None,
        }
    }
}

/// The default of [`NativeWidget::inspect`]: the nodes the widget gives
/// screen readers, as parts. An `inspect` of its own may call it too.
pub fn access_regions<W: NativeWidget + ?Sized>(widget: &W, cx: &WidgetCx, builder: &mut InspectBuilder) {
    let mut access = AccessBuilder { node: cx.node(), origin: (0.0, 0.0), open: Vec::new(), done: Vec::new() };
    widget.access(cx, &mut access);
    builder.add_access(&access.finish());
}

/// How the engine measures a child for a widget (frame.rs).
pub(crate) trait ChildSizer {
    /// The border-box size `child` wants in `available` room.
    fn child_size(&self, child: NodeId, available: Size) -> Size;
    /// Did `child` or a node inside it change since it was laid out?
    fn child_changed(&self, child: NodeId) -> bool;
}

/// Where a widget put a child: its border box and its clip, in local
/// coordinates, and how it is drawn there ([`Children::place_with`]).
pub(crate) type Placed = (Rect, Option<Rect>, Option<Placing>);

/// How a placed child is drawn: see [`Children::place_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placing {
    /// Around the middle of the child's box.
    pub matrix: Matrix3d,
    pub opacity: f32,
}

/// How the children a widget placed are drawn together: one eye for all
/// of them, their order, and whether they are moving. Set it with
/// [`Children::set_space`] in `layout`, or with [`WidgetCx::set_child_space`]
/// between layouts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChildSpace {
    /// CSS `perspective` for the placed children: the distance of the eye
    /// from the widget's plane in pixels. `None`: no perspective.
    pub perspective: Option<f32>,
    /// Where the eye looks at, in local coordinates. `None`: the middle
    /// of the content box.
    pub origin: Option<(f32, f32)>,
    /// The children share one 3D space, like the children of a CSS
    /// `transform-style: preserve-3d` node: they are painted from back to
    /// front by the depth of the middle of each box. Children whose planes
    /// cross are drawn in parts, so each one is in front where it is
    /// nearer to the eye, and the child that is nearest to the eye under
    /// the pointer gets it. The children listed in `order` are not part
    /// of the space.
    pub shared: bool,
    /// A child that shows its back is not drawn and not hit (CSS
    /// `backface-visibility: hidden`).
    pub backface_hidden: bool,
    /// The paint order: child indices from back to front. Children that
    /// are not listed come first: in tree order, or with `shared` in the
    /// order of the 3D space. The listed ones are painted after them (the
    /// buttons of a carousel over its slides). `None`: tree order.
    pub order: Option<Vec<usize>>,
    /// The transforms change from frame to frame. The engine then keeps
    /// the picture of each moving child and only moves it (text in it is
    /// gray while it moves, as under an animated CSS transform). Set it
    /// back to false when the motion ends: the children are drawn sharp
    /// again.
    pub animating: bool,
}

/// The child nodes of a widget during [`NativeWidget::layout`].
pub struct Children<'a> {
    nodes: &'a [NodeId],
    sizer: &'a dyn ChildSizer,
    rects: Vec<Option<Placed>>,
    space: Option<ChildSpace>,
}

impl Children<'_> {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The child at `index`, in tree order.
    pub fn node(&self, index: usize) -> NodeId {
        self.nodes[index]
    }

    /// The size (border box) the child wants when offered `available` room:
    /// its CSS `width`/`height` where set (percentages are of `available`),
    /// else the size of its content. `f32::INFINITY` on an axis: as much as
    /// wanted; 0: as little as possible. Zero for a `display: none` child.
    pub fn measure(&self, index: usize, available: Size) -> Size {
        self.nodes.get(index).map_or(Size::default(), |&c| self.sizer.child_size(c, available))
    }

    /// True when the child, or a node inside it, changed since the widget
    /// last placed it (a property, its text, its style), or when it has
    /// no box yet. A widget with many children keeps what it knows about
    /// each child (its size, its place) and asks again only for these:
    /// then a change in one child costs that child.
    pub fn changed(&self, index: usize) -> bool {
        self.nodes.get(index).is_none_or(|&c| self.sizer.child_changed(c))
    }

    /// Put the child's border box at `rect`, in the widget's local
    /// coordinates. The size given wins over the child's CSS size.
    pub fn place(&mut self, index: usize, rect: Rect) {
        if let Some(r) = self.rects.get_mut(index) {
            *r = Some((rect, None, None));
        }
    }

    /// Like [`Children::place`], and draw the child through `transform`
    /// with `opacity` (0 to 1). The transform is a 4 x 4 matrix in the CSS
    /// `matrix3d()` order ([`matrix`] has the functions to make one). It
    /// works around the middle of `rect`, like a CSS `transform` with the
    /// default `transform-origin`, and comes on top of the child's own CSS
    /// `transform` and `opacity`.
    ///
    /// Nothing is styled or laid out for it: the values go straight to
    /// painting and hit testing, and `Ui::node_to_screen` follows. A matrix
    /// that stays in the plane takes the 2D path. A child with opacity 0 is
    /// not drawn and does not get the pointer. To change the values without
    /// a new layout use [`WidgetCx::move_child`]; see [`ChildSpace`] for
    /// perspective, depth order and moving children.
    pub fn place_with(&mut self, index: usize, rect: Rect, transform: Matrix3d, opacity: f32) {
        if let Some(r) = self.rects.get_mut(index) {
            *r = Some((rect, None, Some(Placing { matrix: transform, opacity: opacity.clamp(0.0, 1.0) })));
        }
    }

    /// How the placed children are drawn together (perspective, order,
    /// moving): see [`ChildSpace`]. It stays until it is set again.
    pub fn set_space(&mut self, space: ChildSpace) {
        self.space = Some(space);
    }

    /// Like [`Children::place`], and cut the child (and what is inside it)
    /// at `clip`, a rectangle in the widget's local coordinates: a cell
    /// half under a sticky header shows only its other half, and the
    /// pointer goes to the widget where the child is cut away.
    pub fn place_clipped(&mut self, index: usize, rect: Rect, clip: Rect) {
        if let Some(r) = self.rects.get_mut(index) {
            *r = Some((rect, Some(clip), None));
        }
    }
}

/// A new property for [`Ui::register_native`]. Use `flags::LAYOUT` (with
/// [`PropDesc`] directly) for a property that changes the measured size.
pub fn prop(name: &str, kind: rf_core::Kind, default: impl Into<Value>) -> PropDesc {
    PropDesc { name: name.into(), kind, default: default.into(), flags: rf_core::flags::PAINT, category: String::new(), doc: String::new() }
}

// ---- text ------------------------------------------------------------------

/// Fonts and the text layout cache: what text needs in every callback.
#[derive(Clone, Copy)]
pub(crate) struct TextEnv<'a> {
    pub fonts: &'a FontCollection,
    pub set: Option<FontSet>,
    pub cache: &'a RefCell<TextCache>,
}

impl TextEnv<'_> {
    fn layout(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextLayout {
        let inner = match self.set {
            Some(set) => self.cache.borrow_mut().plain(self.fonts, &set, text, style, max_width),
            None => Arc::new(rf_text::TextLayout::default()),
        };
        TextLayout { inner }
    }
}

/// Text shaped with the engine's fonts: measure it, draw it
/// ([`Painter::draw_text`]) and find characters in it.
#[derive(Clone, Debug)]
pub struct TextLayout {
    inner: Arc<rf_text::TextLayout>,
}

impl TextLayout {
    pub fn width(&self) -> f32 {
        self.inner.width
    }
    pub fn height(&self) -> f32 {
        self.inner.height
    }
    pub fn size(&self) -> Size {
        Size::new(self.inner.width, self.inner.height)
    }
    pub fn line_count(&self) -> usize {
        self.inner.lines.len()
    }
    /// The byte offset of the character boundary nearest to a point
    /// (relative to the top left of the text).
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        self.inner.hit_test(x, y)
    }
    /// Where a caret at byte `offset` goes: (x, top, height).
    pub fn caret(&self, offset: usize) -> (f32, f32, f32) {
        self.inner.caret(offset.min(self.inner.text_len))
    }
    /// Byte length of the text.
    pub fn text_len(&self) -> usize {
        self.inner.text_len
    }
    /// Line `index` (None past the last line).
    pub fn line(&self, index: usize) -> Option<TextLine> {
        let l = self.inner.lines.get(index)?;
        Some(TextLine { start: l.start, end: l.end, top: l.top, height: l.height, baseline: l.baseline, width: l.width })
    }
    /// The rectangles that cover the bytes `start..end`, one per line
    /// (relative to the top left of the text): what a selection paints.
    pub fn selection_rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut out = Vec::new();
        if start < end {
            let block = rf_text::TextBlock::single(self.inner.clone());
            crate::textfield::range_rects(&block, (start, end.min(self.inner.text_len)), (f32::MIN, f32::MAX), None, |r| out.push(r));
        }
        out
    }
}

/// One line of a [`TextLayout`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLine {
    /// Byte range of the line in the text. For a wrapped line `end` is the
    /// start of the next line; else it is the place of the line break.
    pub start: usize,
    pub end: usize,
    /// Top of the line, from the top of the text.
    pub top: f32,
    pub height: f32,
    /// The baseline, from the top of the text.
    pub baseline: f32,
    /// Width without trailing spaces.
    pub width: f32,
}

// ---- the widget context ----------------------------------------------------

/// What a widget asked for during a callback. Applied after it returns.
#[derive(Default)]
pub(crate) struct Outbox {
    repaint: bool,
    relayout: bool,
    frame: bool,
    focus: Option<bool>,
    capture: Option<bool>,
    actions: Vec<Action>,
    sets: Vec<(Atom, Value)>,
    /// The caret area for the input method: set (Some(Some)) or cleared.
    ime: Option<Option<Rect>>,
    /// `request_tick` and `request_tick_at`: when the next tick is due
    /// (0: with the next frame).
    tick: Option<f64>,
    /// `move_child`: (child index, how it is drawn).
    moves: Vec<(usize, Placing)>,
    /// `set_child_space`.
    space: Option<ChildSpace>,
    /// What the widget asks of the clipboard (clipboard.rs).
    clipboard: Vec<ClipboardRequest>,
    /// The widget's selection changed (for the primary selection).
    selection_changed: bool,
    /// `set_on`: properties of other nodes.
    sets_on: Vec<(NodeId, Atom, Value)>,
    /// `request_repaint_of`: other native widgets to paint again.
    repaints: Vec<NodeId>,
}

impl Outbox {
    fn is_empty(&self) -> bool {
        !(self.repaint || self.relayout || self.frame || self.selection_changed)
            && self.focus.is_none()
            && self.capture.is_none()
            && self.actions.is_empty()
            && self.sets.is_empty()
            && self.ime.is_none()
            && self.tick.is_none()
            && self.moves.is_empty()
            && self.space.is_none()
            && self.clipboard.is_empty()
            && self.sets_on.is_empty()
            && self.repaints.is_empty()
    }
}

/// Which CSS variables a widget last read: see [`WidgetCx::vars_changed`].
#[derive(Clone, Default)]
pub struct VarsStamp(Option<Arc<Vars>>);

/// The widget's view of its node and the UI during a callback.
pub struct WidgetCx<'a> {
    node: NodeId,
    ctx: &'a Context,
    text: TextEnv<'a>,
    style: Option<&'a ComputedStyle>,
    vars: Option<&'a Arc<Vars>>,
    /// What the stylesheets gave the node (for `transition`).
    sheet: Option<&'a crate::frame::Sheet>,
    size: Size,
    scale: f32,
    now: f64,
    focused: bool,
    focus_within: bool,
    /// The focus shows (`:focus-visible`): it came from the keyboard or code.
    focus_visible: bool,
    /// `disabled` or `inert` here or above.
    disabled: bool,
    /// How scrolling feels (`Ui::scroll_config`): for the widget's own scroll bars.
    scroll: crate::ScrollConfig,
    /// Measures child nodes; only while measuring and laying out.
    sizer: Option<&'a dyn ChildSizer>,
    /// The edit keys and the clipboard settings of the UI (in event callbacks).
    edit: EditEnv,
    /// The laid-out tree: for `rect_of`, `style_of` and `var_of`. None
    /// while the layout is computed (the boxes are not final then).
    frame: Option<&'a crate::frame::FrameState>,
    /// The node under the pointer (in event callbacks).
    pointer: Option<NodeId>,
    out: &'a mut Outbox,
}

impl WidgetCx<'_> {
    pub fn node(&self) -> NodeId {
        self.node
    }

    /// The tree and reflection, read only.
    pub fn context(&self) -> &Context {
        self.ctx
    }

    /// How the app runs: release, debug or editor (`Ui::mode`). A widget
    /// can show editor handles or debug read-outs with it; the UI paints
    /// every widget again when the mode changes.
    pub fn mode(&self) -> crate::Mode {
        self.ctx.mode()
    }

    /// An atom for a name (keep it to compare with `props_changed`).
    pub fn atom(&self, name: &str) -> Atom {
        self.ctx.intern(name)
    }

    /// A property of the node: what was set, else the type's default.
    pub fn prop(&self, name: &str) -> Value {
        self.ctx.lookup_atom(name).map_or(Value::Null, |a| self.prop_atom(a))
    }

    /// Like [`WidgetCx::prop`] with an atom (no name lookup).
    pub fn prop_atom(&self, name: Atom) -> Value {
        self.ctx.get(self.node, name).unwrap_or(Value::Null)
    }

    /// A number property (0 when it is not a number).
    pub fn prop_f32(&self, name: &str) -> f32 {
        match self.prop(name) {
            Value::Float(f) => f as f32,
            Value::Int(i) => i as f32,
            Value::Length(l) => l.value,
            _ => 0.0,
        }
    }

    pub fn prop_bool(&self, name: &str) -> bool {
        self.prop(name) == Value::Bool(true)
    }

    /// A string property ("" when it is not a string).
    pub fn prop_string(&self, name: &str) -> Arc<str> {
        match self.prop(name) {
            Value::String(s) => s,
            _ => Arc::from(""),
        }
    }

    /// A color property, straight alpha 0xAARRGGBB (0 when it is not a color).
    pub fn prop_color(&self, name: &str) -> u32 {
        match self.prop(name) {
            Value::Color(c) => c,
            _ => 0,
        }
    }

    /// Size of the content box from the last layout (zero while measuring).
    pub fn size(&self) -> Size {
        self.size
    }

    /// Device pixels per logical pixel.
    pub fn pixel_scale(&self) -> f32 {
        self.scale
    }

    /// The size in device pixels at which a frame at `scale` (device
    /// pixels per logical pixel, the window's) shows the content box: the
    /// distance between its edges rounded to whole pixels, as the GPU draws
    /// it ([`rf_render::gpu::shown_size`]). A render target of this size,
    /// painted over the content box, is shown 1:1: sharp at every display
    /// scale. Scroll offsets and transforms above the node are not
    /// counted. Before the first layout: the size times the scale.
    pub fn pixel_size(&self, scale: f32) -> (u32, u32) {
        match self.frame.and_then(|f| f.layout(self.node)) {
            Some(l) => rf_render::gpu::shown_size(l.content.x, l.content.y, l.content.width, l.content.height, scale),
            None => (((self.size.width * scale).round() as u32).max(1), ((self.size.height * scale).round() as u32).max(1)),
        }
    }

    /// The UI clock in seconds (`Ui::now`).
    pub fn time(&self) -> f64 {
        self.now
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// The focus is on the node and it shows (CSS `:focus-visible`): it
    /// came from the keyboard or from code, not from a press.
    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }

    /// The node is `disabled` or `inert`, or below such a node: it gets no
    /// input. For `paint` (CSS dims the node with `:disabled`; a widget
    /// may also leave out what only a live widget shows, like a caret).
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Draw the focus ring around a part of the widget (the active cell,
    /// the focused key), when the focus shows ([`WidgetCx::focus_visible`]);
    /// else nothing is drawn. The ring is the skin's: the color
    /// `--rf-focus-ring` (else `--rf-accent`) and the width `--rf-focus-ring-width`
    /// (else 2). For a ring around the whole node, use CSS:
    /// `my-widget:focus-visible { outline: ... }`. True when it was drawn.
    pub fn focus_ring(&self, painter: &mut Painter, rect: Rect, radius: f32) -> bool {
        if !self.focus_visible {
            return false;
        }
        let accent = self.color_var("--rf-accent", 0xFF4A_8CFF);
        let color = self.color_var("--rf-focus-ring", accent);
        let width = self.var("--rf-focus-ring-width").and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|w| *w > 0.0).unwrap_or(2.0);
        painter.border(rect, radius, width, color);
        true
    }

    /// How scrolling feels (`Ui::scroll_config`): reduced motion, and
    /// whether a click on a scroll bar's track jumps there.
    pub fn scroll_config(&self) -> crate::ScrollConfig {
        self.scroll
    }

    /// The look of the widget's own scroll bars from the CSS variables at
    /// the node: `--<prefix>scrollbar-*` over `base` (see
    /// [`crate::scrollbar::ScrollbarStyle::read`]).
    pub fn scrollbar_style(&self, prefix: &str, base: crate::scrollbar::ScrollbarStyle) -> crate::scrollbar::ScrollbarStyle {
        crate::scrollbar::ScrollbarStyle::read(|n| self.var(n), prefix, base)
    }

    /// The node's computed style (None before the first layout).
    pub fn style(&self) -> Option<&ComputedStyle> {
        self.style
    }

    /// The node's computed font and text color (CSS `color`, `font-size`...).
    pub fn text_style(&self) -> TextStyle {
        self.style.map_or(TextStyle::ROOT, |s| s.text)
    }

    /// A CSS variable in effect at the node (`--rf-accent`): how themes reach
    /// native code.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars?.get(name).map(|s| s.as_str())
    }

    /// How the node's CSS `transition` moves `property` (a property name
    /// like `transform` or `opacity`; an `all` entry counts): its times
    /// and its curve. `None`: the node has no transition for it (also
    /// before the node's first layout, and without the `animations`
    /// feature).
    ///
    /// For a widget that moves a part itself: it takes the motion from
    /// CSS, so a skin changes it like any transition.
    ///
    /// ```ignore
    /// // carousel { transition: transform 300ms ease-out }
    /// let timing = cx.transition("transform");
    /// self.kinetic.glide(cx.time(), from, to, timing, cx.reduced_motion());
    /// ```
    pub fn transition(&self, property: &str) -> Option<crate::TransitionTiming> {
        let text = crate::frame::transition_text(self.ctx, self.node, self.sheet)?;
        crate::animate::timing_of(&text, property)
    }

    /// True when the CSS variables at the node may differ from the ones
    /// `stamp` remembers; `stamp` then remembers the new ones. A widget
    /// that reads many variables keeps the parsed values and reads them
    /// again only when this is true, not at every paint:
    ///
    /// ```ignore
    /// if self.skin.is_none() || cx.vars_changed(&mut self.stamp) {
    ///     self.skin = Some(Skin::read(cx));
    /// }
    /// ```
    pub fn vars_changed(&self, stamp: &mut VarsStamp) -> bool {
        let same = match (&stamp.0, self.vars) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            stamp.0 = self.vars.cloned();
        }
        !same
    }

    /// The border box of a node below this widget, in the widget's local
    /// coordinates: where layout put it. A widget that draws between its
    /// children reads its anchor points here (the ports of a node graph,
    /// the ends of a connector line). Scroll offsets and transforms of
    /// nodes between the two are not applied. `None`: the node has no box
    /// (hidden, or not laid out yet), or the layout is being computed
    /// right now (in `measure` and `layout`).
    pub fn rect_of(&self, node: NodeId) -> Option<Rect> {
        let frame = self.frame?;
        let (own, l) = (frame.layout(self.node)?, frame.layout(node)?);
        Some(Rect::new(l.rect.x - own.content.x, l.rect.y - own.content.y, l.rect.width, l.rect.height))
    }

    /// The computed style of another node (a child that carries the look
    /// of something this widget draws: the color of a wire). `None` while
    /// the layout is computed.
    pub fn style_of(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.frame?.layout(node).map(|l| &*l.style)
    }

    /// A CSS variable in effect at another node (see [`WidgetCx::var`]).
    /// `None` while the layout is computed.
    pub fn var_of(&self, node: NodeId, name: &str) -> Option<&str> {
        self.frame?.vars_of(node)?.get(name).map(|s| s.as_str())
    }

    /// The node under the pointer, in pointer events: this node or a node
    /// below it. A widget that sees the pointer over its children
    /// ([`NativeWidget::sees_child_pointers`]) reads here which one it is.
    pub fn pointer_target(&self) -> Option<NodeId> {
        self.pointer
    }

    /// A CSS variable as a color, or `fallback`.
    pub fn color_var(&self, name: &str, fallback: u32) -> u32 {
        self.var(name).and_then(|v| rf_core::value::parse_color(v.trim())).unwrap_or(fallback)
    }

    /// The fonts of the UI: for a widget that places glyphs itself
    /// ([`Painter::glyphs`]).
    pub fn fonts(&self) -> &FontCollection {
        self.text.fonts
    }

    /// The font the engine draws text of `style` with (its `font-family`,
    /// weight and slant). `None`: the UI has no fonts.
    pub fn font(&self, style: &TextStyle) -> Option<FontId> {
        self.text.set.map(|set| crate::frame::font_for(self.text.fonts, &set, style))
    }

    /// Shape text with the engine's fonts. `max_width`: wrap there.
    pub fn text_layout(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextLayout {
        self.text.layout(text, style, max_width)
    }

    /// Set a property of another node: a child that is part of this
    /// widget (the place of a node the user dragged, its `selected`
    /// state), or a widget this one works with (a minimap that moves the
    /// view of its graph). Applied after the callback, like
    /// [`WidgetCx::set`].
    pub fn set_on(&mut self, node: NodeId, name: &str, value: impl Into<Value>) {
        let atom = self.ctx.intern(name);
        self.out.sets_on.push((node, atom, value.into()));
    }

    /// Ask another native widget to paint again: one that shows what this
    /// widget holds (a minimap, a ruler beside a canvas).
    pub fn request_repaint_of(&mut self, node: NodeId) {
        self.out.repaints.push(node);
    }

    /// True when the CSS variables at `node` may differ from the ones
    /// `stamp` remembers (see [`WidgetCx::vars_changed`]): for a widget
    /// that keeps the look of each child it draws for.
    pub fn vars_changed_of(&self, node: NodeId, stamp: &mut VarsStamp) -> bool {
        let now = self.frame.and_then(|f| f.vars_of(node));
        let same = match (&stamp.0, now) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            stamp.0 = now.cloned();
        }
        !same
    }

    /// The node's child nodes, in tree order.
    pub fn children(&self) -> &[NodeId] {
        self.ctx.node(self.node).map_or(&[], |n| &n.children)
    }

    /// The size a child node wants when offered `available` room (see
    /// [`Children::measure`]). Works in `measure` and `layout`, for widgets
    /// that place their children; zero elsewhere.
    pub fn measure_child(&self, child: NodeId, available: Size) -> Size {
        self.sizer.map_or(Size::default(), |s| s.child_size(child, available))
    }

    /// Tell the input method where the caret is (local coordinates), so
    /// its candidate window opens next to it: `Ui::ime_area` returns the
    /// rectangle in window coordinates while this widget has the focus.
    /// Call it again when the caret moves.
    pub fn set_ime_area(&mut self, caret: Rect) {
        self.out.ime = Some(Some(caret));
    }

    /// Forget the caret area (`Ui::ime_area` is None again).
    pub fn clear_ime_area(&mut self) {
        self.out.ime = Some(None);
    }

    /// Paint again before the next frame is shown.
    pub fn request_repaint(&mut self) {
        self.out.repaint = true;
    }

    /// Measure and lay out again (the wanted size changed).
    pub fn request_layout(&mut self) {
        self.out.relayout = true;
    }

    /// Ask for an [`Event::Frame`] with the next frame (animation). Ask
    /// again from that event to keep going; `Ui::is_animating` stays true.
    pub fn request_frame(&mut self) {
        self.out.frame = true;
    }

    /// Ask for an [`Event::Frame`] with the next frame, like
    /// [`WidgetCx::request_frame`], but the widget is not painted again
    /// for it. For a widget that only moves its children
    /// ([`WidgetCx::move_child`]): what it drew itself stays.
    pub fn request_tick(&mut self) {
        self.out.tick = Some(0.0);
    }

    /// Ask for an [`Event::Frame`] when the UI clock ([`WidgetCx::time`])
    /// reaches `time`: a timer. Nothing is painted for it and the app can
    /// sleep until then (`Ui::next_frame_in`). A widget has one timer: a
    /// new request replaces the old one.
    pub fn request_tick_at(&mut self, time: f64) {
        self.out.tick = Some(time.max(f64::MIN_POSITIVE));
    }

    /// Change how a child placed with [`Children::place_with`] is drawn:
    /// its transform and opacity, with the same meaning as there. No
    /// layout and no style work follows, and neither the widget nor the
    /// child is painted again: with [`ChildSpace::animating`] the kept
    /// picture of the child is moved. The child keeps its rectangle; one
    /// that is not placed stays hidden.
    pub fn move_child(&mut self, index: usize, transform: Matrix3d, opacity: f32) {
        self.out.moves.push((index, Placing { matrix: transform, opacity: opacity.clamp(0.0, 1.0) }));
    }

    /// [`Children::set_space`] between layouts.
    pub fn set_child_space(&mut self, space: ChildSpace) {
        self.out.space = Some(space);
    }

    /// The user asked for less motion (`Ui::set_reduced_motion`).
    pub fn reduced_motion(&self) -> bool {
        self.scroll.reduced_motion
    }

    /// The keyboard focus is on the node or on a node inside it.
    pub fn focus_within(&self) -> bool {
        self.focus_within
    }

    /// The edit command of a key press (copy, paste, undo...), with the
    /// UI's key table: Cmd+C on macOS, Ctrl+C or Ctrl+Insert on Windows
    /// and Linux (see `renderfi::EditKeys`). Map keys with this before
    /// your own shortcuts, so every editable widget has the same keys.
    pub fn edit_command(&self, key: &Key, mods: Modifiers) -> Option<EditCommand> {
        self.edit.keys.command(key, mods)
    }

    /// The UI's key table (`Ui::set_edit_keys`): `Mac` (Cmd) or `Pc`
    /// (Ctrl). A widget with shortcuts of its own follows it.
    pub fn edit_keys(&self) -> crate::EditKeys {
        self.edit.keys
    }

    /// True when the UI serves copy, cut and paste (`Ui::set_clipboard_keys`).
    /// When false, the app does: send your copy and paste events only.
    pub fn clipboard_keys(&self) -> bool {
        self.edit.clipboard
    }

    /// True when the host has a primary selection (X11, Wayland): a middle
    /// click then pastes it ([`WidgetCx::request_primary_paste`]).
    pub fn primary_selection(&self) -> bool {
        self.edit.primary
    }

    /// Put text on the clipboard (the host does it after the event). Does
    /// nothing when the app serves the clipboard itself
    /// ([`WidgetCx::clipboard_keys`] is false).
    pub fn copy_to_clipboard(&mut self, text: String) {
        self.copy_clip(Clip { text, html: None });
    }

    /// [`WidgetCx::copy_to_clipboard`] with a richer form next to the text
    /// (`clip.html` goes as `text/html`).
    pub fn copy_clip(&mut self, clip: Clip) {
        if self.edit.clipboard {
            self.out.clipboard.push(ClipboardRequest::Set { primary: false, clip });
        }
    }

    /// Ask for the clipboard: the text comes to [`NativeWidget::paste`].
    /// Does nothing when the app serves the clipboard itself.
    pub fn request_paste(&mut self) {
        if self.edit.clipboard {
            self.out.clipboard.push(ClipboardRequest::Paste { primary: false, rich: false });
        }
    }

    /// Ask for the primary selection (a middle click): the text comes to
    /// [`NativeWidget::paste`]. Does nothing without a primary selection.
    pub fn request_primary_paste(&mut self) {
        if self.edit.primary {
            self.out.clipboard.push(ClipboardRequest::Paste { primary: true, rich: false });
        }
    }

    /// The selection changed: once the mouse button is up, the UI asks
    /// `NativeWidget::selected_text` for the primary selection. Cheap;
    /// call it at every change.
    pub fn selection_changed(&mut self) {
        self.out.selection_changed = true;
    }

    /// Take the keyboard focus.
    pub fn focus(&mut self) {
        self.out.focus = Some(true);
    }

    /// Give the keyboard focus up.
    pub fn blur(&mut self) {
        self.out.focus = Some(false);
    }

    /// Get all pointer moves and releases until every button is up (a used
    /// press does this by itself).
    pub fn capture_pointer(&mut self) {
        self.out.capture = Some(true);
    }

    pub fn release_pointer(&mut self) {
        self.out.capture = Some(false);
    }

    /// Send an action to the app: it comes out of `Ui::input` (or
    /// `Ui::take_actions`) with event "emit", this node and `payload`.
    pub fn emit(&mut self, name: &str, payload: impl Into<Value>) {
        self.out.actions.push(Action { name: Arc::from(name), event: "emit", node: self.node, target: self.node, payload: payload.into(), ..Default::default() });
    }

    /// Send the action of one of the node's event handlers, as the engine
    /// does for its own editable nodes: `fire("input", "insertText")` sends
    /// the action that `on-input` names, with the event "input". For an
    /// editor: `beforeinput`, `input`, `selectionchange`, `change`.
    /// Nothing when the node has no such handler.
    pub fn fire(&mut self, event: &'static str, payload: impl Into<Value>) {
        let name = self.prop_string(&format!("on-{event}"));
        if !name.is_empty() {
            self.out.actions.push(Action { name, event, node: self.node, target: self.node, payload: payload.into(), ..Default::default() });
        }
    }

    /// Set a property of the node (so bindings and CSS selectors see state
    /// the user changed, like a zoom level).
    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.out.sets.push((self.ctx.intern(name), value.into()));
    }
}

// ---- painting --------------------------------------------------------------

/// Draws a widget in local coordinates. The output is display-list
/// commands, the same on the CPU and GPU backends.
pub struct Painter<'a> {
    dl: &'a mut DisplayList,
    text: TextEnv<'a>,
    images: &'a HashMap<String, Arc<Image>>,
    vectors: &'a crate::vectors::VectorStore,
    /// Local to window coordinates, with the transforms pushed so far.
    cur: Transform,
    stack: Vec<Transform>,
    /// `cur` only moves and scales (no rotation, no flip).
    simple: bool,
    opacity: f32,
    scale: f32,
    clips: u32,
}

fn is_simple(t: &Transform) -> bool {
    t[1] == 0.0 && t[2] == 0.0 && t[0] > 0.0 && t[3] > 0.0
}

fn stroke_style(width: f32) -> StrokeStyle {
    StrokeStyle { width, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 }
}

impl Painter<'_> {
    #[inline]
    fn map(&self, r: Rect) -> Rect {
        let t = &self.cur;
        Rect::new(r.x * t[0] + t[4], r.y * t[3] + t[5], r.width * t[0], r.height * t[3])
    }

    #[inline]
    fn color(&self, c: u32) -> u32 {
        with_opacity(c, self.opacity)
    }

    /// A path made for this paint only (backends do not keep it).
    fn temp_path(verbs: Vec<PathVerb>) -> Arc<Path> {
        let mut p = Path::new(verbs);
        p.set_volatile(true);
        Arc::new(p)
    }

    /// A filled rectangle. Colors are straight alpha 0xAARRGGBB.
    #[inline]
    pub fn rect(&mut self, rect: Rect, color: u32) {
        self.rounded_rect(rect, 0.0, color);
    }

    #[inline]
    pub fn rounded_rect(&mut self, rect: Rect, radius: f32, color: u32) {
        if self.simple {
            self.dl.rect(self.map(rect), radius * self.cur[0], Fill::Solid(self.color(color)));
        } else {
            let fill = Fill::Solid(self.color(color));
            self.turned(|dl| dl.rect(rect, radius, fill));
        }
    }

    /// A rectangle filled with a gradient from `top` to `bottom`.
    pub fn gradient_rect(&mut self, rect: Rect, radius: f32, top: u32, bottom: u32) {
        let (top, bottom) = (self.color(top), self.color(bottom));
        if self.simple {
            self.dl.rect(self.map(rect), radius * self.cur[0], Fill::VerticalGradient(top, bottom));
        } else {
            self.turned(|dl| dl.rect(rect, radius, Fill::VerticalGradient(top, bottom)));
        }
    }

    /// A border drawn inside `rect`, `width` wide.
    pub fn border(&mut self, rect: Rect, radius: f32, width: f32, color: u32) {
        let color = self.color(color);
        if self.simple {
            self.dl.border(self.map(rect), radius * self.cur[0], width * self.cur[0], color);
        } else {
            self.turned(|dl| dl.border(rect, radius, width, color));
        }
    }

    /// A blurred shadow of a rounded box (like CSS `box-shadow`).
    pub fn shadow(&mut self, rect: Rect, radius: f32, blur: f32, color: u32) {
        let color = self.color(color);
        if self.simple {
            let k = self.cur[0];
            self.dl.shadow(self.map(rect), radius * k, blur * k, color);
        } else {
            self.turned(|dl| dl.shadow(rect, radius, blur, color));
        }
    }

    /// Draw in local coordinates through the display list's own transform
    /// (for rotated and flipped drawing; the fast path maps rectangles itself).
    fn turned(&mut self, draw: impl FnOnce(&mut DisplayList)) {
        self.dl.push_transform(self.cur, false);
        draw(self.dl);
        self.dl.pop_transform();
    }

    /// The box around `rect` after the current transform.
    fn bounds(&self, r: Rect) -> Rect {
        if self.simple {
            return self.map(r);
        }
        let t = &self.cur;
        let pt = |x: f32, y: f32| (x * t[0] + y * t[2] + t[4], x * t[1] + y * t[3] + t[5]);
        let ps = [pt(r.x, r.y), pt(r.x + r.width, r.y), pt(r.x, r.y + r.height), pt(r.x + r.width, r.y + r.height)];
        let (x0, y0) = ps.iter().fold((f32::MAX, f32::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
        let (x1, y1) = ps.iter().fold((f32::MIN, f32::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// One line of text with its top left corner at (x, y). Returns its
    /// width. The style is usually [`WidgetCx::text_style`], changed as needed.
    pub fn text(&mut self, text: &str, style: &TextStyle, x: f32, y: f32) -> f32 {
        let layout = self.text.layout(text, style, None);
        self.draw_text(&layout, x, y, style.color);
        layout.width()
    }

    /// Draw text shaped before ([`WidgetCx::text_layout`], [`Painter::text_layout`]).
    pub fn draw_text(&mut self, layout: &TextLayout, x: f32, y: f32, color: u32) {
        self.glyphs(color, layout.inner.glyphs.iter().map(|g| (g.font, g.glyph, x + g.x, y + g.y, g.size)));
    }

    /// Glyphs the widget placed itself: (font, glyph, x, y, size), with
    /// the glyph's origin on its baseline at (x, y) and `size` pixels per
    /// em. One draw command, like a run of text. For glyphs that no text
    /// layout gives: the parts of a stretched bracket, music, icons of a
    /// symbol font. Every glyph the painter draws goes through here.
    pub fn glyphs(&mut self, color: u32, glyphs: impl IntoIterator<Item = (FontId, GlyphId, f32, f32, f32)>) {
        let color = self.color(color);
        // moved and scaled glyphs are placed here; turned ones go through
        // the display list's transform
        let t = if self.simple { self.cur } else { IDENTITY };
        let glyphs = glyphs.into_iter().map(|(font, glyph, x, y, size)| GlyphInstance { font, glyph, x: x * t[0] + t[4], y: y * t[3] + t[5], size: size * t[0] }).collect();
        if self.simple {
            self.dl.glyphs(color, glyphs);
        } else {
            self.turned(|dl| dl.glyphs(color, glyphs));
        }
    }

    /// Draw text in several colors: `runs` holds (end byte, color) in
    /// order, each run from the end of the one before (syntax colors).
    /// Bytes past the last run take its color. One shaping, one glyph run
    /// per color change.
    pub fn draw_text_runs(&mut self, layout: &TextLayout, x: f32, y: f32, runs: &[(usize, u32)]) {
        let Some(&(_, last)) = runs.last() else { return };
        let (mut run, mut cur, mut out) = (0, None, Vec::new());
        for g in &layout.inner.glyphs {
            // glyphs follow the text order, so the run only moves forward
            // (a cluster before the current run, as a ligature may give, keeps it)
            while run + 1 < runs.len() && runs[run].0 <= g.cluster {
                run += 1;
            }
            let color = if runs[run].0 > g.cluster { runs[run].1 } else { last };
            if let Some(c) = cur.filter(|c| *c != color) {
                self.glyphs(c, std::mem::take(&mut out));
            }
            cur = Some(color);
            out.push((g.font, g.glyph, x + g.x, y + g.y, g.size));
        }
        if let Some(c) = cur {
            self.glyphs(c, out);
        }
    }

    /// Draw an image the widget keeps itself (pixels it makes, such as a
    /// minimap) scaled into `rect`. Keep the `Arc` between paints and make
    /// a changed picture with `Image::next`: backends keep the upload by
    /// the image's id and version.
    pub fn draw_image(&mut self, image: &Arc<Image>, rect: Rect) {
        if self.simple {
            self.dl.image(self.map(rect), image.clone());
        } else {
            let img = image.clone();
            self.turned(|dl| dl.image(rect, img));
        }
    }

    /// Shape text (the same as [`WidgetCx::text_layout`]).
    pub fn text_layout(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextLayout {
        self.text.layout(text, style, max_width)
    }

    /// Fill and/or stroke a path. Keep the `Arc<Path>` between paints when
    /// the shape stays the same: backends cache it by its id.
    pub fn path(&mut self, path: &Arc<Path>, fill: Option<Paint>, stroke: Option<(Paint, f32)>) {
        let fade = |p: Paint, op: f32| match p {
            Paint::Solid(c) => Paint::Solid(with_opacity(c, op)),
            other => other,
        };
        let fill = fill.map(|p| (fade(p, self.opacity), FillRule::NonZero));
        let stroke = stroke.map(|(p, w)| (fade(p, self.opacity), stroke_style(w)));
        self.dl.path(path.clone(), self.cur, fill, stroke);
    }

    /// Stroke a path with a full stroke style: caps, joins and dashes
    /// (`dash` is on and off lengths; `dash_offset` moves the pattern, so
    /// a value that follows the clock makes the dashes run). One path can
    /// hold many lines (a `MoveTo` starts each): the whole batch is one
    /// draw command. Keep the `Arc<Path>` between paints when it stays.
    pub fn stroke_path(&mut self, path: &Arc<Path>, paint: Paint, style: StrokeStyle) {
        let paint = match paint {
            Paint::Solid(c) => Paint::Solid(with_opacity(c, self.opacity)),
            other => other,
        };
        self.dl.path(path.clone(), self.cur, None, Some((paint, style)));
    }

    /// Fill a shape made for this paint.
    pub fn fill(&mut self, verbs: Vec<PathVerb>, color: u32) {
        self.path(&Self::temp_path(verbs), Some(Paint::Solid(color)), None);
    }

    /// Stroke a shape made for this paint (round joins and caps).
    pub fn stroke(&mut self, verbs: Vec<PathVerb>, color: u32, width: f32) {
        self.path(&Self::temp_path(verbs), None, Some((Paint::Solid(color), width)));
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: u32, width: f32) {
        self.stroke(vec![PathVerb::MoveTo(x0, y0), PathVerb::LineTo(x1, y1)], color, width);
    }

    /// An app image (`Ui::set_image`) scaled into `rect`. False: no such image.
    pub fn image(&mut self, name: &str, rect: Rect) -> bool {
        match self.images.get(name) {
            Some(img) => {
                let (img, opacity) = (img.clone(), self.opacity);
                if self.simple {
                    self.dl.image_with_opacity(self.map(rect), img, opacity);
                } else {
                    self.turned(|dl| dl.image_with_opacity(rect, img, opacity));
                }
                true
            }
            None => false,
        }
    }

    /// An SVG fitted and centered in `rect`: a name registered with
    /// `Ui::add_svg`, or inline source (`<svg ...>`). `color` is its
    /// `currentColor`. False: no such image, or the source is broken.
    /// A skin can hand a widget its icons this way (a CSS variable holds
    /// the name or the source).
    pub fn svg(&mut self, src: &str, rect: Rect, color: u32) -> bool {
        let Ok(v) = self.vectors.get(src) else { return false };
        let opacity = self.opacity;
        if self.simple {
            v.draw(self.dl, self.map(rect), color, opacity);
        } else {
            self.turned(|dl| v.draw(dl, rect, color, opacity));
        }
        true
    }

    /// A canvas drawing with its origin at (x, y).
    pub fn drawing(&mut self, drawing: &Drawing, x: f32, y: f32) {
        let t = mul(&self.cur, &[1.0, 0.0, 0.0, 1.0, x, y]);
        Prepared::new(drawing, true).draw_with(self.dl, t, self.opacity);
    }

    /// Cut what is drawn next to a (rounded) rectangle, until `pop_clip`.
    /// Under rotation the clip is the box around the turned rectangle.
    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.dl.push_clip(self.bounds(rect), radius * self.cur[0].abs());
        self.clips += 1;
    }

    pub fn pop_clip(&mut self) {
        if self.clips > 0 {
            self.clips -= 1;
            self.dl.pop_clip();
        }
    }

    /// Map what is drawn next through `t` (a b c d e f: x' = a x + c y + e,
    /// y' = b x + d y + f), inside the transforms pushed before.
    pub fn push_transform(&mut self, t: Transform) {
        self.stack.push(self.cur);
        self.cur = mul(&self.cur, &t);
        self.simple = is_simple(&self.cur);
    }

    /// Move the origin: `push_transform` of a translation.
    pub fn push_translate(&mut self, x: f32, y: f32) {
        self.push_transform([1.0, 0.0, 0.0, 1.0, x, y]);
    }

    /// Zoom about the origin: `push_transform` of a scale.
    pub fn push_scale(&mut self, k: f32) {
        self.push_transform([k, 0.0, 0.0, k, 0.0, 0.0]);
    }

    pub fn pop_transform(&mut self) {
        if let Some(t) = self.stack.pop() {
            self.cur = t;
            self.simple = is_simple(&self.cur);
        }
    }

    /// Device pixels per logical pixel (for hairlines: `1.0 / pixel_scale`).
    pub fn pixel_scale(&self) -> f32 {
        self.scale
    }

    /// Commands recorded so far (a measure of how much the widget draws).
    pub fn len(&self) -> usize {
        self.dl.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dl.is_empty()
    }
}

// ---- accessibility ---------------------------------------------------------

/// The role of a stand-in for a child node ([`AccessBuilder::embed`]);
/// access.rs puts the child's own nodes there.
pub(crate) const EMBED: &str = "\u{1}embed";

/// Builds the accessibility subtree inside a widget: `begin` a node, add
/// what it has, `end` it. Nodes begun before `end` are its children.
pub struct AccessBuilder {
    node: NodeId,
    origin: (f32, f32),
    open: Vec<AccessNode>,
    done: Vec<AccessNode>,
}

/// Action names live as long as the program (accessibility trees hold
/// `&'static str`): each new name is kept once.
fn static_name(name: &str) -> &'static str {
    const KNOWN: &[&str] = &["click", "drag", "dismiss", "edit", "focus", "select", "expand", "collapse", "increment", "decrement", "scroll"];
    if let Some(k) = KNOWN.iter().find(|k| **k == name) {
        return k;
    }
    static EXTRA: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut extra = EXTRA.lock().unwrap();
    match extra.iter().find(|k| **k == name) {
        Some(k) => k,
        None => {
            let k: &'static str = Box::leak(name.to_string().into_boxed_str());
            extra.push(k);
            k
        }
    }
}

impl AccessBuilder {
    /// Start a node. `id` names it in [`Event::AccessAction`] (not 0);
    /// `role` is a role keyword ("cell", "button", "group"...); `bounds` are local.
    pub fn begin(&mut self, id: u64, role: &str, name: &str, bounds: Rect) {
        let mut n = AccessNode::new(self.node, role.to_string(), Rect::new(bounds.x + self.origin.0, bounds.y + self.origin.1, bounds.width, bounds.height));
        n.virtual_id = id;
        n.name = name.to_string();
        self.open.push(n);
    }

    fn top(&mut self) -> Option<&mut AccessNode> {
        self.open.last_mut()
    }

    /// The value of the node begun last (a cell's text, a slider's number).
    pub fn value(&mut self, value: &str) {
        if let Some(n) = self.top() {
            n.value = Some(value.to_string());
        }
    }

    /// An action the node supports ("click", "select"...).
    pub fn action(&mut self, action: &str) {
        if let Some(n) = self.top() {
            n.actions.push(static_name(action));
        }
    }

    pub fn checked(&mut self, checked: bool) {
        if let Some(n) = self.top() {
            n.checked = Some(checked);
        }
    }

    pub fn focused(&mut self, focused: bool) {
        if let Some(n) = self.top() {
            n.focused = focused;
        }
    }

    /// The node is part of the selection (a cell, a graph node).
    pub fn selected(&mut self, selected: bool) {
        if let Some(n) = self.top() {
            n.selected = selected;
        }
    }

    pub fn disabled(&mut self, disabled: bool) {
        if let Some(n) = self.top() {
            n.disabled = disabled;
        }
    }

    /// The node begun last has a number from `min` to `max` (a scroll
    /// bar's position); `step` is how far one step goes (0: not set). A
    /// screen reader that sets it sends [`Event::AccessSetValue`].
    pub fn range(&mut self, value: f64, min: f64, max: f64, step: f64) {
        if let Some(n) = self.top() {
            n.range = Some(crate::AccessRange { value, min, max, step });
        }
    }

    /// The node begun last goes up and down (a vertical scroll bar).
    pub fn vertical(&mut self, vertical: bool) {
        if let Some(n) = self.top() {
            n.vertical = vertical;
        }
    }

    /// The node begun last is a table or grid with this many rows and
    /// columns, also those not in view (a long grid makes only the rows
    /// it shows).
    pub fn table(&mut self, rows: u32, cols: u32) {
        if let Some(n) = self.top() {
            n.table.rows = Some(rows);
            n.table.cols = Some(cols);
        }
    }

    /// The node begun last is a row (only `row`), a column header (only
    /// `col`) or a cell of a table, at this row and column (from 0,
    /// counting the rows and columns not in view).
    pub fn cell(&mut self, row: Option<u32>, col: Option<u32>) {
        if let Some(n) = self.top() {
            n.table.row = row;
            n.table.col = col;
        }
    }

    /// Put the accessibility nodes of `child`, a child node of the widget
    /// (a real widget placed over a cell), inside the node begun last, so
    /// screen readers find it in its cell. A child no node takes stays
    /// where it is: after the widget's own nodes.
    pub fn embed(&mut self, child: NodeId) {
        if let Some(n) = self.top() {
            n.children.push(AccessNode::new(child, EMBED.to_string(), Rect::new(0.0, 0.0, 0.0, 0.0)));
        }
    }

    /// Finish the node begun last.
    pub fn end(&mut self) {
        if let Some(n) = self.open.pop() {
            match self.open.last_mut() {
                Some(parent) => parent.children.push(n),
                None => self.done.push(n),
            }
        }
    }

    fn finish(mut self) -> Vec<AccessNode> {
        while !self.open.is_empty() {
            self.end();
        }
        self.done
    }
}

// ---- storage ---------------------------------------------------------------

type Factory = dyn Fn(&mut WidgetCx) -> Box<dyn NativeWidget> + Send + Sync;

/// What a cached paint depends on besides the widget's own state.
#[derive(Clone)]
struct PaintKey {
    size: (f32, f32),
    scale: f32,
    opacity: f32,
    text: TextStyle,
    vars: Option<Arc<Vars>>,
    /// The clip (border box) relative to the content box, and its radius.
    clip: (f32, f32, f32, f32, f32),
    /// `WidgetCx::is_disabled`.
    off: bool,
}

impl PartialEq for PaintKey {
    fn eq(&self, o: &PaintKey) -> bool {
        let vars = match (&self.vars, &o.vars) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            (None, None) => true,
            _ => false,
        };
        self.size == o.size && self.scale == o.scale && self.opacity == o.opacity && self.text == o.text && self.clip == o.clip && self.off == o.off && vars
    }
}

/// How often a widget was asked to work. For tests and tuning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeStats {
    /// Calls of `paint` (a cached paint is not a call).
    pub paints: u32,
    /// Calls of `measure` (a cached result is not a call).
    pub measures: u32,
    /// Display-list commands of the last paint.
    pub commands: usize,
    /// Calls of `layout` (widgets that place their children).
    pub layouts: u32,
    /// Calls of `inspect` (only tools ask for parts).
    pub inspects: u32,
    /// Input the widget got: pointer presses and moves, the wheel, keys,
    /// text, drops, edit commands and pastes. A widget that takes no
    /// input (disabled, inert) gets none: tests check it with this.
    pub inputs: u32,
}

/// One widget instance and its caches.
struct Slot {
    id: NodeId,
    widget: Box<dyn NativeWidget>,
    /// The node's set properties when the widget last saw them.
    props: Vec<(Atom, Value)>,
    /// The last paint, in window coordinates for `origin`. The frame's
    /// display list shares it (`Cmd::List`): it is never copied.
    fragment: Arc<DisplayList>,
    /// What `fragment` was painted for. None: paint again.
    painted: Option<PaintKey>,
    origin: (f32, f32),
    /// Measure results by (known width, known height, available width, height).
    measured: Vec<([u32; 4], Option<Size>)>,
    /// The font the results in `measured` were made with.
    measured_text: Option<TextStyle>,
    /// The widget places its children itself (`NativeWidget::places_children`).
    places: bool,
    /// `NativeWidget::sees_child_pointers`.
    child_pointers: bool,
    /// `NativeWidget::takes_text`.
    takes_text: bool,
    /// The layout pass (`LayoutHook::pass`) the results in `measured` are
    /// from. Used when the size depends on the children.
    measured_pass: u64,
    /// The caret area the widget gave for the input method (local).
    ime: Option<Rect>,
    stats: NativeStats,
}

impl NativeStore {
    /// For memory reports: each instance with its struct, what it says it
    /// holds (`NativeWidget::heap_bytes`) and its caches, as (node, bytes).
    /// Its last paint is counted when its address is not in `seen` (the
    /// frame's display list shares it).
    pub(crate) fn memory(&self, seen: &mut rf_util::FastSet<usize>) -> Vec<(NodeId, usize)> {
        use rf_util::mem::vec_bytes;
        self.slots
            .iter()
            .flatten()
            .map(|s| {
                let mut bytes = size_of::<Slot>() + size_of_val(&*s.widget) + s.widget.heap_bytes() + vec_bytes(&s.props) + vec_bytes(&s.measured);
                if seen.insert(Arc::as_ptr(&s.fragment) as usize) {
                    bytes += s.fragment.heap_bytes(seen);
                }
                (s.id, bytes)
            })
            .collect()
    }

    /// The bytes of the instance table itself.
    pub(crate) fn table_bytes(&self) -> usize {
        rf_util::mem::vec_bytes(&self.slots) + rf_util::mem::vec_bytes(&self.by_type)
    }
}

/// A slot that is out of the store for a callback of its widget. It goes
/// back on every way out, also when the callback panics. Without this a
/// panic that the app catches (the C API does) would drop the widget: the
/// node would stay, but as a node without its widget.
struct Taken<'a> {
    store: &'a std::cell::RefCell<NativeStore>,
    slot: Option<Box<Slot>>,
}

impl Taken<'_> {
    fn slot(&mut self) -> &mut Slot {
        self.slot.as_mut().expect("out until the drop")
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        // (the store is free here: a callback has no access to it)
        if let (Some(slot), Ok(mut store)) = (self.slot.take(), self.store.try_borrow_mut()) {
            store.put(slot);
        }
    }
}

/// All native widget types and instances of one `Ui`.
#[derive(Default)]
pub(crate) struct NativeStore {
    /// Registered types: (type, factory).
    types: Vec<(TypeId, Arc<Factory>)>,
    /// Per type id: index into `types` + 1 for native types and types
    /// derived from them, 0 for others. Rebuilt when the registry grows.
    by_type: Vec<u32>,
    /// Instances by node index.
    slots: Vec<Option<Box<Slot>>>,
    count: usize,
    /// How many instances place their children themselves.
    placing: usize,
    /// How many instances see the pointer over their children.
    watching: usize,
    /// `Context::layout_version` when instances were last matched to the tree.
    tree_seen: u64,
    /// Match every node of the tree, not only the changed ones: a type was
    /// made native, or the types changed.
    scan_all: bool,
    /// `Context::paint_version` when properties were last compared.
    props_seen: u64,
    /// Widgets that want an `Event::Frame`.
    frames: Vec<NodeId>,
    /// Widgets that asked for a frame while nothing of them can be seen:
    /// they get it when they can be seen again (`Ui::native_wake`). A
    /// widget draws again with a frame; what cannot be seen needs none.
    pub(crate) frames_asleep: Vec<NodeId>,
    /// Widgets that want an `Event::Frame` without a repaint, and when
    /// (0: with the next frame): `request_tick`, `request_tick_at`.
    ticks: Vec<(NodeId, f64)>,
    /// How scrolling feels (`Ui::scroll_config`), with the user's wish for
    /// less motion.
    scroll: crate::ScrollConfig,
    /// A frame was built since the last `Event::Frame` round.
    shown: bool,
    /// Requests made during layout and paint, applied at the next update.
    pending: Vec<(NodeId, Outbox)>,
    /// The widget that gets all pointer events until the buttons are up.
    capture: Option<NodeId>,
    /// The widget under the pointer.
    hovered: Option<NodeId>,
    /// Pointer buttons held (bit per button).
    buttons: u32,
    /// Counts layout passes (see `LayoutHook::pass`).
    pass: u64,
}

fn button_bit(b: PointerButton) -> u32 {
    match b {
        PointerButton::Primary => 1,
        PointerButton::Secondary => 2,
        PointerButton::Middle => 4,
        PointerButton::Other(n) => 1u32.checked_shl(3 + n as u32).unwrap_or(0),
    }
}

impl NativeStore {
    /// Any native type registered? False for UIs that do not use native
    /// widgets: every hook stops at this test.
    pub(crate) fn active(&self) -> bool {
        !self.types.is_empty()
    }

    fn has_instances(&self) -> bool {
        self.count > 0
    }

    fn slot(&self, node: NodeId) -> Option<&Slot> {
        self.slots.get(node.index()?)?.as_deref().filter(|s| s.id == node)
    }

    fn slot_mut(&mut self, node: NodeId) -> Option<&mut Slot> {
        self.slots.get_mut(node.index()?)?.as_deref_mut().filter(|s| s.id == node)
    }

    /// Does the widget of `node` place its children itself?
    pub(crate) fn places(&self, node: NodeId) -> bool {
        self.placing > 0 && self.slot(node).is_some_and(|s| s.places)
    }

    pub(crate) fn has(&self, node: NodeId) -> bool {
        self.slot(node).is_some()
    }

    /// The text baseline the widget of `node` gives (`NativeWidget::baseline`).
    pub(crate) fn baseline(&self, node: NodeId) -> Option<f32> {
        self.slot(node)?.widget.baseline()
    }

    fn take(&mut self, node: NodeId) -> Option<Box<Slot>> {
        let s = self.slots.get_mut(node.index()?)?;
        if s.as_ref().is_some_and(|s| s.id == node) { s.take() } else { None }
    }

    fn put(&mut self, slot: Box<Slot>) {
        let i = slot.id.index().expect("a live node");
        self.slots[i] = Some(slot);
    }

    /// Types were registered again (a base may have changed): find the
    /// factories again.
    pub(crate) fn types_changed(&mut self) {
        self.by_type.clear();
        self.scan_all = true;
    }

    /// The factory for a node type (its own or a base type's).
    fn factory(&mut self, ctx: &Context, ty: TypeId) -> Option<Arc<Factory>> {
        let reg = ctx.registry();
        if self.by_type.len() != reg.len() + 1 {
            self.by_type = vec![0; reg.len() + 1];
            for t in reg.ids() {
                // the nearest native type at or above `t`
                let mut cur = Some(t);
                while let Some(c) = cur {
                    if let Some(i) = self.types.iter().position(|(n, _)| *n == c) {
                        self.by_type[t.0 as usize] = i as u32 + 1;
                        break;
                    }
                    cur = reg.get(c).and_then(|info| info.base);
                }
            }
        }
        match self.by_type.get(ty.0 as usize) {
            Some(&i) if i > 0 => Some(self.types[i as usize - 1].1.clone()),
            _ => None,
        }
    }

    fn mark_dirty(&mut self, node: NodeId) {
        if let Some(s) = self.slot_mut(node) {
            s.painted = None;
        }
    }
}

// ---- hooks for frame.rs ----------------------------------------------------

/// Layout's way to native widgets (see `Adapter::measure` in frame.rs).
#[derive(Clone, Copy)]
pub(crate) struct LayoutHook<'a> {
    pub store: &'a RefCell<NativeStore>,
    pub vars: &'a [Option<Arc<Vars>>],
    pub sheets: &'a [Option<Arc<crate::frame::Sheet>>],
    pub scale: f32,
    pub now: f64,
    pub focused: Option<NodeId>,
    /// Some widget places its children itself (else `places` is not asked).
    pub placing: bool,
    /// Changes with every layout pass: sizes that depend on children are
    /// kept only inside one pass.
    pub pass: u64,
}

impl<'a> LayoutHook<'a> {
    pub(crate) fn new(store: &'a RefCell<NativeStore>, vars: &'a [Option<Arc<Vars>>], sheets: &'a [Option<Arc<crate::frame::Sheet>>], scale: f32, now: f64, focused: Option<NodeId>) -> LayoutHook<'a> {
        let mut s = store.borrow_mut();
        s.pass += 1;
        LayoutHook { store, vars, sheets, scale, now, focused, placing: s.placing > 0, pass: s.pass }
    }

    /// Does the widget of `node` place its children itself? Such a node is
    /// a leaf for the normal layout.
    #[inline]
    pub(crate) fn places(&self, node: NodeId) -> bool {
        self.placing && self.store.borrow().places(node)
    }

    /// Run a callback of the widget of `node` with a context. The slot is
    /// taken out of the store meanwhile, so the widget can ask for the
    /// sizes of children that are native widgets too.
    #[allow(clippy::too_many_arguments)]
    fn call<R>(&self, ctx: &Context, node: NodeId, style: Option<&ComputedStyle>, text: TextEnv, size: Size, sizer: Option<&dyn ChildSizer>, f: impl FnOnce(&mut Slot, &mut WidgetCx) -> R) -> Option<(R, Outbox)> {
        let (slot, scroll) = {
            let mut store = self.store.borrow_mut();
            (store.take(node)?, store.scroll)
        };
        let mut taken = Taken { store: self.store, slot: Some(slot) };
        let mut out = Outbox::default();
        let vars = self.vars.get(node.index()?).and_then(|v| v.as_ref());
        let sheet = self.sheets.get(node.index()?).and_then(|s| s.as_deref());
        let focus_within = focus_within(ctx, self.focused, node);
        let mut cx = WidgetCx { node, ctx, text, style, vars, sheet, size, scale: self.scale, now: self.now, focused: self.focused == Some(node), focus_within, focus_visible: false, disabled: false, scroll, sizer, edit: EditEnv::default(), frame: None, pointer: None, out: &mut out };
        let r = f(taken.slot(), &mut cx);
        drop(taken); // the slot goes back
        Some((r, out))
    }

    /// The measured size of a native widget, from its cache when possible.
    /// None: not a native widget, or it has no size of its own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn measure(&self, ctx: &Context, node: NodeId, style: Option<&ComputedStyle>, text: TextEnv, sizer: &dyn ChildSizer, known: L::Size<Option<f32>>, available: L::Size<L::AvailableSpace>) -> Option<L::Size<f32>> {
        let room = |known: Option<f32>, avail: L::AvailableSpace| match (known, avail) {
            (Some(k), _) => k,
            (None, L::AvailableSpace::Definite(a)) => a,
            (None, L::AvailableSpace::MaxContent) => f32::INFINITY,
            (None, L::AvailableSpace::MinContent) => 0.0,
        };
        let avail = Size::new(room(known.width, available.width), room(known.height, available.height));
        let key = [known.width.map_or(u32::MAX, f32::to_bits), known.height.map_or(u32::MAX, f32::to_bits), avail.width.to_bits(), avail.height.to_bits()];
        let cached = {
            let mut store = self.store.borrow_mut();
            let slot = store.slot_mut(node)?;
            let font = style.map(|s| s.text);
            // a size that depends on children holds for one layout pass
            if slot.measured_text != font || (slot.places && slot.measured_pass != self.pass) {
                slot.measured_text = font;
                slot.measured_pass = self.pass;
                slot.measured.clear();
            }
            slot.measured.iter().find(|(k, _)| *k == key).map(|(_, s)| *s)
        };
        let size = match cached {
            Some(s) => s,
            None => {
                let (s, mut out) = self.call(ctx, node, style, text, Size::default(), Some(sizer), |slot, cx| {
                    rf_trace::zone!("native.measure");
                    let s = slot.widget.measure(cx, avail);
                    slot.stats.measures += 1;
                    if slot.measured.len() >= 8 {
                        slot.measured.remove(0);
                    }
                    slot.measured.push((key, s));
                    s
                })?;
                // asking for layout while measuring would never end
                out.relayout = false;
                self.keep(node, out);
                s
            }
        }?;
        let fix = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Some(L::Size { width: known.width.unwrap_or(fix(size.width)), height: known.height.unwrap_or(fix(size.height)) })
    }

    /// Ask the widget of `node` (one that places its children) where its
    /// children go: one rectangle (and maybe a clip) per child of the node,
    /// None for a child to hide. `size` is the content box.
    pub(crate) fn layout(&self, ctx: &Context, node: NodeId, style: Option<&ComputedStyle>, text: TextEnv, sizer: &dyn ChildSizer, size: Size) -> Option<(Vec<Option<Placed>>, Option<ChildSpace>)> {
        let nodes: &[NodeId] = ctx.node(node).map_or(&[], |n| &n.children);
        let (rects, mut out) = self.call(ctx, node, style, text, size, Some(sizer), |slot, cx| {
            let mut children = Children { nodes, sizer, rects: vec![None; nodes.len()], space: None };
            slot.widget.layout(cx, size, &mut children);
            slot.stats.layouts += 1;
            (children.rects, children.space)
        })?;
        out.relayout = false;
        self.keep(node, out);
        Some(rects)
    }

    /// Requests made during layout are applied at the next update.
    fn keep(&self, node: NodeId, out: Outbox) {
        if !out.is_empty() {
            self.store.borrow_mut().pending.push((node, out));
        }
    }
}

/// True when `focused` is `node` or a node inside it.
fn focus_within(ctx: &Context, focused: Option<NodeId>, node: NodeId) -> bool {
    let mut cur = focused;
    while let Some(n) = cur {
        if n == node {
            return true;
        }
        cur = ctx.node(n).and_then(|n| n.parent);
    }
    false
}

/// Painting's way to native widgets (see `display_list` in frame.rs).
#[derive(Clone, Copy)]
pub(crate) struct PaintHook<'a> {
    store: &'a RefCell<NativeStore>,
    fonts: &'a FontCollection,
    font_set: Option<FontSet>,
    vectors: &'a crate::vectors::VectorStore,
    now: f64,
    focus: Focus,
}

/// Where the keyboard focus is, for painting.
#[derive(Clone, Copy, Default)]
pub(crate) struct Focus {
    pub node: Option<NodeId>,
    /// The node `:focus-visible` matches.
    pub visible: Option<NodeId>,
}

/// What the frame knows about the node being painted.
pub(crate) struct PaintArgs<'a> {
    pub ctx: &'a Context,
    pub layout: &'a NodeLayout,
    /// The node's border box on screen (scrolled, snapped to pixels).
    pub rect: Rect,
    /// Scroll offset applied to the node.
    pub off: (f32, f32),
    pub opacity: f32,
    pub scale: f32,
    pub cache: &'a RefCell<TextCache>,
    pub vars: Option<&'a Arc<Vars>>,
    pub sheet: Option<&'a crate::frame::Sheet>,
    pub images: &'a HashMap<String, Arc<Image>>,
    /// The laid-out tree (for `WidgetCx::rect_of`).
    pub frame: &'a crate::frame::FrameState,
}

impl<'a> PaintHook<'a> {
    /// None when the UI has no native widget instances.
    pub(crate) fn new(store: &'a RefCell<NativeStore>, fonts: &'a FontCollection, font_set: Option<FontSet>, vectors: &'a crate::vectors::VectorStore, now: f64, focus: Focus) -> Option<PaintHook<'a>> {
        let has = store.borrow().has_instances();
        has.then_some(PaintHook { store, fonts, font_set, vectors, now, focus })
    }

    /// A display list is being built: a frame will be shown.
    pub(crate) fn frame_shown(&self) {
        self.store.borrow_mut().shown = true;
    }

    /// Add the widget's drawing to `dl`: the cached commands when nothing
    /// changed, else a new paint. Nodes that are not native widgets cost
    /// one array lookup.
    pub(crate) fn paint(&self, dl: &mut DisplayList, a: PaintArgs) {
        let id = a.layout.id;
        let mut store = self.store.borrow_mut();
        let scroll = store.scroll;
        let NativeStore { slots, pending, .. } = &mut *store;
        let Some(slot) = id.index().and_then(|i| slots.get_mut(i)).and_then(|s| s.as_deref_mut()).filter(|s| s.id == id) else { return };
        let l = a.layout;
        // the content box on screen; its corner on a device pixel, so whole
        // local coordinates stay sharp
        let s = if a.scale > 0.0 { a.scale } else { 1.0 };
        let origin = (((l.content.x - a.off.0) * s).round() / s, ((l.content.y - a.off.1) * s).round() / s);
        // nothing shows outside the node's padding box (not over its border)
        let (r, radii) = crate::deco::child_clip(&l.style.paint, &a.rect);
        let radius = radii.clamped(r.width, r.height).0.iter().map(|c| c[0].min(c[1])).fold(f32::INFINITY, f32::min);
        let key = PaintKey {
            size: (l.content.width, l.content.height),
            scale: a.scale,
            opacity: a.opacity,
            text: l.style.text,
            vars: a.vars.cloned(),
            clip: (r.x - origin.0, r.y - origin.1, r.width, r.height, radius),
            off: l.is_off(),
        };
        if slot.painted.as_ref() != Some(&key) {
            let text = TextEnv { fonts: self.fonts, set: self.font_set, cache: a.cache };
            let mut out = Outbox::default();
            let mut cx = WidgetCx {
                node: id,
                ctx: a.ctx,
                text,
                style: Some(&l.style),
                vars: a.vars,
                sheet: a.sheet,
                size: Size::new(l.content.width, l.content.height),
                scale: a.scale,
                now: self.now,
                focused: self.focus.node == Some(id),
                focus_within: focus_within(a.ctx, self.focus.node, id),
                focus_visible: self.focus.visible == Some(id),
                disabled: l.is_off(),
                scroll,
                sizer: None,
                edit: EditEnv::default(),
                frame: Some(a.frame),
                pointer: None,
                out: &mut out,
            };
            // Record into the old list when nobody else holds it (the frame's
            // list was cleared before painting). Else someone kept a frame:
            // leave that one alone and start a list of the same size.
            if Arc::get_mut(&mut slot.fragment).is_none() {
                slot.fragment = Arc::new(DisplayList { cmds: Vec::with_capacity(slot.fragment.len()) });
            }
            let fragment = Arc::get_mut(&mut slot.fragment).expect("not shared");
            fragment.clear();
            fragment.push_clip(r, radius);
            let cur = [1.0, 0.0, 0.0, 1.0, origin.0, origin.1];
            let mut painter = Painter { dl: fragment, text, images: a.images, vectors: self.vectors, cur, stack: Vec::new(), simple: true, opacity: a.opacity, scale: a.scale, clips: 0 };
            rf_trace::zone!("native.paint");
            slot.widget.paint(&mut cx, &mut painter);
            rf_trace::counter!("native commands", painter.len());
            while painter.clips > 0 {
                painter.pop_clip();
            }
            fragment.pop_clip();
            slot.stats.paints += 1;
            slot.stats.commands = fragment.len().saturating_sub(2); // (an empty clip is taken out again)
            slot.painted = Some(key);
            slot.origin = origin;
            // a repaint asked for while painting would never end
            out.repaint = false;
            if !out.is_empty() {
                pending.push((id, out));
            }
        }
        // the selected part (select.rs), behind the widget's drawing as
        // behind the glyphs of text: the engine paints it for every widget
        if !a.frame.selected.is_empty()
            && let Some(&(from, to)) = a.frame.selected.get(&id)
        {
            let size = Size::new(l.content.width, l.content.height);
            let rects = match slot.widget.selectable() {
                Selectable::Text(_) => {
                    let mut out = Outbox::default();
                    let cx = WidgetCx {
                        node: id,
                        ctx: a.ctx,
                        text: TextEnv { fonts: self.fonts, set: self.font_set, cache: a.cache },
                        style: Some(&l.style),
                        vars: a.vars,
                        sheet: a.sheet,
                        size,
                        scale: a.scale,
                        now: self.now,
                        focused: self.focus.node == Some(id),
                        focus_within: false,
                        focus_visible: self.focus.visible == Some(id),
                        disabled: l.is_off(),
                        scroll,
                        sizer: None,
                        edit: EditEnv::default(),
                        frame: Some(a.frame),
                        pointer: None,
                        out: &mut out,
                    };
                    slot.widget.select_rects(&cx, from, to)
                }
                _ => vec![Rect::new(0.0, 0.0, size.width, size.height)],
            };
            let fill = crate::textfield::selection_fill(&l.style.text, a.opacity);
            dl.push_clip(r, radius);
            for q in rects {
                dl.rect(Rect::new(origin.0 + q.x, origin.1 + q.y, q.width, q.height), 0.0, fill);
            }
            dl.pop_clip();
        }
        // one command, however much the widget draws; a widget that only
        // moved (scrolling) keeps its list and gets another offset
        dl.list(slot.fragment.clone(), (origin.0 - slot.origin.0, origin.1 - slot.origin.1));
    }
}

// ---- the Ui side -----------------------------------------------------------

impl Ui {
    /// Register a node type drawn and driven by native code.
    ///
    /// `base` is the type it derives from (usually "box"), `props` its new
    /// properties (see [`prop`]) and `defaults` new defaults for properties
    /// of the base (`focusable`, `role`, `cursor`, sizes...). `factory`
    /// makes the instance of each node of the type; it may read the node's
    /// properties from its [`WidgetCx`]. The instance is dropped when the
    /// node is destroyed. Types derived from a native type are native too.
    /// Registering a name again replaces the factory (nodes that exist keep
    /// their instances).
    pub fn register_native(
        &mut self,
        type_name: &str,
        base: &str,
        props: Vec<PropDesc>,
        defaults: &[(&str, Value)],
        factory: impl Fn(&mut WidgetCx) -> Box<dyn NativeWidget> + Send + Sync + 'static,
    ) -> Result<TypeId, Error> {
        let ty = self.ctx.add_type(type_name, base, "A native widget.", defaults, props)?;
        self.make_native(ty, factory);
        Ok(ty)
    }

    /// Make a type that is registered already (`Context::add_type`) a native
    /// widget: `factory` makes the instance of each of its nodes.
    pub fn make_native(&mut self, ty: TypeId, factory: impl Fn(&mut WidgetCx) -> Box<dyn NativeWidget> + Send + Sync + 'static) {
        let store = self.native.get_mut();
        let factory: Arc<Factory> = Arc::new(factory);
        match store.types.iter_mut().find(|(t, _)| *t == ty) {
            Some(slot) => slot.1 = factory,
            None => store.types.push((ty, factory)),
        }
        store.by_type.clear();
        store.tree_seen = 0;
        store.scan_all = true;
    }

    /// Is the type of `node` (or a base of it) a native widget's? True
    /// before the instance of a new node is made.
    pub(crate) fn is_native_type(&mut self, node: NodeId) -> bool {
        let Some(ty) = self.ctx.node(node).map(|n| n.ty) else { return false };
        self.native.get_mut().factory(&self.ctx, ty).is_some()
    }

    /// Is `node` a native widget with a live instance?
    pub fn is_native(&self, node: NodeId) -> bool {
        self.native.borrow().has(node)
    }

    /// The names of the node types that are native widgets, in the order
    /// they were registered. For tools and tests that check every type
    /// (`rf_testkit::check_native_widgets`).
    pub fn native_types(&self) -> Vec<Arc<str>> {
        let store = self.native.borrow();
        store.types.iter().filter_map(|(t, _)| self.ctx.registry().get(*t).map(|info| self.ctx.atom_name(info.name).unwrap_or_default())).collect()
    }

    /// What the native widget of `node` offers for selection and copy
    /// ([`NativeWidget::selectable`]). None: not a native widget.
    pub fn native_selectable(&self, node: NodeId) -> Option<Selectable<'static>> {
        let store = self.native.borrow();
        Some(match store.slot(node)?.widget.selectable() {
            Selectable::None => Selectable::None,
            Selectable::Whole => Selectable::Whole,
            Selectable::Own => Selectable::Own,
            Selectable::Text(t) => Selectable::Text(Cow::Owned(t.into_owned())),
        })
    }

    /// The cursor keyword the native widget under the pointer asks for
    /// now, as it gave it ([`NativeWidget::cursor`]), also when it is no
    /// CSS cursor keyword (then [`Ui::cursor`] shows the node's cursor).
    /// For tests.
    pub fn native_cursor_keyword(&self) -> Option<String> {
        let store = self.native.borrow();
        let node = store.capture.or(self.input.hovered)?;
        let (x, y) = self.input.pointer?;
        let (x, y) = self.native_local(node, x, y);
        store.slot(node)?.widget.cursor(x, y).map(str::to_string)
    }

    /// How often the widget of `node` was painted and measured.
    pub fn native_stats(&self, node: NodeId) -> Option<NativeStats> {
        self.native.borrow().slot(node).map(|s| s.stats)
    }

    /// Run `f` on the widget instance of `node`, if it is a `T`: the way for
    /// the app to hand a widget data that does not fit in properties (a
    /// graph, a table model). `f` gets the same context as a callback, so
    /// it can ask for a repaint.
    pub fn with_native<T: NativeWidget, R>(&mut self, node: NodeId, f: impl FnOnce(&mut T, &mut WidgetCx) -> R) -> Option<R> {
        self.native_sync();
        self.native_call(node, |w, cx| (w as &mut dyn Any).downcast_mut::<T>().map(|t| f(t, cx)))?
    }

    /// Actions made outside `input` (by native widgets during `update`,
    /// by hover): the same ones the next `input` call would return.
    pub fn take_actions(&mut self) -> Vec<Action> {
        let mut out = std::mem::take(&mut self.input.pending);
        self.route_component_actions(&mut out);
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    /// Run an accessibility action on a virtual node of a native widget
    /// (ids and action names from `accessibility_tree`). False: no widget.
    pub fn access_action(&mut self, node: NodeId, virtual_id: u64, action: &str) -> bool {
        self.native_event(node, &Event::AccessAction { id: virtual_id, action: action.to_string() }).is_some()
    }

    /// A screen reader set the number of a virtual node of a native widget
    /// (`Ui::access_set_value`). False: no widget.
    pub(crate) fn native_set_value(&mut self, node: NodeId, virtual_id: u64, value: f64) -> bool {
        self.native_event(node, &Event::AccessSetValue { id: virtual_id, value }).is_some()
    }

    /// Something moved on screen: the widgets that wait for a frame and
    /// can be seen now get it in the next update (see `frames_asleep`).
    pub(crate) fn native_wake(&mut self) {
        if self.native.get_mut().frames_asleep.is_empty() {
            return;
        }
        let asleep = std::mem::take(&mut self.native.get_mut().frames_asleep);
        for node in asleep {
            let unseen = self.frame.unseen(&self.ctx, &self.input.scroll, node);
            let store = self.native.get_mut();
            match unseen {
                true => store.frames_asleep.push(node),
                false if !store.frames.contains(&node) => store.frames.push(node),
                false => {}
            }
        }
    }

    /// True while a native widget waits for an `Event::Frame`.
    pub(crate) fn native_animating(&self) -> bool {
        let store = self.native.borrow();
        !store.frames.is_empty() || store.ticks.iter().any(|(_, due)| *due == 0.0)
    }

    /// Seconds until the next timer of a native widget
    /// (`WidgetCx::request_tick_at`) is due.
    pub(crate) fn native_wait(&self) -> Option<f64> {
        let now = self.now();
        self.native.borrow().ticks.iter().filter(|(_, due)| *due > 0.0).map(|(_, due)| (due - now).max(0.0)).reduce(f64::min)
    }

    /// A window point in the local coordinates of `node` (its content box;
    /// scrolling and CSS transforms undone).
    fn native_local(&self, node: NodeId, x: f32, y: f32) -> (f32, f32) {
        self.frame.point_in(&self.ctx, &self.input.scroll, node, x, y)
    }

    /// Call the widget of `node` with a context, then apply what it asked for.
    fn native_call<R>(&mut self, node: NodeId, f: impl FnOnce(&mut dyn NativeWidget, &mut WidgetCx) -> R) -> Option<R> {
        let slot = self.native.get_mut().take(node)?;
        let mut taken = Taken { store: &self.native, slot: Some(slot) };
        let mut out = Outbox::default();
        let r = {
            let l = self.frame.layout(node);
            let mut cx = WidgetCx {
                node,
                ctx: &self.ctx,
                text: TextEnv { fonts: &self.fonts, set: self.font_set, cache: self.frame.text_cache() },
                style: l.map(|l| &*l.style),
                vars: self.frame.vars_of(node),
                sheet: self.frame.sheet_of(node),
                size: l.map_or(Size::default(), |l| Size::new(l.content.width, l.content.height)),
                scale: self.frame.pixel_scale,
                now: self.now(),
                focused: self.input.focused == Some(node),
                focus_within: focus_within(&self.ctx, self.input.focused, node),
                focus_visible: self.input.focus_visible == Some(node),
                disabled: l.is_some_and(|l| l.is_off()),
                scroll: self.input.physics.config,
                sizer: None,
                edit: self.edit_env(),
                frame: Some(&self.frame),
                pointer: self.input.hovered,
                out: &mut out,
            };
            f(&mut *taken.slot().widget, &mut cx)
        };
        drop(taken); // the slot goes back
        self.native_apply(node, out);
        Some(r)
    }

    /// Send an event to the widget of `node`. This is the one way in for
    /// events: a widget that is disabled, inert or outside the focus scope
    /// gets no input here (see the module docs).
    fn native_event(&mut self, node: NodeId, event: &Event) -> Option<Handled> {
        rf_trace::zone!("native.event");
        if event.is_input() {
            if self.native_off(node) {
                return None;
            }
            self.native_input(node);
        }
        self.native_call(node, |w, cx| w.event(cx, event))
    }

    /// Count an input for the widget of `node` (`NativeStats::inputs`).
    fn native_input(&mut self, node: NodeId) {
        if let Some(s) = self.native.get_mut().slot_mut(node) {
            s.stats.inputs += 1;
        }
    }

    /// The node takes no input: `disabled` or `inert` here or above, or
    /// outside the focus scope that holds the pointer.
    fn native_off(&self, node: NodeId) -> bool {
        self.frame.layout(node).is_some_and(|l| l.is_off()) || !self.in_pointer_scope(node)
    }

    /// Where the focus is, for the paint hook.
    pub(crate) fn native_focus(&self) -> Focus {
        Focus { node: self.input.focused, visible: self.input.focus_visible }
    }

    /// Run an edit command on the widget of `node`: its own code
    /// ([`NativeWidget::command`]), else for Copy what it gives to copy.
    /// `explicit`: asked by a call (the edit menu), not by a key: the
    /// clipboard is used also when the app serves the keys itself.
    fn native_edit(&mut self, node: NodeId, command: EditCommand, explicit: bool) -> bool {
        if self.native_off(node) {
            return false;
        }
        self.native_input(node);
        if self.native_call(node, |w, cx| w.command(cx, command)) == Some(Handled::Yes) {
            return true;
        }
        if command == EditCommand::Copy
            && (explicit || self.input.clip.env.clipboard)
            && let Some(clip) = self.native_own_selection(node)
        {
            self.input.clip.requests.push(ClipboardRequest::Set { primary: false, clip });
            return true;
        }
        false
    }

    /// The selected part of a widget that keeps its own selection
    /// ([`Selectable::Own`]), for the clipboard.
    fn native_own_selection(&self, node: NodeId) -> Option<Clip> {
        self.native_read(node, |w, cx, _| matches!(w.selectable(), Selectable::Own).then(|| w.copy(cx, 0..0)).flatten())?.0
    }

    // ---- selection (hooks in select.rs) ------------------------------------

    /// How much the widget of `node` adds to the text selection: 1 for a
    /// widget selected as a whole, the length of its text for one with
    /// text. None for other widgets and other nodes.
    pub(crate) fn native_select_len(&self, node: NodeId) -> Option<usize> {
        let store = self.native.borrow();
        if !store.has_instances() {
            return None;
        }
        match store.slot(node)?.widget.selectable() {
            Selectable::Whole => Some(1),
            Selectable::Text(t) => Some(t.len()),
            Selectable::None | Selectable::Own => None,
        }
    }

    /// The widget of `node` is selected as a whole ([`Selectable::Whole`]).
    pub(crate) fn native_selects_whole(&self, node: NodeId) -> bool {
        let store = self.native.borrow();
        store.has_instances() && store.slot(node).is_some_and(|s| matches!(s.widget.selectable(), Selectable::Whole))
    }

    /// The selectable text of the widget of `node` (empty for a widget
    /// selected as a whole).
    pub(crate) fn native_select_text(&self, node: NodeId) -> String {
        let store = self.native.borrow();
        match store.slot(node).map(|s| s.widget.selectable()) {
            Some(Selectable::Text(t)) => t.into_owned(),
            _ => String::new(),
        }
    }

    /// The offset in the widget's selectable content under the window
    /// point (x, y): for a widget selected as a whole, 0 in its left half
    /// and 1 in its right half.
    pub(crate) fn native_select_at(&self, node: NodeId, x: f32, y: f32) -> usize {
        let (x, y) = self.native_local(node, x, y);
        self.native_read(node, |w, cx, _| match w.selectable() {
            Selectable::Text(t) => w.select_at(cx, x, y).min(t.len()),
            _ => (x >= cx.size().width / 2.0) as usize,
        })
        .map_or(0, |(at, _)| at)
    }

    /// What the widget of `node` gives the clipboard for a part of its
    /// selectable content.
    pub(crate) fn native_copy(&self, node: NodeId, start: usize, end: usize) -> Option<Clip> {
        self.native_read(node, |w, cx, _| w.copy(cx, start..end))?.0
    }

    /// Do what a widget asked for during a callback.
    fn native_apply(&mut self, node: NodeId, out: Outbox) {
        if out.is_empty() {
            return;
        }
        let store = self.native.get_mut();
        if out.repaint || out.relayout {
            store.mark_dirty(node);
            self.frame.repaint_node(node);
        }
        if out.relayout {
            if let Some(s) = store.slot_mut(node) {
                s.measured.clear();
            }
            self.frame.invalidate_layout_of(node);
        }
        if out.frame && !store.frames.contains(&node) {
            store.frames.push(node);
        }
        if let Some(due) = out.tick {
            store.ticks.retain(|(n, _)| *n != node);
            store.ticks.push((node, due));
        }
        if !out.moves.is_empty() || out.space.is_some() {
            self.frame.move_children(&self.ctx, node, &out.moves, out.space);
        }
        match out.capture {
            Some(true) => store.capture = Some(node),
            Some(false) if store.capture == Some(node) => store.capture = None,
            _ => {}
        }
        for (prop, value) in out.sets {
            if let Err(e) = self.ctx.set(node, prop, value) {
                let name = self.ctx.atom_name(prop).unwrap_or_default();
                self.frame.warn(format!("native widget: set {name}: {e}"));
            }
        }
        for (other, prop, value) in out.sets_on {
            if let Err(e) = self.ctx.set(other, prop, value) {
                let name = self.ctx.atom_name(prop).unwrap_or_default();
                self.frame.warn(format!("native widget: set {name} of another node: {e}"));
            }
        }
        for other in out.repaints {
            if self.native.get_mut().has(other) {
                self.native.get_mut().mark_dirty(other);
                self.frame.repaint_node(other);
            }
        }
        if let Some(area) = out.ime
            && let Some(s) = self.native.get_mut().slot_mut(node)
        {
            s.ime = area;
        }
        if self.sandbox.active() {
            // (a widget in a sandboxed document: the policy decides now,
            // while the node is known to be the document's)
            for a in out.actions {
                let doc = self.document_for(a.node);
                self.queue_action_of(doc, a);
            }
        } else {
            self.input.pending.extend(out.actions);
        }
        self.input.clip.requests.extend(out.clipboard);
        if out.selection_changed {
            self.input.clip.native_changes += 1;
        }
        match out.focus {
            // (a widget that takes no input cannot take the focus)
            Some(true) if !self.native_off(node) => self.focus(Some(node)),
            Some(true) => {}
            Some(false) if self.input.focused == Some(node) => self.focus(None),
            _ => {}
        }
    }

    /// Frame boundary (hook in `update`): make instances for new nodes, drop
    /// those of destroyed nodes, report changed properties, send frame
    /// events. Does nothing when no native type is registered.
    pub(crate) fn native_sync(&mut self) {
        if !self.native.get_mut().active() {
            return;
        }
        self.native.get_mut().scroll = self.input.physics.config;
        // requests made while measuring and painting
        for (node, out) in std::mem::take(&mut self.native.get_mut().pending) {
            self.native_apply(node, out);
        }
        self.native_adopt();
        let time = self.now();
        let store = self.native.get_mut();
        let shown = std::mem::take(&mut store.shown);
        // ticks: frames without a repaint, and timers that are due
        if !store.ticks.is_empty() {
            let due = |d: f64| if d == 0.0 { shown } else { time >= d };
            let now: Vec<NodeId> = store.ticks.iter().filter(|(_, d)| due(*d)).map(|(n, _)| *n).collect();
            store.ticks.retain(|(_, d)| !due(*d));
            for node in now {
                self.native_event(node, &Event::Frame { time });
            }
        }
        let store = self.native.get_mut();
        if shown && !store.frames.is_empty() {
            let frames = std::mem::take(&mut store.frames);
            for node in frames {
                if self.frame.unseen(&self.ctx, &self.input.scroll, node) {
                    let asleep = &mut self.native.get_mut().frames_asleep;
                    if !asleep.contains(&node) {
                        asleep.push(node);
                    }
                    continue;
                }
                self.native.get_mut().mark_dirty(node);
                self.frame.repaint_node(node);
                self.native_event(node, &Event::Frame { time });
            }
        } else if shown && store.ticks.iter().all(|(_, d)| *d != 0.0) {
            // nobody used the frame: the next request still finds it
            store.shown = true;
        }
    }

    /// Match instances to the tree: make instances for new nodes, drop
    /// those of destroyed nodes, and tell widgets which properties changed.
    /// Cost follows the change: it looks at the nodes the tree lists as
    /// changed and detached since the last frame. `update` calls it again
    /// just before styling, for nodes that the steps after `native_sync`
    /// made.
    pub(crate) fn native_adopt(&mut self) {
        if !self.native.get_mut().active() {
            return;
        }
        if self.native.get_mut().tree_seen != self.ctx.layout_version() {
            self.native.get_mut().tree_seen = self.ctx.layout_version();
            let all = std::mem::take(&mut self.native.get_mut().scan_all);
            if all {
                self.native_drop_dead();
            } else {
                let gone: Vec<NodeId> = self.ctx.tree().detached().to_vec();
                self.native_drop(&gone);
            }
            let mut new: Vec<(NodeId, Arc<Factory>)> = Vec::new();
            let store = self.native.get_mut();
            let tree = self.ctx.tree();
            if all {
                for n in tree.iter() {
                    if !store.has(n.id)
                        && let Some(f) = store.factory(&self.ctx, n.ty)
                    {
                        new.push((n.id, f));
                    }
                }
            } else {
                for &id in tree.changed() {
                    if let Some(n) = tree.get(id)
                        && !store.has(id)
                        && let Some(f) = store.factory(&self.ctx, n.ty)
                    {
                        new.push((id, f));
                    }
                }
                // (in the order of a walk over all nodes)
                rf_util::sort::sort_by_key(&mut new, |(n, _)| n.index());
                new.dedup_by_key(|(n, _)| *n);
            }
            for (node, factory) in new {
                self.native_create(node, &factory);
            }
        }
        if self.native.get_mut().props_seen != self.ctx.paint_version() {
            self.native.get_mut().props_seen = self.ctx.paint_version();
            self.native_props();
        }
    }

    fn native_create(&mut self, node: NodeId, factory: &Arc<Factory>) {
        let mut out = Outbox::default();
        let widget = {
            let mut cx = WidgetCx {
                node,
                ctx: &self.ctx,
                text: TextEnv { fonts: &self.fonts, set: self.font_set, cache: self.frame.text_cache() },
                style: None,
                vars: None,
                sheet: None,
                size: Size::default(),
                scale: self.frame.pixel_scale,
                now: self.now(),
                focused: false,
                focus_within: false,
                focus_visible: false,
                disabled: false,
                scroll: self.input.physics.config,
                sizer: None,
                edit: self.edit_env(),
                frame: None,
                pointer: None,
                out: &mut out,
            };
            factory(&mut cx)
        };
        let props = self.ctx.node(node).map(|n| n.props.clone()).unwrap_or_default();
        let places = widget.places_children();
        let child_pointers = widget.sees_child_pointers();
        let takes_text = widget.takes_text();
        let slot = Box::new(Slot {
            id: node,
            widget,
            props,
            fragment: Arc::default(),
            painted: None,
            origin: (0.0, 0.0),
            measured: Vec::new(),
            measured_text: None,
            places,
            child_pointers,
            takes_text,
            measured_pass: 0,
            ime: None,
            stats: NativeStats::default(),
        });
        let store = self.native.get_mut();
        let i = node.index().expect("a live node");
        if store.slots.len() <= i {
            store.slots.resize_with(i + 1, || None);
        }
        // a slot index reused by a new node: the old instance goes first
        match store.slots[i].take() {
            Some(old) => {
                store.placing -= old.places as usize;
                store.watching -= old.child_pointers as usize;
            }
            None => store.count += 1,
        }
        store.placing += places as usize;
        store.watching += child_pointers as usize;
        store.slots[i] = Some(slot);
        self.native_apply(node, out);
    }

    /// Drop the instances of all nodes that no longer exist.
    pub(crate) fn native_drop_dead(&mut self) {
        let store = self.native.get_mut();
        if !store.has_instances() {
            return;
        }
        let ctx = &self.ctx;
        let dead: Vec<NodeId> = store.slots.iter().flatten().map(|s| s.id).filter(|&n| ctx.node(n).is_none()).collect();
        self.native_drop(&dead);
    }

    /// Drop the instances of these nodes when the nodes no longer exist
    /// (hook in `destroy`: the nodes it removed).
    pub(crate) fn native_drop(&mut self, nodes: &[NodeId]) {
        let store = self.native.get_mut();
        if !store.has_instances() || nodes.is_empty() {
            return;
        }
        let ctx = &self.ctx;
        let mut any = false;
        for &n in nodes {
            if ctx.node(n).is_none()
                && let Some(old) = store.take(n)
            {
                // (dropping `old` drops the widget)
                store.placing -= old.places as usize;
                store.watching -= old.child_pointers as usize;
                store.count -= 1;
                any = true;
            }
        }
        if !any {
            return;
        }
        let alive = |n: &NodeId| ctx.node(*n).is_some();
        store.frames.retain(alive);
        store.frames_asleep.retain(alive);
        store.ticks.retain(|(n, _)| alive(n));
        store.capture = store.capture.filter(alive);
        store.hovered = store.hovered.filter(alive);
    }

    /// Tell widgets which of their node's properties changed.
    fn native_props(&mut self) {
        let mut changed_nodes: Vec<(NodeId, Vec<Atom>, bool)> = Vec::new();
        {
            let store = self.native.get_mut();
            if !store.has_instances() {
                return;
            }
            let ctx = &self.ctx;
            // only the nodes that changed: in the order of the instances
            let mut nodes: Vec<NodeId> = ctx.tree().changed().iter().copied().filter(|&n| store.has(n)).collect();
            rf_util::sort::sort_by_key(&mut nodes, |n| n.index());
            nodes.dedup();
            for node in nodes {
                let Some(slot) = store.slot_mut(node) else { continue };
                let Some(n) = ctx.node(slot.id) else { continue };
                if n.dirty == 0 || n.props == slot.props {
                    continue;
                }
                // both lists are sorted by atom: walk them together
                let (old, new) = (&slot.props, &n.props);
                let (mut i, mut j) = (0, 0);
                let mut changed = Vec::new();
                while i < old.len() || j < new.len() {
                    match (old.get(i), new.get(j)) {
                        (Some(a), Some(b)) if a.0 == b.0 => {
                            if a.1 != b.1 {
                                changed.push(a.0);
                            }
                            i += 1;
                            j += 1;
                        }
                        (Some(a), Some(b)) if a.0 < b.0 => {
                            changed.push(a.0);
                            i += 1;
                        }
                        (Some(a), None) => {
                            changed.push(a.0);
                            i += 1;
                        }
                        (_, Some(b)) => {
                            changed.push(b.0);
                            j += 1;
                        }
                        (None, None) => break,
                    }
                }
                slot.props = n.props.clone();
                slot.painted = None;
                // a property that changes the layout may change the measured size
                let info = ctx.type_info(slot.id);
                let layout = changed.iter().any(|a| info.and_then(|t| t.property(*a)).is_some_and(|p| p.flags & rf_core::flags::LAYOUT != 0));
                if layout {
                    slot.measured.clear();
                }
                changed_nodes.push((slot.id, changed, layout));
            }
        }
        for (node, changed, _) in changed_nodes {
            self.native_call(node, |w, cx| w.props_changed(cx, &changed));
            // (a property can make a widget take text: `<math editable>`)
            if let Some(s) = self.native.get_mut().slot_mut(node) {
                s.takes_text = s.widget.takes_text();
            }
        }
    }

    // ---- input (hooks in input.rs) ----------------------------------------

    /// Before the engine handles an event: native widgets get captured
    /// pointer moves, the wheel, keys and text first. `Err`: the event was
    /// used, return these actions. `Ok(Some(e))`: call `native_after(e)`
    /// when the engine is done with the event.
    pub(crate) fn native_before(&mut self, event: &Input) -> Result<Option<Input>, Vec<Action>> {
        if !self.native.get_mut().has_instances() {
            return Ok(None);
        }
        let focused = self.input.focused.filter(|&f| self.native.get_mut().has(f) && self.input.edit.is_none());
        let used = match event {
            Input::PointerMove { x, y } => match self.native.get_mut().capture {
                Some(node) => {
                    self.input.pointer = Some((*x, *y));
                    self.native_pointer(node, *x, *y, |x, y, buttons, mods| Event::PointerMove { x, y, buttons, mods });
                    true
                }
                None => return Ok(Some(event.clone())),
            },
            Input::PointerDown { .. } | Input::PointerUp { .. } | Input::PointerLeave | Input::PointerCancel => return Ok(Some(event.clone())),
            // drops from outside go to `on-drop` handlers only, autofill to its field, a paste to `Ui::paste`, a screen reader's request to the UI
            Input::DropEnter { .. } | Input::DropMove { .. } | Input::DropLeave | Input::Drop { .. } | Input::Pinch { .. } | Input::Pointer(_) | Input::Autofill { .. } | Input::Paste { .. } | Input::Access(_) => false,
            // a widget gets each scroll as it comes (no gliding or flinging)
            Input::ScrollPhase(_) => false,
            Input::Wheel { dx, dy } | Input::Scroll { dx, dy, .. } => {
                let (dx, dy) = (*dx, *dy);
                let Some((x, y)) = self.input.pointer else { return Ok(None) };
                // the widget under the pointer, else the next one above it
                let mut at = self.hit_test(x, y);
                let mut used = false;
                while let Some(node) = at.and_then(|h| self.native_wheel_target(h)) {
                    if self.native_pointer(node, x, y, |x, y, _, mods| Event::Wheel { x, y, dx, dy, mods }) == Some(Handled::Yes) {
                        used = true;
                        break;
                    }
                    at = self.ctx.node(node).and_then(|n| n.parent);
                }
                used
            }
            Input::Key { key, pressed, mods } => {
                self.input.mods = *mods;
                focused.is_some_and(|f| {
                    // the edit keys of the platform, one table for every widget
                    let command = if *pressed { self.edit_command_of(key, *mods) } else { None };
                    command.is_some_and(|c| self.native_edit(f, c, false)) || self.native_event(f, &Event::Key { key: key.clone(), pressed: *pressed, mods: *mods }) == Some(Handled::Yes)
                })
            }
            // A commit takes the place of the composition: the widget gets
            // an empty composition first, then the text.
            Input::Text(t) => focused.is_some_and(|f| {
                if !std::mem::take(&mut self.input.native_preedit).is_empty() {
                    self.native_event(f, &Event::ImePreedit(String::new()));
                }
                self.native_event(f, &Event::Text(t.clone())) == Some(Handled::Yes)
            }),
            Input::ImePreedit(t) => focused.is_some_and(|f| {
                self.input.native_preedit.clone_from(t);
                self.native_event(f, &Event::ImePreedit(t.clone())) == Some(Handled::Yes)
            }),
            // the composition stays as typed text
            Input::ImeFinish => focused.is_some_and(|f| {
                let t = std::mem::take(&mut self.input.native_preedit);
                !t.is_empty() && {
                    self.native_event(f, &Event::ImePreedit(String::new()));
                    self.native_event(f, &Event::Text(t)) == Some(Handled::Yes)
                }
            }),
        };
        if used { Err(self.take_actions()) } else { Ok(None) }
    }

    /// The native widget that gets the wheel over `hit`: the node itself,
    /// or the nearest native widget above it (a widget in a grid cell does
    /// not stop the grid from scrolling). A scroll container on the way
    /// scrolls itself: then none.
    fn native_wheel_target(&self, hit: NodeId) -> Option<NodeId> {
        let store = self.native.borrow();
        let mut cur = Some(hit);
        while let Some(n) = cur {
            if store.has(n) {
                return Some(n);
            }
            if self.frame.layout(n).is_some_and(|l| l.style.layout.overflow == L::Overflow::Scroll) {
                return None;
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    /// Send a pointer event to a widget with local coordinates.
    fn native_pointer(&mut self, node: NodeId, x: f32, y: f32, make: impl FnOnce(f32, f32, u32, Modifiers) -> Event) -> Option<Handled> {
        let (x, y) = self.native_local(node, x, y);
        let e = make(x, y, self.native.get_mut().buttons, self.input.mods);
        self.native_event(node, &e)
    }

    /// After the engine handled a pointer event (hover, focus and `on-*`
    /// actions are done): enter and leave, moves, presses and releases.
    pub(crate) fn native_after(&mut self, event: Input) {
        let under = self.native_under();
        match event {
            Input::PointerMove { x, y } => {
                self.native_hover(under);
                if let Some(node) = under {
                    self.native_pointer(node, x, y, |x, y, buttons, mods| Event::PointerMove { x, y, buttons, mods });
                }
            }
            Input::PointerLeave => self.native_hover(None),
            Input::PointerCancel => {
                // the system took the pointer: no release will come
                let store = self.native.get_mut();
                store.buttons = 0;
                store.capture = None;
                self.native_hover(None);
            }
            Input::PointerDown { x, y, button, .. } => {
                self.native_hover(under);
                let store = self.native.get_mut();
                store.buttons |= button_bit(button);
                if let Some(node) = store.capture.or(under) {
                    // the engine's press gave the focus for the primary button;
                    // the other buttons focus a widget too (a middle click
                    // pastes, a right click opens a menu for what is there)
                    if button != PointerButton::Primary && self.input.focused != Some(node) && self.can_focus(node) {
                        self.input.focus_by_pointer = true;
                        self.focus(Some(node));
                        self.input.focus_by_pointer = false;
                    }
                    let used = self.native_pointer(node, x, y, |x, y, _, mods| Event::PointerDown { x, y, button, mods });
                    let store = self.native.get_mut();
                    if used == Some(Handled::Yes) && store.capture.is_none() && store.has(node) {
                        store.capture = Some(node);
                    }
                }
            }
            Input::PointerUp { x, y, button } => {
                let store = self.native.get_mut();
                store.buttons &= !button_bit(button);
                let captured = store.capture;
                if let Some(node) = captured.or(under) {
                    self.native_pointer(node, x, y, |x, y, _, mods| Event::PointerUp { x, y, button, mods });
                }
                let store = self.native.get_mut();
                if store.buttons == 0 && store.capture.take().is_some() {
                    // the pointer may be somewhere else now: hover again
                    let actions = self.input(Input::PointerMove { x, y });
                    self.input.pending.extend(actions);
                }
            }
            _ => {}
        }
    }

    /// A drag from outside moved over the drop target `now`, after it was
    /// over `old` (hook in `drop_update` and `drop`): the widgets among
    /// them are told. `dropped`: the data, when this is the drop.
    pub(crate) fn native_dropping(&mut self, old: Option<NodeId>, now: Option<NodeId>, (x, y): (f32, f32), dropped: Option<(&str, &[u8])>) {
        if !self.native.get_mut().has_instances() {
            return;
        }
        if let Some(o) = old.filter(|&o| Some(o) != now && self.native.get_mut().has(o)) {
            self.native_event(o, &Event::DropLeave);
        }
        if let Some(n) = now.filter(|&n| self.native.get_mut().has(n)) {
            let (x, y) = self.native_local(n, x, y);
            let event = match dropped {
                Some((mime, data)) => Event::Drop { x, y, mime: Arc::from(mime), data: Arc::from(data) },
                None => Event::DropOver { x, y },
            };
            self.native_event(n, &event);
        }
    }

    /// The native widget under the pointer: the hovered node, or a widget
    /// above it that sees the pointer over its children.
    fn native_under(&mut self) -> Option<NodeId> {
        let hovered = self.input.hovered?;
        let store = self.native.get_mut();
        if store.has(hovered) {
            return Some(hovered);
        }
        if store.watching == 0 {
            return None;
        }
        let mut cur = self.ctx.node(hovered).and_then(|n| n.parent);
        while let Some(n) = cur {
            if store.slot(n).is_some_and(|s| s.child_pointers) {
                return Some(n);
            }
            cur = self.ctx.node(n).and_then(|n| n.parent);
        }
        None
    }

    /// The pointer is over another widget (or none): leave, then enter.
    fn native_hover(&mut self, now: Option<NodeId>) {
        let old = self.native.get_mut().hovered;
        if old == now {
            return;
        }
        self.native.get_mut().hovered = now;
        if let Some(o) = old {
            self.native_event(o, &Event::PointerLeave);
        }
        if let Some(n) = now {
            self.native_event(n, &Event::PointerEnter);
        }
    }

    /// The focus moved (hook in `set_focus`).
    pub(crate) fn native_focus_changed(&mut self, old: Option<NodeId>, new: Option<NodeId>) {
        if old == new || !self.native.get_mut().has_instances() {
            return;
        }
        if let Some(o) = old {
            // the caret area is the focused widget's: it gives it again
            if let Some(s) = self.native.get_mut().slot_mut(o) {
                s.ime = None;
            }
            self.native_event(o, &Event::FocusOut);
        }
        if let Some(n) = new {
            self.native_event(n, &Event::FocusIn);
        }
        // a widget shows the focus: both are painted again
        for n in [old, new].into_iter().flatten() {
            if self.native.get_mut().has(n) {
                self.native.get_mut().mark_dirty(n);
                self.frame.repaint_node(n);
            }
        }
    }

    /// Text for the focused native widget (pasted text when no field is
    /// edited: hook in `insert_text`).
    pub(crate) fn native_text(&mut self, s: &str) -> Vec<Action> {
        match self.input.focused.filter(|&f| self.native.get_mut().has(f)) {
            Some(f) if self.native_event(f, &Event::Text(s.to_string())) == Some(Handled::Yes) => self.take_actions(),
            _ => Vec::new(),
        }
    }

    /// Pasted text for the focused native widget (hook in `Ui::paste`).
    pub(crate) fn native_paste(&mut self, s: &str) -> Vec<Action> {
        match self.input.focused.filter(|&f| self.native.get_mut().has(f)) {
            Some(f) if !self.native_off(f) => {
                self.native_input(f);
                if self.native_call(f, |w, cx| w.paste(cx, s)) == Some(Handled::Yes) { self.take_actions() } else { Vec::new() }
            }
            _ => Vec::new(),
        }
    }

    /// An edit command for a native widget (hook in `Ui::edit_command`).
    /// None: the widget did not use it.
    pub(crate) fn native_command(&mut self, node: NodeId, command: EditCommand) -> Option<Vec<Action>> {
        self.native_edit(node, command, true).then(|| self.take_actions())
    }

    /// The focused native widget, when it keeps a selection of its own
    /// ([`Selectable::Own`]): its selection is the UI's selection then.
    pub(crate) fn native_selecting(&self) -> Option<NodeId> {
        let store = self.native.borrow();
        self.input.focused.filter(|&f| store.slot(f).is_some_and(|s| matches!(s.widget.selectable(), Selectable::Own)))
    }

    /// The selection of the focused native widget, if one that keeps its
    /// own selection has the focus (the inner None: it is empty).
    pub(crate) fn native_selected_clip(&self) -> Option<Option<Clip>> {
        let f = self.native_selecting()?;
        Some(self.native_own_selection(f))
    }

    /// A mouse button is held on a native widget (a drag may be selecting).
    pub(crate) fn native_buttons_down(&self) -> bool {
        self.native.borrow().buttons != 0
    }

    /// Is the focus on a native widget? Whether it takes typed text is
    /// [`Ui::takes_text`](crate::Ui::takes_text): a viewport does not.
    pub fn native_focused(&self) -> bool {
        self.input.focused.is_some_and(|f| self.is_native(f))
    }

    /// Does the focused node hold a native widget that takes typed text
    /// ([`NativeWidget::takes_text`])? Part of [`Ui::takes_text`].
    pub(crate) fn native_takes_text(&self) -> bool {
        let Some(node) = self.input.focused else { return false };
        self.native.borrow().slot(node).is_some_and(|s| s.takes_text)
    }

    /// The caret area the focused native widget gave with
    /// [`WidgetCx::set_ime_area`], in window coordinates (hook in `ime_area`).
    pub(crate) fn native_ime_area(&self) -> Option<Rect> {
        let store = self.native.borrow();
        if !store.has_instances() {
            return None;
        }
        let node = self.input.focused?;
        let r = store.slot(node)?.ime?;
        Some(self.frame.rect_out(&self.ctx, &self.input.scroll, node, r))
    }

    /// The native widget that took the press and gets every pointer event
    /// until the buttons are up.
    pub(crate) fn native_capture(&self) -> Option<NodeId> {
        self.native.borrow().capture
    }

    /// The cursor a native widget wants at the pointer (hook in `cursor`).
    pub(crate) fn native_cursor(&self) -> Option<Atom> {
        let store = self.native.borrow();
        if !store.has_instances() {
            return None;
        }
        let node = store.capture.or(self.input.hovered)?;
        let slot = store.slot(node)?;
        let (x, y) = self.input.pointer?;
        let (x, y) = self.native_local(node, x, y);
        self.ctx.lookup_atom(slot.widget.cursor(x, y)?)
    }

    // ---- accessibility (hook in access.rs) --------------------------------

    /// The accessibility nodes inside the native widget `node`, in window
    /// coordinates. Empty for other nodes.
    pub(crate) fn native_access(&self, node: NodeId) -> Vec<AccessNode> {
        self.native_read(node, |widget, cx, origin| {
            let mut b = AccessBuilder { node, origin, open: Vec::new(), done: Vec::new() };
            widget.access(cx, &mut b);
            b.finish()
        })
        .map(|(mut parts, to_screen)| {
            fn place(parts: &mut [AccessNode], to_screen: &Transform) {
                for part in parts {
                    part.bounds = rf_render::map_rect(to_screen, &part.bounds);
                    place(&mut part.children, to_screen);
                }
            }
            place(&mut parts, &to_screen);
            parts
        })
        .unwrap_or_default()
    }

    // ---- parts for tools (hook in parts.rs) ---------------------------------

    /// The parts inside the native widget `node`, in window coordinates.
    pub(crate) fn native_regions(&self, node: NodeId) -> Option<Vec<Region>> {
        let (mut parts, to_screen) = self.native_read(node, |widget, cx, origin| {
            let vars = cx.vars.map(|v| &**v);
            let mut b = InspectBuilder::new(vars);
            widget.inspect(cx, &mut b);
            let mut parts = b.finish();
            Ui::place_regions(&mut parts, &|r: Rect| Rect::new(r.x + origin.0, r.y + origin.1, r.width, r.height));
            parts
        })?;
        if let Some(slot) = self.native.borrow_mut().slot_mut(node) {
            slot.stats.inspects += 1;
        }
        Ui::place_regions(&mut parts, &|r: Rect| rf_render::map_rect(&to_screen, &r));
        Some(parts)
    }

    /// A tool changes a property of a part of the native widget `node`.
    pub(crate) fn native_set_region(&mut self, node: NodeId, path: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        self.native_sync();
        self.native_call(node, |w, cx| w.set_region(cx, path, name, value)).unwrap_or_else(|| Err("the node is not a native widget".into()))
    }

    /// Run `f` on the widget of `node` with a read-only context (for
    /// accessibility and tools), and the origin of its content box in the
    /// node's box. Returns what `f` gave and the node-to-screen transform.
    fn native_read<R>(&self, node: NodeId, f: impl FnOnce(&dyn NativeWidget, &WidgetCx, (f32, f32)) -> R) -> Option<(R, Transform)> {
        let store = self.native.borrow();
        let slot = store.slot(node)?;
        let l = self.frame.layout(node)?;
        let mut out = Outbox::default();
        let cx = WidgetCx {
            node,
            ctx: &self.ctx,
            text: TextEnv { fonts: &self.fonts, set: self.font_set, cache: self.frame.text_cache() },
            style: Some(&l.style),
            vars: self.frame.vars_of(node),
            sheet: self.frame.sheet_of(node),
            size: Size::new(l.content.width, l.content.height),
            scale: self.frame.pixel_scale,
            now: self.now(),
            focused: self.input.focused == Some(node),
            focus_within: focus_within(&self.ctx, self.input.focused, node),
            focus_visible: self.input.focus_visible == Some(node),
            disabled: l.is_off(),
            scroll: self.input.physics.config,
            sizer: None,
            edit: self.edit_env(),
            frame: Some(&self.frame),
            pointer: None,
            out: &mut out,
        };
        // The widget gives rectangles in its content box. On screen they are
        // where the widget's content is: moved by its own scroll offset, then
        // scrolled and transformed like the widget (as the bounds of other nodes).
        let own = self.input.scroll.get(&node).copied().unwrap_or((0.0, 0.0));
        let r = f(&*slot.widget, &cx, (l.content.x - own.0, l.content.y - own.1));
        drop(store);
        Some((r, self.frame.node_to_screen(&self.ctx, &self.input.scroll, node)))
    }
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "native_contract_tests.rs"]
mod contract_tests;
