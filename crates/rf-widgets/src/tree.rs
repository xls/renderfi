//! Small helpers shared by all widgets: walking the tree, registering
//! types, adding parts, copying text properties and reading screen
//! positions. They use only the public renderfi API, so widget crates
//! outside this one (like rf-timeline) use them too.

use renderfi::{Atom, Context, Error, Kind, NodeId, PropDesc, Rect, TypeDesc, TypeId, Ui, Value, atoms};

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
    PropDesc { name: name.into(), kind, default: default.into(), flags: 0, doc: doc.into() }
}

/// Register a type that derives from `base`. `defaults` gives other default
/// values to properties of the base (as CSS text), so stylesheets can still
/// change them. The engine reads type defaults everywhere (cursor, role,
/// handlers, ...), so a widget sets them once here, not on every node.
/// `props` are new properties.
pub fn add_type(ctx: &mut Context, name: &str, base: &str, doc: &str, defaults: &[(&str, &str)], mut props: Vec<PropDesc>) -> Result<TypeId, Error> {
    let base_info = ctx.registry().find(ctx.intern(base)).and_then(|t| ctx.registry().get(t)).ok_or(Error::UnknownType)?.clone();
    for &(prop, value) in defaults {
        let p = base_info.property(ctx.intern(prop)).ok_or(Error::UnknownProperty)?;
        props.push(PropDesc { name: prop.into(), kind: p.kind.clone(), default: value.into(), flags: p.flags, doc: p.doc.to_string() });
    }
    ctx.register_type(TypeDesc { name: name.into(), base: Some(base.into()), doc: doc.into(), props })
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

/// Set `left` and `top` of an absolutely placed child of the root, from
/// screen coordinates.
pub fn place_at(ui: &mut Ui, node: NodeId, x: f32, y: f32) -> Result<(), Error> {
    let (ox, oy) = root_rect(ui).map_or((0.0, 0.0), |(_, r)| (r.x, r.y));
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
