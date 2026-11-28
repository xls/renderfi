//! Composite widgets from other crates.
//!
//! A composite widget is a node type whose look is made of child nodes
//! (its parts) and whose behavior is code: like `slider` or `select` in
//! this crate. Implement [`Composite`] and register it with
//! [`Widgets::register_composite`]; the widget then has the same life as
//! the built-in ones:
//!
//! - its parts are built once per node, when [`Widgets`] first sees it;
//! - [`Composite::sync`] shows its properties in the parts after every
//!   change (markup, data bindings, `ui.set`), and from [`Widgets::sync`];
//! - actions of the node and its parts whose names start with `widget:`
//!   come to [`Composite::action`], keys of the focused widget to
//!   [`Composite::key`];
//! - it can open a popup ([`CompositeCx::open_popup`],
//!   [`CompositeCx::open_list`]) that takes the focus and gives it back;
//! - it has a tooltip (`tooltip`, `tooltip-key`) and an `on-change` action.
//!
//! One object serves all nodes of the type, and the state of a widget is
//! in its node's properties. A UI without composite widgets pays one test
//! per frame for all of this.

use super::list::ListSpec;
use super::{Anchor, PopupBody, WidgetKind, Widgets, action};
use crate::tree::{inside, prop};
use renderfi::{Action, Atom, Error, Key, Kind, Modifiers, NodeId, PropDesc, TypeId, Ui, Value};

/// The code of a composite widget type. One object serves every node of
/// the type; keep a widget's state in its node's properties.
pub trait Composite: Send + 'static {
    /// Add the parts (child nodes) of a new widget. Called once per node.
    /// Give the parts types of their own (`rf_widgets::tree::add_type`), so
    /// their styles and handlers are type defaults and CSS can change them.
    fn build(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error>;

    /// Show the node's properties in its parts. Called after `build`,
    /// after every change of the UI, and by [`Widgets::sync`]. Setting a
    /// property to the value it has costs nothing, so just set them all.
    fn sync(&self, ui: &mut Ui, node: NodeId) -> Result<(), Error>;

    /// An action of the widget (`cx.node()`), of one of its parts or of a
    /// node in its popup: `a.node` is the node with the handler. Only
    /// actions whose names start with `widget:` come here (name them after
    /// your type: `widget:stepper`).
    fn action(&mut self, cx: &mut CompositeCx, a: &Action) -> Result<(), Error> {
        let _ = (cx, a);
        Ok(())
    }

    /// A key pressed while the widget, one of its parts or its own popup
    /// has the focus. Return true when the key was used.
    fn key(&mut self, cx: &mut CompositeCx, key: &Key, mods: Modifiers) -> Result<bool, Error> {
        let _ = (cx, key, mods);
        Ok(false)
    }

    /// The user chose a row of the list opened with
    /// [`CompositeCx::open_list`]; `source` is the node the row was made from.
    fn picked(&mut self, cx: &mut CompositeCx, source: NodeId) -> Result<(), Error> {
        let _ = (cx, source);
        Ok(())
    }

    /// Does the focused widget `node` take this key itself, so the app must
    /// not use it as a shortcut (see [`Widgets::wants_key`])?
    fn wants_key(&self, ui: &Ui, node: NodeId, key: &Key, mods: Modifiers) -> bool {
        let _ = (ui, node, key, mods);
        false
    }

    /// Once per [`Widgets::frame`], with every node of the type: work that
    /// follows the layout (parts that depend on the widget's size).
    /// Return true when something changed and another frame is needed.
    fn frame(&mut self, ui: &mut Ui, widgets: &mut Widgets, nodes: &[NodeId]) -> bool {
        let _ = (ui, widgets, nodes);
        false
    }

    /// When the next frame must run without input, as a time of `Ui::now`
    /// (see [`Widgets::wake_at`]).
    fn wake_at(&self) -> Option<f64> {
        None
    }
}

/// What a composite widget works with in a callback: the UI, the other
/// widgets and its own node.
pub struct CompositeCx<'a> {
    pub ui: &'a mut Ui,
    pub widgets: &'a mut Widgets,
    node: NodeId,
}

impl CompositeCx<'_> {
    /// The widget's node.
    pub fn node(&self) -> NodeId {
        self.node
    }

    /// Tell the app that the user changed the value: an action with the
    /// node's `on-change` name and the event "change".
    pub fn changed(&mut self) {
        self.widgets.emit_change(self.ui, self.node);
    }

    /// Give the app an action of your own making.
    pub fn send(&mut self, action: Action) {
        self.widgets.out.push(action);
    }

    /// Open an empty popup under the widget (see [`Widgets::open_popup`]).
    pub fn open_popup(&mut self, class: &str, role: &str) -> Result<NodeId, Error> {
        let anchor = self.below()?;
        self.widgets.open_popup(self.ui, self.node, class, role, anchor)
    }

    /// Open a popup list under the widget with one row per source node
    /// (see [`Widgets::open_list`]). The chosen row comes to
    /// [`Composite::picked`].
    pub fn open_list(&mut self, spec: ListSpec) -> Result<(), Error> {
        let anchor = self.below()?;
        self.widgets.open_list(self.ui, self.node, anchor, spec)
    }

    /// The widget's open popup.
    pub fn popup(&self) -> Option<NodeId> {
        self.widgets.popup_of(self.node)
    }

    /// Close the widget's popup, if it is open.
    pub fn close_popup(&mut self) {
        if self.popup().is_some() {
            self.widgets.close_popup(self.ui);
        }
    }

    fn below(&self) -> Result<Anchor, Error> {
        crate::tree::screen_rect(self.ui, self.node).map(Anchor::Below).ok_or(Error::NO_NODE)
    }
}

/// One registered type.
struct Entry {
    ty: TypeId,
    /// The `parts-built` property.
    built: Atom,
    /// False when the parts come from elsewhere (a markup component's
    /// template, see `Widgets::attach_composite`): `build` is not called.
    builds: bool,
    /// None while one of its `&mut self` callbacks runs.
    widget: Option<Box<dyn Composite>>,
    /// The nodes of the type, found at the last sync of the tree.
    nodes: Vec<NodeId>,
}

/// The composite types of one [`Widgets`].
#[derive(Default)]
pub(crate) struct Registry {
    entries: Vec<Entry>,
    /// Per type id: index into `entries` + 1, or 0.
    by_type: Vec<u32>,
}

impl Registry {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn kind(&self, ty: TypeId) -> Option<WidgetKind> {
        match self.by_type.get(ty.0 as usize) {
            Some(&i) if i > 0 => Some(WidgetKind::Custom(i - 1)),
            _ => None,
        }
    }

    /// Build the parts of `node` if it has none yet, then show its state.
    pub(crate) fn sync(&self, ui: &mut Ui, i: u32, node: NodeId) -> Result<(), Error> {
        let e = &self.entries[i as usize];
        // while a callback of the type runs, it syncs its nodes itself
        let Some(w) = &e.widget else { return Ok(()) };
        if e.builds && ui.get(node, e.built) != Ok(Value::Bool(true)) {
            w.build(ui, node)?;
            ui.set(node, e.built, true)?;
        }
        w.sync(ui, node)
    }

    /// Remember the nodes of every type (from the tree walk of `sync_all`).
    pub(crate) fn set_nodes(&mut self, widgets: &[(NodeId, WidgetKind)]) {
        if self.entries.is_empty() {
            return;
        }
        for e in &mut self.entries {
            e.nodes.clear();
        }
        for &(node, kind) in widgets {
            if let WidgetKind::Custom(i) = kind {
                self.entries[i as usize].nodes.push(node);
            }
        }
    }

    pub(crate) fn wake_at(&self) -> Option<f64> {
        self.entries.iter().filter_map(|e| e.widget.as_ref()?.wake_at()).reduce(f64::min)
    }
}

/// Properties every composite type gets, unless it or its base has them.
fn common_props() -> [PropDesc; 4] {
    [
        prop("tooltip", Kind::String, "", "Text shown after the pointer rests on the node."),
        prop("tooltip-key", Kind::String, "", "Language key of the tooltip (like text-key)."),
        prop("on-change", Kind::String, "", "Action name sent when the user changes the value."),
        prop("parts-built", Kind::Bool, false, "True once the widget's parts are made. Set by Widgets."),
    ]
}

impl Widgets {
    /// Register a composite widget type: a node type whose parts are child
    /// nodes and whose behavior is `widget` (see [`Composite`]).
    ///
    /// `base` is the type it derives from (usually "box"), `props` its new
    /// properties and `defaults` new defaults for properties of the base, as
    /// CSS text (like `rf_widgets::tree::add_type`). The type also gets
    /// `tooltip`, `tooltip-key` and `on-change` properties, and defaults
    /// that send its keys and hover to the widgets (`on-key`, `on-hover`).
    ///
    /// Call it before loading markup that uses the type. Nodes of exactly
    /// this type are the widgets (not types derived from it). Registering
    /// a name again replaces the code.
    pub fn register_composite(&mut self, ui: &mut Ui, name: &str, base: &str, mut props: Vec<PropDesc>, defaults: &[(&str, &str)], widget: impl Composite) -> Result<TypeId, Error> {
        let base_info = match ui.context().registry().find(ui.context().intern(base)).and_then(|t| ui.context().registry().get(t)) {
            Some(info) => info.clone(),
            None => return Err(crate::tree::unknown_type(ui, base)),
        };
        let ctx = ui.context_mut();
        for p in common_props() {
            if !props.iter().any(|q| q.name == p.name) && base_info.property(ctx.intern(&p.name)).is_none() {
                props.push(p);
            }
        }
        let mut all: Vec<(&str, &str)> = defaults.to_vec();
        for d in [("on-key", action::KEY), ("on-hover", action::TIP)] {
            if !all.iter().any(|a| a.0 == d.0) {
                all.push(d);
            }
        }
        let ty = crate::tree::add_type(ctx, name, base, "A composite widget.", &all, props)?;
        self.add_composite(ui, ty, Box::new(widget), true);
        Ok(ty)
    }

    /// Give a type that exists already the behavior `widget`: most often a
    /// markup component (`ui.load_components`), whose template makes the
    /// parts, so [`Composite::build`] is not called. Its props are the
    /// state; [`Composite::sync`], actions (`on-click="widget:..."` in the
    /// template), keys, popups and frames work as for
    /// [`Widgets::register_composite`]. The type keeps its properties and
    /// defaults; give it `on-key="widget:key"` in its `<component>` to
    /// get keys.
    pub fn attach_composite(&mut self, ui: &mut Ui, ty: TypeId, widget: impl Composite) -> Result<(), Error> {
        ui.context().registry().get(ty).ok_or_else(|| ui.context().registry().unknown_type_id(ty))?;
        self.add_composite(ui, ty, Box::new(widget), false);
        Ok(())
    }

    fn add_composite(&mut self, ui: &mut Ui, ty: TypeId, widget: Box<dyn Composite>, builds: bool) {
        let built = ui.context().intern("parts-built");
        let reg = &mut self.custom;
        let entry = Entry { ty, built, builds, widget: Some(widget), nodes: Vec::new() };
        let i = match reg.entries.iter().position(|e| e.ty == ty) {
            Some(i) => {
                reg.entries[i] = entry;
                i
            }
            None => {
                reg.entries.push(entry);
                reg.entries.len() - 1
            }
        };
        if reg.by_type.len() <= ty.0 as usize {
            reg.by_type.resize(ty.0 as usize + 1, 0);
        }
        reg.by_type[ty.0 as usize] = i as u32 + 1;
        // the next frame looks at the whole tree again
        self.seen = u64::MAX;
    }

    /// Run a `&mut self` callback of composite type `i` for `node`.
    pub(crate) fn composite_call<R>(&mut self, ui: &mut Ui, i: u32, node: NodeId, f: impl FnOnce(&mut dyn Composite, &mut CompositeCx) -> R) -> Option<R> {
        let mut w = self.custom.entries[i as usize].widget.take()?;
        let r = f(&mut *w, &mut CompositeCx { ui, widgets: self, node });
        let slot = &mut self.custom.entries[i as usize].widget;
        // registered again during the call: the new code stays
        if slot.is_none() {
            *slot = Some(w);
        }
        Some(r)
    }

    /// The composite widget an action or key from `node` belongs to: the
    /// owner of the popup `node` is in, else the widget at or above it.
    fn composite_of(&self, ui: &Ui, node: NodeId) -> Option<(NodeId, u32)> {
        let from = match &self.popup {
            Some(p) if matches!(p.body, PopupBody::Custom) && inside(ui, node, p.node) => p.owner,
            _ => node,
        };
        match self.widget_of(ui, from)? {
            (n, WidgetKind::Custom(i)) => Some((n, i)),
            _ => None,
        }
    }

    /// A `widget:` action that is not one of the built-in widgets'.
    pub(crate) fn composite_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        if self.custom.is_empty() {
            return Ok(());
        }
        let Some((node, i)) = self.composite_of(ui, a.node) else { return Ok(()) };
        // the press that closed the widget's popup must not open it again
        if a.event == "click" && self.suppress == Some(node) {
            self.suppress = None;
            return Ok(());
        }
        self.composite_call(ui, i, node, |w, cx| w.action(cx, a)).unwrap_or(Ok(()))
    }

    /// A key in the popup that the composite widget `owner` filled itself.
    pub(crate) fn composite_key(&mut self, ui: &mut Ui, owner: NodeId, key: &Key, mods: Modifiers) -> bool {
        let Some((node, i)) = self.composite_of(ui, owner) else { return false };
        let r = self.composite_call(ui, i, node, |w, cx| w.key(cx, key, mods)).unwrap_or(Ok(false));
        debug_assert!(r.is_ok(), "composite key: {r:?}");
        r.unwrap_or(false)
    }

    pub(crate) fn composite_wants_key(&self, ui: &Ui, key: &Key, mods: Modifiers) -> bool {
        if self.custom.is_empty() {
            return false;
        }
        let Some((node, i)) = ui.focused().and_then(|f| self.composite_of(ui, f)) else { return false };
        self.custom.entries[i as usize].widget.as_ref().is_some_and(|w| w.wants_key(ui, node, key, mods))
    }

    /// The per-frame hooks of the composite types. True if one changed
    /// something. Also closes a popup whose owner is gone.
    pub(crate) fn composites_frame(&mut self, ui: &mut Ui) -> bool {
        if self.popup.as_ref().is_some_and(|p| matches!(p.body, PopupBody::Custom) && ui.context().node(p.owner).is_none()) {
            self.close_popup(ui);
        }
        let mut changed = false;
        for i in 0..self.custom.entries.len() {
            let e = &mut self.custom.entries[i];
            let Some(mut w) = e.widget.take() else { continue };
            let mut nodes = std::mem::take(&mut e.nodes);
            nodes.retain(|&n| ui.context().node(n).is_some());
            changed |= w.frame(ui, self, &nodes);
            let e = &mut self.custom.entries[i];
            if e.widget.is_none() {
                e.widget = Some(w);
            }
            if e.nodes.is_empty() {
                e.nodes = nodes;
            }
        }
        changed
    }
}
