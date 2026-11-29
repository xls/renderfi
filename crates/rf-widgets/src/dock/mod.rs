//! Docking: splits, tab groups and panels, like Blender or VS Code.
//!
//! # The tree
//!
//! The dock is made of node types that [`register`] adds to the engine.
//! Markup can use them like built-in types:
//!
//! ```text
//! <dock id="dock" class="dock-animate">
//!   <dock-split axis="row">
//!     <dock-area size="320">
//!       <dock-panel id="outliner" title="Outliner"> ... </dock-panel>
//!       <dock-panel id="history" title="History"> ... </dock-panel>
//!     </dock-area>
//!     <dock-area>
//!       <dock-panel id="view" title="View"> ... </dock-panel>
//!     </dock-area>
//!   </dock-split>
//! </dock>
//! ```
//!
//! - `dock`: the root. It holds one `dock-split` or `dock-area`.
//! - `dock-split`: lays its children out in a row or a column (`axis`).
//! - `dock-area`: a tab group. It shows one of its panels (`active`).
//! - `dock-panel`: the app's content, with a `title` (and `title-key` for
//!   translation). The node is moved when the user drags its tab; it is never
//!   rebuilt, so everything inside keeps its state.
//! - `dock-float`: a floating group over the dock, at its own place and
//!   size (`left`, `top`, `width`, `height` in pixels). It holds one
//!   `dock-area` or `dock-split`, like the dock itself. A tab dropped with
//!   Shift held floats its panel there; [`Dock::float_panel`] does it from
//!   code. Drag the empty part of a floating tab strip to move the group.
//!   Tabs of a floating group dock again like any other tab. A floating
//!   group whose last panel leaves goes away.
//!
//! [`Dock::attach`] adds the parts the user sees: a `dock-tabs` strip with
//! one `dock-tab` per panel in every area, and a `dock-handle` between the
//! children of every split.
//!
//! The node tree is the only model. Sizes are the `flex-grow` and
//! `flex-basis` of the splits and areas: a fixed size is `flex-grow: 0` plus
//! a `flex-basis` in pixels, a flexible one shares the free space by its
//! `flex-grow`. `size="320"` in markup is a short way to write a fixed size.
//!
//! # Use
//!
//! ```no_run
//! use renderfi::Ui;
//! use rf_widgets::dock::{self, Dock};
//! let mut ui = Ui::new();
//! rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
//! let root = ui.load_markup("<dock id='dock'><dock-panel title='A'/></dock>").unwrap();
//! ui.set_root(root).unwrap();
//! let mut dock = Dock::attach(&mut ui, root).unwrap();
//! // in the event loop:
//! # let event = renderfi::Input::PointerLeave;
//! for action in ui.input(event) {
//!     if !dock.handle(&mut ui, &action) {
//!         // an action of the app
//!     }
//! }
//! ui.update(800.0, 600.0);
//! dock.frame(&mut ui); // only needed for the `dock-animate` class
//! ```
//!
//! # Your own controls in the tab strip
//!
//! `header-slot="node-id"` on a `dock-panel` names a node inside the panel
//! (a select, a button). The dock moves it into the tab strip, at the right
//! of the tabs and before the maximize button, so it needs no row of its
//! own. It shows while the panel is the active one of its area. If the
//! panel is moved to another area, the node goes with it.
//!
//! # Looks
//!
//!
//! The dock sets no colors or sizes of its own, except the things it needs to
//! work. Style it with CSS: `dock-tabs`, `dock-tab`, `dock-tab.active`,
//! `dock-handle`, `dock-max` (the maximize button), `dock-area.maximized`,
//! `.dock-ghost` (follows the pointer while a tab is dragged), `.dock-drop`
//! (shows where the tab would land) and `.dock-enter` (put a `transition` on
//! `flex-grow` and `flex-basis` here to animate new areas).

mod drag;
mod edit;
mod float;
mod layout;

pub use edit::Zone;
pub use layout::MAX_SPLIT_DEPTH;

use crate::tree::{add_type, children, closest, copy_props, is, parent, prop, put, type_id};
use renderfi::{Action, Atom, Error, Kind, LengthUnit, NodeId, TypeId, Ui, Value, atoms};

/// Action names the dock puts on its nodes. All start with [`ACTION_PREFIX`].
pub mod action {
    /// Click a tab to show its panel; drag it to move the panel.
    pub const TAB: &str = "dock:tab";
    /// Drag a handle between two areas.
    pub const RESIZE: &str = "dock:resize";
    /// Click the maximize button of an area.
    pub const MAXIMIZE: &str = "dock:max";
    /// Drag the empty part of a floating tab strip to move the group.
    pub const FLOAT: &str = "dock:float";
}

/// Apps can route every action with this prefix to [`Dock::handle`].
pub const ACTION_PREFIX: &str = "dock:";

/// `(flex-grow, flex-basis in pixels)` of a split or an area.
type Flex = (f32, f32);

/// Shares the free space evenly. The default of splits and areas.
const FLEXIBLE: Flex = (1.0, 0.0);

/// Register the dock node types. [`crate::install`] calls it.
pub(crate) fn register(ui: &mut Ui) -> Result<(), Error> {
    let ctx = ui.context_mut();
    let size = || prop("size", Kind::Float, 0.0, "Fixed size in pixels along the parent split. 0: share the free space. Dock::attach turns it into flex-basis.");
    let shrinkable = [("min-width", "0"), ("min-height", "0")];
    let item = [("flex-grow", "1"), ("flex-basis", "0"), ("min-width", "0"), ("min-height", "0")];
    let axis = Kind::Enum(vec![atoms::ROW, atoms::COLUMN]);

    add_type(ctx, "dock", "box", "Root of a dock tree. Holds one dock-split or dock-area.", &shrinkable, vec![])?;
    add_type(ctx, "dock-split", "box", "Lays out dock-areas and dock-splits in a row or column, with a handle between them.", &item, vec![
        prop("axis", axis, atoms::ROW, "row: children side by side. column: children stacked."),
        size(),
    ])?;
    add_type(ctx, "dock-area", "box", "A tab group: shows one of its dock-panels.", &[("flex-direction", "column"), ("overflow", "hidden")].into_iter().chain(item).collect::<Vec<_>>(), vec![
        prop("active", Kind::Int, 0, "Index of the panel that is shown."),
        size(),
    ])?;
    add_type(ctx, "dock-panel", "box", "App content inside a dock-area.", &[("flex-direction", "column"), ("flex-grow", "1"), ("min-width", "0"), ("min-height", "0")], vec![
        prop("title", Kind::String, "", "Text on the panel's tab."),
        prop("title-key", Kind::String, "", "Language key for the tab text (like text-key)."),
        prop("hide-tab", Kind::Bool, false, "Hide the tab strip while this panel is alone in its area."),
        prop("header-slot", Kind::String, "", "The id of a node inside this panel to show in the tab strip, at the right, before the maximize button, while the panel is the active one."),
    ])?;
    add_type(ctx, "dock-float", "box", "A floating group over the dock at its own place and size (left, top, width, height). Holds one dock-area or dock-split.",
        &[("position", "absolute"), ("flex-direction", "column"), ("min-width", "0"), ("min-height", "0")], vec![])?;
    add_type(ctx, "dock-tabs", "box", "The tab strip of a dock-area. Made by the dock.", &[("flex-shrink", "0"), ("role", "tablist")], vec![])?;
    add_type(ctx, "dock-tab", "box", "One tab. Made by the dock.", &[("on-click", action::TAB), ("on-drag", action::TAB), ("cursor", "pointer"), ("role", "tab")], vec![])?;
    add_type(ctx, "dock-max", "box", "The maximize button of a dock-area. Made by the dock.",
        &[("on-click", action::MAXIMIZE), ("cursor", "pointer"), ("role", "button"), ("label", "Maximize"), ("label-key", "rf.dock.maximize")], vec![])?;
    // the cursor of a row split; handles of column splits set ns-resize
    add_type(ctx, "dock-handle", "box", "The bar between two children of a dock-split. Drag it to resize them. Made by the dock.",
        &[("flex-basis", "4"), ("flex-shrink", "0"), ("on-drag", action::RESIZE), ("cursor", "ew-resize"), ("role", "splitter")], vec![])?;
    Ok(())
}

/// Type ids and property atoms of the dock types, looked up once.
#[derive(Clone, Copy)]
struct Names {
    dock: TypeId,
    float: TypeId,
    split: TypeId,
    area: TypeId,
    panel: TypeId,
    tabs: TypeId,
    handle: TypeId,
    axis: Atom,
    size: Atom,
    active: Atom,
    title: Atom,
    title_key: Atom,
    hide_tab: Atom,
    header_slot: Atom,
}

impl Names {
    fn new(ui: &Ui) -> Result<Names, Error> {
        let ctx = ui.context();
        let ty = |name| type_id(ui, name);
        Ok(Names {
            dock: ty("dock")?,
            float: ty("dock-float")?,
            split: ty("dock-split")?,
            area: ty("dock-area")?,
            panel: ty("dock-panel")?,
            tabs: ty("dock-tabs")?,
            handle: ty("dock-handle")?,
            axis: ctx.intern("axis"),
            size: ctx.intern("size"),
            active: ctx.intern("active"),
            title: ctx.intern("title"),
            title_key: ctx.intern("title-key"),
            hide_tab: ctx.intern("hide-tab"),
            header_slot: ctx.intern("header-slot"),
        })
    }
}

/// One dock tree. It holds only what is not in the node tree: the running
/// drag, the maximized area and sizes that still have to animate in.
pub struct Dock {
    root: NodeId,
    n: Names,
    drag: Option<drag::TabDrag>,
    resize: Option<drag::Resize>,
    /// Sizes to set in the next [`Dock::frame`] (the `dock-animate` class).
    entering: Vec<(NodeId, Flex)>,
    maximized: Option<edit::Maximized>,
    /// A floating group being moved: the group and its place at the start.
    moving: Option<(NodeId, (f32, f32))>,
    /// The smallest size in pixels that dragging a handle leaves to a neighbour.
    pub min_size: f32,
}

impl Dock {
    /// Take over a `dock` node built from markup or code: add tab strips and
    /// handles. The `dock` must hold one `dock-split` or `dock-area`, or only
    /// `dock-panel`s (they become the tabs of one area).
    ///
    /// Parts that already have their tab strip or handles are left as they
    /// are, so attaching again to the same node only gives a new `Dock`.
    pub fn attach(ui: &mut Ui, root: NodeId) -> Result<Dock, Error> {
        let n = Names::new(ui)?;
        if !is(ui, root, n.dock) {
            return Err(Error::InvalidArgument("Dock::attach needs a <dock> node"));
        }
        let mut dock = Dock { root, n, drag: None, resize: None, entering: Vec::new(), maximized: None, moving: None, min_size: 40.0 };
        let (floats, kids): (Vec<NodeId>, Vec<NodeId>) = children(ui, root).iter().partition(|&&k| is(ui, k, n.float));
        if !kids.is_empty() && kids.iter().all(|&k| is(ui, k, n.panel)) {
            let area = ui.add(None, "dock-area", "")?;
            ui.insert_child(root, 0, area)?;
            kids.iter().try_for_each(|&k| ui.append_child(area, k))?;
        }
        let main: Vec<NodeId> = children(ui, root).iter().copied().filter(|&k| !is(ui, k, n.float)).collect();
        let &[item] = &main[..] else {
            return Err(Error::InvalidArgument("a <dock> holds one dock-split or dock-area, or only dock-panels (and dock-floats)"));
        };
        dock.adopt(ui, item)?;
        for float in floats {
            let &[inner] = children(ui, float) else {
                return Err(Error::InvalidArgument("a dock-float holds one dock-split or dock-area"));
            };
            dock.adopt(ui, inner)?;
        }
        Ok(dock)
    }

    /// Add handles and tab strips to a split or area from markup, and to everything below it.
    fn adopt(&mut self, ui: &mut Ui, item: NodeId) -> Result<(), Error> {
        // `size` is a short way to write a fixed flex-basis
        if let Some(px) = ui.context().get_set(item, self.n.size).and_then(Value::as_f32) {
            if px > 0.0 {
                set_flex(ui, item, (0.0, px))?;
            }
            ui.set(item, self.n.size, Value::Null)?;
        }
        let kids = children(ui, item).to_vec();
        if is(ui, item, self.n.split) {
            if kids.iter().any(|&k| is(ui, k, self.n.handle)) {
                // adopted before: only look below
                return self.items(ui, item).collect::<Vec<_>>().into_iter().try_for_each(|k| self.adopt(ui, k));
            }
            kids.iter().try_for_each(|&k| self.adopt(ui, k))?;
            self.set_axis(ui, item, self.is_column(ui, item))?;
            self.link_split(ui, item, &kids)?;
            self.keep_filled(ui, item)
        } else if is(ui, item, self.n.area) {
            if kids.first().is_some_and(|&k| is(ui, k, self.n.tabs)) {
                return Ok(()); // adopted before
            }
            if !kids.iter().all(|&k| is(ui, k, self.n.panel)) {
                return Err(Error::InvalidArgument("a dock-area holds only dock-panels"));
            }
            let tabs = ui.add(None, "dock-tabs", "")?;
            ui.insert_child(item, 0, tabs)?;
            self.sync_tabs(ui, item)
        } else {
            Err(Error::InvalidArgument("a dock-split holds only dock-splits and dock-areas"))
        }
    }

    // ---- reading the tree -------------------------------------------------

    /// The `dock` node.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Every area, in tree order: the docked ones, then the floating ones.
    pub fn areas(&self, ui: &Ui) -> Vec<NodeId> {
        let mut out = Vec::new();
        let tops = std::iter::once(self.main_item(ui)).chain(self.floats(ui).into_iter().map(|f| children(ui, f).first().copied()));
        for top in tops.flatten() {
            let mut stack = vec![top];
            while let Some(n) = stack.pop() {
                if is(ui, n, self.n.area) {
                    out.push(n);
                } else if is(ui, n, self.n.split) {
                    stack.extend(self.items(ui, n).rev());
                }
            }
        }
        out
    }

    /// The docked split or area: the first child of the dock that is not
    /// a floating group (nor the ghost of a drag).
    fn main_item(&self, ui: &Ui) -> Option<NodeId> {
        children(ui, self.root).iter().copied().find(|&k| is(ui, k, self.n.split) || is(ui, k, self.n.area))
    }

    /// The panels of `area`, in tab order.
    pub fn panels<'a>(&self, ui: &'a Ui, area: NodeId) -> &'a [NodeId] {
        // the first child is the tab strip
        children(ui, area).get(1..).unwrap_or(&[])
    }

    /// The panel that `area` shows.
    pub fn active_panel(&self, ui: &Ui, area: NodeId) -> Option<NodeId> {
        self.panels(ui, area).get(self.active_index(ui, area)).copied()
    }

    /// The area of this dock that `node` is in (a panel, a tab, or anything inside them).
    pub fn area_of(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        closest(ui, node, self.n.area).filter(|&a| self.owns(ui, a))
    }

    /// The tab of `panel`.
    pub fn tab_of(&self, ui: &Ui, panel: NodeId) -> Option<NodeId> {
        let area = parent(ui, panel)?;
        let i = self.panels(ui, area).iter().position(|&p| p == panel)?;
        children(ui, *children(ui, area).first()?).get(i).copied()
    }

    /// The panel with this [`Dock::panel_key`].
    pub fn find_panel(&self, ui: &Ui, key: &str) -> Option<NodeId> {
        self.areas(ui).into_iter().flat_map(|a| self.panels(ui, a)).copied().find(|&p| self.panel_key(ui, p) == key)
    }

    /// The name of a panel in saved layouts: its `id`, else its `title-key`, else its `title`.
    pub fn panel_key(&self, ui: &Ui, panel: NodeId) -> String {
        let text = |prop| ui.context().get_set(panel, prop).and_then(Value::as_str).filter(|s| !s.is_empty());
        text(atoms::ID).or_else(|| text(self.n.title_key)).or_else(|| text(self.n.title)).unwrap_or_default().to_string()
    }

    /// The area that is maximized now.
    pub fn maximized(&self) -> Option<NodeId> {
        self.maximized.as_ref().map(|max| max.area)
    }

    /// True if `node` is inside this dock and not inside a nested one.
    fn owns(&self, ui: &Ui, node: NodeId) -> bool {
        closest(ui, node, self.n.dock) == Some(self.root)
    }

    /// The splits and areas inside `split` (every second child; handles are between them).
    fn items<'a>(&self, ui: &'a Ui, split: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + 'a {
        children(ui, split).iter().copied().step_by(2)
    }

    fn is_column(&self, ui: &Ui, split: NodeId) -> bool {
        ui.get(split, self.n.axis) == Ok(Value::Atom(atoms::COLUMN))
    }

    fn active_index(&self, ui: &Ui, area: NodeId) -> usize {
        match ui.get(area, self.n.active) {
            Ok(Value::Int(i)) => i.max(0) as usize,
            _ => 0,
        }
    }

    /// The size `node` has in the normal layout: not maximized, and after
    /// it has animated in.
    fn final_flex(&self, ui: &Ui, node: NodeId) -> Flex {
        let normal = self.maximized.iter().flat_map(|max| &max.sizes);
        self.entering.iter().chain(normal).find(|(n, _)| *n == node).map_or_else(|| flex(ui, node), |(_, f)| *f)
    }

    // ---- events -----------------------------------------------------------

    /// Handle an action from `Ui::input`. Returns true if it was a dock
    /// action of this dock; the app should then ignore it.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        if !a.name.starts_with(ACTION_PREFIX) || !self.owns(ui, a.node) {
            return false;
        }
        let result = match (&*a.name, a.event) {
            (action::TAB, "click") => self.show_tab(ui, a.node),
            (action::TAB, "drag-start") => self.tab_drag_start(ui, a),
            (action::TAB, "drag") => self.tab_drag_move(ui, a),
            (action::TAB, "drag-end") => self.tab_drop(ui, a),
            (action::RESIZE, "drag-start") => self.resize_start(ui, a),
            (action::RESIZE, "drag") => self.resize_move(ui, a),
            (action::RESIZE, "drag-end") => self.resize_move(ui, a).inspect(|_| self.resize = None),
            (action::MAXIMIZE, "click") => self.area_of(ui, a.node).map_or(Ok(()), |area| self.toggle_maximize(ui, area)),
            (action::FLOAT, "drag-start") => self.float_drag_start(ui, a),
            (action::FLOAT, "drag") => self.float_drag_move(ui, a),
            (action::FLOAT, "drag-end") => self.float_drag_move(ui, a).inspect(|_| self.moving = None),
            _ => return false,
        };
        debug_assert!(result.is_ok(), "dock action {}/{}: {result:?}", a.name, a.event);
        true
    }

    /// Start the size animations of new areas. Call it once per frame, after
    /// `Ui::update` or a render. Returns true if something changed: draw
    /// another frame. Only the `dock-animate` class needs this.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        rf_trace::zone!("dock.frame");
        let changed = !self.entering.is_empty();
        for (node, size) in self.entering.drain(..) {
            // a node destroyed meanwhile is fine
            let _ = set_flex(ui, node, size);
        }
        changed
    }

    // ---- tabs -------------------------------------------------------------

    /// Show `panel` in its area (bring its tab to the front).
    pub fn activate(&self, ui: &mut Ui, panel: NodeId) -> Result<(), Error> {
        let area = parent(ui, panel).ok_or(Error::InvalidHandle { node: panel })?;
        let i = self.panels(ui, area).iter().position(|&p| p == panel).ok_or(Error::NO_NODE)?;
        ui.set(area, self.n.active, i as i64)?;
        self.show_active(ui, area)
    }

    fn show_tab(&self, ui: &mut Ui, tab: NodeId) -> Result<(), Error> {
        self.panel_of_tab(ui, tab).map_or(Ok(()), |panel| self.activate(ui, panel))
    }

    fn panel_of_tab(&self, ui: &Ui, tab: NodeId) -> Option<NodeId> {
        let strip = parent(ui, tab)?;
        let i = children(ui, strip).iter().position(|&t| t == tab)?;
        self.panels(ui, parent(ui, strip)?).get(i).copied()
    }

    /// Build the tab strip of `area` again from its panels.
    fn sync_tabs(&self, ui: &mut Ui, area: NodeId) -> Result<(), Error> {
        let kids = children(ui, area).to_vec();
        let (strip, panels) = (kids[0], &kids[1..]);
        // header slots belong to the app: back into their panels before the strip is rebuilt
        // (also the ones of a panel that left this area: it may be in another one now)
        let all: Vec<NodeId> = self.areas(ui).into_iter().flat_map(|a| self.panels(ui, a).to_vec()).collect();
        for c in children(ui, strip).to_vec() {
            let id = ui.context().get_set(c, atoms::ID).and_then(Value::as_str).map(str::to_string).unwrap_or_default();
            if let Some(&owner) = all.iter().find(|&&p| !id.is_empty() && self.header_slot_id(ui, p) == id) {
                ui.append_child(owner, c)?;
            }
        }
        for old in children(ui, strip).to_vec() {
            ui.destroy(old)?;
        }
        for &panel in panels {
            let tab = ui.add(Some(strip), "dock-tab", "")?;
            self.title_text(ui, tab, panel)?;
        }
        let spacer = ui.add(Some(strip), "box", "flex-grow: 1")?;
        if self.float_of(ui, area).is_some() {
            // the empty part of a floating strip moves the group
            ui.set(spacer, atoms::ON_DRAG, action::FLOAT)?;
            ui.set(spacer, atoms::CURSOR, atoms::MOVE)?;
        }
        // the header slots of the panels, then the maximize button
        for &panel in panels {
            if let Some(node) = self.header_slot(ui, panel) {
                ui.append_child(strip, node)?;
            }
        }
        ui.add(Some(strip), "dock-max", "")?;
        // `dock-area::part(tabs)`, `part(tab)`, `part(max)`
        crate::tree::mark_part(ui, strip, area, "dock-tabs", "")?;
        crate::tree::adopt_parts(ui, area, strip, &|_, _| false)?;
        let bare = panels.len() == 1 && ui.get(panels[0], self.n.hide_tab) == Ok(Value::Bool(true));
        ui.set(strip, atoms::DISPLAY, if bare { Value::Atom(atoms::NONE) } else { Value::Null })?;
        self.show_active(ui, area)
    }

    /// Show the active panel of `area`, hide the others, and mark its tab.
    fn show_active(&self, ui: &mut Ui, area: NodeId) -> Result<(), Error> {
        let kids = children(ui, area).to_vec();
        let (tabs, panels) = (children(ui, kids[0]).to_vec(), &kids[1..]);
        let active = self.active_index(ui, area).min(panels.len().saturating_sub(1));
        ui.set(area, self.n.active, active as i64)?;
        for (i, (&panel, &tab)) in panels.iter().zip(&tabs).enumerate() {
            ui.set_class(tab, "active", i == active)?;
            ui.set(panel, atoms::DISPLAY, if i == active { Value::Null } else { Value::Atom(atoms::NONE) })?;
            // the header slot of a panel that is not shown is hidden too
            if let Some(slot) = self.header_slot(ui, panel) {
                ui.set(slot, atoms::DISPLAY, if i == active { Value::Null } else { Value::Atom(atoms::NONE) })?;
            }
        }
        Ok(())
    }

    /// The id in the `header-slot` of `panel` (empty: none).
    fn header_slot_id(&self, ui: &Ui, panel: NodeId) -> String {
        ui.context().get_set(panel, self.n.header_slot).and_then(Value::as_str).unwrap_or_default().to_string()
    }

    /// The node the `header-slot` of `panel` names.
    fn header_slot(&self, ui: &Ui, panel: NodeId) -> Option<NodeId> {
        Some(self.header_slot_id(ui, panel)).filter(|s| !s.is_empty()).and_then(|id| ui.find(&id))
    }

    /// Add a text node with the title of `panel` to `parent` (a tab or the drag ghost).
    fn title_text(&self, ui: &mut Ui, parent: NodeId, panel: NodeId) -> Result<(), Error> {
        let text = ui.add(Some(parent), "text", "")?;
        copy_props(ui, panel, text, &[(self.n.title, atoms::TEXT), (self.n.title_key, atoms::TEXT_KEY)])
    }

    // ---- building blocks --------------------------------------------------

    /// A new, empty area with its tab strip.
    fn new_area(&self, ui: &mut Ui) -> Result<NodeId, Error> {
        let area = ui.add(None, "dock-area", "")?;
        ui.add(Some(area), "dock-tabs", "")?;
        Ok(area)
    }

    fn new_split(&self, ui: &mut Ui, column: bool) -> Result<NodeId, Error> {
        let split = ui.add(None, "dock-split", "")?;
        self.set_axis(ui, split, column)?;
        Ok(split)
    }

    /// Set the `axis` of a split and the flex direction that goes with it.
    fn set_axis(&self, ui: &mut Ui, split: NodeId, column: bool) -> Result<(), Error> {
        let axis = if column { atoms::COLUMN } else { atoms::ROW };
        ui.set(split, self.n.axis, axis)?;
        ui.set(split, atoms::FLEX_DIRECTION, axis)
    }

    fn new_handle(&self, ui: &mut Ui, column: bool) -> Result<NodeId, Error> {
        let handle = ui.add(None, "dock-handle", "")?;
        if column {
            ui.set(handle, atoms::CURSOR, atoms::NS_RESIZE)?;
        }
        Ok(handle)
    }

    /// Make `items` the children of `split`, with a handle between them.
    /// `split` must hold no other children.
    fn link_split(&self, ui: &mut Ui, split: NodeId, items: &[NodeId]) -> Result<(), Error> {
        let column = self.is_column(ui, split);
        for (i, &item) in items.iter().enumerate() {
            if i > 0 {
                let handle = self.new_handle(ui, column)?;
                ui.insert_child(split, 2 * i - 1, handle)?;
            }
            put(ui, split, 2 * i, item)?;
        }
        Ok(())
    }
}

fn flex(ui: &Ui, node: NodeId) -> Flex {
    let grow = ui.get(node, atoms::FLEX_GROW).ok().and_then(|v| v.as_f32()).unwrap_or(0.0);
    let basis = match ui.get(node, atoms::FLEX_BASIS) {
        Ok(Value::Length(l)) if l.unit == LengthUnit::Px => l.value,
        _ => 0.0,
    };
    (grow, basis)
}

fn set_flex(ui: &mut Ui, node: NodeId, (grow, basis): Flex) -> Result<(), Error> {
    ui.set(node, atoms::FLEX_GROW, grow)?;
    ui.set(node, atoms::FLEX_BASIS, basis)
}
