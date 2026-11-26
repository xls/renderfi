//! Small helpers shared by all widgets: walking the tree, registering
//! types, copying text properties and reading screen positions.

use renderfi::{Atom, Context, Error, Kind, NodeId, PropDesc, Rect, TypeDesc, TypeId, Ui, Value, atoms};

pub(crate) fn parent(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node)?.parent
}

pub(crate) fn children(ui: &Ui, node: NodeId) -> &[NodeId] {
    ui.context().node(node).map_or(&[], |n| &n.children)
}

/// The type of `node`.
pub(crate) fn type_of(ui: &Ui, node: NodeId) -> Option<TypeId> {
    ui.context().node(node).map(|n| n.ty)
}

/// True if `node` has exactly the type `ty`.
pub(crate) fn is(ui: &Ui, node: NodeId, ty: TypeId) -> bool {
    type_of(ui, node) == Some(ty)
}

/// The nearest node of type `ty`, starting at `node` and going up.
pub(crate) fn closest(ui: &Ui, node: NodeId, ty: TypeId) -> Option<NodeId> {
    ancestors(ui, node).find(|&n| is(ui, n, ty))
}

/// `node`, its parent, its grandparent, ... up to the root.
pub(crate) fn ancestors(ui: &Ui, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(Some(node), |&n| parent(ui, n))
}

/// True if `node` is `ancestor` or inside it.
pub(crate) fn inside(ui: &Ui, node: NodeId, ancestor: NodeId) -> bool {
    ui.context().tree().is_ancestor(ancestor, node)
}

/// Make `kids` the children of `parent`, in this order.
/// `kids` must name every node that should stay a child.
/// (The engine can only append, so each node is appended again.)
pub(crate) fn set_children(ui: &mut Ui, parent: NodeId, kids: &[NodeId]) -> Result<(), Error> {
    kids.iter().try_for_each(|&k| ui.append_child(parent, k))
}

/// Put `new` where `old` is in its parent. `old` is detached, not destroyed.
pub(crate) fn replace(ui: &mut Ui, old: NodeId, new: NodeId) -> Result<(), Error> {
    let p = parent(ui, old).ok_or(Error::InvalidHandle)?;
    let kids: Vec<NodeId> = children(ui, p).iter().map(|&k| if k == old { new } else { k }).collect();
    ui.context_mut().detach(old)?;
    set_children(ui, p, &kids)
}

/// Copy properties from one node to another: `(from, to)` pairs. A property
/// that is not set on `from` is reset on `to`, so calling it again keeps
/// `to` in sync. Used for titles, labels and tooltips that a widget shows
/// in a text node of its own.
pub(crate) fn copy_props(ui: &mut Ui, from: NodeId, to: NodeId, pairs: &[(Atom, Atom)]) -> Result<(), Error> {
    for &(src, dst) in pairs {
        let v = ui.context().get_set(from, src).cloned().unwrap_or(Value::Null);
        ui.set(to, dst, v)?;
    }
    Ok(())
}

/// A string property (explicitly set or the type default). "" if missing.
pub(crate) fn string(ui: &Ui, node: NodeId, prop: Atom) -> String {
    ui.get(node, prop).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// A number property (explicitly set or the type default).
pub(crate) fn number(ui: &Ui, node: NodeId, prop: Atom) -> f64 {
    match ui.get(node, prop) {
        Ok(Value::Float(f)) => f,
        Ok(Value::Int(i)) => i as f64,
        _ => 0.0,
    }
}

pub(crate) fn flag(ui: &Ui, node: NodeId, prop: Atom) -> bool {
    ui.get(node, prop) == Ok(Value::Bool(true))
}

/// Where `node` is on screen: its layout rect moved by the scroll offsets
/// of the scroll containers above it. Pointer positions use this space.
pub(crate) fn screen_rect(ui: &Ui, node: NodeId) -> Option<Rect> {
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
pub(crate) fn prop(name: &str, kind: Kind, default: impl Into<Value>, doc: &str) -> PropDesc {
    PropDesc { name: name.into(), kind, default: default.into(), flags: 0, doc: doc.into() }
}

/// Register a type that derives from `base`. `defaults` gives other default
/// values to properties of the base (as CSS text), so stylesheets can still
/// change them; `props` are new properties.
pub(crate) fn add_type(ctx: &mut Context, name: &str, base: &str, doc: &str, defaults: &[(&str, &str)], mut props: Vec<PropDesc>) -> Result<TypeId, Error> {
    let base_info = ctx.registry().find(ctx.intern(base)).and_then(|t| ctx.registry().get(t)).ok_or(Error::UnknownType)?.clone();
    for &(prop, value) in defaults {
        let p = base_info.property(ctx.intern(prop)).ok_or(Error::UnknownProperty)?;
        props.push(PropDesc { name: prop.into(), kind: p.kind.clone(), default: value.into(), flags: p.flags, doc: p.doc.to_string() });
    }
    ctx.register_type(TypeDesc { name: name.into(), base: Some(base.into()), doc: doc.into(), props })
}

/// Look up a type id by name.
pub(crate) fn type_id(ui: &Ui, name: &str) -> Result<TypeId, Error> {
    let ctx = ui.context();
    ctx.registry().find(ctx.intern(name)).ok_or(Error::UnknownType)
}

/// The root node and its size: popups are placed inside it.
pub(crate) fn root_rect(ui: &Ui) -> Option<(NodeId, Rect)> {
    let root = ui.context().root()?;
    Some((root, ui.layout(root)?.rect))
}

/// Properties the engine reads only when set on the node or by a
/// stylesheet, not from type defaults. [`own_defaults`] copies them.
const NOT_FROM_TYPE: [Atom; 2] = [atoms::CURSOR, atoms::POINTER_EVENTS];

/// Set the type defaults of `cursor` and `pointer-events` on the node
/// itself, so the engine sees them (it reads these two only when set).
/// Only defaults that the node's own type gives are copied.
pub(crate) fn own_defaults(ui: &mut Ui, node: NodeId) -> Result<(), Error> {
    let Some(info) = ui.context().type_info(node).cloned() else { return Err(Error::InvalidHandle) };
    for prop in NOT_FROM_TYPE {
        if let Some(p) = info.property(prop).filter(|p| p.declared_by == info.id)
            && ui.context().get_set(node, prop).is_none()
        {
            ui.set(node, prop, p.default.clone())?;
        }
    }
    Ok(())
}

/// Create a node of type `ty` (with [`own_defaults`]) and append it to `parent`.
pub(crate) fn create(ui: &mut Ui, parent: Option<NodeId>, ty: &str) -> Result<NodeId, Error> {
    let node = ui.add(parent, ty, "")?;
    own_defaults(ui, node)?;
    Ok(node)
}

/// Set `left` and `top` of an absolutely placed child of the root, from
/// screen coordinates.
pub(crate) fn place_at(ui: &mut Ui, node: NodeId, x: f32, y: f32) -> Result<(), Error> {
    let (ox, oy) = root_rect(ui).map_or((0.0, 0.0), |(_, r)| (r.x, r.y));
    ui.set(node, atoms::LEFT, (x - ox).round())?;
    ui.set(node, atoms::TOP, (y - oy).round())
}
