//! Small tree helpers shared by the widgets.

use renderfi::{Error, NodeId, TypeId, Ui};

pub(crate) fn parent(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node)?.parent
}

pub(crate) fn children(ui: &Ui, node: NodeId) -> &[NodeId] {
    ui.context().node(node).map_or(&[], |n| &n.children)
}

/// True if `node` has exactly the type `ty`.
pub(crate) fn is(ui: &Ui, node: NodeId, ty: TypeId) -> bool {
    ui.context().node(node).is_some_and(|n| n.ty == ty)
}

/// The nearest node of type `ty`, starting at `node` and going up.
pub(crate) fn closest(ui: &Ui, node: NodeId, ty: TypeId) -> Option<NodeId> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if is(ui, n, ty) {
            return Some(n);
        }
        cur = parent(ui, n);
    }
    None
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
