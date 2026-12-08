//! `content-visibility`: what is inside a node that is out of view is not
//! laid out and not drawn.
//!
//! A node with `content-visibility: auto` (a row of a long list, a section
//! of a long page) is *skipped* while it is out of view: the layout sees
//! it as a box with nothing inside, as big as `contain-intrinsic-size`
//! says (with `auto` there: as big as its content was when it last
//! showed). The nodes inside keep their styles, but have no boxes: they
//! are not laid out, not drawn and not hit. When the node comes near the
//! view, or holds the focus, it *shows*: what is inside is laid out in the
//! same update. `content-visibility: hidden` skips always.
//!
//! [`Skips`] holds the state of each such node. The state changes in
//! [`Skips::pass`], after an update that laid something out, scrolled or
//! moved the focus. The nodes are looked at by parent, in groups of
//! [`GROUP`] children: a group with nothing showing whose box is far out of
//! view costs one test. So a list of 100,000 rows costs a scroll frame
//! what its groups cost, not what its rows cost.
//!
//! The layout with it is not the layout without it, as in a browser: a
//! skipped node has the size `contain-intrinsic-size` gives, not the size
//! of its content. And the state follows what showed before, so an update
//! that starts over can give another layout. What shows has the boxes it
//! has in any case (`skip_tests.rs`).

use rf_core::style::{CONTAIN_REMEMBER, ContentVisibility};
use rf_core::{Context, NodeId};
use rf_layout as L;
use rf_util::FastMap;

/// A box as (left, top, right, bottom).
type Bounds = [f32; 4];

/// A skipped node shows when it is this near to the view (pixels): what is
/// inside is laid out a little before it scrolls in.
const NEAR: f32 = 200.0;
/// A node that shows is skipped when it is this far out of view: further
/// than [`NEAR`], so that a node at the edge does not change back and forth.
const FAR: f32 = 320.0;
/// Children in a group.
const GROUP: usize = 64;
/// Most passes in a row that may change a state (each one makes a new
/// layout, which can move other nodes in or out of view).
const ROUNDS: u8 = 4;

/// The state of a node with `content-visibility: auto` or `hidden`.
struct Skip {
    /// What is inside is not laid out and not drawn now.
    skipped: bool,
    /// `content-visibility: hidden`: skipped whatever the view is.
    always: bool,
    /// The size of its content box when it last showed.
    size: Option<(f32, f32)>,
}

/// The children of one parent, a group at a time.
struct Groups {
    /// For each group of children (in tree order): the box around the
    /// nodes of [`Skips`] in it, from the parent's corner, and how many of
    /// them show.
    groups: Vec<(Bounds, u32)>,
    /// The number of children the groups were made for.
    children: usize,
}

/// What can be seen of the inside of a node (see [`Skips::pass`]).
pub(crate) enum Inside {
    /// Nothing, whatever is there: the node is not shown at all.
    Nothing,
    /// Not known (a transform above, a node drawn out of order): all of it counts as seen.
    All,
    /// `Clip` below a transform (the observers make it,
    /// `FrameState::observer_view`): `clip` is in the window, and a box
    /// inside is there at its place less `off`, seen through `turn`.
    Turned { clip: Bounds, off: (f32, f32), origin: (f32, f32), turn: [f32; 9] },
    /// What is inside `clip` once it is moved by the scroll offsets `off`.
    /// `origin`: the node's corner, which the boxes of its children count from.
    Clip { clip: Bounds, off: (f32, f32), origin: (f32, f32) },
}

/// The nodes with `content-visibility: auto` or `hidden`.
#[derive(Default)]
pub(crate) struct Skips {
    nodes: FastMap<NodeId, Skip>,
    /// The parents of those nodes, with their groups (`None`: to be made).
    parents: FastMap<NodeId, Option<Groups>>,
    /// The view the states were made for.
    view: u64,
    /// A node is new, or a layout was made: look again.
    stale: bool,
    rounds: u8,
}

/// True when `b`, moved by `off`, is more than `margin` outside `clip`.
fn outside(b: Bounds, off: (f32, f32), clip: Bounds, margin: f32) -> bool {
    b[0] - off.0 - margin >= clip[2] || b[2] - off.0 + margin <= clip[0] || b[1] - off.1 - margin >= clip[3] || b[3] - off.1 + margin <= clip[1]
}

impl Skips {
    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// How many nodes have `content-visibility: auto` or `hidden`.
    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// `node` has `content-visibility: auto` or `hidden` (skipped or not).
    #[inline]
    pub(crate) fn has(&self, node: NodeId) -> bool {
        !self.nodes.is_empty() && self.nodes.contains_key(&node)
    }

    /// The parents of the nodes.
    pub(crate) fn parents(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.parents.keys().copied()
    }

    /// What is inside `node` is skipped now.
    #[inline]
    pub(crate) fn skipped(&self, node: NodeId) -> bool {
        !self.nodes.is_empty() && self.nodes.get(&node).is_some_and(|s| s.skipped)
    }

    /// The size the content of `node` counts as while it is skipped
    /// (`None`: it is not skipped): the one it had when it last showed,
    /// when `contain-intrinsic-size` says `auto` and it showed before,
    /// else the set one.
    pub(crate) fn content_size(&self, node: NodeId, style: &L::Style) -> Option<(f32, f32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let s = self.nodes.get(&node).filter(|s| s.skipped)?;
        let set = (style.contain_size.width, style.contain_size.height);
        Some(s.size.filter(|_| style.contain & CONTAIN_REMEMBER != 0).unwrap_or(set))
    }

    /// `node` was styled: its `content-visibility` is `kind`. A node that
    /// is new here starts skipped (the next pass shows it if it is in
    /// view). True when the node must be laid out again.
    pub(crate) fn set(&mut self, ctx: &Context, node: NodeId, kind: ContentVisibility) -> bool {
        let always = kind == ContentVisibility::Hidden;
        if kind == ContentVisibility::Visible {
            return self.nodes.remove(&node).is_some_and(|s| s.skipped);
        }
        self.stale = true;
        if let Some(parent) = ctx.node(node).and_then(|n| n.parent) {
            // (a new node, or one under another parent now)
            *self.parents.entry(parent).or_insert(None) = None;
        }
        match self.nodes.get_mut(&node) {
            Some(s) => {
                let skip_now = always && !s.skipped;
                (s.always, s.skipped) = (always, s.skipped || always);
                skip_now
            }
            None => {
                self.nodes.insert(node, Skip { skipped: true, always, size: None });
                false
            }
        }
    }

    /// `node` is gone.
    pub(crate) fn forget(&mut self, node: NodeId) {
        if !self.nodes.is_empty() {
            self.nodes.remove(&node);
            self.parents.remove(&node);
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Skips::default();
    }

    /// Make the states right for the view: a skipped node near the view
    /// shows, a node far out of view is skipped. `view` is a number that
    /// changes with the window, the scroll offsets and the focus;
    /// `relayout`: the update laid something out. Without either, and
    /// with no new node, the call costs nothing.
    ///
    /// `focused`: the node with the focus (a node that holds it shows).
    /// `inside` says what can be seen of the inside of a parent, `rect`
    /// gives the box of a node from its parent's corner, `content` the
    /// size of its content box.
    ///
    /// Returns the nodes whose state changed: lay them out again, and call
    /// this again after that update.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pass(
        &mut self,
        ctx: &Context,
        focused: Option<NodeId>,
        view: u64,
        relayout: bool,
        inside: &mut dyn FnMut(NodeId) -> Inside,
        rect: &dyn Fn(NodeId) -> Option<Bounds>,
        content: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    ) -> Vec<NodeId> {
        let mut flipped = Vec::new();
        if self.nodes.is_empty() || !(self.stale || relayout || view != self.view) {
            self.rounds = 0;
            return flipped;
        }
        (self.view, self.stale) = (view, false);
        if self.rounds >= ROUNDS {
            // (the states do not settle: they stay as they are until the view changes)
            self.rounds = 0;
            return flipped;
        }
        // the nodes that hold the focus
        let held: Vec<NodeId> = std::iter::successors(focused, |&n| ctx.node(n).and_then(|n| n.parent)).filter(|n| self.nodes.contains_key(n)).collect();
        let parents: Vec<NodeId> = self.parents.keys().copied().collect();
        for parent in parents {
            let Some(kids) = ctx.node(parent).map(|n| &n.children[..]) else {
                self.parents.remove(&parent);
                continue;
            };
            let mut groups = match self.parents.get_mut(&parent).and_then(Option::take).filter(|g| g.children == kids.len()) {
                Some(groups) => groups,
                None => self.groups(kids, rect),
            };
            if groups.groups.iter().all(|g| g.0[0] > g.0[2]) && !kids.iter().any(|k| self.nodes.contains_key(k)) {
                // (no node of ours is a child of it any more)
                self.parents.remove(&parent);
                continue;
            }
            let seen = inside(parent);
            for (chunk, (bounds, shown)) in kids.chunks(GROUP).zip(&mut groups.groups) {
                // nothing of the group shows, and all of it is far away: stays so
                if *shown == 0 && !chunk.iter().any(|c| held.contains(c)) {
                    match &seen {
                        Inside::Nothing => continue,
                        Inside::Clip { clip, off, origin } if outside([bounds[0] + origin.0, bounds[1] + origin.1, bounds[2] + origin.0, bounds[3] + origin.1], *off, *clip, NEAR) => continue,
                        _ => {}
                    }
                }
                for &c in chunk {
                    let Some(s) = self.nodes.get_mut(&c) else { continue };
                    let near = |margin: f32| match (&seen, rect(c)) {
                        (Inside::Nothing, _) => false,
                        (Inside::All | Inside::Turned { .. }, _) => true,
                        (Inside::Clip { clip, off, origin }, Some(b)) => !outside([b[0] + origin.0, b[1] + origin.1, b[2] + origin.0, b[3] + origin.1], *off, *clip, margin),
                        // (no box yet: it stays as it is)
                        (Inside::Clip { .. }, None) => !s.skipped,
                    };
                    let show = !s.always && (held.contains(&c) || near(if s.skipped { NEAR } else { FAR }));
                    if show == s.skipped {
                        if show {
                            *shown += 1;
                        } else {
                            *shown -= 1;
                            s.size = content(c).or(s.size);
                        }
                        s.skipped = !show;
                        flipped.push(c);
                    }
                }
            }
            self.parents.insert(parent, Some(groups));
        }
        self.rounds = if flipped.is_empty() { 0 } else { self.rounds + 1 };
        flipped
    }

    /// The groups of the children `kids` of one parent.
    fn groups(&self, kids: &[NodeId], rect: &dyn Fn(NodeId) -> Option<Bounds>) -> Groups {
        let groups = kids
            .chunks(GROUP)
            .map(|chunk| {
                // (an empty box: left of its right edge)
                let mut group = ([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], 0);
                for &c in chunk {
                    let Some(s) = self.nodes.get(&c) else { continue };
                    group.1 += !s.skipped as u32;
                    // (a node with no box yet counts as everywhere: it is looked at)
                    let b = rect(c).unwrap_or([f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY]);
                    group.0 = [group.0[0].min(b[0]), group.0[1].min(b[1]), group.0[2].max(b[2]), group.0[3].max(b[3])];
                }
                group
            })
            .collect();
        Groups { groups, children: kids.len() }
    }

    /// The boxes of the children of `parent` changed, or its list of children.
    pub(crate) fn moved(&mut self, parent: NodeId) {
        if let Some(groups) = self.parents.get_mut(&parent) {
            *groups = None;
        }
    }

    /// (tests) How many nodes there are, and how many of them show.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.nodes.len(), self.nodes.values().filter(|s| !s.skipped).count())
    }
}
