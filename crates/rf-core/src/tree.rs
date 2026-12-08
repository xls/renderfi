//! Node storage with generational handles.

use crate::atom::Atom;
use crate::error::Error;
use crate::types::TypeId;
use crate::value::Value;

/// Generational node handle: low 32 bits = slot index + 1, high 32 bits = generation.
/// `NodeId(0)` is null. A destroyed node's id never becomes valid again
/// (until its slot's generation wraps after 2^32 reuses).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u64);

impl NodeId {
    pub const NULL: NodeId = NodeId(0);
    pub fn new(index: u32, generation: u32) -> NodeId {
        NodeId(((generation as u64) << 32) | (index as u64 + 1))
    }
    pub fn is_null(self) -> bool {
        self.0 & 0xFFFF_FFFF == 0
    }
    pub fn index(self) -> Option<usize> {
        let lo = (self.0 & 0xFFFF_FFFF) as u32;
        if lo == 0 { None } else { Some(lo as usize - 1) }
    }
    pub fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// Hands out node ids. Shared (behind a mutex) so any thread can reserve an
/// id immediately, even when the node itself is created later on the owner thread.
#[derive(Debug, Default)]
pub struct HandleAllocator {
    generations: Vec<u32>,
    free: Vec<u32>,
}

impl HandleAllocator {
    pub fn reserve(&mut self) -> NodeId {
        if let Some(i) = self.free.pop() {
            NodeId::new(i, self.generations[i as usize])
        } else {
            let i = self.generations.len() as u32;
            self.generations.push(1);
            NodeId::new(i, 1)
        }
    }
    /// True while `id` is handed out and not released (its node exists, or
    /// its creation is still queued).
    pub fn is_live(&self, id: NodeId) -> bool {
        // release bumps the generation, so only a handed out id still matches
        id.index().is_some_and(|i| self.generations.get(i).copied() == Some(id.generation()))
    }

    /// Hand out up to `n` ids at once into `out` (a thread keeps them and
    /// takes one after the other without locking, see `context.rs`).
    pub fn reserve_block(&mut self, n: usize, out: &mut Vec<NodeId>) {
        for _ in 0..n {
            out.push(self.reserve());
        }
    }

    /// Take back an id that was reserved but never used: its slot is free
    /// again, with the same generation (no handle to it was ever given out).
    pub fn unreserve(&mut self, id: NodeId) {
        if let Some(i) = id.index()
            && self.generations.get(i).copied() == Some(id.generation())
        {
            self.free.push(i as u32);
        }
    }

    /// Invalidate `id` and recycle its slot.
    pub fn release(&mut self, id: NodeId) {
        if let Some(i) = id.index()
            && self.generations.get(i).copied() == Some(id.generation()) {
                self.generations[i] = self.generations[i].wrapping_add(1).max(1);
                self.free.push(i as u32);
            }
    }
}

/// Dirty bits.
pub mod dirty {
    pub const LAYOUT: u8 = 1;
    pub const PAINT: u8 = 2;
    /// The change can reach the styles of the nodes below: the child list
    /// changed, or a property that children inherit or that selectors
    /// look at (class, id, checked, ...). Without this bit only the node
    /// itself gets a new style.
    pub const SUBTREE: u8 = 4;
    /// Stylesheet selectors may match differently, for this node and every
    /// node below, and nothing tells how: a new node, a node put under
    /// another parent, another host or scope. Without this bit the nodes
    /// still match the rules they matched before, unless `CHILDREN` or
    /// `ATTRS` say what changed.
    pub const SELECTORS: u8 = 8;
    /// The child list changed (a child added, moved or taken out). Rules
    /// that look at positions (`:first-child`) may match the other
    /// children differently.
    pub const CHILDREN: u8 = 16;
    /// A property that selectors look at changed (class, id, checked, an
    /// attribute): `Tree::selector_changes` has its old value, so a frame
    /// can restyle only the nodes some rule can see the change from.
    pub const ATTRS: u8 = 32;
    /// Only how the node's finished picture is put on screen changed
    /// (`opacity`, `transform`, `filter`, ...): set in place of `PAINT`. A
    /// kept picture of the node (a layer) is still good.
    pub const COMPOSITE: u8 = 64;
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: NodeId,
    pub ty: TypeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// Explicitly set properties, sorted by atom.
    pub props: Vec<(Atom, Value)>,
    /// Dirty bits. Add bits with [`Tree::mark`], which also lists the node.
    pub dirty: u8,
    /// The component node whose template made this node (its inside, for
    /// scoped styles and actions); null for every other node.
    pub host: NodeId,
    /// The element name the markup wrote, when it is not the name of the
    /// type: the HTML preset makes `<input type="date">` a `date-picker`,
    /// whose alias is `input`. Type selectors match it as well as the
    /// type's name (`rf_markup::Element::tag_alias`). `Atom::NONE` for
    /// nearly every node.
    pub alias: Atom,
}

impl Node {
    pub fn get_set(&self, name: Atom) -> Option<&Value> {
        self.props.binary_search_by_key(&name, |(a, _)| *a).ok().map(|i| &self.props[i].1)
    }
    /// Store a coerced value; `Value::Null` removes it. Returns true if it changed.
    pub fn store(&mut self, name: Atom, v: Value) -> bool {
        match self.props.binary_search_by_key(&name, |(a, _)| *a) {
            Ok(i) => {
                if v == Value::Null {
                    self.props.remove(i);
                    true
                } else if self.props[i].1 != v {
                    self.props[i].1 = v;
                    true
                } else {
                    false
                }
            }
            Err(i) => {
                if v == Value::Null {
                    false
                } else {
                    if self.props.is_empty() {
                        // most nodes have one or two properties
                        self.props.reserve_exact(1);
                    }
                    self.props.insert(i, (name, v));
                    true
                }
            }
        }
    }
}

/// What a child was when it was taken out of its parent (see
/// [`Tree::removed_children`]): what a selector could see of it.
#[derive(Clone, Debug)]
pub struct RemovedChild {
    pub parent: NodeId,
    /// Its place among the parent's children then.
    pub index: u32,
    pub ty: TypeId,
    /// Its `Node::alias`.
    pub alias: Atom,
    /// Its `id` and `class` values (null: not set).
    pub id: Value,
    pub class: Value,
    /// The properties set on it, as bits: `1 << (atom % 64)` for each
    /// (see [`attr_bits`]).
    pub attrs: u64,
    /// It had children.
    pub deep: bool,
    /// The nodes below it (when `deep`): what a selector could see of
    /// each, `BELOW_MAX` of them at most. None when it had more, or when
    /// one of them had a changed id or class (the last frame may have seen
    /// another one): anything may have been below it then.
    pub below: Option<Box<[RemovedNode]>>,
    /// A property that selectors look at had changed since the last
    /// `clear_dirty`: the last frame may have seen another id or class.
    pub changed: bool,
}

/// A node below a removed child (see [`RemovedChild::below`]).
#[derive(Clone, Debug)]
pub struct RemovedNode {
    pub ty: TypeId,
    /// Its `Node::alias`.
    pub alias: Atom,
    /// Its `id` and `class` values (null: not set).
    pub id: Value,
    pub class: Value,
    /// The properties set on it (see [`attr_bits`]).
    pub attrs: u64,
}

/// The properties set on a node as bits, `1 << (atom % 64)` for each (a
/// `false` does not count): a bit that is not set says the node has none
/// of the properties with that bit.
pub fn attr_bits(node: &Node) -> u64 {
    node.props.iter().filter(|(_, v)| *v != Value::Bool(false)).fold(0, |bits, (a, _)| bits | 1 << (a.0 % 64))
}

/// `Tree::removed_children` lists this many children at most.
const REMOVED_MAX: usize = 64;
/// `RemovedChild::below` lists this many nodes at most.
const BELOW_MAX: usize = 256;

#[derive(Debug, Default)]
pub struct Tree {
    slots: Vec<Option<Node>>,
    count: usize,
    /// Nodes that became dirty since `clear_dirty` (a frame then looks at
    /// these only, not at the whole tree). May name destroyed nodes.
    changed: Vec<NodeId>,
    /// Nodes taken out of their parent or destroyed since `clear_dirty`.
    detached: Vec<NodeId>,
    /// The children taken out of a parent since `clear_dirty`, the first
    /// `REMOVED_MAX` of them; `removed_more`: there were more.
    removed_children: Vec<RemovedChild>,
    removed_more: bool,
    /// Changes of properties that selectors look at since `clear_dirty`:
    /// (node, property, the value before). See `dirty::ATTRS`.
    selector_changes: Vec<(NodeId, Atom, Value)>,
    /// Bumped when a node is added, removed or moved; never by property
    /// changes. Unlike `changed` and `detached` it is not cleared by a
    /// frame, so code that runs between frames can compare it.
    structure_version: u64,
    /// Nodes inserted since the tree was made (never goes down).
    inserted: u64,
}

impl Tree {
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let n = self.slots.get(id.index()?)?.as_ref()?;
        (n.id == id).then_some(n)
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let n = self.slots.get_mut(id.index()?)?.as_mut()?;
        (n.id == id).then_some(n)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// Materialize a node for a reserved id.
    pub fn insert(&mut self, id: NodeId, ty: TypeId) -> Result<(), Error> {
        self.insert_with(id, ty, Vec::new(), NodeId::NULL)
    }

    /// Materialize a node with properties already converted to their kinds
    /// and sorted by atom (a copy of another node's `props`), made by the
    /// template of component `host` (null: none).
    pub fn insert_with(&mut self, id: NodeId, ty: TypeId, props: Vec<(Atom, Value)>, host: NodeId) -> Result<(), Error> {
        debug_assert!(props.windows(2).all(|w| w[0].0 < w[1].0), "props must be sorted by atom");
        let i = id.index().ok_or(Error::InvalidHandle { node: id })?;
        if self.slots.len() <= i {
            self.slots.resize_with(i + 1, || None);
        }
        if self.slots[i].is_some() {
            return Err(Error::InvalidHandle { node: id });
        }
        self.slots[i] = Some(Node {
            id,
            ty,
            parent: None,
            children: Vec::new(),
            props,
            dirty: dirty::LAYOUT | dirty::PAINT | dirty::SUBTREE | dirty::SELECTORS,
            host,
            alias: Atom::NONE,
        });
        self.changed.push(id);
        self.count += 1;
        self.inserted += 1;
        self.structure_version += 1;
        Ok(())
    }

    /// Detach `id` and remove it with its subtree. Returns the removed ids.
    pub fn remove_subtree(&mut self, id: NodeId) -> Result<Vec<NodeId>, Error> {
        if !self.contains(id) {
            return Err(Error::InvalidHandle { node: id });
        }
        self.detach(id)?;
        let mut removed = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            if let Some(i) = n.index()
                && let Some(node) = self.slots[i].take() {
                    stack.extend(node.children.iter().copied());
                    removed.push(n);
                    self.detached.push(n);
                    self.count -= 1;
                }
        }
        self.structure_version += 1;
        Ok(removed)
    }

    pub fn is_ancestor(&self, ancestor: NodeId, mut node: NodeId) -> bool {
        loop {
            if node == ancestor {
                return true;
            }
            match self.get(node).and_then(|n| n.parent) {
                Some(p) => node = p,
                None => return false,
            }
        }
    }

    /// What selectors could see of the nodes below `id` (see
    /// [`RemovedChild::below`]).
    fn removed_below(&self, id: NodeId) -> Option<Box<[RemovedNode]>> {
        use crate::builtin::atoms;
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.get(id)?.children.clone();
        while let Some(c) = stack.pop() {
            let n = self.get(c)?;
            if out.len() >= BELOW_MAX || n.dirty & dirty::ATTRS != 0 {
                return None;
            }
            let value = |a| n.get_set(a).cloned().unwrap_or_default();
            out.push(RemovedNode { ty: n.ty, alias: n.alias, id: value(atoms::ID), class: value(atoms::CLASS), attrs: attr_bits(n) });
            stack.extend(n.children.iter().copied());
        }
        Some(out.into_boxed_slice())
    }

    pub fn detach(&mut self, id: NodeId) -> Result<(), Error> {
        let parent = self.get(id).ok_or(Error::InvalidHandle { node: id })?.parent;
        if let Some(p) = parent {
            if self.removed_children.len() < REMOVED_MAX {
                use crate::builtin::atoms;
                let n = self.get(id).unwrap();
                let index = self.get(p).and_then(|pn| pn.children.iter().position(|&c| c == id)).unwrap_or(0) as u32;
                let below = match n.children.is_empty() {
                    true => Some(Box::default()),
                    false => self.removed_below(id),
                };
                let value = |a| n.get_set(a).cloned().unwrap_or_default();
                let child = RemovedChild { parent: p, index, ty: n.ty, alias: n.alias, id: value(atoms::ID), class: value(atoms::CLASS), attrs: attr_bits(n), deep: !n.children.is_empty(), below, changed: n.dirty & dirty::ATTRS != 0 };
                self.removed_children.push(child);
            } else {
                self.removed_more = true;
            }
            if let Some(pn) = self.get_mut(p) {
                pn.children.retain(|&c| c != id);
            }
            self.mark(p, dirty::LAYOUT | dirty::CHILDREN);
            self.get_mut(id).unwrap().parent = None;
            self.detached.push(id);
            self.structure_version += 1;
        }
        Ok(())
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), Error> {
        self.insert_child(parent, usize::MAX, child)
    }

    /// Move `child` to position `index` among `parent`'s children (clamped:
    /// a large index appends). Index counts the children without `child`.
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) -> Result<(), Error> {
        if !self.contains(parent) {
            return Err(Error::InvalidHandle { node: parent });
        }
        if !self.contains(child) {
            return Err(Error::InvalidHandle { node: child });
        }
        if self.is_ancestor(child, parent) {
            return Err(Error::Cycle { node: child, parent });
        }
        self.detach(child)?;
        self.get_mut(child).unwrap().parent = Some(parent);
        let p = self.get_mut(parent).unwrap();
        let at = index.min(p.children.len());
        p.children.insert(at, child);
        self.mark(parent, dirty::LAYOUT | dirty::CHILDREN);
        // what is above the child changed: every selector may match it and
        // its subtree differently
        self.mark(child, dirty::SELECTORS);
        self.structure_version += 1;
        Ok(())
    }

    /// Add dirty bits to a node and list it as changed.
    pub fn mark(&mut self, id: NodeId, bits: u8) {
        if let Some(n) = self.get_mut(id) {
            let was = n.dirty;
            n.dirty |= bits;
            if was == 0 && bits != 0 {
                self.changed.push(id);
            }
        }
    }

    /// A number that grows whenever a node is added, removed or moved
    /// (see `Context::structure_version`).
    /// How many nodes were inserted since the tree was made: the
    /// difference of two reads is the nodes made between them.
    pub fn inserted(&self) -> u64 {
        self.inserted
    }

    pub fn structure_version(&self) -> u64 {
        self.structure_version
    }

    /// The nodes with dirty bits (and maybe some destroyed ones).
    pub fn changed(&self) -> &[NodeId] {
        &self.changed
    }

    /// Nodes taken out of their parent (maybe put back elsewhere) or
    /// destroyed since the last `clear_dirty`.
    pub fn detached(&self) -> &[NodeId] {
        &self.detached
    }

    /// The children taken out of their parents (removed, or moved away)
    /// since the last `clear_dirty`, as they were then. None when there
    /// were too many to list: then any child may have been removed.
    pub fn removed_children(&self) -> Option<&[RemovedChild]> {
        (!self.removed_more).then_some(&self.removed_children[..])
    }

    /// Note that property `prop` of `node`, which selectors look at, had
    /// the value `old` and was changed (marks the node `ATTRS`).
    pub fn note_selector_change(&mut self, node: NodeId, prop: Atom, old: Value) {
        self.selector_changes.push((node, prop, old));
        self.mark(node, dirty::ATTRS);
    }

    /// The changes noted with `note_selector_change` since the last
    /// `clear_dirty`, oldest first: (node, property, value before). A
    /// property changed twice is listed twice; the first entry has the
    /// value the last frame saw.
    pub fn selector_changes(&self) -> &[(NodeId, Atom, Value)] {
        &self.selector_changes
    }

    /// Clear all dirty bits and both lists.
    pub fn clear_dirty(&mut self) {
        for id in std::mem::take(&mut self.changed) {
            if let Some(n) = self.get_mut(id) {
                n.dirty = 0;
            }
        }
        self.detached.clear();
        self.removed_children.clear();
        self.removed_more = false;
        // (a frame after a big change must not keep the list's memory)
        self.selector_changes = Vec::new();
    }

    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        self.slots.iter().filter_map(|s| s.as_ref())
    }

    /// Highest slot index + 1 (for dense side tables indexed by `NodeId::index`).
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// The bytes of the tree outside its nodes: the slot table (empty
    /// slots too) and the change lists.
    pub fn table_bytes(&self) -> usize {
        use rf_util::mem::vec_bytes;
        vec_bytes(&self.slots) + vec_bytes(&self.changed) + vec_bytes(&self.detached) + vec_bytes(&self.selector_changes)
    }
}

impl Node {
    /// The bytes this node holds outside its slot: its child list, its
    /// properties and their texts.
    pub fn heap_bytes(&self) -> usize {
        use rf_util::mem::vec_bytes;
        let texts: usize = self.props.iter().map(|(_, v)| if let Value::String(s) = v { s.len() } else { 0 }).sum();
        vec_bytes(&self.children) + vec_bytes(&self.props) + texts
    }
}
