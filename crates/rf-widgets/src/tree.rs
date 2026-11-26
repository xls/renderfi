//! Small helpers shared by all widgets: walking the tree, registering
//! types, adding parts, copying text properties and reading screen
//! positions. They use only the public renderfi API, so widget crates
//! outside this one (like rf-timeline) use them too.

use renderfi::{Atom, Context, Error, Kind, NodeId, PropDesc, Rect, TypeId, Ui, Value, atoms};

pub fn parent(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node)?.parent
}

pub fn children(ui: &Ui, node: NodeId) -> &[NodeId] {
    ui.context().node(node).map_or(&[], |n| &n.children)
}

/// The type of `node`.
pub fn type_of(ui: &Ui, node: NodeId) -> Option<TypeId> {
    ui.context().node(node).map(|n| n.ty)
}

/// True if `node` has exactly the type `ty`.
pub fn is(ui: &Ui, node: NodeId, ty: TypeId) -> bool {
    type_of(ui, node) == Some(ty)
}

/// True if `node` has the type named `base` or a type derived from it.
pub fn is_a(ui: &Ui, node: NodeId, base: &str) -> bool {
    match (type_of(ui, node), type_id(ui, base)) {
        (Some(t), Ok(b)) => ui.context().registry().is_a(t, b),
        _ => false,
    }
}

/// The nearest node of type `ty`, starting at `node` and going up.
pub fn closest(ui: &Ui, node: NodeId, ty: TypeId) -> Option<NodeId> {
    ancestors(ui, node).find(|&n| is(ui, n, ty))
}

/// `node`, its parent, its grandparent, ... up to the root.
pub fn ancestors(ui: &Ui, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(Some(node), |&n| parent(ui, n))
}

/// True if `node` is `ancestor` or inside it.
pub fn inside(ui: &Ui, node: NodeId, ancestor: NodeId) -> bool {
    ui.context().tree().is_ancestor(ancestor, node)
}

/// Put `child` at `index` among the children of `parent` (it moves if it
/// is elsewhere; nothing happens if it is there already).
pub fn put(ui: &mut Ui, parent: NodeId, index: usize, child: NodeId) -> Result<(), Error> {
    if children(ui, parent).get(index) == Some(&child) {
        return Ok(());
    }
    ui.insert_child(parent, index, child)
}

/// Put `new` where `old` is in its parent. `old` is detached, not destroyed.
pub fn replace(ui: &mut Ui, old: NodeId, new: NodeId) -> Result<(), Error> {
    let p = parent(ui, old).ok_or(Error::InvalidHandle)?;
    let at = children(ui, p).iter().position(|&k| k == old).ok_or(Error::InvalidHandle)?;
    ui.context_mut().detach(old)?;
    ui.insert_child(p, at, new)
}

/// Copy properties from one node to another: `(from, to)` pairs. A property
/// that is not set on `from` is reset on `to`, so calling it again keeps
/// `to` in sync. Used for titles, labels and tooltips that a widget shows
/// in a text node of its own.
pub fn copy_props(ui: &mut Ui, from: NodeId, to: NodeId, pairs: &[(Atom, Atom)]) -> Result<(), Error> {
    for &(src, dst) in pairs {
        let v = ui.context().get_set(from, src).cloned().unwrap_or(Value::Null);
        ui.set(to, dst, v)?;
    }
    Ok(())
}

/// A string property (explicitly set or the type default). "" if missing.
pub fn string(ui: &Ui, node: NodeId, prop: Atom) -> String {
    ui.get(node, prop).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// A number property (explicitly set or the type default).
pub fn number(ui: &Ui, node: NodeId, prop: Atom) -> f64 {
    match ui.get(node, prop) {
        Ok(Value::Float(f)) => f,
        Ok(Value::Int(i)) => i as f64,
        _ => 0.0,
    }
}

pub fn flag(ui: &Ui, node: NodeId, prop: Atom) -> bool {
    ui.get(node, prop) == Ok(Value::Bool(true))
}

/// Where `node` is on screen: its layout rect moved by the scroll offsets
/// of the scroll containers above it. Pointer positions use this space.
pub fn screen_rect(ui: &Ui, node: NodeId) -> Option<Rect> {
    let mut r = ui.layout(node)?.rect;
    for a in ancestors(ui, node).skip(1) {
        let (sx, sy) = ui.scroll_offset(a);
        r.x -= sx;
        r.y -= sy;
    }
    Some(r)
}

// ---- registering types ------------------------------------------------------

/// A new property for [`add_type`].
pub fn prop(name: &str, kind: Kind, default: impl Into<Value>, doc: &str) -> PropDesc {
    PropDesc::new(name, kind, default).with_doc(doc)
}

/// The form rule `validate` (rf-app-kit checks it inside a `form`).
pub(crate) fn validate_prop() -> PropDesc {
    prop("validate", Kind::String, "", "Form validation: names of validators the app registered, separated by spaces.")
}

/// The form rules `required` (what it means for this widget) and `validate`.
pub(crate) fn rules(required: &str) -> Vec<PropDesc> {
    vec![prop("required", Kind::Bool, false, required), validate_prop()]
}

/// Register a type that derives from `base`. `defaults` gives other default
/// values to properties of the base (as CSS text), so stylesheets can still
/// change them. The engine reads type defaults everywhere (cursor, role,
/// handlers, ...), so a widget sets them once here, not on every node.
/// `props` are new properties.
pub fn add_type(ctx: &mut Context, name: &str, base: &str, doc: &str, defaults: &[(&str, &str)], props: Vec<PropDesc>) -> Result<TypeId, Error> {
    let defaults: Vec<(&str, Value)> = defaults.iter().map(|&(p, v)| (p, Value::from(v))).collect();
    ctx.add_type(name, base, doc, &defaults, props)
}

/// Look up a type id by name.
pub fn type_id(ui: &Ui, name: &str) -> Result<TypeId, Error> {
    let ctx = ui.context();
    ctx.registry().find(ctx.intern(name)).ok_or(Error::UnknownType)
}

/// The root node and its size: popups are placed inside it.
pub fn root_rect(ui: &Ui) -> Option<(NodeId, Rect)> {
    let root = ui.context().root()?;
    Some((root, ui.layout(root)?.rect))
}

/// Set `left` and `top` of an absolutely placed node, from screen
/// coordinates. They count from its parent's padding box (the root, or a
/// dialog for popups opened inside one).
pub fn place_at(ui: &mut Ui, node: NodeId, x: f32, y: f32) -> Result<(), Error> {
    let base = parent(ui, node).or_else(|| ui.context().root());
    let (ox, oy) = base.and_then(|p| Some((screen_rect(ui, p)?, ui.layout(p)?.style.layout.border))).map_or((0.0, 0.0), |(r, b)| (r.x + b.left, r.y + b.top));
    ui.set(node, atoms::LEFT, (x - ox).round())?;
    ui.set(node, atoms::TOP, (y - oy).round())
}

// ---- parts: the child nodes a widget makes --------------------------------

/// Add a node of type `ty` with `class` (may be empty) at position `index` of `parent`.
pub fn add(ui: &mut Ui, parent: NodeId, index: usize, ty: &str, class: &str) -> Result<NodeId, Error> {
    let node = ui.add(None, ty, "")?;
    if !class.is_empty() {
        ui.set(node, atoms::CLASS, class)?;
    }
    ui.insert_child(parent, index, node)?;
    Ok(node)
}

/// Add an icon (a registered svg) to `parent`. A press on it goes to the
/// nearest handler above it, like on any other child.
pub fn icon(ui: &mut Ui, parent: NodeId, index: usize, src: &str, class: &str) -> Result<NodeId, Error> {
    let node = add(ui, parent, index, "svg", class)?;
    ui.set(node, atoms::SRC, src)?;
    Ok(node)
}

/// The `i`-th child of `node`.
pub fn part(ui: &Ui, node: NodeId, i: usize) -> Result<NodeId, Error> {
    children(ui, node).get(i).copied().ok_or(Error::InvalidHandle)
}

/// Show or hide a node (`display: none`).
/// Showing goes back to the stylesheet's display, or to `flex` when the
/// type hides the node by default.
pub fn show(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    if !on {
        return ui.set(node, atoms::DISPLAY, atoms::NONE);
    }
    ui.set(node, atoms::DISPLAY, Value::Null)?;
    if ui.get(node, atoms::DISPLAY)? == Value::Atom(atoms::NONE) {
        ui.set(node, atoms::DISPLAY, atoms::FLEX)?;
    }
    Ok(())
}

/// The first node with `class` at or below `root`, in tree order.
pub fn find_class(ui: &Ui, root: NodeId, class: &str) -> Option<NodeId> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if ui.has_class(n, class) {
            return Some(n);
        }
        stack.extend(children(ui, n).iter().rev());
    }
    None
}
