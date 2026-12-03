//! The context: one writer (the owner thread), any number of submitters.
//!
//! - The owner thread mutates the tree directly through `&mut Context`.
//! - Any other thread uses a [`Remote`] to build [`Transaction`]s. Node ids
//!   are reserved immediately (so a remote can create a node and refer to it
//!   in the same transaction), and committed transactions are applied, in
//!   order and each as a whole, by [`Context::apply_pending`] at the next
//!   frame boundary.
//! - The tree is never locked and never visible half-updated.

use crate::atom::{Atom, Interner};
use crate::builtin::atoms;
use crate::error::Error;
use crate::tree::{HandleAllocator, Node, NodeId, Tree, dirty};
use crate::types::{Registry, TypeDesc, TypeId, TypeInfo, coerce_prop, flags};
use crate::value::Value;
use std::cell::RefCell;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::thread::ThreadId;

/// A queued change.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Create { id: NodeId, ty: Atom },
    Destroy(NodeId),
    Append { parent: NodeId, child: NodeId },
    Insert { parent: NodeId, index: usize, child: NodeId },
    Detach(NodeId),
    SetRoot(NodeId),
    Set { node: NodeId, prop: Atom, value: Value },
}

/// A failed queued change, reported after `apply_pending`.
#[derive(Clone, Debug, PartialEq)]
pub struct OpError {
    pub op: Op,
    pub error: Error,
    /// Where the op was in its transaction (0 for the first).
    pub index: usize,
}

struct Shared {
    queue: Mutex<Vec<Vec<Op>>>,
    alloc: Mutex<HandleAllocator>,
    interner: RwLock<Interner>,
    /// The type registry as other threads see it: the owner swaps in a new
    /// snapshot after every registration.
    registry: RwLock<Arc<Registry>>,
}

/// How many node ids a thread reserves at once for its transactions.
const ID_BLOCK: usize = 64;

/// Node ids one thread reserved from one context and has not handed out
/// yet. A worker that builds transactions takes ids from here without
/// locking; it locks the allocator once per `ID_BLOCK` ids.
struct IdBlock {
    shared: Weak<Shared>,
    /// Handed out from the end.
    ids: Vec<NodeId>,
}

impl Drop for IdBlock {
    /// The thread ends: ids it never handed out are free again.
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade()
            && let Ok(mut alloc) = shared.alloc.lock()
        {
            self.ids.iter().for_each(|&id| alloc.unreserve(id));
        }
    }
}

thread_local! {
    static ID_BLOCKS: RefCell<Vec<IdBlock>> = const { RefCell::new(Vec::new()) };
}

/// A new node id for a transaction, from this thread's block of ids
/// for `shared` (a new block when it is empty). The id is a normal
/// generational handle: valid at once, stale after the node is destroyed.
fn block_id(shared: &Arc<Shared>) -> NodeId {
    let from_block = ID_BLOCKS.try_with(|blocks| {
        let mut blocks = blocks.borrow_mut();
        let mine = |b: &IdBlock| b.shared.strong_count() > 0 && std::ptr::eq(b.shared.as_ptr(), Arc::as_ptr(shared));
        let i = match blocks.iter().position(mine) {
            Some(i) => i,
            None => {
                // (blocks of contexts that are gone are dropped here)
                blocks.retain(|b| b.shared.strong_count() > 0);
                blocks.push(IdBlock { shared: Arc::downgrade(shared), ids: Vec::new() });
                blocks.len() - 1
            }
        };
        let block = &mut blocks[i];
        if block.ids.is_empty() {
            shared.alloc.lock().unwrap().reserve_block(ID_BLOCK, &mut block.ids);
            block.ids.reverse(); // hand out in the order they were reserved
        }
        block.ids.pop()
    });
    // (while the thread ends, its blocks are gone: lock for each id)
    from_block.ok().flatten().unwrap_or_else(|| shared.alloc.lock().unwrap().reserve())
}

/// Anything that names an atom: an `Atom` or a `&str` (interned on use).
pub trait IntoAtom {
    fn into_atom(self, interner: &RwLock<Interner>) -> Atom;
}
impl IntoAtom for Atom {
    fn into_atom(self, _: &RwLock<Interner>) -> Atom {
        self
    }
}
impl IntoAtom for &str {
    fn into_atom(self, interner: &RwLock<Interner>) -> Atom {
        if let Some(a) = interner.read().unwrap().lookup(self) {
            return a;
        }
        interner.write().unwrap().intern(self)
    }
}
impl IntoAtom for &String {
    fn into_atom(self, interner: &RwLock<Interner>) -> Atom {
        self.as_str().into_atom(interner)
    }
}

pub struct Context {
    /// A number no other context of this process has (see `Context::uid`).
    uid: u64,
    owner: ThreadId,
    shared: Arc<Shared>,
    registry: Arc<Registry>,
    tree: Tree,
    root: Option<NodeId>,
    errors: Vec<OpError>,
    /// Bumped on every change that needs a new layout.
    layout_version: u64,
    /// Bumped on every change that needs repainting.
    paint_version: u64,
    /// Properties that stylesheet selectors look at (`[attr]`).
    selector_props: Vec<Atom>,
    /// `set_root` calls, part of `structure_version`.
    root_changes: u64,
    /// How the app runs (see `Mode`).
    mode: rf_util::Mode,
    /// Destroyed nodes, kept while some code wants them (`track_destroyed`):
    /// the C API tells script hosts which nodes went away.
    destroyed: Option<Vec<NodeId>>,
    /// Changed nodes, kept while some code wants them (`track_changes`).
    changes: Option<ChangeLog>,
    /// Containers of sandboxed documents: (style scope, app styles reach in).
    /// See `set_document_scope`. Empty in apps without such documents.
    document_scopes: std::collections::HashMap<NodeId, (u32, bool)>,
    /// Class lists in use: nodes with the same `class` share one string
    /// (the rows of a list have the same few).
    class_lists: rf_util::FastSet<Arc<str>>,
    /// Names every node takes as text besides `data-*` and `aria-*`
    /// (see `allow_free_attribute`; the HTML preset adds `title` ...).
    free: Vec<Atom>,
}

/// See `Context::track_changes`.
#[derive(Default)]
struct ChangeLog {
    /// (node, its dirty bits: what changed, see `tree::dirty`)
    nodes: Vec<(NodeId, u8)>,
    /// Who took the changes last (0: nobody yet).
    reader: u64,
    /// Some changes were dropped since the last `take_changes`.
    lost: bool,
}

impl Context {
    /// Create a context owned by the calling thread.
    pub fn new() -> Context {
        let mut interner = Interner::with_builtins();
        let registry = Arc::new(Registry::with_builtins(&mut interner));
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Context {
            uid: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            owner: std::thread::current().id(),
            shared: Arc::new(Shared {
                queue: Mutex::new(Vec::new()),
                alloc: Mutex::new(HandleAllocator::default()),
                interner: RwLock::new(interner),
                registry: RwLock::new(registry.clone()),
            }),
            registry,
            tree: Tree::default(),
            root: None,
            errors: Vec::new(),
            layout_version: 1,
            paint_version: 1,
            selector_props: Vec::new(),
            root_changes: 0,
            mode: rf_util::Mode::from_env(cfg!(debug_assertions)),
            destroyed: None,
            changes: None,
            document_scopes: Default::default(),
            class_lists: Default::default(),
            free: Vec::new(),
        }
    }

    /// Keep a list of the nodes destroyed from now on (every destroy, also
    /// of subtrees), until `take_destroyed`. Off by default.
    pub fn track_destroyed(&mut self, on: bool) {
        match (on, &self.destroyed) {
            (true, None) => self.destroyed = Some(Vec::new()),
            (false, Some(_)) => self.destroyed = None,
            _ => {}
        }
    }

    /// The nodes destroyed since the last call (empty when not tracking).
    pub fn take_destroyed(&mut self) -> Vec<NodeId> {
        self.destroyed.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Keep a list of the nodes that change from now on (new, moved,
    /// changed properties: every node a frame finds dirty), until
    /// `take_changes`. Code that follows the tree between frames (the
    /// widgets) then looks at these nodes only, not at all of them. Off
    /// by default.
    pub fn track_changes(&mut self, on: bool) {
        match (on, &self.changes) {
            (true, None) => self.changes = Some(ChangeLog::default()),
            (false, Some(_)) => self.changes = None,
            _ => {}
        }
    }

    /// The nodes that changed since the last call by `reader` (a number
    /// the caller picks; may name destroyed nodes, and a node more than
    /// once), with their dirty bits (`tree::dirty`: what changed). None when the list is not complete: tracking is off, it
    /// just started, another reader took the changes in between, or so
    /// many piled up that they were dropped. The caller then looks at all
    /// nodes.
    pub fn take_changes(&mut self, reader: u64) -> Option<Vec<(NodeId, u8)>> {
        let log = self.changes.as_mut()?;
        let complete = log.reader == reader && !log.lost;
        (log.reader, log.lost) = (reader, false);
        let mut nodes = std::mem::take(&mut log.nodes);
        if !complete {
            return None;
        }
        // (and the ones changed since the last frame)
        nodes.extend(self.tree.changed().iter().filter_map(|&id| Some((id, self.tree.get(id)?.dirty))));
        Some(nodes)
    }

    /// True on the owner thread.
    pub fn is_owner(&self) -> bool {
        std::thread::current().id() == self.owner
    }

    /// Make the calling thread the owner. Needs `&mut`, so no other thread
    /// can be using the context at the same time.
    pub fn rebind_owner(&mut self) {
        self.owner = std::thread::current().id();
    }

    /// A handle other threads use to submit changes.
    pub fn remote(&self) -> Remote {
        Remote { shared: self.shared.clone() }
    }

    // ---- atoms & reflection ---------------------------------------------

    pub fn intern(&self, s: &str) -> Atom {
        s.into_atom(&self.shared.interner)
    }

    pub fn atom_name(&self, a: Atom) -> Option<Arc<str>> {
        self.shared.interner.read().unwrap().name(a).cloned()
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Shared snapshot of the registry (copy-on-write: later registrations
    /// do not change a snapshot already handed out).
    pub fn registry_snapshot(&self) -> Arc<Registry> {
        self.registry.clone()
    }

    pub fn register_type(&mut self, desc: TypeDesc) -> Result<TypeId, Error> {
        let shared = self.shared.clone();
        let mut interner = shared.interner.write().unwrap();
        let id = self.edit_registry(|r| r.register(desc, &mut interner));
        drop(interner);
        let id = id?;
        self.layout_version += 1;
        Ok(id)
    }

    /// Change the registry. Other threads see it through
    /// `Remote::registry`: their copy is let go while it changes (so the
    /// registry is changed in place, not copied) and set again before the
    /// lock opens.
    fn edit_registry<R>(&mut self, f: impl FnOnce(&mut Registry) -> R) -> R {
        let mut shared = self.shared.registry.write().unwrap();
        *shared = Arc::default();
        let r = f(Arc::make_mut(&mut self.registry));
        *shared = self.registry.clone();
        r
    }

    /// Mark `ty` as a markup component type (see `TypeInfo::component`).
    pub fn set_component_type(&mut self, ty: TypeId, on: bool) {
        if self.registry.get(ty).is_some_and(|t| t.component != on) {
            self.edit_registry(|r| r.set_component(ty, on));
        }
    }

    /// Mark `ty` as retired: its owner is gone (see `TypeInfo::retired`).
    pub fn retire_type(&mut self, ty: TypeId) {
        if self.registry.get(ty).is_some_and(|t| !t.retired) {
            self.edit_registry(|r| r.set_retired(ty, true));
        }
    }

    /// What the node tree holds, for memory reports (`rf_util::mem`):
    /// `nodes/tree` (nodes, child lists, properties, the slot table) and
    /// `nodes/names` (atoms and shared class lists). With `details`, the
    /// nodes by type.
    pub fn memory(&self, out: &mut rf_util::mem::Snapshot, details: bool) {
        let slot = size_of::<Option<crate::tree::Node>>();
        let mut bytes = self.tree.table_bytes();
        let mut by_type: Vec<(usize, usize)> = Vec::new(); // by TypeId: (count, bytes)
        for n in self.tree.iter() {
            let heap = n.heap_bytes();
            bytes += heap;
            if details {
                let i = n.ty.0 as usize;
                if by_type.len() <= i {
                    by_type.resize(i + 1, (0, 0));
                }
                by_type[i].0 += 1;
                by_type[i].1 += slot + heap;
            }
        }
        out.usage.add("nodes/tree", bytes, self.tree.len());
        let names = self.shared.interner.read().map(|it| (it.heap_bytes(), it.len())).unwrap_or((0, 0));
        let classes: usize = self.class_lists.iter().map(|c| c.len() + 2 * size_of::<usize>()).sum::<usize>() + rf_util::mem::set_bytes(&self.class_lists);
        out.usage.add("nodes/names", names.0 + classes, names.1 + self.class_lists.len());
        if details {
            let interner = self.shared.interner.read().ok();
            for (i, &(count, bytes)) in by_type.iter().enumerate().filter(|(_, c)| c.0 > 0) {
                let name = self.registry.get(TypeId(i as u32)).and_then(|t| interner.as_ref()?.name(t.name).cloned());
                out.detail("nodes/tree", name.as_deref().unwrap_or("?"), bytes, count);
            }
        }
    }

    pub fn type_info(&self, node: NodeId) -> Option<&Arc<TypeInfo>> {
        self.registry.get(self.tree.get(node)?.ty)
    }

    // ---- tree access ------------------------------------------------------

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.tree.get(id)
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root.filter(|r| self.tree.contains(*r))
    }

    /// How the app runs: release, debug or editor. At the start it is the
    /// environment variable `RF_MODE`, else debug in a debug build and
    /// release in a release build.
    pub fn mode(&self) -> rf_util::Mode {
        self.mode
    }

    /// Change the mode. Use `Ui::set_mode` in an app: it also brings the
    /// styles up to date.
    pub fn set_mode(&mut self, mode: rf_util::Mode) {
        self.mode = mode;
    }

    /// A number no other context of this process has, also not one made
    /// after this one is gone. With the three versions it is a key for
    /// what code keeps about the tree between calls.
    pub fn uid(&self) -> u64 {
        self.uid
    }

    pub fn layout_version(&self) -> u64 {
        self.layout_version
    }

    pub fn paint_version(&self) -> u64 {
        self.paint_version
    }

    /// Grows whenever the tree's structure changes: a node created,
    /// destroyed, attached, detached or moved, or a new root. Property
    /// changes (text, values, styles) never change it, so code that keeps
    /// a list of nodes (forms and their fields) can find them again only
    /// when this moved: one compare per frame.
    pub fn structure_version(&self) -> u64 {
        self.tree.structure_version() + self.root_changes
    }

    /// Tell which properties the stylesheets' attribute selectors
    /// (`[axis=row]`) look at. A change of one of them is noted with its
    /// old value (`Tree::selector_changes`), like a class change, so the
    /// frame restyles the nodes the rules can see it from; other
    /// properties that children do not inherit restyle only the node.
    pub fn set_selector_props(&mut self, props: Vec<Atom>) {
        self.selector_props = props;
    }

    /// Free attributes: `data-*`, `aria-*` and the names given to
    /// [`Context::allow_free_attribute`] are text that any node keeps, though
    /// no type declares them (markup `data-id="7"`, CSS `[data-state=open]`
    /// and `attr(data-label)`). They change no layout and no paint.
    pub fn is_free_attribute(&self, prop: Atom) -> bool {
        if self.free.contains(&prop) {
            return true;
        }
        let it = self.shared.interner.read().unwrap();
        it.name(prop).is_some_and(|n| n.starts_with("data-") || n.starts_with("aria-"))
    }

    /// Let every node keep `name` as a free attribute (see
    /// [`Context::is_free_attribute`]). The HTML preset adds `title`,
    /// `hidden` and the like.
    pub fn allow_free_attribute(&mut self, name: &str) {
        let a = self.intern(name);
        if !self.free.contains(&a) {
            self.free.push(a);
        }
    }

    /// Set a free attribute: the value as text. A boolean is what the web
    /// makes of it (React's `aria-selected={true}`): on `aria-*` and
    /// `data-*` the text "true" or "false", so `[aria-selected="true"]`
    /// matches; on the others (`hidden`, `open`, ...) a boolean attribute,
    /// there ("") when true and gone when false, so `[hidden]` matches
    /// only when true.
    fn set_free(&mut self, node: NodeId, prop: Atom, value: Value) -> Result<(), Error> {
        let text_bool = || {
            let it = self.shared.interner.read().unwrap();
            it.name(prop).is_some_and(|n| n.starts_with("aria-") || n.starts_with("data-"))
        };
        let v = match value {
            Value::Null => Value::Null,
            Value::String(s) => Value::String(s),
            Value::Bool(b) if text_bool() => Value::from(if b { "true" } else { "false" }),
            Value::Bool(true) => Value::from(""),
            Value::Bool(false) => Value::Null,
            Value::Int(i) => Value::from(i.to_string()),
            Value::Float(f) => Value::from(f.to_string()),
            other => return Err(Error::mismatch("string", other.kind_name()).for_property(&self.atom_text(prop))),
        };
        let selectors = self.selector_props.contains(&prop);
        let n = self.tree.get_mut(node).ok_or(Error::InvalidHandle { node })?;
        let old = n.get_set(prop).cloned().unwrap_or(Value::Null);
        if n.store(prop, v) {
            self.tree.mark(node, dirty::PAINT);
            if selectors {
                self.tree.note_selector_change(node, prop, old);
            }
            self.paint_version += 1;
        }
        Ok(())
    }

    /// Clear dirty bits after a frame used them.
    pub fn clear_dirty(&mut self) {
        if let Some(log) = &mut self.changes {
            // (nobody reads them: keep the memory bounded)
            if log.nodes.len() > 4 * self.tree.len() + 4096 {
                log.nodes = Vec::new();
                log.lost = true;
            }
            if !log.lost {
                let tree = &self.tree;
                log.nodes.extend(tree.changed().iter().filter_map(|&id| Some((id, tree.get(id)?.dirty))));
            }
        }
        self.tree.clear_dirty();
    }

    /// The content of `node` changed outside its properties (a text
    /// field's text buffer): lay it out and paint it again, like a changed
    /// layout property would.
    pub fn mark_layout_dirty(&mut self, node: NodeId) {
        if self.tree.get(node).is_some() {
            self.tree.mark(node, dirty::LAYOUT | dirty::PAINT);
            self.layout_version += 1;
            self.paint_version += 1;
        }
    }

    // ---- mutation (owner thread) ----------------------------------------

    pub fn create(&mut self, ty: impl IntoAtom) -> Result<NodeId, Error> {
        let ty = ty.into_atom(&self.shared.interner);
        let tid = self.registry.find(ty).ok_or_else(|| self.unknown_type(ty))?;
        let id = self.shared.alloc.lock().unwrap().reserve();
        self.tree.insert(id, tid)?;
        Ok(id)
    }

    /// Create a node from a prepared copy: `props` are already converted
    /// to their kinds and sorted by atom (the `props` of another node of
    /// the same type), so nothing is parsed or checked. `host` is the
    /// component node whose template it belongs to (null: none). This is
    /// how component templates are copied fast.
    pub fn create_prepared(&mut self, ty: TypeId, props: Vec<(Atom, Value)>, host: NodeId) -> Result<NodeId, Error> {
        self.registry.get(ty).ok_or_else(|| self.registry.unknown_type_id(ty))?;
        let id = self.shared.alloc.lock().unwrap().reserve();
        self.tree.insert_with(id, ty, props, host)?;
        Ok(id)
    }

    /// Say which component's inside `node` belongs to (see `Node::host`).
    pub fn set_host(&mut self, node: NodeId, host: NodeId) -> Result<(), Error> {
        let n = self.tree.get_mut(node).ok_or(Error::InvalidHandle { node })?;
        if n.host != host {
            n.host = host;
            self.tree.mark(node, dirty::PAINT | dirty::SUBTREE | dirty::SELECTORS);
            self.paint_version += 1;
        }
        Ok(())
    }

    /// Give `node` the element name the markup wrote when it is not its
    /// type's name (see `Node::alias`); `Atom::NONE` takes it back.
    pub fn set_alias(&mut self, node: NodeId, alias: Atom) -> Result<(), Error> {
        let n = self.tree.get_mut(node).ok_or(Error::InvalidHandle { node })?;
        if n.alias != alias {
            n.alias = alias;
            self.tree.mark(node, dirty::PAINT | dirty::SUBTREE | dirty::SELECTORS);
            self.paint_version += 1;
        }
        Ok(())
    }

    /// Make `node` the container of a sandboxed document: the nodes whose
    /// `host` it is are styled by the sheets with this scope number only
    /// (and by the app's sheets too when `open`). None takes it back.
    /// Scope numbers of documents start at 0x8000_0000, above every type id.
    pub fn set_document_scope(&mut self, node: NodeId, scope: Option<(u32, bool)>) {
        match scope {
            Some(s) => self.document_scopes.insert(node, s),
            None => self.document_scopes.remove(&node),
        };
        self.tree.mark(node, dirty::PAINT | dirty::SUBTREE | dirty::SELECTORS);
        self.paint_version += 1;
    }

    /// The scope a document container gives its inside (see `set_document_scope`).
    #[inline]
    pub fn document_scope(&self, node: NodeId) -> Option<(u32, bool)> {
        if self.document_scopes.is_empty() { None } else { self.document_scopes.get(&node).copied() }
    }

    pub fn destroy(&mut self, id: NodeId) -> Result<(), Error> {
        let removed = self.tree.remove_subtree(id)?;
        if !self.document_scopes.is_empty() {
            for r in &removed {
                self.document_scopes.remove(r);
            }
        }
        if let Some(log) = &mut self.destroyed {
            log.extend_from_slice(&removed);
        }
        let mut alloc = self.shared.alloc.lock().unwrap();
        for r in removed {
            alloc.release(r);
        }
        self.layout_version += 1;
        self.paint_version += 1;
        Ok(())
    }

    /// Move `child` to position `index` among `parent`'s children (a large index appends).
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) -> Result<(), Error> {
        self.tree.insert_child(parent, index, child)?;
        self.layout_version += 1;
        self.paint_version += 1;
        Ok(())
    }

    /// Register a type derived from `base` that changes only some property
    /// defaults (kinds, flags and docs are copied from the base).
    pub fn derive_type(&mut self, name: &str, base: &str, doc: &str, defaults: &[(&str, Value)]) -> Result<TypeId, Error> {
        self.add_type(name, base, doc, defaults, Vec::new())
    }

    /// Register a type derived from `base` with new properties (`props`)
    /// and new defaults for properties of the base (`defaults`: handlers,
    /// role, cursor, styles...). This is how widgets are made: markup can
    /// use the type by name, CSS can still change every default, and the
    /// engine reads type defaults everywhere.
    pub fn add_type(&mut self, name: &str, base: &str, doc: &str, defaults: &[(&str, Value)], props: Vec<crate::types::PropDesc>) -> Result<TypeId, Error> {
        self.add_type_with_events(name, base, doc, defaults, props, Vec::new())
    }

    /// Like `add_type`, with the events the type sends (a native widget's
    /// emitted names), for tools and script hosts.
    pub fn add_type_with_events(
        &mut self,
        name: &str,
        base: &str,
        doc: &str,
        defaults: &[(&str, Value)],
        mut props: Vec<crate::types::PropDesc>,
        events: Vec<crate::types::EventDesc>,
    ) -> Result<TypeId, Error> {
        let base_atom = self.intern(base);
        let base_ty = self.registry.find(base_atom).ok_or_else(|| self.unknown_type(base_atom))?;
        let info = self.registry.get(base_ty).ok_or_else(|| self.registry.unknown_type_id(base_ty))?.clone();
        props.reserve(defaults.len());
        for (prop, value) in defaults {
            let p = info.property(self.intern(prop)).ok_or_else(|| self.unknown_property(base_ty, self.intern(prop)))?;
            props.push(crate::types::PropDesc {
                name: prop.to_string(),
                kind: p.kind.clone(),
                default: value.clone(),
                flags: p.flags,
                doc: p.doc.to_string(),
                category: self.atom_name(p.category).map(|s| s.to_string()).unwrap_or_default(),
            });
        }
        self.register_type(TypeDesc { name: name.into(), base: Some(base.into()), doc: doc.into(), props, events })
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), Error> {
        self.tree.append_child(parent, child)?;
        self.layout_version += 1;
        self.paint_version += 1;
        Ok(())
    }

    pub fn detach(&mut self, id: NodeId) -> Result<(), Error> {
        self.tree.detach(id)?;
        self.layout_version += 1;
        self.paint_version += 1;
        Ok(())
    }

    pub fn set_root(&mut self, id: NodeId) -> Result<(), Error> {
        if !self.tree.contains(id) {
            return Err(Error::InvalidHandle { node: id });
        }
        self.root = Some(id);
        self.root_changes += 1;
        self.layout_version += 1;
        self.paint_version += 1;
        Ok(())
    }

    /// Set a property; the value is converted to the property's kind
    /// (see [`crate::types::coerce`]). `Value::Null` resets to the default.
    pub fn set(&mut self, node: NodeId, prop: impl IntoAtom, value: impl Into<Value>) -> Result<(), Error> {
        let prop = prop.into_atom(&self.shared.interner);
        self.set_atom(node, prop, value.into())
    }

    /// [`Context::set`] after the conversions: one copy of the code for
    /// all the types `set` is called with.
    fn set_atom(&mut self, node: NodeId, prop: Atom, value: Value) -> Result<(), Error> {
        let ty = self.tree.get(node).ok_or(Error::InvalidHandle { node })?.ty;
        let tinfo = self.registry.get(ty).ok_or_else(|| self.registry.unknown_type_id(ty))?;
        let Some(pinfo) = tinfo.property(prop) else {
            // (only names no type declares: the normal path is not slower)
            return if self.is_free_attribute(prop) { self.set_free(node, prop, value) } else { Err(self.unknown_property(ty, prop)) };
        };
        if pinfo.flags & flags::READ_ONLY != 0 {
            return Err(Error::ReadOnly { property: (&*self.atom_text(prop)).into() });
        }
        let v = {
            let mut interner = self.shared.interner.write().unwrap();
            match coerce_prop(prop, &value, &pinfo.kind, &mut interner) {
                Ok(v) => v,
                Err(e) => return Err(e.for_property(interner.name(prop).map_or("", |n| &**n))),
            }
        };
        let (pflags, declared_by) = (pinfo.flags, pinfo.declared_by);
        let v = if prop == atoms::CLASS { self.shared_class_list(v) } else { v };
        // can stylesheet selectors see the change?
        let selectors = matches!(prop, atoms::CLASS | atoms::ID | atoms::CHECKED | atoms::DISABLED | atoms::VALIDITY) || self.selector_props.contains(&prop);
        // can the change reach the styles of the nodes below?
        let subtree = pflags & flags::INHERITED != 0 || matches!(prop, atoms::POINTER_EVENTS | atoms::INERT);
        // (these change how the node's picture is shown, not the picture)
        // (a type's own property of such a name, like the `filter` text
        // of a tree view, is content)
        let composite = matches!(prop, atoms::OPACITY | atoms::TRANSFORM | atoms::TRANSLATE | atoms::ROTATE | atoms::SCALE | atoms::OFFSET_PATH | atoms::OFFSET_DISTANCE | atoms::OFFSET_ROTATE | atoms::OFFSET_ANCHOR | atoms::OFFSET_POSITION | atoms::TRANSFORM_ORIGIN | atoms::FILTER | atoms::BACKDROP_FILTER | atoms::MIX_BLEND_MODE) && Some(declared_by) == self.registry.node_type();
        let n = self.tree.get_mut(node).unwrap();
        let old = if selectors { n.get_set(prop).cloned().unwrap_or(Value::Null) } else { Value::Null };
        if n.store(prop, v) {
            let mut bits = if composite { dirty::COMPOSITE } else { dirty::PAINT };
            if pflags & flags::LAYOUT != 0 {
                bits |= dirty::LAYOUT;
                self.layout_version += 1;
            }
            if subtree {
                bits |= dirty::SUBTREE;
            }
            self.tree.mark(node, bits);
            if selectors {
                // the frame restyles what some rule can see the change from
                self.tree.note_selector_change(node, prop, old);
            }
            self.paint_version += 1;
        }
        Ok(())
    }

    /// The same class list as a string some node already has, if there is one.
    fn shared_class_list(&mut self, v: Value) -> Value {
        let Value::String(s) = v else { return v };
        if let Some(have) = self.class_lists.get(&*s) {
            return Value::String(have.clone());
        }
        if self.class_lists.len() >= 4096 {
            self.class_lists.clear();
        }
        self.class_lists.insert(s.clone());
        Value::String(s)
    }

    /// True when some node type has a property `name` that takes `value`
    /// (CSS text). For `@supports`.
    pub fn accepts(&self, name: &str, value: &str) -> bool {
        let Some(prop) = self.lookup_atom(name) else { return false };
        let value = Value::from(value);
        let mut interner = self.shared.interner.write().unwrap();
        self.registry.ids().filter_map(|t| self.registry.get(t)?.property(prop)).any(|p| coerce_prop(prop, &value, &p.kind, &mut interner).is_ok())
    }

    /// Convert `value` to the kind of `prop` on `node`'s type, without setting it.
    /// Used by the CSS cascade.
    pub fn convert(&self, node: NodeId, prop: Atom, value: &Value) -> Result<Value, Error> {
        let ty = self.tree.get(node).ok_or(Error::InvalidHandle { node })?.ty;
        let tinfo = self.registry.get(ty).ok_or_else(|| self.registry.unknown_type_id(ty))?;
        let pinfo = tinfo.property(prop).ok_or_else(|| self.unknown_property(ty, prop))?;
        let mut interner = self.shared.interner.write().unwrap();
        // (no property name in a mismatch: the callers put it in front)
        coerce_prop(prop, value, &pinfo.kind, &mut interner)
    }

    /// Does the type of `node` have the property `prop`? A cheap check
    /// for code that tries a property on many nodes: it makes no error.
    pub fn has_property(&self, node: NodeId, prop: Atom) -> bool {
        self.tree.get(node).and_then(|n| self.registry.get(n.ty)).is_some_and(|t| t.property(prop).is_some())
    }

    /// The text of an atom, empty if there is none.
    fn atom_text(&self, a: Atom) -> Arc<str> {
        self.atom_name(a).unwrap_or_else(|| Arc::from(""))
    }

    #[cold]
    fn unknown_type(&self, name: Atom) -> Error {
        self.registry.unknown_type(&self.atom_text(name), &self.shared.interner.read().unwrap())
    }

    #[cold]
    fn unknown_property(&self, ty: TypeId, prop: Atom) -> Error {
        self.registry.unknown_property(ty, prop, &self.shared.interner.read().unwrap())
    }

    /// How many atoms there are (atoms are never taken away).
    pub fn atom_count(&self) -> usize {
        self.shared.interner.read().unwrap().len()
    }

    /// All atom strings, indexed by atom id (a snapshot; cheap Arc clones).
    pub fn atom_names(&self) -> Vec<Arc<str>> {
        let mut out = Vec::new();
        self.more_atom_names(&mut out);
        out
    }

    /// Bring `names` (from [`Context::atom_names`], made earlier) up to
    /// date: the strings of the atoms made since are added. Atoms are
    /// never taken away, so the ones in it stay as they are.
    pub fn more_atom_names(&self, names: &mut Vec<Arc<str>>) {
        let it = self.shared.interner.read().unwrap();
        names.extend((names.len() as u32..it.len() as u32).map(|i| it.name(Atom(i)).cloned().unwrap_or_else(|| Arc::from(""))));
    }

    /// The atom of a property name (created if new).
    pub fn atom_of(&self, prop: impl IntoAtom) -> Atom {
        prop.into_atom(&self.shared.interner)
    }

    /// Look up an atom without creating it.
    pub fn lookup_atom(&self, s: &str) -> Option<Atom> {
        self.shared.interner.read().unwrap().lookup(s)
    }

    /// The property's value: explicitly set, else the type default.
    /// (Inheritance is resolved by style computation, not here.)
    pub fn get(&self, node: NodeId, prop: impl IntoAtom) -> Result<Value, Error> {
        let prop = prop.into_atom(&self.shared.interner);
        let n = self.tree.get(node).ok_or(Error::InvalidHandle { node })?;
        let tinfo = self.registry.get(n.ty).ok_or_else(|| self.registry.unknown_type_id(n.ty))?;
        let Some(pinfo) = tinfo.property(prop) else {
            // a free attribute that is not set: null
            return if self.is_free_attribute(prop) { Ok(n.get_set(prop).cloned().unwrap_or(Value::Null)) } else { Err(self.unknown_property(n.ty, prop)) };
        };
        Ok(n.get_set(prop).cloned().unwrap_or_else(|| pinfo.default.clone()))
    }

    /// The default a derived type gives `prop` (like `b` making font-weight
    /// bold), or None when the property keeps the base `node` default. Used
    /// where "not set" must not mean "use the base default".
    pub fn type_default(&self, node: NodeId, prop: Atom) -> Option<Value> {
        let info = self.type_info(node)?.property(prop)?;
        (Some(info.declared_by) != self.registry.node_type()).then(|| info.default.clone())
    }

    /// Explicitly set value only (no default).
    pub fn get_set(&self, node: NodeId, prop: Atom) -> Option<&Value> {
        self.tree.get(node)?.get_set(prop)
    }

    /// Find the first node in the tree whose `id` property equals `name`.
    pub fn find_by_id(&self, name: &str) -> Option<NodeId> {
        let id_atom = crate::builtin::atoms::ID;
        self.tree.iter().find(|n| n.get_set(id_atom).and_then(Value::as_str) == Some(name)).map(|n| n.id)
    }

    // ---- transactions -----------------------------------------------------

    /// Start a transaction (usable from this thread; see [`Context::commit`]).
    pub fn transaction(&self) -> Transaction {
        Transaction { shared: self.shared.clone(), ops: Vec::new() }
    }

    /// Apply a transaction now (owner thread). Stops at the first failing op
    /// and returns its error; earlier ops stay applied.
    pub fn commit(&mut self, tx: Transaction) -> Result<(), OpError> {
        self.apply_ops(tx.ops, false)
    }

    /// Number of queued transactions that wait for `apply_pending`.
    pub fn pending(&self) -> usize {
        self.shared.queue.lock().unwrap().len()
    }

    /// Frame boundary: apply all queued transactions in commit order.
    /// Returns the number of transactions applied; failures are collected
    /// in [`Context::take_errors`].
    pub fn apply_pending(&mut self) -> usize {
        let batches = std::mem::take(&mut *self.shared.queue.lock().unwrap());
        let n = batches.len();
        for ops in batches {
            if let Err(e) = self.apply_ops(ops, true) {
                self.errors.push(e);
            }
        }
        n
    }

    pub fn take_errors(&mut self) -> Vec<OpError> {
        std::mem::take(&mut self.errors)
    }

    fn apply_ops(&mut self, ops: Vec<Op>, continue_on_error: bool) -> Result<(), OpError> {
        let mut first_err = None;
        for (index, op) in ops.into_iter().enumerate() {
            if let Err(error) = self.apply_op(&op) {
                // (tools that listen see it: the inspector's console)
                rf_util::log_error!("ui", "a change failed: {error} ({op:?})");
                let e = OpError { op, error, index };
                if !continue_on_error {
                    return Err(e);
                }
                if first_err.is_none() {
                    first_err = Some(e);
                } else {
                    self.errors.push(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Apply one change now (owner thread), with no transaction around it:
    /// the cheap path for a single change made on the owner thread.
    pub fn apply_op(&mut self, op: &Op) -> Result<(), Error> {
        match op {
            Op::Create { id, ty } => match self.registry.find(*ty) {
                Some(tid) => self.tree.insert(*id, tid),
                None => {
                    // the reserved id will never materialize: free it
                    self.shared.alloc.lock().unwrap().release(*id);
                    Err(self.unknown_type(*ty))
                }
            },
            Op::Destroy(id) => self.destroy(*id),
            Op::Append { parent, child } => self.append_child(*parent, *child),
            Op::Insert { parent, index, child } => self.insert_child(*parent, *index, *child),
            Op::Detach(id) => self.detach(*id),
            Op::SetRoot(id) => self.set_root(*id),
            Op::Set { node, prop, value } => self.set(*node, *prop, value.clone()),
        }
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

/// Submits changes from any thread. Cheap to clone, `Send + Sync`.
#[derive(Clone)]
pub struct Remote {
    shared: Arc<Shared>,
}

impl Remote {
    pub fn transaction(&self) -> Transaction {
        Transaction { shared: self.shared.clone(), ops: Vec::new() }
    }

    pub fn intern(&self, s: &str) -> Atom {
        s.into_atom(&self.shared.interner)
    }

    pub fn atom_name(&self, a: Atom) -> Option<Arc<str>> {
        self.shared.interner.read().unwrap().name(a).cloned()
    }

    /// The type registry as of the last registration on the owner thread:
    /// built-in types and every type registered at runtime. A snapshot;
    /// later registrations do not change it.
    pub fn registry(&self) -> Arc<Registry> {
        self.shared.registry.read().unwrap().clone()
    }

    /// The type named `name`, if it is registered (from any thread).
    pub fn find_type(&self, name: impl IntoAtom) -> Option<TypeId> {
        let name = name.into_atom(&self.shared.interner);
        self.shared.registry.read().unwrap().find(name)
    }

    /// Look up an atom without creating it (any thread).
    pub fn lookup_atom(&self, s: &str) -> Option<Atom> {
        self.shared.interner.read().unwrap().lookup(s)
    }

    /// Check that `value` can be set as `prop` on a node of type `ty`
    /// without setting anything: the property exists, is not read-only
    /// and takes the value (any thread, on the registry snapshot).
    pub fn check_value(&self, ty: TypeId, prop: Atom, value: &Value) -> Result<(), Error> {
        let registry = self.registry();
        let pinfo = registry.get(ty).ok_or_else(|| registry.unknown_type_id(ty))?.property(prop).ok_or_else(|| registry.unknown_property(ty, prop, &self.shared.interner.read().unwrap()))?;
        if pinfo.flags & flags::READ_ONLY != 0 {
            return Err(Error::ReadOnly { property: self.atom_name(prop).as_deref().unwrap_or("").into() });
        }
        let mut interner = self.shared.interner.write().unwrap();
        coerce_prop(prop, value, &pinfo.kind, &mut interner).map(drop)
    }

    /// True while a node handle is valid: the node exists, or its creation
    /// is queued. Any thread.
    pub fn is_live(&self, id: NodeId) -> bool {
        self.shared.alloc.lock().unwrap().is_live(id)
    }

    /// Queue a single-op transaction.
    pub fn submit(&self, op: Op) {
        self.shared.queue.lock().unwrap().push(vec![op]);
    }

    /// Number of transactions waiting for the next frame.
    pub fn pending(&self) -> usize {
        self.shared.queue.lock().unwrap().len()
    }
}

/// A batch of changes applied together. Build it on any thread; commit with
/// [`Transaction::commit`] (queues for the next frame) or, on the owner
/// thread, [`Context::commit`] (applies now).
pub struct Transaction {
    shared: Arc<Shared>,
    ops: Vec<Op>,
}

impl Transaction {
    /// Create a node. The id is valid immediately for use in this and later
    /// transactions. Ids come from a block the thread reserved, so worker
    /// loops that create many nodes do not lock for each one.
    pub fn create(&mut self, ty: impl IntoAtom) -> NodeId {
        let ty = ty.into_atom(&self.shared.interner);
        let id = block_id(&self.shared);
        self.ops.push(Op::Create { id, ty });
        id
    }
    pub fn destroy(&mut self, id: NodeId) {
        self.ops.push(Op::Destroy(id));
    }
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) {
        self.ops.push(Op::Insert { parent, index, child });
    }
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.ops.push(Op::Append { parent, child });
    }
    pub fn detach(&mut self, id: NodeId) {
        self.ops.push(Op::Detach(id));
    }
    pub fn set_root(&mut self, id: NodeId) {
        self.ops.push(Op::SetRoot(id));
    }
    pub fn set(&mut self, node: NodeId, prop: impl IntoAtom, value: impl Into<Value>) {
        let prop = prop.into_atom(&self.shared.interner);
        self.ops.push(Op::Set { node, prop, value: value.into() });
    }
    pub fn push(&mut self, op: Op) {
        self.ops.push(op);
    }
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
    /// Queue for the next frame boundary.
    pub fn commit(self) {
        if !self.ops.is_empty() {
            self.shared.queue.lock().unwrap().push(self.ops);
        }
    }
    /// Take the ops out (e.g. for the owner thread to apply directly).
    pub fn into_ops(self) -> Vec<Op> {
        self.ops
    }
}
