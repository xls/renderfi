//! Cancel tokens owned by nodes: [`Ui::scope`].
//!
//! Work that a part of the UI started (a request for a screen, a search for
//! a panel) belongs to that part. When the part goes, its work should stop,
//! as React code stops a `fetch` with an `AbortController` when a component
//! unmounts. A scope is a [`CancelToken`] that ends with
//! [`CancelReason::Gone`] when its node is destroyed: by `Ui::destroy`, by
//! a row of a `repeat` that goes, by a router that leaves a route.
//!
//! It costs nothing while no scope exists. With scopes, each update and
//! each destroy looks at the scopes (not at the tree), so keep one per
//! screen or panel, not one per row.

use crate::Ui;
use rf_core::NodeId;
use rf_util::cancel::{CancelReason, CancelToken};

#[derive(Default)]
pub(crate) struct Scopes {
    list: Vec<(NodeId, CancelToken)>,
}

impl Scopes {
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

impl Ui {
    /// The cancel token of `node`: it ends with [`CancelReason::Gone`] when
    /// the node is destroyed (at once by [`Ui::destroy`], else at the next
    /// update). The same node gives the same token. Pass it to requests
    /// (`rf_net::Request::signal`), to tasks (`UiExecutor::spawn_in`) and to
    /// blocking work (`rf_util::promise::spawn_blocking`). A node that does
    /// not exist gives a token that has ended.
    pub fn scope(&mut self, node: NodeId) -> CancelToken {
        if let Some((_, t)) = self.scopes.list.iter().find(|(n, t)| *n == node && !t.is_cancelled()) {
            return t.clone();
        }
        let t = CancelToken::new();
        if self.ctx.node(node).is_none() {
            t.cancel_with(CancelReason::Gone);
            return t;
        }
        self.scopes.list.retain(|(n, _)| *n != node);
        self.scopes.list.push((node, t.clone()));
        t
    }

    /// How many nodes have a live scope.
    pub fn scope_count(&self) -> usize {
        self.scopes.list.len()
    }

    /// End the scopes of nodes that are gone, and forget scopes that were
    /// cancelled by hand.
    pub(crate) fn end_scopes(&mut self) {
        let ctx = &self.ctx;
        self.scopes.list.retain(|(n, t)| {
            if ctx.node(*n).is_none() {
                t.cancel_with(CancelReason::Gone);
                return false;
            }
            !t.is_cancelled()
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;
    use rf_util::cancel::CancelReason;

    // region: scope
    #[test]
    fn a_scope_ends_when_its_node_or_an_ancestor_goes() {
        let mut ui = Ui::new();
        let root = ui.load_markup(r#"<box><box id="page"><box id="panel"/></box><box id="side"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let (page, panel, side) = (ui.find("page").unwrap(), ui.find("panel").unwrap(), ui.find("side").unwrap());
        let a = ui.scope(panel);
        assert_eq!(ui.scope(panel), a);
        let b = ui.scope(side);
        let child = a.child();
        assert_eq!(ui.scope_count(), 2);
        // the parent of the panel goes: at once
        ui.destroy(page).unwrap();
        assert_eq!(a.reason(), Some(CancelReason::Gone));
        assert!(child.is_cancelled());
        assert!(!b.is_cancelled());
        assert_eq!(ui.scope_count(), 1);
        // a gone node gives an ended token
        assert!(ui.scope(panel).is_cancelled());
        // removed another way: the next update ends it
        ui.context_mut().destroy(side).unwrap();
        ui.update(100.0, 100.0);
        assert_eq!(b.reason(), Some(CancelReason::Gone));
        assert_eq!(ui.scope_count(), 0);
    }
    // endregion
}
