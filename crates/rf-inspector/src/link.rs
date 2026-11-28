//! How the inspector's panel reaches the app: through the protocol only.
//!
//! In the same process the calls go to the [`Agent`] directly ([`Local`]);
//! in another process they go over the socket (`remote.rs`). The panel
//! cannot tell the two apart.

use renderfi::{Input, NodeId, Ui};
use rf_inspect::{Agent, Error, Json, Versions};

/// A node on the way to the root, and the part that holds it (a part id)
/// when a part of a native widget holds it.
pub type Ancestor = (NodeId, Option<String>);

/// What the panel needs from the app.
pub trait Link {
    /// Call a protocol method.
    fn call(&mut self, method: &str, params: &Json) -> Result<Json, Error>;
    /// What changed: numbers that grow ([`Versions`]).
    fn versions(&mut self) -> Versions;
    /// Inspect (pick) mode is on.
    fn pick_mode(&self) -> bool;
    fn set_pick_mode(&mut self, on: bool);
    /// The layout editor is on.
    fn editing(&self) -> bool;
    /// Input for the layout editor (a palette entry dragged into the app).
    /// False: it did not take it.
    fn edit_event(&mut self, input: &Input) -> bool;
    /// The root node of the app.
    fn root(&mut self) -> Option<NodeId>;
    /// The node and the nodes above it up to the topmost; `None` when the
    /// node is gone. The last one is the root when the node is in the tree.
    fn ancestors(&mut self, node: NodeId) -> Option<Vec<Ancestor>>;
}

/// The app in the same process: its agent and its UI.
pub struct Local<'a> {
    pub agent: &'a mut Agent,
    pub ui: &'a mut Ui,
}

/// The path of `node` to the top, in a UI of this process.
pub(crate) fn path_in(ui: &Ui, node: NodeId) -> Option<Vec<Ancestor>> {
    let ctx = ui.context();
    ctx.node(node)?;
    let mut out = Vec::new();
    let mut cur = Some(node);
    while let Some(n) = cur {
        out.push((n, ui.region_holding(n).map(|(owner, path)| format!("{}/{path}", owner.0))));
        cur = ctx.node(n).and_then(|x| x.parent);
    }
    Some(out)
}

impl Link for Local<'_> {
    fn call(&mut self, method: &str, params: &Json) -> Result<Json, Error> {
        self.agent.call(self.ui, method, params)
    }
    fn versions(&mut self) -> Versions {
        self.agent.versions(self.ui)
    }
    fn pick_mode(&self) -> bool {
        self.agent.pick_mode()
    }
    fn set_pick_mode(&mut self, on: bool) {
        self.agent.set_pick_mode(self.ui, on);
    }
    fn editing(&self) -> bool {
        self.agent.editing()
    }
    fn edit_event(&mut self, input: &Input) -> bool {
        self.agent.edit_event(self.ui, input)
    }
    fn root(&mut self) -> Option<NodeId> {
        self.ui.context().root()
    }
    fn ancestors(&mut self, node: NodeId) -> Option<Vec<Ancestor>> {
        path_in(self.ui, node)
    }
}
