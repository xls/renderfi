//! Signals: the state of the UI, by name.
//!
//! A signal is a named value stored in the `Ui`: `count`, `user.name`,
//! `todos`. It knows who reads it. A write goes to its readers and to
//! nothing else: there is no virtual tree and no diff.
//!
//! - **A write** (`Ui::set_data`, a typed [`Signal`]) stores the value at
//!   once. An equal value does nothing more. Else the signal goes onto the
//!   dirty list, once.
//! - **The flush** runs at the start of `Ui::update`. It walks the dirty
//!   list, runs the expressions that read the dirty signals (each once),
//!   sets the bound properties, syncs the repeats of changed lists and
//!   calls the watches. With an empty dirty list it is one check.
//! - **A computed signal** is an expression. It finds what it reads by
//!   itself, keeps its value, and computes it again only when it is read
//!   and stale.
//!
//! The readers of a signal are its dependents (`Dep`). Tools show them
//! (`Ui::dump_signals`), so a person or an agent can see why something
//! did or did not update.

use crate::expr::{self, Expr, Form};
use crate::{Atom, Error, NodeId, Ui, Value, atoms};
use rf_util::FastMap;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

static NULL: Value = Value::Null;

pub(crate) type Sid = u32;
pub(crate) const NO_SIG: Sid = u32::MAX;

/// Most rounds of one flush: a watch that writes a signal makes a new
/// round. More rounds are a loop.
const MAX_ROUNDS: usize = 16;

/// A reader of a signal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Dep {
    /// `attr={path}`: the property takes the value as it is.
    Prop(NodeId, Atom),
    /// An expression (`bindings[i]`) reads the signal.
    Bind(u32),
    /// A computed signal reads the signal.
    Computed(Sid),
    /// A watch on this path.
    Watch(u32),
}

struct Computed {
    expr: Arc<Expr>,
    sigs: Box<[Sid]>,
    /// Empty: stale. It is filled when the signal is read.
    cache: OnceCell<Value>,
    running: Cell<bool>,
    /// How often it was computed, and the UI time of the last time (for tools).
    runs: Cell<u32>,
    at: Cell<f64>,
}

/// The changes of a list that its repeats have not followed yet.
enum Pending {
    None,
    /// Splices and moves, in order (a few).
    Changes(Vec<crate::data::ListChange>),
    /// Many changes, or a whole new list: the repeats sync as a whole.
    Sync,
}

/// More changes of a list in one frame than this: the repeats sync as a whole.
const MAX_CHANGES: usize = 32;

pub(crate) struct List {
    pub keys: Vec<String>,
    /// The field names its rows had.
    pub fields: Vec<String>,
    pending: Pending,
}

pub(crate) struct Sig {
    pub path: Box<str>,
    value: Value,
    deps: Vec<Dep>,
    /// About how many of `deps` are of destroyed nodes.
    dead: u32,
    generation: u32,
    dirty: bool,
    /// The last write before the flush came from a two-way binding (the
    /// user's edit): a newer edit of the user in the same frame takes its
    /// place (typing, then an input method's composition).
    by_user: bool,
    /// The plain property readers have the value already (`Ui::set_data_now`).
    applied: bool,
    /// A computed signal reads this one.
    feeds: bool,
    /// The flush round that put it on the work list, and the one that
    /// told its readers (`Signals::epoch`).
    mark: u32,
    done: u32,
    /// For a field of a row: the list of the row.
    owner: Sid,
    computed: Option<Box<Computed>>,
    pub list: Option<Box<List>>,
    /// The text of a password field reads it: tools (the signal list,
    /// the change log, the bindings of a node) show dots, not the value.
    /// It stays set for the life of the signal.
    secret: bool,
}

/// Where the value of an expression goes.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Prop(NodeId, Atom),
    /// `style={...}`: CSS declarations for the node (`"--level: " + pct`).
    Style(NodeId),
    /// `--level={...}`: a custom property of the node's own style.
    Var(NodeId, Atom),
    Watch(u32),
}

struct Binding {
    expr: Arc<Expr>,
    sigs: Box<[Sid]>,
    target: Target,
    dirty: bool,
    warned: Cell<bool>,
    /// The text of a text node with bindings (`Hello {user.name}`).
    template: bool,
    /// Why the last run did not give the target a value (for tools).
    error: Option<Box<str>>,
    /// The text a `style` binding set last: the next one replaces it.
    style: Option<Box<str>>,
}

/// What signals a node reads, to forget them when the node is destroyed.
#[derive(Default)]
struct Bound {
    /// (property, signal, two-way)
    props: Vec<(Atom, Sid, bool)>,
    binds: Vec<u32>,
}

/// What a watch looks at.
#[derive(Clone, Debug, PartialEq)]
pub enum Watch {
    /// One signal: `cart.count`.
    Path(String),
    /// Every signal below a path: `form` hears `form.name` and `form.agree`,
    /// `todos` hears the list and the fields of its rows. It is told once
    /// per frame, with one of the signals that changed.
    Prefix(String),
    /// The value of an expression: `cart.total > 100`.
    Expr(String),
}

impl Watch {
    pub fn path(p: impl Into<String>) -> Watch {
        Watch::Path(p.into())
    }
    pub fn prefix(p: impl Into<String>) -> Watch {
        Watch::Prefix(p.into())
    }
    pub fn expr(e: impl Into<String>) -> Watch {
        Watch::Expr(e.into())
    }
}

/// A change that a watch hears: the signal and its value now.
#[derive(Clone, Debug, PartialEq)]
pub struct SignalChange {
    /// The watch that heard it.
    pub watch: WatchId,
    /// The path of the signal (for an expression: the expression).
    pub path: String,
    /// The value now. Null for a list.
    pub value: Value,
    /// The signal is a list, and its rows changed.
    pub list: bool,
}

/// The handle of a watch (`Ui::watch`, `Ui::unwatch`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WatchId(pub u64);

type WatchFn = Box<dyn FnMut(&mut Ui, &SignalChange) + Send>;

struct WatchEntry {
    id: u32,
    what: Watch,
    /// None: the changes queue for `Ui::next_signal_change`.
    callback: Option<WatchFn>,
    /// The signal of a path watch, the binding of an expression watch.
    sig: Sid,
    binding: u32,
    last: Value,
    /// For hosts that group what they make (the C API's owners).
    owner: u64,
}

/// One write, for a batch from another thread ([`SignalSender::write`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SignalOp {
    /// Set a value. Null takes the value away.
    Set(String, Value),
    /// Replace a list, matched by key.
    SetList(String, Vec<crate::Row>),
    /// At `index`: take out `remove` rows, put in `rows`.
    SpliceList { path: String, index: usize, remove: usize, rows: Vec<crate::Row> },
    /// Move the row at `from` to `to`.
    MoveRow { path: String, from: usize, to: usize },
    /// Set fields of the row with `key`.
    PatchRow { path: String, key: String, fields: Vec<(String, Value)> },
    /// Make `path` a computed signal of an expression.
    Computed(String, String),
}

type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Shared {
    queue: Mutex<Vec<Vec<SignalOp>>>,
    waker: Mutex<Option<Waker>>,
}

/// Writes signals from any thread. The writes of one call are applied
/// together, in order, at the start of the next `Ui::update`: a frame
/// never shows half of them. The loop is woken ([`Ui::set_signal_waker`]).
/// Cheap to clone.
#[derive(Clone)]
pub struct SignalSender {
    shared: Arc<Shared>,
}

impl SignalSender {
    pub fn set(&self, path: impl Into<String>, value: impl Into<Value>) {
        self.write(vec![SignalOp::Set(path.into(), value.into())]);
    }
    pub fn set_list(&self, path: impl Into<String>, rows: Vec<crate::Row>) {
        self.write(vec![SignalOp::SetList(path.into(), rows)]);
    }
    /// Several writes as one step.
    pub fn write(&self, ops: Vec<SignalOp>) {
        if ops.is_empty() {
            return;
        }
        self.shared.queue.lock().unwrap().push(ops);
        let waker = self.shared.waker.lock().unwrap().clone();
        if let Some(w) = waker {
            w();
        }
    }
}

/// Counters of the signal table (`Ui::signal_stats`). Tests use them to
/// check what a write costs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalStats {
    /// Signals in the table.
    pub signals: usize,
    /// Expressions and plain bindings that read signals.
    pub bindings: usize,
    /// Calls that wrote a value (equal values count too).
    pub writes: u64,
    /// Flushes that had work.
    pub flushes: u64,
    /// Expressions that ran (bindings, computeds, watches).
    pub evaluations: u64,
    /// Properties that a flush set.
    pub property_sets: u64,
    /// Calls of watches.
    pub watch_calls: u64,
    /// Writes the change log recorded (`Ui::set_signal_log`). It stays 0
    /// while the log is off: then a write costs one branch more.
    pub logged: u64,
}

/// The table of signal names: from the hash of a path to its signal.
/// The path itself is in the signal (`Sig::path`), so the table holds no
/// text: a new name is one hash and no copy of the path, and a table
/// that grows reads no path again (a page of 20 rows of 172 fields makes
/// 3,440 names). Two paths with the same hash: the later one is at the
/// next free number after it.
#[derive(Default)]
struct Names {
    map: FastMap<u64, Sid>,
    /// (tests: fewer bits of the hash, so that paths share one)
    #[cfg(test)]
    narrow: bool,
}

impl Names {
    fn hash(&self, path: &str) -> u64 {
        use std::hash::Hasher;
        let mut h = rf_util::FastHasher::default();
        h.write(path.as_bytes());
        #[cfg(test)]
        if self.narrow {
            return h.finish() & 3;
        }
        h.finish()
    }

    /// The signal of `path`; else the free number where it goes.
    fn find(&self, sigs: &[Sig], path: &str) -> Result<Sid, u64> {
        let mut at = self.hash(path);
        loop {
            match self.map.get(&at) {
                None => return Err(at),
                Some(&s) if &*sigs[s as usize].path == path => return Ok(s),
                Some(_) => at = at.wrapping_add(1),
            }
        }
    }

    /// Take the signal `s` out (its path is still in `sigs`).
    fn remove(&mut self, sigs: &[Sig], s: Sid) {
        let mut gap = self.hash(&sigs[s as usize].path);
        loop {
            match self.map.get(&gap) {
                None => return,
                Some(&x) if x == s => break,
                Some(_) => gap = gap.wrapping_add(1),
            }
        }
        self.map.remove(&gap);
        // the names after it that are not at their own hash: one that
        // was put past the gap moves into it, so that it is still found
        let mut next = gap.wrapping_add(1);
        while let Some(&x) = self.map.get(&next) {
            let home = self.hash(&sigs[x as usize].path);
            if next.wrapping_sub(home) >= next.wrapping_sub(gap) {
                self.map.remove(&next);
                self.map.insert(gap, x);
                gap = next;
            }
            next = next.wrapping_add(1);
        }
    }
}

#[derive(Default)]
pub(crate) struct Signals {
    ids: Names,
    sigs: Vec<Sig>,
    free: Vec<Sid>,
    /// The signals written since the last flush, each once.
    dirty: Vec<Sid>,
    bindings: Vec<Option<Binding>>,
    free_bindings: Vec<u32>,
    bound: FastMap<NodeId, Bound>,
    /// How many two-way bindings there are.
    two_way: usize,
    watches: Vec<Option<WatchEntry>>,
    watch_ids: u32,
    prefix_watches: usize,
    /// Changes of watches with no callback.
    changes: VecDeque<SignalChange>,
    shared: Arc<Shared>,
    pub(crate) exprs: expr::Cache,
    epoch: u32,
    /// Signals a reader made that have no value: checked once for a
    /// likely typing mistake.
    fresh: Vec<Sid>,
    /// Signals whose row went away: freed when nothing reads them.
    unused: Vec<Sid>,
    /// The generation of a slot that is new at the end of `sigs`: above
    /// the generations of the slots that `compact` took off the end, so
    /// an old `Signal` handle never matches a new signal.
    generation_floor: u32,
    /// Something reads an `env.*` signal.
    env: bool,
    flushing: bool,
    stats: SignalStats,
    evaluations: Cell<u64>,
    warnings: RefCell<Vec<String>>,
    /// The owner that new watches get (`Ui::set_watch_owner`).
    owner: u64,
    /// Why the last `Ui::bind` with an expression failed.
    binding_error: Option<String>,
    /// The change log (signal_tools.rs). `logging`: it is there and not
    /// paused; the one thing a write checks.
    log: Option<Box<tools::ChangeLog>>,
    logging: bool,
    /// Who writes now (for the change log; set only while it records).
    source: tools::WriteSource,
    /// The UI time of the last flush with work.
    now: f64,
    /// Grows with every change of a value, a list or a computed signal.
    version: u64,
}

/// The built-in signals that the core writes.
pub const ENV_SIGNALS: &[(&str, &str)] = &[
    ("env.dark", "true when the color scheme is dark"),
    ("env.reduced_motion", "true when the user asked for less motion"),
    ("env.locale", "the locale of numbers and dates, like \"de-AT\" (Ui::format_locale)"),
    ("env.language", "the code of the language table the UI shows, like \"de\"; \"\" for none"),
    ("env.width", "the width of the UI in pixels"),
    ("env.height", "the height of the UI in pixels"),
    ("env.visible", "true while the window can be seen (document.visibilityState == \"visible\"; Ui::set_page_state)"),
    ("env.focused", "true while the window has the keyboard focus (document.hasFocus())"),
    ("env.online", "true while the network can be reached (navigator.onLine)"),
];

impl Signals {
    /// The signal that property `prop` of `node` is bound to both ways.
    pub(crate) fn two_way_signal(&self, node: NodeId, prop: Atom) -> Option<Sid> {
        self.bound.get(&node)?.props.iter().find(|&&(p, _, two)| p == prop && two).map(|p| p.1)
    }

    /// True when property `prop` of `node` has a two-way binding (`{bind path}`).
    #[cfg(feature = "contenteditable")]
    pub(crate) fn is_bound(&self, node: NodeId, prop: Atom) -> bool {
        self.two_way > 0 && self.bound.get(&node).is_some_and(|b| b.props.iter().any(|&(p, _, two)| p == prop && two))
    }

    /// Some of `props` of `node` are bound to a signal (`in-view={bind
    /// path}`): observers (observe.rs) look for nodes that want them.
    pub(crate) fn binds_any(&self, node: NodeId, props: &[Atom]) -> bool {
        !self.bound.is_empty() && self.bound.get(&node).is_some_and(|b| b.props.iter().any(|(p, _, _)| props.contains(p)))
    }

    /// For memory reports: about the bytes, and how many signals there are.
    pub(crate) fn memory(&self) -> (usize, usize) {
        use rf_util::mem::{map_bytes, vec_bytes};
        let sigs: usize = self.sigs.iter().map(|s| s.path.len() + s.value.as_str().map_or(0, str::len) + vec_bytes(&s.deps) + s.list.as_ref().map_or(0, |l| vec_bytes(&l.keys) + l.keys.iter().map(String::capacity).sum::<usize>())).sum();
        (vec_bytes(&self.sigs) + sigs + map_bytes(&self.ids.map) + vec_bytes(&self.bindings) + map_bytes(&self.bound), self.ids.map.len())
    }

    pub(crate) fn find(&self, path: &str) -> Option<Sid> {
        self.ids.find(&self.sigs, path).ok()
    }

    /// The id of `path`, made when it is new.
    pub(crate) fn intern(&mut self, path: &str) -> Sid {
        let at = match self.ids.find(&self.sigs, path) {
            Ok(s) => return s,
            Err(at) => at,
        };
        let sig = Sig { path: path.into(), value: Value::Null, deps: Vec::new(), dead: 0, generation: self.generation_floor, dirty: false, by_user: false, applied: false, feeds: false, mark: 0, done: 0, owner: NO_SIG, computed: None, list: None, secret: false };
        let s = match self.free.pop() {
            Some(s) => {
                let generation = self.sigs[s as usize].generation;
                self.sigs[s as usize] = Sig { generation, ..sig };
                s
            }
            None => {
                self.sigs.push(sig);
                (self.sigs.len() - 1) as Sid
            }
        };
        self.ids.map.insert(at, s);
        if path.starts_with("env.") {
            self.env = true;
        }
        s
    }

    pub(crate) fn sig(&self, s: Sid) -> &Sig {
        &self.sigs[s as usize]
    }

    pub(crate) fn list(&self, path: &str) -> Option<&List> {
        self.find(path).and_then(|s| self.sigs[s as usize].list.as_deref())
    }

    pub(crate) fn list_mut(&mut self, s: Sid) -> &mut List {
        self.sigs[s as usize].list.get_or_insert_with(|| Box::new(List { keys: Vec::new(), fields: Vec::new(), pending: Pending::None }))
    }

    /// `s` is a field of a row of `list`.
    pub(crate) fn set_owner(&mut self, s: Sid, list: Sid) {
        self.sigs[s as usize].owner = list;
    }

    /// The rows of a list changed: its repeats follow at the flush.
    /// `change`: the splice or move it was; None: anything.
    pub(crate) fn list_changed(&mut self, list: Sid, change: Option<crate::data::ListChange>) {
        if self.logging {
            self.log_list(list, change.as_ref());
        }
        let l = self.list_mut(list);
        l.pending = match (std::mem::replace(&mut l.pending, Pending::None), change) {
            (Pending::None, Some(c)) => Pending::Changes(vec![c]),
            (Pending::Changes(mut v), Some(c)) if v.len() < MAX_CHANGES => {
                v.push(c);
                Pending::Changes(v)
            }
            _ => Pending::Sync,
        };
        self.touch(list);
    }

    /// The value of a signal. A stale computed signal is computed now.
    pub(crate) fn value(&self, s: Sid) -> &Value {
        let sig = &self.sigs[s as usize];
        let Some(c) = &sig.computed else { return &sig.value };
        if let Some(v) = c.cache.get() {
            return v;
        }
        if c.running.replace(true) {
            self.warnings.borrow_mut().push(format!("the computed signal '{}' reads itself (through {}); it is null there", sig.path, c.expr.source));
            return &NULL;
        }
        self.evaluations.set(self.evaluations.get() + 1);
        c.runs.set(c.runs.get().saturating_add(1));
        c.at.set(self.now);
        let (v, bad) = c.expr.eval(&mut Reader { signals: self, sigs: &c.sigs });
        if bad {
            self.warnings.borrow_mut().push(format!("the computed signal '{}': a value in {{{}}} has a type that an operator or a function cannot use; the result is null", sig.path, c.expr.source));
        }
        c.running.set(false);
        c.cache.get_or_init(|| v)
    }

    /// Store a value. True: it is another value than before.
    pub(crate) fn write(&mut self, s: Sid, value: Value) -> bool {
        self.stats.writes += 1;
        let sig = &mut self.sigs[s as usize];
        if sig.value == value || sig.computed.is_some() {
            return false;
        }
        if self.logging {
            self.log_write(s, &value);
        }
        let sig = &mut self.sigs[s as usize];
        sig.value = value;
        sig.by_user = false;
        self.touch(s);
        true
    }

    /// Put a signal on the dirty list (once). The computed signals that
    /// read it become stale now, so a read before the flush is true.
    pub(crate) fn touch(&mut self, s: Sid) {
        self.version += 1;
        let sig = &mut self.sigs[s as usize];
        if !sig.dirty {
            sig.dirty = true;
            self.dirty.push(s);
        }
        let (feeds, owner) = (sig.feeds, sig.owner);
        // (a field of a row: what reads the rows of its list is stale too)
        let owner_feeds = owner != NO_SIG && self.sigs.get(owner as usize).is_some_and(|o| o.feeds);
        if feeds || owner_feeds {
            self.make_stale(s, owner_feeds.then_some(owner));
        }
    }

    /// Empty the caches of the computed signals that read `s` (and
    /// `also`), and of those that read them. Each goes onto the dirty
    /// list, so its readers follow at the flush. One whose cache is
    /// empty already told its readers: the walk stops there.
    fn make_stale(&mut self, s: Sid, also: Option<Sid>) {
        let mut stack: Vec<Sid> = std::iter::once(s).chain(also).collect();
        while let Some(x) = stack.pop() {
            for k in 0..self.sigs[x as usize].deps.len() {
                let Dep::Computed(c) = self.sigs[x as usize].deps[k] else { continue };
                let cs = &mut self.sigs[c as usize];
                if cs.computed.as_mut().is_some_and(|x| x.cache.take().is_some()) {
                    if !cs.dirty {
                        cs.dirty = true;
                        self.dirty.push(c);
                    }
                    stack.push(c);
                }
            }
        }
    }

    /// Is there work for a flush?
    pub(crate) fn pending(&self) -> bool {
        !self.dirty.is_empty() || !self.fresh.is_empty() || !self.unused.is_empty()
    }

    pub(crate) fn queue_is_empty(&self) -> bool {
        self.shared.queue.lock().unwrap().is_empty()
    }

    fn add_dep(&mut self, s: Sid, dep: Dep) {
        let sig = &mut self.sigs[s as usize];
        sig.feeds |= matches!(dep, Dep::Computed(_));
        sig.deps.push(dep);
    }

    fn remove_dep(&mut self, s: Sid, dep: Dep) {
        if let Some(sig) = self.sigs.get_mut(s as usize)
            && let Some(i) = sig.deps.iter().position(|d| *d == dep)
        {
            sig.deps.swap_remove(i);
        }
    }

    fn add_binding(&mut self, b: Binding) -> u32 {
        let i = match self.free_bindings.pop() {
            Some(i) => {
                self.bindings[i as usize] = Some(b);
                i
            }
            None => {
                self.bindings.push(Some(b));
                (self.bindings.len() - 1) as u32
            }
        };
        let sigs = self.bindings[i as usize].as_ref().map(|b| b.sigs.clone()).unwrap_or_default();
        for &s in sigs.iter() {
            self.add_dep(s, Dep::Bind(i));
        }
        i
    }

    fn drop_binding(&mut self, i: u32) {
        let Some(b) = self.bindings.get_mut(i as usize).and_then(Option::take) else { return };
        for &s in b.sigs.iter() {
            self.remove_dep(s, Dep::Bind(i));
        }
        self.free_bindings.push(i);
    }

    /// Give a signal back when nothing uses it.
    fn release(&mut self, s: Sid) {
        let sig = &mut self.sigs[s as usize];
        if sig.path.is_empty() || sig.value != Value::Null || !sig.deps.is_empty() || sig.computed.is_some() || sig.list.is_some() || sig.dirty {
            return; // (free already, or in use)
        }
        self.ids.remove(&self.sigs, s);
        let sig = &mut self.sigs[s as usize];
        sig.path = "".into();
        sig.deps = Vec::new(); // (empty, but it kept the memory of its readers)
        sig.generation = sig.generation.wrapping_add(1);
        sig.owner = NO_SIG;
        self.free.push(s);
    }

    /// Give memory back after many signals were freed (a long list that
    /// was replaced or emptied): free slots at the end of `sigs` go away,
    /// and the tables shrink when they are less than a quarter full.
    fn compact(&mut self) {
        let free_at_end = |sigs: &[Sig], free: &[Sid]| sigs.last().is_some_and(|s| s.path.is_empty()) && free.contains(&((sigs.len() - 1) as Sid));
        if self.free.len() * 2 >= self.sigs.len() && free_at_end(&self.sigs, &self.free) {
            let mut free: Vec<Sid> = std::mem::take(&mut self.free);
            rf_util::sort::sort(&mut free);
            while let (Some(last), Some(&f)) = (self.sigs.last(), free.last())
                && f as usize == self.sigs.len() - 1
                && last.path.is_empty()
            {
                self.generation_floor = self.generation_floor.max(last.generation);
                self.sigs.pop();
                free.pop();
            }
            // (pop gives the lowest slot first again)
            free.reverse();
            self.free = free;
            let n = self.sigs.len() as Sid;
            self.dirty.retain(|&s| s < n);
            self.fresh.retain(|&s| s < n);
        }
        fn shrink<T>(v: &mut Vec<T>) {
            if v.capacity() > 64 && v.len() * 4 < v.capacity() {
                v.shrink_to(v.len() * 2);
            }
        }
        shrink(&mut self.sigs);
        shrink(&mut self.free);
        shrink(&mut self.bindings);
        shrink(&mut self.free_bindings);
        if self.ids.map.capacity() > 64 && self.ids.map.len() * 4 < self.ids.map.capacity() {
            self.ids.map.shrink_to(self.ids.map.len() * 2);
        }
        if self.bound.capacity() > 64 && self.bound.len() * 4 < self.bound.capacity() {
            self.bound.shrink_to(self.bound.len() * 2);
        }
    }
}

/// Gives an expression the values of its names.
struct Reader<'a> {
    signals: &'a Signals,
    sigs: &'a [Sid],
}

/// The event object that a handler in braces reads as `event`, as an
/// inline handler of the web does (`event.animationName`).
pub(crate) struct HandlerEvent {
    /// The fields, by name without `event.`.
    pub fields: Vec<(&'static str, Value)>,
}

impl HandlerEvent {
    /// The value of path `event.name`; None for a path that is not `event.*`.
    fn field(&self, path: &str) -> Option<Value> {
        let name = path.strip_prefix("event.")?;
        Some(self.fields.iter().find(|(n, _)| *n == name).map_or(Value::Null, |(_, v)| v.clone()))
    }
}

/// A [`Reader`] where some names are fields of the event.
struct EventReader<'a> {
    inner: Reader<'a>,
    fields: &'a [Option<Value>],
}

impl expr::Scope for EventReader<'_> {
    fn get(&mut self, name: usize) -> Value {
        match &self.fields[name] {
            Some(v) => v.clone(),
            None => self.inner.get(name),
        }
    }
    fn rows(&mut self, name: usize) -> Option<usize> {
        self.fields[name].is_none().then(|| self.inner.rows(name)).flatten()
    }
    fn each(&mut self, name: usize, field: &str, f: &mut dyn FnMut(&Value)) {
        if self.fields[name].is_none() {
            self.inner.each(name, field, f);
        }
    }
}

impl expr::Scope for Reader<'_> {
    fn get(&mut self, name: usize) -> Value {
        let s = self.sigs[name];
        match self.signals.sigs[s as usize].list {
            Some(_) => Value::Bool(true), // (a list is truthy, as an array is)
            None => self.signals.value(s).clone(),
        }
    }
    fn rows(&mut self, name: usize) -> Option<usize> {
        self.signals.sigs[self.sigs[name] as usize].list.as_ref().map(|l| l.keys.len())
    }
    fn each(&mut self, name: usize, field: &str, f: &mut dyn FnMut(&Value)) {
        let sig = &self.signals.sigs[self.sigs[name] as usize];
        let Some(list) = &sig.list else { return };
        let mut path = String::with_capacity(sig.path.len() + field.len() + 24);
        path.push_str(&sig.path);
        path.push('.');
        let base = path.len();
        for k in &list.keys {
            path.truncate(base);
            path.push_str(k);
            path.push('.');
            path.push_str(field);
            match self.signals.find(&path) {
                Some(s) => f(self.signals.value(s)),
                None => f(&Value::Null),
            }
        }
    }
}

/// A typed handle of a signal: the id of the signal, so a read or a
/// write does not look the path up. `Copy`. Made by [`Ui::signal`].
pub struct Signal<T> {
    id: Sid,
    generation: u32,
    kind: PhantomData<fn() -> T>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}

/// A type that a typed signal can hold.
pub trait SignalValue: Sized {
    fn to_value(self) -> Value;
    fn from_value(v: &Value) -> Option<Self>;
}

impl SignalValue for bool {
    fn to_value(self) -> Value {
        Value::Bool(self)
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Null => None,
            v => Some(expr::truthy(v)),
        }
    }
}
impl SignalValue for i64 {
    fn to_value(self) -> Value {
        Value::Int(self)
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
}
impl SignalValue for f64 {
    fn to_value(self) -> Value {
        Value::Float(self)
    }
    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
}
impl SignalValue for String {
    fn to_value(self) -> Value {
        Value::from(self)
    }
    fn from_value(v: &Value) -> Option<Self> {
        v.as_str().map(str::to_string)
    }
}
impl SignalValue for Value {
    fn to_value(self) -> Value {
        self
    }
    fn from_value(v: &Value) -> Option<Self> {
        Some(v.clone())
    }
}

impl<T: SignalValue + Default> Signal<T> {
    /// The value now. A signal with no value (or of another type) gives
    /// the default of the type.
    pub fn get(&self, ui: &Ui) -> T {
        match ui.signals.sigs.get(self.id as usize) {
            Some(s) if s.generation == self.generation => T::from_value(ui.signals.value(self.id)).unwrap_or_default(),
            _ => T::default(),
        }
    }

    /// Write a value. An equal value does nothing.
    pub fn set(&self, ui: &mut Ui, value: T) {
        match ui.signals.sigs.get(self.id as usize) {
            Some(s) if s.generation == self.generation => ui.write_signal(self.id, value.to_value()),
            _ => ui.frame.warn("a Signal handle was used after its signal was removed (the row of a list went away)".into()),
        }
    }

    /// Change the value in place: `count.update(&mut ui, |n| *n += 1)`.
    pub fn update(&self, ui: &mut Ui, f: impl FnOnce(&mut T)) {
        let mut v = self.get(ui);
        f(&mut v);
        self.set(ui, v);
    }

    /// The path of the signal.
    pub fn path<'a>(&self, ui: &'a Ui) -> &'a str {
        ui.signals.sigs.get(self.id as usize).map_or("", |s| &s.path)
    }
}

/// Typed signals as the fields of a struct, below one path.
///
/// ```
/// use renderfi::{Ui, signals};
/// signals! {
///     pub struct Form at "form" {
///         name: String = String::new(),
///         agree: bool = false,
///     }
/// }
/// let mut ui = Ui::new();
/// let form = Form::new(&mut ui);
/// form.name.set(&mut ui, "Ada".into());
/// assert_eq!(ui.data("form.name").and_then(|v| v.as_str()), Some("Ada"));
/// ```
#[macro_export]
macro_rules! signals {
    ($(#[$meta:meta])* $vis:vis struct $name:ident at $prefix:literal { $($(#[$fmeta:meta])* $field:ident : $ty:ty = $init:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy)]
        $vis struct $name {
            $($(#[$fmeta])* pub $field: $crate::Signal<$ty>,)*
        }
        impl $name {
            /// Make the signals. One that has a value keeps it.
            $vis fn new(ui: &mut $crate::Ui) -> Self {
                Self { $($field: ui.signal::<$ty>(concat!($prefix, ".", stringify!($field)), $init),)* }
            }
        }
    };
}

/// Is `path` a path of signals: dotted names (`a.b.c`; a row key may
/// start with a digit), or a state of a component instance (`#1f.open`).
/// A secret value as tools show it: one dot per character of its text.
pub(crate) fn masked(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        v => Value::from(crate::frame::mask_text(&expr::text(v))),
    }
}

pub(crate) fn valid_path(p: &str) -> bool {
    let p = p.strip_prefix('#').unwrap_or(p);
    !p.is_empty()
        && p.split('.').all(|part| {
            let mut cs = part.chars();
            cs.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') && cs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '$')
        })
}

impl Ui {
    // ---- writes and reads ------------------------------------------------------

    /// Write a signal by its path. Bound properties, expressions and
    /// watches that read it follow at the next `update` (or
    /// [`Ui::flush_signals`]). An equal value does nothing. Null takes the
    /// value away. A value that a bound property cannot take becomes a
    /// warning (`take_warnings`) that names the signal and the node.
    pub fn set_data(&mut self, path: &str, value: impl Into<Value>) {
        if crate::locales::is_locale_signal(path) {
            let v = value.into();
            if let Err(why) = self.write_env_locale(path, &v) {
                self.frame.warn(format!("{path}: {why}"));
            }
            return;
        }
        match self.writable(path) {
            Ok(s) => self.write_signal(s, value.into()),
            Err(why) => self.frame.warn(why),
        }
    }

    /// The signal to write for `path`. Err: why it cannot be written.
    pub(crate) fn writable(&mut self, path: &str) -> Result<Sid, String> {
        if path.starts_with("env.") {
            return Err(format!("the signal '{path}' is read-only: the env.* signals are written by renderfi"));
        }
        if self.is_media_signal(path) {
            return Err(format!("the signal '{path}' is read-only: it is a media signal (Ui::set_media_signal), written by renderfi"));
        }
        if !valid_path(path) {
            return Err(format!("'{path}' is not a path of a signal: use dotted names like user.name"));
        }
        let s = self.signals.intern(path);
        if self.signals.sigs[s as usize].computed.is_some() {
            return Err(format!("the signal '{path}' is computed from {{{}}}: it cannot be written", self.signals.sigs[s as usize].computed.as_ref().map_or("", |c| &*c.expr.source)));
        }
        Ok(s)
    }

    /// [`Ui::set_data`], and the properties bound to the path with a
    /// plain binding (`attr={path}`) take the value at once, not at the
    /// next flush. Returns the properties that could not take it. For
    /// widgets that show another row in the same nodes and must read the
    /// properties back (a pool of rows); app code uses `set_data`.
    pub fn set_data_now(&mut self, path: &str, value: impl Into<Value>) -> Vec<(NodeId, Error)> {
        let Ok(s) = self.writable(path) else { return Vec::new() };
        let value = value.into();
        if !self.signals.write(s, value.clone()) {
            return Vec::new();
        }
        let mut errors = Vec::new();
        for k in 0..self.signals.sigs[s as usize].deps.len() {
            let Dep::Prop(node, prop) = self.signals.sigs[s as usize].deps[k] else { continue };
            if self.ctx.node(node).is_none() {
                continue;
            }
            self.signals.stats.property_sets += 1;
            match self.ctx.set(node, prop, value.clone()) {
                Ok(()) => self.signal_set_hooks(node, prop),
                Err(e) => errors.push((node, e)),
            }
        }
        self.signals.sigs[s as usize].applied = true;
        errors
    }

    pub(crate) fn write_signal(&mut self, s: Sid, value: Value) {
        if self.signals.logging {
            self.signals.now = self.now();
        }
        self.signals.write(s, value);
    }

    /// The value of a signal (also of a computed one). None: no value.
    pub fn data(&self, path: &str) -> Option<&Value> {
        let s = self.signals.find(path)?;
        Some(self.signals.value(s)).filter(|v| **v != Value::Null)
    }

    /// A typed handle of the signal `path`. A signal with no value gets
    /// `initial`; one that has a value keeps it.
    pub fn signal<T: SignalValue + Default>(&mut self, path: &str, initial: T) -> Signal<T> {
        let s = self.signals.intern(path);
        if self.signals.sigs[s as usize].value == Value::Null && self.signals.sigs[s as usize].computed.is_none() && !path.starts_with("env.") {
            self.signals.write(s, initial.to_value());
        }
        Signal { id: s, generation: self.signals.sigs[s as usize].generation, kind: PhantomData }
    }

    /// Make `path` a computed signal: its value is the expression, which
    /// can read other signals (`"cart.price * cart.qty"`). It finds what it
    /// reads by itself. It is computed when it is read and stale, never
    /// else. Err: the expression does not parse.
    pub fn set_computed(&mut self, path: &str, expression: &str) -> Result<(), String> {
        if !valid_path(path) || path.starts_with("env.") || self.is_media_signal(path) {
            return Err(format!("'{path}' cannot be a computed signal: use dotted names like cart.total"));
        }
        let expr = self.signals.exprs.get(expression, Form::Value).map_err(|e| format!("computed signal '{path}': {{{expression}}}: {e}"))?;
        let s = self.signals.intern(path);
        let sigs: Box<[Sid]> = expr.names.iter().map(|n| self.signals.intern(n)).collect();
        // (a new expression for a computed signal: forget what the old one read)
        if let Some(old) = self.signals.sigs[s as usize].computed.take() {
            for &r in old.sigs.iter() {
                self.signals.remove_dep(r, Dep::Computed(s));
            }
        }
        for &r in sigs.iter() {
            self.signals.add_dep(r, Dep::Computed(s));
        }
        let sig = &mut self.signals.sigs[s as usize];
        sig.value = Value::Null;
        sig.computed = Some(Box::new(Computed { expr, sigs, cache: OnceCell::new(), running: Cell::new(false), runs: Cell::new(0), at: Cell::new(0.0) }));
        self.signals.touch(s);
        Ok(())
    }

    /// Every signal path that there is, sorted. For tools: code completion
    /// offers them inside `{...}`.
    pub fn data_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.signals.sigs.iter().filter(|s| !s.path.is_empty()).map(|s| s.path.to_string()).collect();
        rf_util::sort::sort(&mut out);
        out
    }

    /// The counters of the signal table.
    pub fn signal_stats(&self) -> SignalStats {
        SignalStats { signals: self.signals.ids.map.len(), bindings: self.binding_count(), evaluations: self.signals.evaluations.get(), ..self.signals.stats }
    }

    /// Number of live bindings (for tests and the inspector).
    pub fn binding_count(&self) -> usize {
        self.signals.bound.iter().filter(|(n, _)| self.ctx.node(**n).is_some()).map(|(_, b)| b.props.len() + b.binds.len()).sum()
    }

    // ---- bindings ----------------------------------------------------------------

    /// Bind `prop` of `node` to signals. `binding` is what markup writes
    /// between the braces of `attr={...}`: a path (`user.name`), an
    /// expression (`count * 2`), or `bind path` for a two-way binding (a
    /// change of the property by the user writes the signal). The value of
    /// now is applied at once; later changes at each flush.
    pub fn bind(&mut self, node: NodeId, prop: &str, binding: &str) -> Result<(), Error> {
        self.bind_scoped(node, prop, binding, None)
    }

    /// `bind` for markup: `host` is the component instance whose props
    /// and state the names can be.
    pub(crate) fn bind_scoped(&mut self, node: NodeId, prop: &str, binding: &str, host: Option<NodeId>) -> Result<(), Error> {
        let atom = self.ctx.intern(prop);
        let text = binding.trim();
        let (path, two_way) = match text.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)) {
            Some(p) => (p.trim(), true),
            None => (text, false),
        };
        if two_way && (!valid_path(path) || path.contains('-')) {
            return Err(Error::InvalidArgument("a two-way binding takes a path: {bind form.name}"));
        }
        // a prop of kind `bind` of a component: the instance reads and
        // writes the signal itself
        if self.is_bind_prop(node, prop) {
            if !two_way {
                return Err(Error::InvalidArgument("this prop of the component is of kind bind: give it a signal with {bind path}"));
            }
            let s = self.resolve_name(path, host).map_err(|_| Error::InvalidArgument("item.* only works inside <repeat>"))?;
            self.component_bind_arg(node, atom, s);
            return Ok(());
        }
        // `style={"width: " + w + "px"}`: CSS declarations; `--level={pct +
        // "%"}`: a custom property that the CSS reads with var()
        if prop == "style" || prop.starts_with("--") {
            let expr = match self.signals.exprs.get(text, Form::Value) {
                Ok(e) => e,
                Err(e) => {
                    self.signals.binding_error = Some(format!("{prop}={{{text}}}: {e}"));
                    return Err(Error::InvalidArgument("the binding is not an expression (Ui::take_binding_error says where it goes wrong)"));
                }
            };
            let target = if prop == "style" { Target::Style(node) } else { Target::Var(node, atom) };
            return self.bind_target(node, target, expr, host).map_err(|_| Error::InvalidArgument("item.* only works inside <repeat>"));
        }
        // check the property exists on this node
        if self.ctx.type_info(node).and_then(|t| t.property(atom)).is_none() && !self.ctx.is_free_attribute(atom) {
            // (reading the property makes the error that names it)
            return Err(self.ctx.get(node, atom).err().unwrap_or(Error::InvalidHandle { node }));
        }
        if two_way || (valid_path(path) && !path.contains('-') && !matches!(path, "true" | "false" | "null") && !path.ends_with(".length") && !path.as_bytes()[0].is_ascii_digit()) {
            let s = self.resolve_name(path, host).map_err(|_| Error::InvalidArgument("item.* only works inside <repeat>"))?;
            self.bind_plain(node, atom, s, two_way);
            return Ok(());
        }
        let expr = match self.signals.exprs.get(text, Form::Value) {
            Ok(e) => e,
            Err(e) => {
                self.signals.binding_error = Some(format!("{prop}={{{text}}}: {e}"));
                return Err(Error::InvalidArgument("the binding is not an expression (Ui::take_binding_error says where it goes wrong)"));
            }
        };
        self.bind_expr(node, atom, expr, host).map_err(|_| Error::InvalidArgument("item.* only works inside <repeat>"))
    }

    /// Why the last [`Ui::bind`] failed, when its text was an expression
    /// that does not parse: the text, the reason and the place.
    pub fn take_binding_error(&mut self) -> Option<String> {
        self.signals.binding_error.take()
    }

    /// Is `path` a list signal (`Ui::set_list`)?
    pub fn is_list(&self, path: &str) -> bool {
        self.signals.list(path).is_some()
    }

    /// The signal a name of markup stands for: `item.x` is the row being
    /// built, a prop or a state of the component `host` is that
    /// instance's, anything else is the path itself.
    pub(crate) fn resolve_name(&mut self, name: &str, host: Option<NodeId>) -> Result<Sid, ()> {
        if let Some(h) = host
            && let Some((s, _)) = self.component_local(h, name)
        {
            return Ok(s);
        }
        let path = self.data.scoped(name).ok_or(())?;
        let s = self.signals.intern(&path);
        if self.signals.sigs[s as usize].value == Value::Null && self.signals.sigs[s as usize].computed.is_none() && self.signals.sigs[s as usize].list.is_none() {
            self.signals.fresh.push(s);
        }
        Ok(s)
    }

    /// `attr={path}`: the property takes the value of the signal.
    pub(crate) fn bind_plain(&mut self, node: NodeId, prop: Atom, s: Sid, two_way: bool) {
        self.unbind(node, prop);
        self.signals.add_dep(s, Dep::Prop(node, prop));
        self.signals.bound.entry(node).or_default().props.push((prop, s, two_way));
        self.signals.two_way += two_way as usize;
        let v = self.signals.value(s).clone();
        if prop == atoms::TEXT {
            self.secret_text(node);
        }
        if v != Value::Null {
            self.apply_signal(node, prop, v, s);
        } else if two_way {
            // the signal starts as what the property shows
            if let Ok(v) = self.get(node, prop)
                && v != Value::Null
                && self.signals.sigs[s as usize].computed.is_none()
            {
                self.signals.write(s, v);
            }
        }
    }

    /// A text with bindings (`{n} questions`) whose value goes into the
    /// custom property `var` of `node` (the text of a shape inside an
    /// inline svg, html_elements.rs).
    pub(crate) fn bind_text_var(&mut self, node: NodeId, var: &str, text: &str) -> Result<(), String> {
        let expr = self.signals.exprs.get(text, Form::Text).map_err(|e| e.to_string())?;
        let atom = self.ctx.intern(var);
        self.bind_target(node, Target::Var(node, atom), expr, None).map_err(|_| "item.* only works inside <repeat each={...}>".to_string())
    }

    /// `attr={expression}`: the property takes the value of the expression.
    pub(crate) fn bind_expr(&mut self, node: NodeId, prop: Atom, expr: Arc<Expr>, host: Option<NodeId>) -> Result<(), ()> {
        self.bind_target(node, Target::Prop(node, prop), expr, host)
    }

    fn bind_target(&mut self, node: NodeId, target: Target, expr: Arc<Expr>, host: Option<NodeId>) -> Result<(), ()> {
        let mut sigs = Vec::with_capacity(expr.names.len());
        for n in expr.names.iter() {
            sigs.push(self.resolve_name(n, host)?);
        }
        match target {
            Target::Prop(_, prop) => self.unbind(node, prop),
            Target::Var(..) => self.unbind_where(node, |t| t == target),
            _ => self.unbind_where(node, |t| matches!(t, Target::Style(_))),
        }
        let i = self.signals.add_binding(Binding { expr, sigs: sigs.into(), target, dirty: false, warned: Cell::new(false), template: false, error: None, style: None });
        self.signals.bound.entry(node).or_default().binds.push(i);
        if target == Target::Prop(node, atoms::TEXT) {
            self.secret_text(node);
        }
        self.run_binding(i);
        Ok(())
    }

    /// Bind the text of `node` to a text with bindings: `Hello {user.name}`.
    pub(crate) fn bind_text(&mut self, node: NodeId, text: &str, host: Option<NodeId>) -> Result<(), String> {
        let expr = self.signals.exprs.get(text, Form::Text).map_err(|e| e.to_string())?;
        self.bind_expr(node, atoms::TEXT, expr, host).map_err(|_| "item.* only works inside <repeat each={...}>".to_string())?;
        // (tools show it as text with bindings, not as one expression)
        if let Some(&i) = self.signals.bound.get(&node).and_then(|b| b.binds.last())
            && let Some(b) = self.signals.bindings[i as usize].as_mut()
        {
            b.template = true;
        }
        Ok(())
    }

    /// Take the binding of `prop` of `node` away (the property keeps its value).
    pub fn unbind(&mut self, node: NodeId, prop: impl crate::IntoAtom) {
        let prop = self.ctx.atom_of(prop);
        let Some(b) = self.signals.bound.get_mut(&node) else { return };
        let mut gone = Vec::new();
        b.props.retain(|&(a, s, two)| {
            if a == prop {
                gone.push((s, two));
            }
            a != prop
        });
        for (s, two) in gone {
            self.signals.remove_dep(s, Dep::Prop(node, prop));
            self.signals.two_way -= two as usize;
        }
        self.unbind_where(node, |t| t == Target::Prop(node, prop));
    }

    /// Drop the expression bindings of `node` whose target `which` picks.
    fn unbind_where(&mut self, node: NodeId, which: impl Fn(Target) -> bool) {
        let Some(binds) = self.signals.bound.get(&node).map(|b| b.binds.clone()) else { return };
        for i in binds {
            if self.signals.bindings[i as usize].as_ref().is_some_and(|x| which(x.target)) {
                self.signals.drop_binding(i);
                if let Some(b) = self.signals.bound.get_mut(&node) {
                    b.binds.retain(|&x| x != i);
                }
            }
        }
    }

    /// The signal path that `prop` of `node` is bound to with a plain or a
    /// two-way binding, if any (for undo: a widget changes its own
    /// property, the signal still has the old value).
    pub fn binding_of(&self, node: NodeId, prop: Atom) -> Option<&str> {
        let b = self.signals.bound.get(&node)?;
        b.props.iter().find(|p| p.0 == prop).map(|p| &*self.signals.sigs[p.1 as usize].path)
    }

    /// The plain bindings whose signal path is below `scope`: (the rest of
    /// the path, node, property). For widgets that write edits back.
    pub fn bindings_under(&self, scope: &str) -> Vec<(String, NodeId, Atom)> {
        let mut out = Vec::new();
        for (&node, b) in &self.signals.bound {
            if self.ctx.node(node).is_none() {
                continue;
            }
            for &(prop, s, _) in &b.props {
                if let Some(rest) = self.signals.sigs[s as usize].path.strip_prefix(scope).and_then(|r| r.strip_prefix('.')) {
                    out.push((rest.to_string(), node, prop));
                }
            }
        }
        rf_util::sort::sort(&mut out);
        out
    }

    /// Take away the value of `scope` and of every path below it
    /// (`scope.x`, `scope.x.y`). The signals are freed at the next flush
    /// when nothing reads them. For widgets that made a scope of their own
    /// (the rows of a tree view) and go away: without this the paths stay
    /// for as long as the `Ui`. Computed signals stay.
    pub fn forget_data(&mut self, scope: &str) {
        let under = |p: &str| !p.is_empty() && p.strip_prefix(scope).is_some_and(|r| r.is_empty() || r.starts_with('.'));
        let found: Vec<Sid> = (0..self.signals.sigs.len() as Sid).filter(|&s| self.signals.sigs[s as usize].computed.is_none() && under(&self.signals.sigs[s as usize].path)).collect();
        for s in found {
            self.drop_sid(s);
        }
    }

    /// The plain bindings of the nodes in `nodes`: (node, property, path).
    pub(crate) fn data_bindings_of<V>(&self, nodes: &HashMap<NodeId, V>) -> Vec<(NodeId, Atom, String)> {
        let mut out = Vec::new();
        for (&node, b) in &self.signals.bound {
            if nodes.contains_key(&node) {
                out.extend(b.props.iter().map(|&(prop, s, two)| (node, prop, format!("{}{}", if two { "bind " } else { "" }, self.signals.sigs[s as usize].path))));
                for &i in &b.binds {
                    match &self.signals.bindings[i as usize] {
                        Some(Binding { expr, target: Target::Prop(_, prop), .. }) => out.push((node, *prop, expr.source.to_string())),
                        Some(Binding { expr, target: Target::Style(_), .. }) => out.push((node, self.ctx.intern("style"), expr.source.to_string())),
                        Some(Binding { expr, target: Target::Var(_, name), .. }) => out.push((node, *name, expr.source.to_string())),
                        _ => {}
                    }
                }
            }
        }
        out
    }

    /// Set a property from a signal. A value of another kind is tried as
    /// text (a number shown in a text). A value the property cannot take
    /// is a warning that names the signal.
    fn apply_signal(&mut self, node: NodeId, prop: Atom, value: Value, from: Sid) {
        self.signals.stats.property_sets += 1;
        let r = match self.ctx.set(node, prop, value.clone()) {
            Err(Error::TypeMismatch { .. }) if value.as_str().is_none() => self.ctx.set(node, prop, expr::text(&value)),
            r => r,
        };
        if let Err(e) = r {
            if self.ctx.node(node).is_none() {
                return;
            }
            let name = self.ctx.atom_name(prop).unwrap_or_default();
            let tag = self.ctx.type_info(node).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
            let what = match self.signals.sigs.get(from as usize) {
                Some(s) => format!("the signal '{}'", s.path),
                None => "a binding".to_string(),
            };
            let site = self.site_note(node);
            self.frame.warn(format!("{what} could not set '{name}' of <{tag}>: {e}{site}"));
            return;
        }
        self.signal_set_hooks(node, prop);
    }

    /// What follows a property that a signal set: a `<show>` builds or
    /// removes its children, a component instance shows a changed prop.
    pub(crate) fn signal_set_hooks(&mut self, node: NodeId, prop: Atom) {
        if prop == atoms::WHEN {
            self.sync_show(node);
        } else if prop == atoms::PASSWORD {
            self.secret_text(node);
        } else if self.html_preset() && self.html.as_ref().is_some_and(|h| h.type_attr == prop) {
            self.html_input_type_changed(node);
        }
        self.sync_component(node); // (one map lookup when there are components)
    }

    /// `node` is a password field: the signals its text reads become
    /// secret (see `Sig::secret`).
    pub(crate) fn secret_text(&mut self, node: NodeId) {
        if !crate::frame::is_password(&self.ctx, node) {
            return;
        }
        let Some(b) = self.signals.bound.get(&node) else { return };
        let mut sids: Vec<Sid> = b.props.iter().filter(|p| p.0 == atoms::TEXT).map(|p| p.1).collect();
        for &i in &b.binds {
            if let Some(Some(bind)) = self.signals.bindings.get(i as usize)
                && bind.target == Target::Prop(node, atoms::TEXT)
            {
                sids.extend(bind.sigs.iter());
            }
        }
        for s in sids {
            self.signals.sigs[s as usize].secret = true;
        }
    }


    /// Run the expression of binding `i` and put its value where it goes.
    fn run_binding(&mut self, i: u32) {
        let Some(b) = self.signals.bindings.get_mut(i as usize).and_then(Option::as_mut) else { return };
        b.dirty = false;
        let Some(b) = self.signals.bindings[i as usize].as_ref() else { return };
        let target = b.target;
        if let Target::Prop(node, _) | Target::Style(node) | Target::Var(node, _) = target
            && self.ctx.node(node).is_none()
        {
            self.signals.drop_binding(i);
            return;
        }
        self.signals.evaluations.set(self.signals.evaluations.get() + 1);
        let (v, bad) = b.expr.eval(&mut Reader { signals: &self.signals, sigs: &b.sigs });
        if bad && !b.warned.replace(true) {
            let w = format!("{{{}}}: a value has a type that an operator or a function cannot use; the result is null", b.expr.source);
            self.frame.warn(w);
        }
        // what went wrong this time, for tools (an error that is gone is forgotten)
        let mut error: Option<Box<str>> = bad.then(|| "a value has a type that an operator or a function cannot use; the result is null".into());
        match target {
            Target::Prop(node, prop) => {
                self.signals.stats.property_sets += 1;
                let r = match self.ctx.set(node, prop, v.clone()) {
                    Err(Error::TypeMismatch { .. }) if v.as_str().is_none() => self.ctx.set(node, prop, expr::text(&v)),
                    r => r,
                };
                match r {
                    Ok(()) => self.signal_set_hooks(node, prop),
                    Err(e) => {
                        let name = self.ctx.atom_name(prop).unwrap_or_default();
                        let tag = self.ctx.type_info(node).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
                        let src = self.signals.bindings[i as usize].as_ref().map(|b| b.expr.source.to_string()).unwrap_or_default();
                        error = Some(format!("could not set '{name}' of <{tag}>: {e}").into());
                        let site = self.site_note(node);
                        self.frame.warn(format!("{{{src}}} could not set '{name}' of <{tag}>: {e}{site}"));
                    }
                }
            }
            Target::Style(node) => {
                self.signals.stats.property_sets += 1;
                // (as in React: no value or a bool is no style; a text is CSS)
                let mut css = if matches!(v, Value::Null | Value::Bool(_)) { String::new() } else { expr::text(&v) };
                // (`"mask: " + sign` before `sign` has a value: as in React,
                // where it is `mask: undefined`, the declaration is left out)
                // (and a whole style with no value, joined to another:
                // `a + "; " + b` with no `b` ends in `; null`)
                if css.contains("null") {
                    css = rf_core::effects::split_top(&css, ';').into_iter().filter(|d| d.trim() != "null" && d.split_once(':').is_none_or(|(_, v)| v.trim() != "null")).collect::<Vec<_>>().join(";");
                }
                let old = self.signals.bindings.get_mut(i as usize).and_then(Option::as_mut).and_then(|b| b.style.replace(css.as_str().into()));
                if let Err(e) = self.replace_bound_style(node, old.as_deref(), &css) {
                    let src = self.signals.bindings[i as usize].as_ref().map(|b| b.expr.source.to_string()).unwrap_or_default();
                    error = Some(e.to_string().into());
                    self.frame.warn(format!("style={{{src}}}: {e}"));
                }
            }
            Target::Var(node, name) => {
                self.signals.stats.property_sets += 1;
                let name = self.ctx.atom_name(name).unwrap_or_default();
                // (no value or a bool: the property is taken away, and the sheets' value shows)
                let text = (!matches!(v, Value::Null | Value::Bool(_))).then(|| expr::text(&v));
                let _ = self.set_css_var(node, &name, text.as_deref());
            }
            Target::Watch(w) => self.watch_value(w, v),
        }
        if let Some(b) = self.signals.bindings.get_mut(i as usize).and_then(Option::as_mut)
            && b.error != error
        {
            b.error = error;
        }
    }

    // ---- the flush -----------------------------------------------------------------

    /// Bring every reader of the written signals up to date now.
    /// `Ui::update` does this; call it to read bound properties before the
    /// next update (tests do). True: there was work.
    pub fn flush_signals(&mut self) -> bool {
        if self.signals.flushing {
            return false;
        }
        self.forget_destroyed();
        self.sync_two_way();
        if !self.signals.pending() {
            return false; // (an idle frame ends here)
        }
        self.signals.flushing = true;
        self.signals.stats.flushes += 1;
        self.signals.now = self.now();
        let mut rounds = 0;
        while !self.signals.dirty.is_empty() {
            rounds += 1;
            if rounds > MAX_ROUNDS {
                let names: Vec<String> = self.signals.dirty.iter().take(4).map(|&s| self.signals.sigs[s as usize].path.to_string()).collect();
                self.frame.warn(format!("watches wrote signals again and again ({MAX_ROUNDS} rounds in one frame): {}. A watch must not keep state in step with other state; make that state a computed signal", names.join(", ")));
                break;
            }
            self.flush_round();
        }
        self.check_fresh();
        self.release_unused();
        for w in self.signals.warnings.take() {
            self.frame.warn(w);
        }
        self.signals.flushing = false;
        true
    }

    fn flush_round(&mut self) {
        rf_trace::zone!("ui.signals");
        self.signals.epoch = self.signals.epoch.wrapping_add(1).max(1);
        let epoch = self.signals.epoch;
        let mut work = std::mem::take(&mut self.signals.dirty);
        // (the first signal written, and how many more: for the cause of the work)
        let written: Option<(Sid, usize)> = work.first().map(|&s| (s, work.len() - 1));
        let mut props: Vec<(NodeId, Atom, Sid)> = Vec::new();
        let mut binds: Vec<u32> = Vec::new();
        let mut lists: Vec<Sid> = Vec::new();
        let mut watches: Vec<(u32, Sid)> = Vec::new();
        let mut prefix_hits: Vec<u32> = Vec::new();
        // 1. mark the readers of what was written, through computed signals
        while let Some(s) = work.pop() {
            let sig = &mut self.signals.sigs[s as usize];
            sig.dirty = false;
            sig.by_user = false;
            if sig.done == epoch {
                continue; // (it was on the list twice: written, and the list of a written row)
            }
            sig.done = epoch;
            let owner = sig.owner;
            let applied = std::mem::take(&mut sig.applied);
            if sig.list.as_ref().is_some_and(|l| !matches!(l.pending, Pending::None)) {
                lists.push(s);
            }
            for k in 0..sig.deps.len() {
                match self.signals.sigs[s as usize].deps[k] {
                    Dep::Prop(..) if applied => {}
                    Dep::Prop(n, a) => props.push((n, a, s)),
                    Dep::Bind(b) => {
                        if let Some(Some(x)) = self.signals.bindings.get_mut(b as usize)
                            && !x.dirty
                        {
                            x.dirty = true;
                            binds.push(b);
                        }
                    }
                    // (it became stale at the write, and is on the list itself)
                    Dep::Computed(_) => {}
                    Dep::Watch(w) => watches.push((w, s)),
                }
            }
            // a field of a row: what reads the rows of its list follows
            if owner != NO_SIG
                && let Some(o) = self.signals.sigs.get_mut(owner as usize)
                && o.mark != epoch
                && o.done != epoch
                && o.list.is_some()
            {
                o.mark = epoch;
                work.push(owner);
            }
            if self.signals.prefix_watches > 0 {
                let path = &self.signals.sigs[s as usize].path;
                for w in self.signals.watches.iter().flatten() {
                    // (one call per round for a prefix watch, with the first changed signal)
                    if let Watch::Prefix(p) = &w.what
                        && path.strip_prefix(p.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('.'))
                        && !prefix_hits.contains(&w.id)
                    {
                        prefix_hits.push(w.id);
                        watches.push((w.id, s));
                    }
                }
            }
        }
        // 2. lists: the repeats build, remove and move rows (each one a
        // cause of the frame's work: causes.rs)
        for s in lists {
            let path = self.signals.sigs[s as usize].path.to_string();
            let Some(list) = self.signals.sigs[s as usize].list.as_mut() else { continue };
            let pending = std::mem::replace(&mut list.pending, Pending::None);
            let t = rf_util::time::Instant::now();
            let (count, inserted) = (self.ctx.tree().len(), self.ctx.tree().inserted());
            // (a zone for the profiler, named by the markup: a name per template, not per row)
            let markup = self.repeat_markup(&path);
            let traced = rf_trace::enabled();
            if traced {
                rf_trace::begin(rf_trace::intern(&format!("list {markup}")));
            }
            let mut cause = match &pending {
                Pending::Changes(changes) => {
                    let mut c = crate::causes::UpdateCause::new(crate::CauseKind::ListChange, &path);
                    c.index = usize::MAX;
                    for change in changes {
                        match change {
                            crate::data::ListChange::Splice { index, removed, added, .. } => (c.index, c.added, c.removed) = (c.index.min(*index), c.added + added.len(), c.removed + removed),
                            crate::data::ListChange::Move { from, to, .. } => (c.index, c.moved) = (c.index.min(*from).min(*to), c.moved + 1),
                        }
                    }
                    c
                }
                _ => crate::causes::UpdateCause::new(crate::CauseKind::ListSet, &path),
            };
            match pending {
                Pending::Changes(changes) => self.follow_list_changes(&path, &changes),
                _ => self.sync_repeats(&path),
            }
            if traced {
                rf_trace::end();
            }
            let tree = self.ctx.tree();
            cause.nodes_made = (tree.inserted() - inserted) as usize;
            cause.nodes_gone = (count + cause.nodes_made).saturating_sub(tree.len());
            cause.index = cause.index.min(self.signals.sigs[s as usize].list.as_ref().map_or(0, |l| l.keys.len()));
            cause.markup = if markup.is_empty() { self.repeat_markup(&path) } else { markup };
            cause.micros = t.elapsed().as_micros() as u64;
            // (a list set with nothing to follow: no repeat shows it, or its rows are the ones it has)
            if cause.kind != crate::CauseKind::ListSet || cause.nodes_made + cause.nodes_gone > 0 {
                self.add_cause(cause);
            }
        }
        // 3. expressions, each once; then plain properties
        let t = rf_util::time::Instant::now();
        let mut set_again = 0usize;
        for b in binds {
            // (a node that leaves with its exit motion keeps what it shows:
            // the row it shows may be gone, exit.rs)
            let leaving = |ui: &Ui, b: u32| match ui.signals.bindings.get(b as usize).and_then(|x| x.as_ref()).map(|x| &x.target) {
                Some(Target::Prop(n, _) | Target::Style(n) | Target::Var(n, _)) => ui.leaving(*n),
                _ => false,
            };
            if self.signals.bindings.get(b as usize).is_some_and(|x| x.as_ref().is_some_and(|x| x.dirty)) && !(self.exits_pending() && leaving(self, b)) {
                self.run_binding(b);
                set_again += 1;
            }
        }
        for (node, prop, s) in props {
            if self.ctx.node(node).is_none() {
                self.note_dead(s);
                continue;
            }
            if self.exits_pending() && self.leaving(node) {
                continue;
            }
            let v = self.signals.value(s).clone();
            self.apply_signal(node, prop, v, s);
            set_again += 1;
        }
        if set_again > 0 && let Some((first, more)) = written {
            let mut c = crate::causes::UpdateCause::new(crate::CauseKind::Signals, self.signals.sigs[first as usize].path.as_ref());
            (c.more, c.bindings, c.micros) = (more, set_again, t.elapsed().as_micros() as u64);
            self.add_cause(c);
        }
        // 4. watches: code for work outside the UI
        watches.dedup();
        for (w, s) in watches {
            let (path, list) = (self.signals.sigs[s as usize].path.to_string(), self.signals.sigs[s as usize].list.is_some());
            let value = self.signals.value(s).clone();
            // (a computed signal can come out the same as before)
            if self.signals.sigs[s as usize].computed.is_some() {
                let Some(e) = self.signals.watches.iter_mut().flatten().find(|e| e.id == w) else { continue };
                if e.last == value {
                    continue;
                }
                e.last = value.clone();
            }
            self.call_watch(w, path, value, list);
        }
    }

    /// One more dependent of `s` is of a destroyed node: when they are
    /// many, drop them all in one pass.
    fn note_dead(&mut self, s: Sid) {
        let Some(sig) = self.signals.sigs.get_mut(s as usize) else { return };
        sig.dead += 1;
        if (sig.dead as usize) * 2 > sig.deps.len() {
            let ctx = &self.ctx;
            sig.deps.retain(|d| match d {
                Dep::Prop(n, _) => ctx.node(*n).is_some(),
                _ => true,
            });
            sig.dead = 0;
        }
    }

    /// Forget the bindings of nodes that were destroyed, and the signals
    /// of removed rows that nothing reads any more.
    fn forget_destroyed(&mut self) {
        if !self.signals.bound.is_empty() {
            let tree = self.ctx.tree();
            let gone: Vec<NodeId> = tree.detached().iter().copied().filter(|n| !tree.contains(*n) && self.signals.bound.contains_key(n)).collect();
            for n in gone {
                let Some(b) = self.signals.bound.remove(&n) else { continue };
                for (_, s, two) in b.props {
                    self.signals.two_way -= two as usize;
                    self.note_dead(s);
                }
                for i in b.binds {
                    // (the slot can hold a newer binding of another node)
                    if self.signals.bindings.get(i as usize).is_some_and(|x| x.as_ref().is_some_and(|x| matches!(x.target, Target::Prop(node, _) | Target::Style(node) | Target::Var(node, _) if node == n))) {
                        self.signals.drop_binding(i);
                    }
                }
            }
        }
    }

    /// Free the signals of removed rows and of instances that went away,
    /// when nothing reads them any more.
    fn release_unused(&mut self) {
        if self.signals.unused.is_empty() {
            return;
        }
        self.forget_destroyed(); // the readers that this flush destroyed
        let mut unused = std::mem::take(&mut self.signals.unused);
        rf_util::sort::sort(&mut unused);
        unused.dedup();
        for s in unused {
            let ctx = &self.ctx;
            self.signals.sigs[s as usize].deps.retain(|d| match d {
                Dep::Prop(n, _) => ctx.node(*n).is_some(),
                _ => true,
            });
            self.signals.release(s);
        }
        self.signals.compact();
    }

    /// A signal of a removed row: free it at the next flush, if nothing
    /// reads it then.
    pub(crate) fn drop_signal(&mut self, path: &str) {
        let Some(s) = self.signals.find(path) else { return };
        self.signals.write(s, Value::Null);
        self.signals.unused.push(s);
    }

    /// A signal of an instance that went away: free it at the next flush.
    pub(crate) fn drop_sid(&mut self, s: Sid) {
        self.signals.write(s, Value::Null);
        self.signals.unused.push(s);
    }

    /// Run a handler of markup: `{open = !open}@scope` is the action name
    /// that `on-click={open = !open}` gives its node. The expression is
    /// run with the names of the row (`scope`) and of the component
    /// instance the node is in, and its value is written to the signal.
    pub(crate) fn run_handler(&mut self, node: NodeId, name: &str) {
        self.run_handler_with(node, name, None);
    }

    /// [`Ui::run_handler`] with the event object of the web: the paths
    /// `event.*` of the expression read the fields of `event` (an
    /// animation event: `event.animationName`, `event.elapsedTime`).
    pub(crate) fn run_handler_with(&mut self, node: NodeId, name: &str, event: Option<&HandlerEvent>) {
        let Some((source, scope)) = name[1..].rsplit_once("}@") else { return };
        let expr = match self.signals.exprs.get(source, Form::Handler) {
            Ok(e) => e,
            Err(e) => return self.frame.warn(format!("handler {{{source}}}: {e}")),
        };
        let target = expr.assign.clone().unwrap_or_default();
        let locale_write = crate::locales::is_locale_signal(&target);
        // a document that is not trusted writes and reads only what its policy lists
        if let Some(why) = self.document_handler(node, &expr, event.is_some()) {
            return self.frame.warn(format!("handler {{{source}}}: {why}"));
        }
        let host = self.component_host(node);
        let outer = match scope {
            "" => self.data.scope_take(),
            s => self.data.scope_replace(s),
        };
        // (the names `event.*` read the event, not a signal)
        let fields: Vec<Option<Value>> = expr.names.iter().map(|n| event.and_then(|e| e.field(n))).collect();
        let sigs: Result<Vec<Sid>, ()> = expr.names.iter().zip(&fields).map(|(n, f)| if f.is_some() { Ok(0) } else { self.resolve_name(n, host) }).collect();
        let local = host.and_then(|h| self.component_local(h, &target));
        let to = match local {
            _ if locale_write => Ok(0),
            Some((_, false)) => Err(format!("'{target}' is a prop of the component; only its state and its bind props can be written")),
            Some((s, true)) => Ok(s),
            None => match self.data.scoped(&target) {
                Some(path) => self.writable(&path),
                None => Err("item.* only works inside <repeat>".to_string()),
            },
        };
        self.data.scope_set(outer);
        let (Ok(sigs), Ok(to)) = (sigs, to.as_ref()) else {
            let why = to.err().unwrap_or_else(|| "item.* only works inside <repeat>".to_string());
            return self.frame.warn(format!("handler {{{source}}}: {why}"));
        };
        self.signals.evaluations.set(self.signals.evaluations.get() + 1);
        let reader = Reader { signals: &self.signals, sigs: &sigs };
        let (v, bad) = match event {
            Some(_) => expr.eval(&mut EventReader { inner: reader, fields: &fields }),
            None => expr.eval(&mut { reader }),
        };
        if bad {
            return self.frame.warn(format!("handler {{{source}}}: a value has a type that an operator or a function cannot use; nothing is written"));
        }
        if locale_write {
            // `env.language = "de"`: the app's choice, as Ui::set_locale
            if let Err(why) = self.write_env_locale(&target, &v) {
                self.frame.warn(format!("handler {{{source}}}: {why}"));
            }
            return;
        }
        if self.signals.logging {
            // (the change log names the handler and its node)
            let source = tools::WriteSource::Handler { node, expression: source.to_string() };
            self.write_as(source, |ui| {
                ui.signals.write(*to, v);
            });
            return;
        }
        self.signals.write(*to, v);
    }

    /// Take the handlers of markup (`on-click={open = !open}`) out of
    /// `actions` and run them. They write a signal; no action goes to the app.
    pub(crate) fn run_signal_handlers(&mut self, actions: &mut Vec<crate::Action>) {
        if !actions.iter().any(|a| a.name.starts_with('{')) {
            return;
        }
        let mut run = Vec::new();
        actions.retain(|a| {
            if a.name.starts_with('{') {
                run.push((a.node, a.name.to_string()));
            }
            !a.name.starts_with('{')
        });
        for (node, name) in run {
            self.run_handler(node, &name);
        }
    }

    /// Two-way bindings: a property that the user changed writes its
    /// signal. A signal that code wrote in the same frame wins.
    pub(crate) fn sync_two_way(&mut self) {
        if self.signals.two_way == 0 {
            return;
        }
        let mut writes = Vec::new();
        for &n in self.ctx.tree().changed() {
            let Some(b) = self.signals.bound.get(&n) else { continue };
            for &(prop, s, two) in &b.props {
                let sig = &self.signals.sigs[s as usize];
                if !two || (sig.dirty && !sig.by_user) {
                    continue;
                }
                // (a signal that holds text keeps text: a number or a
                // color from a widget is written the web's way, `#3366cc`)
                let Ok(v) = self.get(n, prop) else { continue };
                let v = match (&v, self.signals.value(s)) {
                    (Value::Null, _) => continue,
                    (Value::Int(_) | Value::Float(_) | Value::Color(_), Value::String(_)) => Value::from(crate::expr::text(&v)),
                    _ => v,
                };
                if !same_value(&v, self.signals.value(s)) {
                    writes.push((s, v, n, prop));
                }
            }
        }
        for (s, v, node, prop) in writes {
            if self.signals.logging {
                // (the change log names the node and the property the user changed)
                let source = tools::WriteSource::TwoWay { node, property: self.ctx.atom_name(prop).unwrap_or_default().to_string() };
                self.write_as(source, |ui| {
                    ui.signals.write(s, v);
                });
            } else {
                self.signals.write(s, v);
            }
            let sig = &mut self.signals.sigs[s as usize];
            sig.by_user = sig.dirty;
        }
    }

    /// Signals that readers made and that have no value: when a signal
    /// with a value has nearly the same name, say so (a typing mistake).
    fn check_fresh(&mut self) {
        if self.signals.fresh.is_empty() {
            return;
        }
        let fresh = std::mem::take(&mut self.signals.fresh);
        // (a signal that only a row built to check a template read: it goes)
        self.signals.unused.extend(fresh.iter().copied().filter(|&s| self.signals.sigs.get(s as usize).is_some_and(|x| x.value == Value::Null)));
        for &s in fresh.iter().take(16) {
            let Some(sig) = self.signals.sigs.get(s as usize) else { continue };
            if sig.value != Value::Null || sig.computed.is_some() || sig.list.is_some() || sig.deps.is_empty() || sig.path.starts_with('#') || sig.path.starts_with("env.") {
                continue;
            }
            // a typing mistake in the last name (`user.nmae`) or in the first (`usr.name`)
            let (head, leaf) = sig.path.rsplit_once('.').unwrap_or(("", &sig.path));
            let (first, tail) = sig.path.split_once('.').unwrap_or((&sig.path, ""));
            let have = || self.signals.sigs.iter().take(4096).filter(|o| o.value != Value::Null || o.computed.is_some() || o.list.is_some()).map(|o| &*o.path);
            let leaves = have().filter_map(|p| p.rsplit_once('.').or(Some(("", p))).filter(|(h, _)| *h == head).map(|(_, l)| l));
            let firsts = have().filter_map(|p| p.split_once('.').or(Some((p, ""))).filter(|(_, t)| *t == tail).map(|(f, _)| f));
            let near = match rf_util::suggest::nearest(leaf, leaves) {
                Some(l) if head.is_empty() => Some(l.to_string()),
                Some(l) => Some(format!("{head}.{l}")),
                None => rf_util::suggest::nearest(first, firsts).map(|f| if tail.is_empty() { f.to_string() } else { format!("{f}.{tail}") }),
            };
            if let Some(near) = near {
                let w = format!("a binding reads the signal '{}', which has no value; did you mean '{near}'?", sig.path);
                self.frame.warn(w);
            }
        }
        for name in fresh.iter().filter_map(|&s| self.signals.sigs.get(s as usize)).filter(|s| s.path.starts_with("env.") && !ENV_SIGNALS.iter().any(|e| e.0 == &*s.path)).map(|s| s.path.to_string()).collect::<Vec<_>>() {
            let all: Vec<&str> = ENV_SIGNALS.iter().map(|e| e.0).collect();
            self.frame.warn(format!("there is no signal '{name}'{}; the env signals are: {}", rf_util::suggest::hint(&name, all.iter().copied()), all.join(", ")));
        }
    }

    /// Write the `env.*` signals when something reads them.
    pub(crate) fn sync_env(&mut self, width: f32, height: f32) {
        if !self.signals.env {
            return;
        }
        let dark = self.preferred_color_scheme() == crate::ColorScheme::Dark;
        let values = [
            ("env.dark", Value::Bool(dark)),
            ("env.reduced_motion", Value::Bool(self.reduced_motion())),
            ("env.locale", Value::from(self.format_locale())),
            ("env.language", Value::from(self.language().unwrap_or(""))),
            ("env.width", Value::Float(width as f64)),
            ("env.height", Value::Float(height as f64)),
            ("env.visible", Value::Bool(self.page.visible)),
            ("env.focused", Value::Bool(self.page.focused)),
            ("env.online", Value::Bool(self.page.online)),
        ];
        self.write_engine_signals(values);
    }

    /// Write signals that renderfi keeps (`env.*`, the media signals):
    /// only the ones whose value is another one.
    pub(crate) fn write_engine_signals<P: AsRef<str>>(&mut self, values: impl IntoIterator<Item = (P, Value)>) {
        let before = self.signals.logging.then(|| std::mem::replace(&mut self.signals.source, tools::WriteSource::Renderfi));
        if self.signals.logging {
            self.signals.now = self.now();
        }
        for (path, v) in values {
            let s = self.signals.intern(path.as_ref());
            if self.signals.sigs[s as usize].value != v {
                self.signals.write(s, v);
            }
        }
        if let Some(b) = before {
            self.signals.source = b;
        }
    }

    /// Apply the writes that other threads sent. Called by `update`.
    pub(crate) fn apply_sent_signals(&mut self) {
        let batches = std::mem::take(&mut *self.signals.shared.queue.lock().unwrap());
        if batches.is_empty() {
            return;
        }
        if self.signals.logging {
            self.signals.now = self.now();
        }
        let before = self.signals.logging.then(|| std::mem::replace(&mut self.signals.source, tools::WriteSource::Thread));
        for op in batches.into_iter().flatten() {
            self.apply_signal_op(op);
        }
        if let Some(b) = before {
            self.signals.source = b;
        }
    }

    /// Apply writes as one step: every write is checked first (the path
    /// is a signal path and can be written, an expression parses), and
    /// only then are they applied, in order. Err: the first problem, and
    /// nothing was written.
    pub fn write_signals(&mut self, ops: Vec<SignalOp>) -> Result<(), String> {
        for op in &ops {
            let path = match op {
                SignalOp::Set(p, _) | SignalOp::SetList(p, _) | SignalOp::Computed(p, _) => p,
                SignalOp::SpliceList { path, .. } | SignalOp::MoveRow { path, .. } | SignalOp::PatchRow { path, .. } => path,
            };
            match op {
                SignalOp::Computed(_, e) => {
                    if !valid_path(path) || path.starts_with("env.") || self.is_media_signal(path) {
                        return Err(format!("'{path}' cannot be a computed signal: use dotted names like cart.total"));
                    }
                    self.signals.exprs.get(e, Form::Value).map_err(|err| format!("computed signal '{path}': {{{e}}}: {err}"))?;
                }
                SignalOp::Set(p, _) if crate::locales::is_locale_signal(p) => {}
                _ => {
                    self.writable(path)?;
                }
            }
        }
        for op in ops {
            if let SignalOp::Set(p, v) = &op
                && crate::locales::is_locale_signal(p)
            {
                self.write_env_locale(p, v)?;
                continue;
            }
            self.apply_signal_op(op);
        }
        Ok(())
    }

    /// Apply one write.
    pub fn apply_signal_op(&mut self, op: SignalOp) {
        match op {
            SignalOp::Set(p, v) => self.set_data(&p, v),
            SignalOp::SetList(p, rows) => self.set_list(&p, rows),
            SignalOp::SpliceList { path, index, remove, rows } => self.splice_list(&path, index, remove, rows),
            SignalOp::MoveRow { path, from, to } => self.move_list_row(&path, from, to),
            SignalOp::PatchRow { path, key, fields } => self.patch_row(&path, &key, fields),
            SignalOp::Computed(path, e) => {
                if let Err(why) = self.set_computed(&path, &e) {
                    self.frame.warn(why);
                }
            }
        }
    }

    /// A sender for writes from other threads (see [`SignalSender`]).
    pub fn signal_sender(&self) -> SignalSender {
        SignalSender { shared: self.signals.shared.clone() }
    }

    /// The function a [`SignalSender`] calls after a write, on its thread:
    /// it wakes the app's loop, so the write shows without waiting for
    /// input. An app loop of renderfi sets it.
    pub fn set_signal_waker(&mut self, waker: impl Fn() + Send + Sync + 'static) {
        *self.signals.shared.waker.lock().unwrap() = Some(Arc::new(waker));
    }

    /// True when writes of signals wait for the next `update`: the app's
    /// loop must run a frame.
    pub fn signals_pending(&self) -> bool {
        self.signals.pending() || !self.signals.queue_is_empty()
    }

    // ---- watches -------------------------------------------------------------------

    /// Run code when a signal changes, for work outside the UI: save a
    /// file, send a request. The callback runs in the flush, once per
    /// frame at most for one signal, after the UI has followed the change.
    ///
    /// A watch is not the way to keep state in step with other state:
    /// make that state a computed signal ([`Ui::set_computed`]) or an
    /// expression in markup.
    pub fn watch(&mut self, what: Watch, callback: impl FnMut(&mut Ui, &SignalChange) + Send + 'static) -> Result<WatchId, String> {
        self.add_watch(what, Some(Box::new(callback)))
    }

    /// A watch with no callback: its changes wait for
    /// [`Ui::next_signal_change`]. For hosts that poll (the C API).
    pub fn watch_queued(&mut self, what: Watch) -> Result<WatchId, String> {
        self.add_watch(what, None)
    }

    fn add_watch(&mut self, what: Watch, callback: Option<WatchFn>) -> Result<WatchId, String> {
        self.signals.watch_ids += 1;
        let id = self.signals.watch_ids;
        let slot = self.signals.watches.iter().position(Option::is_none).unwrap_or(self.signals.watches.len());
        let mut entry = WatchEntry { id, what: what.clone(), callback, sig: NO_SIG, binding: u32::MAX, last: Value::Null, owner: self.signals.owner };
        match &what {
            Watch::Path(p) => {
                if !valid_path(p) {
                    return Err(format!("'{p}' is not a path of a signal"));
                }
                let s = self.signals.intern(p);
                self.signals.add_dep(s, Dep::Watch(id));
                entry.sig = s;
            }
            Watch::Prefix(p) => {
                if !valid_path(p) {
                    return Err(format!("'{p}' is not a path of a signal"));
                }
                self.signals.prefix_watches += 1;
                if p == "env" || p.starts_with("env.") {
                    self.signals.env = true;
                }
            }
            Watch::Expr(e) => {
                let expr = self.signals.exprs.get(e, Form::Value).map_err(|err| format!("watch {{{e}}}: {err}"))?;
                let sigs: Box<[Sid]> = expr.names.iter().map(|n| self.signals.intern(n)).collect();
                let (last, _) = expr.eval(&mut Reader { signals: &self.signals, sigs: &sigs });
                entry.last = last;
                entry.binding = self.signals.add_binding(Binding { expr, sigs, target: Target::Watch(id), dirty: false, warned: Cell::new(false), template: false, error: None, style: None });
            }
        }
        if slot == self.signals.watches.len() {
            self.signals.watches.push(Some(entry));
        } else {
            self.signals.watches[slot] = Some(entry);
        }
        Ok(WatchId(id as u64))
    }

    /// End a watch. False: there is no such watch.
    pub fn unwatch(&mut self, watch: WatchId) -> bool {
        let Some(slot) = self.signals.watches.iter().position(|w| w.as_ref().is_some_and(|w| w.id as u64 == watch.0)) else { return false };
        let Some(w) = self.signals.watches[slot].take() else { return false };
        match w.what {
            Watch::Path(_) => self.signals.remove_dep(w.sig, Dep::Watch(w.id)),
            Watch::Prefix(_) => self.signals.prefix_watches -= 1,
            Watch::Expr(_) => self.signals.drop_binding(w.binding),
        }
        self.signals.changes.retain(|c| c.watch != watch);
        true
    }

    /// New watches belong to `owner` from now on (0: to nobody). A host
    /// that loads plugins sets it around a plugin's code.
    pub fn set_watch_owner(&mut self, owner: u64) {
        self.signals.owner = owner;
    }

    /// End every watch of `owner`.
    pub fn unwatch_owner(&mut self, owner: u64) {
        let ids: Vec<u64> = self.signals.watches.iter().flatten().filter(|w| w.owner == owner).map(|w| w.id as u64).collect();
        for id in ids {
            self.unwatch(WatchId(id));
        }
    }

    /// The oldest change of the watches that have no callback.
    pub fn next_signal_change(&mut self) -> Option<SignalChange> {
        self.signals.changes.pop_front()
    }

    /// An expression watch has a new value: tell it when it differs.
    fn watch_value(&mut self, id: u32, value: Value) {
        let Some(w) = self.signals.watches.iter_mut().flatten().find(|w| w.id == id) else { return };
        if w.last == value {
            return;
        }
        w.last = value.clone();
        let path = match &w.what {
            Watch::Expr(e) => e.clone(),
            _ => String::new(),
        };
        self.call_watch(id, path, value, false);
    }

    fn call_watch(&mut self, id: u32, path: String, value: Value, list: bool) {
        let Some(slot) = self.signals.watches.iter().position(|w| w.as_ref().is_some_and(|w| w.id == id)) else { return };
        let change = SignalChange { watch: WatchId(id as u64), path, value, list };
        self.signals.stats.watch_calls += 1;
        let Some(mut f) = self.signals.watches[slot].as_mut().and_then(|w| w.callback.take()) else {
            if self.signals.changes.len() >= 4096 {
                self.signals.changes.pop_front(); // (nobody reads them: keep the newest)
            }
            self.signals.changes.push_back(change);
            return;
        };
        f(self, &change);
        // (the callback may have ended the watch)
        if let Some(Some(w)) = self.signals.watches.get_mut(slot)
            && w.id == id
        {
            w.callback = Some(f);
        }
    }

    // ---- for tools -------------------------------------------------------------------

    /// Every signal with its value and its readers, as [`SignalInfo`].
    /// For the inspector and other tools.
    pub fn signal_infos(&self) -> Vec<SignalInfo> {
        let mut out = Vec::new();
        for (path, &s) in self.signals.ids.map.values().map(|s| (&self.signals.sigs[*s as usize].path, s)) {
            let sig = &self.signals.sigs[s as usize];
            let kind = match (&sig.computed, &sig.list) {
                (Some(c), _) => SignalKind::Computed(c.expr.source.to_string()),
                (_, Some(l)) => SignalKind::List(l.keys.len()),
                _ => SignalKind::Value,
            };
            let stale = sig.computed.as_ref().is_some_and(|c| c.cache.get().is_none());
            let value = match &sig.computed {
                Some(c) => c.cache.get().cloned().unwrap_or_default(),
                None => sig.value.clone(),
            };
            let value = if sig.secret { masked(&value) } else { value };
            let readers = sig.deps.iter().filter_map(|d| self.reader_info(*d)).collect();
            let (reads, runs, computed_at) = match &sig.computed {
                Some(c) => (c.sigs.iter().map(|&r| self.signals.sigs[r as usize].path.to_string()).collect(), c.runs.get(), (c.runs.get() > 0).then(|| c.at.get())),
                None => (Vec::new(), 0, None),
            };
            out.push(SignalInfo { path: path.to_string(), kind, value, stale, readers, reads, runs, computed_at });
        }
        rf_util::sort::sort_by(&mut out, |a, b| a.path.cmp(&b.path));
        out
    }

    fn reader_info(&self, d: Dep) -> Option<SignalReader> {
        Some(match d {
            Dep::Prop(node, prop) => {
                self.ctx.node(node)?;
                SignalReader::Property { node, property: self.ctx.atom_name(prop)?.to_string(), expression: None }
            }
            Dep::Bind(i) => {
                let b = self.signals.bindings.get(i as usize)?.as_ref()?;
                match b.target {
                    Target::Prop(node, prop) => {
                        self.ctx.node(node)?;
                        SignalReader::Property { node, property: self.ctx.atom_name(prop)?.to_string(), expression: Some(b.expr.source.to_string()) }
                    }
                    Target::Style(node) => {
                        self.ctx.node(node)?;
                        SignalReader::Property { node, property: "style".into(), expression: Some(b.expr.source.to_string()) }
                    }
                    Target::Var(node, name) => {
                        self.ctx.node(node)?;
                        SignalReader::Property { node, property: self.ctx.atom_name(name)?.to_string(), expression: Some(b.expr.source.to_string()) }
                    }
                    Target::Watch(_) => SignalReader::Watch(b.expr.source.to_string()),
                }
            }
            Dep::Computed(c) => SignalReader::Computed(self.signals.sigs.get(c as usize)?.path.to_string()),
            Dep::Watch(_) => SignalReader::Watch(String::new()),
        })
    }

    /// Text dump of the signals: one line per signal with its value, and
    /// under it who reads it. For tests, and for agents that ask why
    /// something did or did not update.
    ///
    /// ```text
    /// signals: 3
    /// cart.qty = 2
    ///   <- computed cart.total
    /// cart.total = 20 computed {cart.price * cart.qty}
    ///   <- text of <text #total> {"Total: " + cart.total}
    /// ```
    ///
    /// The rows of a list are one line (`todos: list of 3 rows`); their
    /// fields are listed when something outside a repeat reads them.
    pub fn dump_signals(&self) -> String {
        use std::fmt::Write;
        let infos = self.signal_infos();
        let mut out = format!("signals: {}\n", infos.len());
        let lists: Vec<String> = infos.iter().filter(|i| matches!(i.kind, SignalKind::List(_))).map(|i| format!("{}.", i.path)).collect();
        let mut hidden = 0;
        for i in &infos {
            // the fields of rows: thousands of lines that say little
            if lists.iter().any(|l| i.path.starts_with(l.as_str())) {
                hidden += 1;
                continue;
            }
            let value = match (&i.kind, &i.value) {
                (SignalKind::List(n), _) => format!(": list of {n} rows"),
                (_, Value::Null) if i.stale => " (stale: computed when it is read)".to_string(),
                (_, Value::Null) => " (no value)".to_string(),
                (_, Value::String(s)) => format!(" = {s:?}"),
                (_, v) => format!(" = {}", expr::text(v)),
            };
            let kind = match &i.kind {
                SignalKind::Computed(e) => format!(" computed {{{e}}}"),
                _ => String::new(),
            };
            let _ = writeln!(out, "{}{value}{kind}", i.path);
            for r in &i.readers {
                let _ = writeln!(out, "  <- {}", self.reader_text(r));
            }
            if i.readers.is_empty() && !matches!(i.kind, SignalKind::List(_)) {
                let _ = writeln!(out, "  (no readers)");
            }
        }
        if hidden > 0 {
            let _ = writeln!(out, "({hidden} fields of rows are not listed)");
        }
        out
    }

    fn reader_text(&self, r: &SignalReader) -> String {
        match r {
            SignalReader::Property { node, property, expression } => {
                let tag = self.ctx.type_info(*node).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
                let id = self.ctx.get_set(*node, atoms::ID).and_then(Value::as_str).map(|i| format!(" #{i}")).unwrap_or_default();
                let e = expression.as_ref().map(|e| format!(" {{{e}}}")).unwrap_or_default();
                format!("{property} of <{tag}{id}>{e}")
            }
            SignalReader::Computed(p) => format!("computed {p}"),
            SignalReader::Watch(e) if e.is_empty() => "a watch".to_string(),
            SignalReader::Watch(e) => format!("a watch on {{{e}}}"),
        }
    }
}

/// Are the two values the same for a two-way binding (`3` and `3.0` are)?
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => *x as f64 == *y,
        _ => a == b,
    }
}

/// What a signal is ([`Ui::signal_infos`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SignalKind {
    Value,
    /// A list, with its number of rows.
    List(usize),
    /// Computed from this expression.
    Computed(String),
}

/// One reader of a signal.
#[derive(Clone, Debug, PartialEq)]
pub enum SignalReader {
    /// A property of a node, through an expression or directly.
    Property { node: NodeId, property: String, expression: Option<String> },
    /// A computed signal.
    Computed(String),
    /// A watch (on the expression, or on the path when the text is empty).
    Watch(String),
}

/// A signal as tools see it.
#[derive(Clone, Debug, PartialEq)]
pub struct SignalInfo {
    pub path: String,
    pub kind: SignalKind,
    pub value: Value,
    /// A computed signal that was not read since its inputs changed.
    pub stale: bool,
    pub readers: Vec<SignalReader>,
    /// What a computed signal reads (empty for others).
    pub reads: Vec<String>,
    /// How often a computed signal was computed, and the UI time
    /// (`Ui::now`, at the flush before) of the last time.
    pub runs: u32,
    pub computed_at: Option<f64>,
}

#[path = "signal_tools.rs"]
mod tools;
pub use tools::{BindingInfo, BindingKind, SignalLogState, SignalWrite, WriteSource};

#[cfg(test)]
#[path = "signal_tests.rs"]
mod tests;
