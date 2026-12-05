//! Observers: reacting to layout, as the web's `ResizeObserver` and
//! `IntersectionObserver` do.
//!
//! An observer watches nodes. A *resize* observer tells when the size of a
//! box of a node changed; an *intersection* observer tells how much of a
//! node is in the view of a root (the window, or a scroll container). Both
//! look once per frame, after the layout and before the frame is drawn
//! (`Ui::update` calls [`Ui::observe_pass`]), and only when something
//! moved: a layout, a scroll offset, the window size, a running animation,
//! or a node that was observed just now. An idle frame costs one compare,
//! and a UI with no observer costs one check.
//!
//! The entries of a frame are batched: [`Ui::take_observer_entries`] gives
//! them by observer, then in document order. Markup has the same without
//! code (the properties `on-resize`, `on-intersect`, `in-view`,
//! `content-width` and `content-height`): those nodes get observations of
//! hidden observers, whose entries become actions and property values.
//!
//! **The loop rule** (as on the web): a handler that runs in the frame (a
//! handler in braces, a `{bind path}`) can change the layout again. Then
//! the frame looks again, but only at nodes deeper in the tree than the
//! shallowest node it told about; the others wait for the next frame, with
//! the warning "ResizeObserver loop completed with undelivered
//! notifications". So a size that feeds back on itself costs one entry per
//! frame, not a hang.
//!
//! **Many nodes** (an intersection observer on every row of a long list):
//! the observed nodes are kept by parent, in groups of [`GROUP`] children
//! with the box around them (from the last layout). A group that is far out
//! of view and has no node in view costs one test, so a scroll frame of a
//! list of 10,000 rows looks at about 160 groups and the rows near the view,
//! not at every row. Where the boxes are not known in advance (below a
//! transform, a node drawn out of tree order) each node is measured.

use crate::skip::Inside;
use crate::{Action, Error, NodeId, Rect, Ui, Value, atoms};
use rf_core::Atom;
use rf_util::{FastMap, FastSet};
use std::sync::Arc;

/// A box as (left, top, right, bottom).
type Bounds = [f32; 4];

/// Children in a group of an intersection observer.
pub(crate) const GROUP: usize = 64;
/// How near the view a `loading="lazy"` image loads (pixels; Chrome uses
/// 1250 on a fast network).
pub(crate) const LAZY_MARGIN: f32 = 1250.0;

/// What an observer watches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ObserverKind {
    /// The size of a box of the node (`ResizeObserver`).
    #[default]
    Resize,
    /// How much of the node is in the view of a root (`IntersectionObserver`).
    Intersection,
}

/// Which box of a node a resize observer measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResizeBox {
    /// Inside the padding (the default, as on the web).
    #[default]
    ContentBox,
    /// With the padding and the border.
    BorderBox,
    /// The content box in device pixels (times the pixel scale, rounded):
    /// for a canvas or a render target that must match the screen.
    DevicePixelContentBox,
}

/// How an observer watches ([`Ui::create_observer`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct ObserverInfo<'a> {
    pub kind: ObserverKind,
    /// Resize: the box whose size counts. An entry has all three sizes.
    pub resize_box: ResizeBox,
    /// Intersection: the node whose box is the view (a scroll container
    /// above the observed nodes). `None`: the window.
    pub root: Option<NodeId>,
    /// Intersection: grows (or with negative values shrinks) the view of
    /// the root, as CSS margin: `"200px"`, `"0px 0px -50% 0px"`. Percent
    /// of the root's height (top, bottom) or width (left, right). Empty: 0.
    pub root_margin: &'a str,
    /// Intersection: the parts of a node (0 to 1) at which an entry comes
    /// when the visible part crosses one. Empty: `[0.0]`.
    pub thresholds: &'a [f32],
    /// Intersection: grows the box of every scroll container between a
    /// node and the root, as `root_margin` grows the root (the web's
    /// `scrollMargin`): rows of a list that are near its view count as in
    /// view. Percent of each container's size. Empty: 0.
    pub scroll_margin: &'a str,
    /// The observer ends ([`Ui::destroy_observer`]) when this node is
    /// destroyed: an observer for a screen or a panel.
    pub owner: Option<NodeId>,
}

/// An observer ([`Ui::create_observer`]). A stale id (of an observer that
/// ended) is never taken for a new one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObserverId(pub u64);

impl ObserverId {
    fn new(slot: usize, generation: u32) -> ObserverId {
        ObserverId(((generation as u64) << 32) | (slot as u64 + 1))
    }

    fn slot(self) -> Option<usize> {
        (self.0 as u32).checked_sub(1).map(|s| s as usize)
    }

    fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// What an observer saw for one node in one frame (`ResizeObserverEntry`,
/// `IntersectionObserverEntry`). Rectangles are in window coordinates:
/// scrolled and transformed (a turned box is the upright box around it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObserverEntry {
    pub observer: ObserverId,
    /// The observed node.
    pub node: NodeId,
    pub kind: ObserverKind,
    /// The UI clock of the frame ([`Ui::now`]).
    pub time: f64,
    /// The size of the content box (0 for a node that is not laid out or
    /// is inside `display: none`).
    pub content_box: (f32, f32),
    /// The size of the border box.
    pub border_box: (f32, f32),
    /// The content box in device pixels.
    pub device_pixel_content_box: (f32, f32),
    /// Intersection: the border box of the node on screen (`boundingClientRect`).
    pub bounding_rect: Rect,
    /// Intersection: the part of `bounding_rect` in view, cut by every box
    /// between the node and the root that clips and by the root's view.
    /// Zero size when nothing shows.
    pub intersection_rect: Rect,
    /// Intersection: the view of the root, grown by the root margin.
    pub root_bounds: Rect,
    /// Intersection: the part of the node that shows, 0 to 1 (by area).
    pub ratio: f32,
    /// Intersection: some of the node is in view (also a box of no area
    /// that touches the view).
    pub is_intersecting: bool,
}

/// Counters of the observers ([`Ui::observer_stats`]): plain numbers for
/// tests and tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObserverStats {
    /// Observers, with the hidden ones of markup.
    pub observers: usize,
    /// Observed nodes (of all observers).
    pub observed: usize,
    /// Frames in which the observers looked at something.
    pub passes: u64,
    /// Nodes measured: resize targets after a layout, and the nodes of an
    /// intersection observer near the view.
    pub checked: u64,
    /// Groups of children of an intersection observer passed over in one
    /// test, because they are far out of view.
    pub groups_skipped: u64,
    /// Entries made (also the ones that became markup actions).
    pub entries: u64,
    /// Resize entries left for the next frame by the loop rule.
    pub deferred: u64,
}

/// A side of a root margin.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Margin {
    Px(f32),
    Percent(f32),
}

/// Parse a root margin: one to four CSS lengths in `px` or `%` (top,
/// right, bottom, left, as CSS `margin`). A bare number is pixels.
fn parse_margin(text: &str) -> Result<[Margin; 4], Error> {
    let mut parts = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()) {
        let m = if let Some(n) = word.strip_suffix('%') {
            Margin::Percent(n.trim().parse().map_err(|_| Error::InvalidArgument("rootMargin: a value is not a number with px or %, such as '200px' or '-10%'"))?)
        } else {
            Margin::Px(word.strip_suffix("px").unwrap_or(word).trim().parse().map_err(|_| Error::InvalidArgument("rootMargin: a value is not a number with px or %, such as '200px' or '-10%'"))?)
        };
        parts.push(m);
    }
    Ok(match parts[..] {
        [] => [Margin::Px(0.0); 4],
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return Err(Error::InvalidArgument("rootMargin: more than four values (top right bottom left)")),
    })
}

/// The margin in pixels for a view of `size`, as (left, top, right, bottom).
fn resolve_margin(m: &[Margin; 4], size: (f32, f32)) -> Bounds {
    let px = |m: Margin, of: f32| match m {
        Margin::Px(v) => v,
        Margin::Percent(p) => p * of / 100.0,
    };
    [px(m[3], size.0), px(m[0], size.1), px(m[1], size.0), px(m[2], size.1)]
}

/// The state of one node of a resize observer: the size last told, of the
/// observer's box (`None`: nothing told yet).
type Told = Option<(f32, f32)>;

/// The state of one node of an intersection observer: the threshold index
/// and whether it was in view, as last told (`index` -1: nothing told yet).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    index: i32,
    hit: bool,
}

impl Seen {
    const NEW: Seen = Seen { index: -1, hit: false };
    const OUT: Seen = Seen { index: 0, hit: false };
}

/// The observed children of one parent, a group at a time.
struct Groups {
    /// For each group of children (in tree order): the box around its
    /// observed nodes from the parent's corner, and how many of them were
    /// last told to be in view or past a threshold.
    groups: Vec<(Bounds, u32)>,
    /// The number of children the groups were made for.
    children: usize,
}

struct Resize {
    resize_box: ResizeBox,
    nodes: FastMap<NodeId, Told>,
}

struct Intersect {
    root: Option<NodeId>,
    margin: [Margin; 4],
    scroll_margin: [Margin; 4],
    thresholds: Vec<f32>,
    nodes: FastMap<NodeId, Seen>,
    /// The parents of the nodes, with their groups (`None`: to be made).
    parents: FastMap<NodeId, Option<Groups>>,
    /// The parents that may have a node in view or past a threshold, or
    /// groups to be made: each pass looks at them (a node may have left),
    /// without a look at every parent. It may hold more than those.
    hot: FastSet<NodeId>,
    /// The structure version (`Context::structure_version`) when the
    /// nodes were last filed under their parents: a layout with the same
    /// tree files none.
    filed: u64,
    /// A node is new (it has no entry yet): its parent is in `hot`, and
    /// the nodes are filed under their parents again.
    fresh: bool,
}

enum Body {
    Resize(Resize),
    Intersect(Intersect),
}

/// What the entries of an observer become.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    /// The app's: [`Ui::take_observer_entries`].
    App,
    /// Markup's: actions and properties of the nodes.
    Markup,
    /// `loading="lazy"` images: their file loads when they come near.
    Lazy,
}

struct Observer {
    generation: u32,
    owner: Option<NodeId>,
    body: Body,
    used: Use,
}

impl Observer {
    fn len(&self) -> usize {
        match &self.body {
            Body::Resize(r) => r.nodes.len(),
            Body::Intersect(i) => i.nodes.len(),
        }
    }
}

/// The markup properties that ask for observations (`on-resize` up to
/// `intersect-once`: the atoms are in one row, see the spec).
const MARKUP: [Atom; 9] = [
    atoms::ON_RESIZE,
    atoms::ON_INTERSECT,
    atoms::IN_VIEW,
    atoms::CONTENT_WIDTH,
    atoms::CONTENT_HEIGHT,
    atoms::INTERSECT_ROOT,
    atoms::INTERSECT_MARGIN,
    atoms::INTERSECT_THRESHOLD,
    atoms::INTERSECT_ONCE,
];

/// What a node of markup asks for: a resize observation, and an
/// intersection observation of the hidden observer with this setting.
#[derive(Clone, Debug, PartialEq)]
struct Marks {
    resize: bool,
    intersect: Option<Box<str>>,
}

/// The observers of a `Ui`.
#[derive(Default)]
pub(crate) struct Observers {
    /// For tests: an intersection pass measures every node it watches,
    /// near the view or not (what the passes that leave nodes out must
    /// give too).
    #[cfg(test)]
    pub(crate) measure_all: bool,
    list: Vec<Option<Observer>>,
    generations: Vec<u32>,
    /// Entries for the app, oldest first.
    entries: std::collections::VecDeque<ObserverEntry>,
    /// What the last pass saw: the layout version, the view key.
    layout: u64,
    view: u64,
    /// Something new to look at (an observer, a node): look in the next pass.
    dirty: bool,
    /// The loop rule: the depth of the shallowest node told about in this
    /// frame (an update that runs again keeps it).
    round: Option<u32>,
    /// Resize entries wait for the next frame (the loop rule).
    waiting: bool,
    stats: ObserverStats,
    /// Nodes of markup that ask for observations.
    marked: FastMap<NodeId, Marks>,
    /// The hidden observers of markup.
    markup_resize: Option<ObserverId>,
    markup_intersect: Vec<(Box<str>, ObserverId)>,
    /// `loading="lazy"` images waiting to come near: (src, is svg).
    lazy: FastMap<NodeId, (String, bool)>,
    lazy_observer: Option<ObserverId>,
}

impl Observers {
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Resize entries wait for the next frame: draw one.
    pub(crate) fn waiting(&self) -> bool {
        self.waiting
    }

    fn get(&self, id: ObserverId) -> Option<&Observer> {
        self.list.get(id.slot()?)?.as_ref().filter(|o| o.generation == id.generation())
    }

    fn get_mut(&mut self, id: ObserverId) -> Option<&mut Observer> {
        self.list.get_mut(id.slot()?)?.as_mut().filter(|o| o.generation == id.generation())
    }

    fn add(&mut self, owner: Option<NodeId>, body: Body, used: Use) -> ObserverId {
        let slot = self.list.iter().position(Option::is_none).unwrap_or_else(|| {
            self.list.push(None);
            self.generations.push(0);
            self.list.len() - 1
        });
        self.generations[slot] = self.generations[slot].wrapping_add(1);
        let generation = self.generations[slot];
        self.list[slot] = Some(Observer { generation, owner, body, used });
        self.dirty = true;
        ObserverId::new(slot, generation)
    }

    fn remove(&mut self, id: ObserverId) -> bool {
        let Some(slot) = id.slot() else { return false };
        if self.get(id).is_none() {
            return false;
        }
        self.list[slot] = None;
        self.entries.retain(|e| e.observer != id);
        // (no observer left: the list goes, and with it every cost)
        while self.list.last().is_some_and(Option::is_none) {
            self.list.pop();
        }
        if self.list.is_empty() {
            self.waiting = false;
        }
        true
    }

    fn observe(&mut self, id: ObserverId, node: NodeId, parent: Option<NodeId>) -> bool {
        let Some(o) = self.get_mut(id) else { return false };
        match &mut o.body {
            Body::Resize(r) => {
                r.nodes.entry(node).or_insert(None);
            }
            Body::Intersect(i) => {
                if i.nodes.contains_key(&node) {
                    return true;
                }
                i.nodes.insert(node, Seen::NEW);
                i.fresh = true;
                if let Some(p) = parent {
                    i.parents.insert(p, None);
                    i.hot.insert(p);
                }
            }
        }
        self.dirty = true;
        true
    }

    fn unobserve(&mut self, id: ObserverId, node: NodeId) -> bool {
        let Some(o) = self.get_mut(id) else { return false };
        match &mut o.body {
            Body::Resize(r) => r.nodes.remove(&node).is_some(),
            // (its parent keeps its groups: they are made again with the next layout)
            Body::Intersect(i) => i.nodes.remove(&node).is_some(),
        }
    }
}

/// The index of the first threshold above `ratio` (the length when it is
/// at or above the last one); 0 when the node is not in view.
fn threshold_index(thresholds: &[f32], ratio: f32, hit: bool) -> i32 {
    if !hit {
        return 0;
    }
    thresholds.iter().position(|&t| t > ratio).unwrap_or(thresholds.len()) as i32
}

fn bounds_of(r: Rect) -> Bounds {
    [r.x, r.y, r.x + r.width, r.y + r.height]
}

fn rect_of(b: Bounds) -> Rect {
    Rect::new(b[0], b[1], (b[2] - b[0]).max(0.0), (b[3] - b[1]).max(0.0))
}

fn cut(a: Bounds, b: Bounds) -> Bounds {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// True when `b` (from a parent's corner `origin`), moved back by `off`,
/// is all outside `clip`, not even touching it.
fn far(b: Bounds, origin: (f32, f32), off: (f32, f32), clip: Bounds) -> bool {
    let (x0, y0, x1, y1) = (b[0] + origin.0 - off.0, b[1] + origin.1 - off.1, b[2] + origin.0 - off.0, b[3] + origin.1 - off.1);
    x0 > clip[2] || x1 < clip[0] || y0 > clip[3] || y1 < clip[1]
}

/// What one intersection observer saw of one node.
struct View {
    bounding: Rect,
    inter: Rect,
    ratio: f32,
    hit: bool,
}

impl Ui {
    // ---- the API ------------------------------------------------------------

    /// Make an observer (`new ResizeObserver`, `new IntersectionObserver`).
    /// Then give it nodes with [`Ui::observe`]; its entries come from
    /// [`Ui::take_observer_entries`] after the updates that saw a change.
    pub fn create_observer(&mut self, info: &ObserverInfo) -> Result<ObserverId, Error> {
        let id = self.make_observer(info, Use::App)?;
        Ok(id)
    }

    fn make_observer(&mut self, info: &ObserverInfo, used: Use) -> Result<ObserverId, Error> {
        if !cfg!(feature = "observers") {
            return Err(Error::InvalidArgument("observers: this build leaves out the renderfi feature 'observers'"));
        }
        if let Some(n) = info.owner.filter(|&n| self.ctx.node(n).is_none()) {
            return Err(Error::InvalidHandle { node: n });
        }
        let body = match info.kind {
            ObserverKind::Resize => Body::Resize(Resize { resize_box: info.resize_box, nodes: FastMap::default() }),
            ObserverKind::Intersection => {
                if let Some(n) = info.root.filter(|&n| self.ctx.node(n).is_none()) {
                    return Err(Error::InvalidHandle { node: n });
                }
                if info.thresholds.iter().any(|t| !(0.0..=1.0).contains(t)) {
                    return Err(Error::InvalidArgument("thresholds: each value must be from 0 to 1"));
                }
                let mut thresholds = info.thresholds.to_vec();
                thresholds.sort_by(f32::total_cmp);
                thresholds.dedup();
                if thresholds.is_empty() {
                    thresholds.push(0.0);
                }
                Body::Intersect(Intersect { root: info.root, margin: parse_margin(info.root_margin)?, scroll_margin: parse_margin(info.scroll_margin)?, thresholds, nodes: FastMap::default(), parents: FastMap::default(), hot: FastSet::default(), filed: 0, fresh: false })
            }
        };
        Ok(self.observers.add(info.owner, body, used))
    }

    /// Watch `node` (`observer.observe(node)`). The first entry for it
    /// comes after the next layout, whatever its size or place. A node
    /// that is destroyed is no longer watched; observing it again does
    /// nothing.
    pub fn observe(&mut self, observer: ObserverId, node: NodeId) -> Result<(), Error> {
        let Some(n) = self.ctx.node(node) else { return Err(Error::InvalidHandle { node }) };
        let parent = n.parent;
        if self.observers.observe(observer, node, parent) { Ok(()) } else { Err(Error::InvalidArgument("the observer does not exist (it was destroyed, or its owner node went away)")) }
    }

    /// Stop watching `node` (`observer.unobserve(node)`). False when the
    /// observer did not watch it.
    pub fn unobserve(&mut self, observer: ObserverId, node: NodeId) -> bool {
        self.observers.unobserve(observer, node)
    }

    /// Stop watching every node (`observer.disconnect()`); the observer
    /// can watch nodes again. False: no such observer.
    pub fn disconnect_observer(&mut self, observer: ObserverId) -> bool {
        let Some(o) = self.observers.get_mut(observer) else { return false };
        match &mut o.body {
            Body::Resize(r) => r.nodes.clear(),
            Body::Intersect(i) => {
                i.nodes.clear();
                i.parents.clear();
                i.hot.clear();
            }
        }
        self.observers.entries.retain(|e| e.observer != observer);
        true
    }

    /// End an observer: it watches nothing, and its entries that were not
    /// taken are dropped. False: no such observer.
    pub fn destroy_observer(&mut self, observer: ObserverId) -> bool {
        self.observers.get(observer).is_some_and(|o| o.used == Use::App) && self.observers.remove(observer)
    }

    /// True while the observer exists (not destroyed, its owner node not gone).
    pub fn observer_exists(&self, observer: ObserverId) -> bool {
        self.observers.get(observer).is_some_and(|o| o.used == Use::App)
    }

    /// The entries of the observers since the last call: one per node
    /// whose size or view changed in a frame, by observer, then in
    /// document order.
    pub fn take_observer_entries(&mut self) -> Vec<ObserverEntry> {
        self.observers.entries.drain(..).collect()
    }

    /// The next entry (for the C API: one at a time).
    pub fn next_observer_entry(&mut self) -> Option<ObserverEntry> {
        self.observers.entries.pop_front()
    }

    /// (tests) How many `loading="lazy"` images wait to come near.
    #[cfg(test)]
    pub(crate) fn lazy_waiting(&self) -> usize {
        self.observers.lazy.len()
    }

    /// The counters of the observers.
    pub fn observer_stats(&self) -> ObserverStats {
        let o = &self.observers;
        ObserverStats { observers: o.list.iter().flatten().count(), observed: o.list.iter().flatten().map(Observer::len).sum(), ..o.stats }
    }

    // ---- markup -------------------------------------------------------------

    /// Before a frame is styled: the nodes that changed and have one of
    /// the markup properties of observers (`on-resize` ... `intersect-once`,
    /// or one of them bound to a signal) get their observations; nodes
    /// that lost them lose them. One search in the sorted properties of
    /// each changed node.
    pub(crate) fn observe_markup(&mut self) {
        if !cfg!(feature = "observers") {
            return; // (the markup properties do nothing)
        }
        // nodes that went away (the lists of the tree are cleared by the layout)
        if !self.observers.is_empty() && !self.ctx.tree().detached().is_empty() {
            self.observers_forget_gone();
        }
        let changed = self.ctx.tree().changed();
        if changed.is_empty() {
            return;
        }
        let (first, last) = (MARKUP[0], MARKUP[MARKUP.len() - 1]);
        let mut found: Vec<(NodeId, Option<Marks>)> = Vec::new();
        for &id in changed {
            let Some(n) = self.ctx.node(id) else { continue };
            let i = n.props.partition_point(|(a, _)| *a < first);
            let has = n.props.get(i).is_some_and(|(a, _)| *a <= last) || self.signals.binds_any(id, &MARKUP[2..5]);
            if has {
                found.push((id, Some(self.marks_of(id))));
            } else if !self.observers.marked.is_empty() && self.observers.marked.contains_key(&id) {
                found.push((id, None));
            }
        }
        for (node, marks) in found {
            self.set_observe_marks(node, marks);
        }
    }

    /// What the markup properties of `node` ask for.
    fn marks_of(&self, node: NodeId) -> Marks {
        let set = |p: Atom| {
            let has = match self.ctx.get_set(node, p) {
                None | Some(Value::Null) => false,
                Some(Value::String(s)) => !s.is_empty(),
                Some(_) => true,
            };
            has || self.signals.binds_any(node, &[p])
        };
        let resize = set(atoms::ON_RESIZE) || set(atoms::CONTENT_WIDTH) || set(atoms::CONTENT_HEIGHT);
        let once = self.ctx.get_set(node, atoms::INTERSECT_ONCE) == Some(&Value::Bool(true));
        // (a node that came into view once with intersect-once stays out)
        let done = once && self.ctx.get_set(node, atoms::IN_VIEW) == Some(&Value::Bool(true));
        let intersect = (set(atoms::ON_INTERSECT) || set(atoms::IN_VIEW)) && !done;
        let text = |p: Atom| self.ctx.get_set(node, p).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let key = intersect.then(|| format!("{}\u{1}{}\u{1}{}", text(atoms::INTERSECT_ROOT), text(atoms::INTERSECT_MARGIN), text(atoms::INTERSECT_THRESHOLD)).into_boxed_str());
        Marks { resize, intersect: key }
    }

    fn set_observe_marks(&mut self, node: NodeId, marks: Option<Marks>) {
        let old = self.observers.marked.get(&node).cloned();
        if old == marks {
            return;
        }
        let old = old.unwrap_or(Marks { resize: false, intersect: None });
        let new = marks.clone().unwrap_or(Marks { resize: false, intersect: None });
        if old.resize != new.resize {
            if new.resize {
                let id = match self.observers.markup_resize.filter(|&id| self.observers.get(id).is_some()) {
                    Some(id) => id,
                    None => {
                        let id = self.make_observer(&ObserverInfo::default(), Use::Markup).expect("a resize observer has no setting that can be wrong");
                        self.observers.markup_resize = Some(id);
                        id
                    }
                };
                let parent = self.ctx.node(node).and_then(|n| n.parent);
                self.observers.observe(id, node, parent);
            } else if let Some(id) = self.observers.markup_resize {
                self.observers.unobserve(id, node);
            }
        }
        if old.intersect != new.intersect {
            if let Some(key) = &old.intersect
                && let Some(&(_, id)) = self.observers.markup_intersect.iter().find(|(k, _)| k == key)
            {
                self.observers.unobserve(id, node);
            }
            if let Some(key) = &new.intersect {
                match self.markup_intersect_observer(node, key) {
                    Ok(id) => {
                        let parent = self.ctx.node(node).and_then(|n| n.parent);
                        self.observers.observe(id, node, parent);
                    }
                    Err(e) => self.frame.warn(format!("on-intersect, in-view: {e}")),
                }
            }
        }
        match marks {
            Some(m) => self.observers.marked.insert(node, m),
            None => self.observers.marked.remove(&node),
        };
    }

    /// The hidden intersection observer of markup with the setting `key`
    /// (root id, margin, thresholds), made when it is needed.
    fn markup_intersect_observer(&mut self, node: NodeId, key: &str) -> Result<ObserverId, Error> {
        if let Some(&(_, id)) = self.observers.markup_intersect.iter().find(|(k, _)| &**k == key)
            && self.observers.get(id).is_some()
        {
            return Ok(id);
        }
        let mut parts = key.split('\u{1}');
        let (root, margin, thresholds) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let root = match root {
            "" => None,
            id => Some(self.find(id).filter(|&r| std::iter::successors(self.ctx.node(node).and_then(|n| n.parent), |&n| self.ctx.node(n).and_then(|n| n.parent)).any(|p| p == r)).ok_or(Error::InvalidArgument("intersect-root: no node above this one has that id"))?),
        };
        let mut list = Vec::new();
        for t in thresholds.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()) {
            list.push(t.parse::<f32>().map_err(|_| Error::InvalidArgument("intersect-threshold: a value is not a number from 0 to 1"))?);
        }
        let id = self.make_observer(&ObserverInfo { kind: ObserverKind::Intersection, root, root_margin: margin, thresholds: &list, ..Default::default() }, Use::Markup)?;
        self.observers.markup_intersect.retain(|(k, _)| &**k != key);
        self.observers.markup_intersect.push((key.into(), id));
        Ok(id)
    }

    /// A `loading="lazy"` image whose file is not loaded yet: it loads when
    /// it comes within [`LAZY_MARGIN`] of the window. True: it waits.
    pub(crate) fn lazy_image(&mut self, node: NodeId, src: &str, svg: bool) -> bool {
        if !cfg!(feature = "observers") || self.ctx.get_set(node, atoms::LOADING) != Some(&Value::Atom(atoms::LAZY)) {
            return false;
        }
        let id = match self.observers.lazy_observer.filter(|&id| self.observers.get(id).is_some()) {
            Some(id) => id,
            None => {
                let margin = format!("{LAZY_MARGIN}px");
                let id = self.make_observer(&ObserverInfo { kind: ObserverKind::Intersection, root_margin: &margin, scroll_margin: &margin, ..Default::default() }, Use::Lazy).expect("the lazy margin parses");
                self.observers.lazy_observer = Some(id);
                id
            }
        };
        let parent = self.ctx.node(node).and_then(|n| n.parent);
        self.observers.observe(id, node, parent);
        self.observers.lazy.insert(node, (src.to_string(), svg));
        true
    }

    // ---- the pass -----------------------------------------------------------

    /// The end of a frame: the loop rule starts again in the next one.
    pub(crate) fn observers_frame_done(&mut self) {
        if !self.observers.is_empty() {
            self.observers.round = None;
        }
    }

    /// After the layout of a frame, before it is drawn: look at what the
    /// observers watch, and tell what changed. `relayout`: the update laid
    /// something out. True: update again now (a lazy image is ready).
    pub(crate) fn observe_pass(&mut self, relayout: bool) -> bool {
        if !cfg!(feature = "observers") || self.observers.is_empty() {
            return false;
        }
        let layout = self.ctx.layout_version();
        // (a transform moves boxes without a layout: the paint version counts too)
        let view = self.view_key() ^ self.ctx.paint_version().wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let moving = self.frame.is_animating() || self.motions_running();
        let laid = relayout || layout != self.observers.layout || view != self.observers.view;
        if !(self.observers.dirty || laid || moving || self.observers.waiting) {
            return false; // (an idle frame ends here)
        }
        rf_trace::zone!("ui.observe");
        self.observers.stats.passes += 1;
        // (sizes do not change when only the view moves: a scroll frame
        // looks at no resize observer)
        let resize = self.observers.dirty || relayout || layout != self.observers.layout || self.observers.waiting;
        let relaid = relayout || layout != self.observers.layout;
        (self.observers.layout, self.observers.view, self.observers.dirty) = (layout, view, false);
        let time = self.now();
        let mut made: Vec<(ObserverEntry, Use)> = Vec::new();
        if resize {
            self.resize_pass(time, &mut made);
        }
        for slot in 0..self.observers.list.len() {
            self.intersect_pass(slot, time, relaid, &mut made);
        }
        if made.is_empty() {
            return false;
        }
        self.observers.stats.entries += made.len() as u64;
        // by observer, then in document order
        let mut keyed: Vec<(ObserverId, Vec<u32>, ObserverEntry, Use)> = made.into_iter().map(|(e, u)| (e.observer, self.tree_path(e.node), e, u)).collect();
        keyed.sort_by(|a, b| (a.0.slot(), &a.1).cmp(&(b.0.slot(), &b.1)));
        let mut again = false;
        let mut markup = false;
        for (_, _, e, used) in keyed {
            match used {
                Use::App => self.observers.entries.push_back(e),
                Use::Markup => {
                    markup = true;
                    self.tell_markup(&e);
                }
                Use::Lazy => again |= self.lazy_seen(&e),
            }
        }
        if markup {
            // `{bind path}` of in-view and content-width: the signals get
            // the values now, so this frame shows what follows from them
            self.sync_two_way();
        }
        again
    }

    /// The child indices from the root down to `node`: sorted, they are
    /// the document order.
    fn tree_path(&self, node: NodeId) -> Vec<u32> {
        let mut path = Vec::new();
        let mut cur = node;
        while let Some(p) = self.ctx.node(cur).and_then(|n| n.parent) {
            let at = self.ctx.node(p).and_then(|n| n.children.iter().position(|&c| c == cur)).unwrap_or(0);
            path.push(at as u32);
            cur = p;
        }
        path.reverse();
        path
    }

    fn depth(&self, node: NodeId) -> u32 {
        std::iter::successors(self.ctx.node(node).and_then(|n| n.parent), |&n| self.ctx.node(n).and_then(|n| n.parent)).count() as u32
    }

    /// Nodes went away (or moved): forget them, end the observers whose
    /// owner went, and file the nodes that moved under their new parents.
    fn observers_forget_gone(&mut self) {
        let ctx = &self.ctx;
        let gone_owner: Vec<ObserverId> = self
            .observers
            .list
            .iter()
            .enumerate()
            .filter_map(|(slot, o)| {
                let o = o.as_ref()?;
                o.owner.filter(|&n| ctx.node(n).is_none()).map(|_| ObserverId::new(slot, o.generation))
            })
            .collect();
        for id in gone_owner {
            self.observers.remove(id);
        }
        let ctx = &self.ctx;
        for o in self.observers.list.iter_mut().flatten() {
            match &mut o.body {
                Body::Resize(r) => r.nodes.retain(|&n, _| ctx.node(n).is_some()),
                Body::Intersect(i) => {
                    i.nodes.retain(|&n, _| ctx.node(n).is_some());
                    let mut parents: FastMap<NodeId, Option<Groups>> = FastMap::default();
                    for &n in i.nodes.keys() {
                        if let Some(p) = ctx.node(n).and_then(|x| x.parent) {
                            let kept = i.parents.remove(&p).flatten();
                            if kept.is_none() {
                                i.hot.insert(p);
                            }
                            parents.entry(p).or_insert(kept);
                        }
                    }
                    i.parents = parents;
                    let parents = &i.parents;
                    i.hot.retain(|p| parents.contains_key(p));
                }
            }
        }
        self.observers.marked.retain(|&n, _| ctx.node(n).is_some());
        self.observers.lazy.retain(|&n, _| ctx.node(n).is_some());
    }

    /// The sizes of a node: content box, border box, device pixel content box.
    fn sizes(&self, node: NodeId) -> ((f32, f32), (f32, f32), (f32, f32)) {
        if !self.frame.is_displayed(&self.ctx, node) || self.frame.in_skipped(&self.ctx, node) {
            return Default::default();
        }
        let Some(l) = self.frame.layout(node) else { return Default::default() };
        let scale = self.frame.pixel_scale;
        let content = (l.content.width, l.content.height);
        (content, (l.rect.width, l.rect.height), ((content.0 * scale).round(), (content.1 * scale).round()))
    }

    /// The resize observers: the nodes whose box has another size than
    /// last told. The loop rule holds back the nodes at or above the
    /// shallowest node told about earlier in this frame.
    fn resize_pass(&mut self, time: f64, made: &mut Vec<(ObserverEntry, Use)>) {
        let round = self.observers.round;
        let mut shallowest = round;
        let mut held = 0u64;
        for slot in 0..self.observers.list.len() {
            let Some(o) = &self.observers.list[slot] else { continue };
            let Body::Resize(r) = &o.body else { continue };
            let (id, used, which) = (ObserverId::new(slot, o.generation), o.used, r.resize_box);
            let nodes: Vec<(NodeId, Told)> = r.nodes.iter().map(|(&n, &t)| (n, t)).collect();
            self.observers.stats.checked += nodes.len() as u64;
            let mut told = Vec::new();
            for (node, last) in nodes {
                let (content, border, device) = self.sizes(node);
                let size = match which {
                    ResizeBox::ContentBox => content,
                    ResizeBox::BorderBox => border,
                    ResizeBox::DevicePixelContentBox => device,
                };
                if last == Some(size) {
                    continue;
                }
                let depth = self.depth(node);
                if round.is_some_and(|d| depth <= d) {
                    held += 1; // (the next frame tells)
                    continue;
                }
                shallowest = Some(shallowest.map_or(depth, |d: u32| d.min(depth)));
                told.push((node, size));
                made.push((ObserverEntry { observer: id, node, kind: ObserverKind::Resize, time, content_box: content, border_box: border, device_pixel_content_box: device, ..Default::default() }, used));
            }
            if let Some(Some(o)) = self.observers.list.get_mut(slot)
                && let Body::Resize(r) = &mut o.body
            {
                for (node, size) in told {
                    r.nodes.insert(node, Some(size));
                }
            }
        }
        if held > 0 {
            self.observers.stats.deferred += held;
            self.frame.warn("ResizeObserver loop completed with undelivered notifications: a size that a handler changed changes the size of a node above it again; the rest comes in the next frame".to_string());
        }
        self.observers.waiting = held > 0;
        self.observers.round = shallowest;
    }

    /// The view of an intersection observer's root, grown by its margin
    /// (window coordinates), and the margin in pixels. `None`: the root
    /// is not shown, so nothing is in its view.
    fn root_view(&self, root: Option<NodeId>, margin: &[Margin; 4]) -> Option<(Bounds, Bounds)> {
        let view = match root {
            None => [0.0, 0.0, self.viewport.0, self.viewport.1],
            Some(r) => {
                if !self.frame.is_displayed(&self.ctx, r) || self.frame.in_skipped(&self.ctx, r) {
                    return None;
                }
                // the padding box: where the root clips what is inside
                let l = self.frame.layout(r)?;
                let b = l.style.layout.border;
                let pad = Rect::new(l.rect.x + b.left, l.rect.y + b.top, (l.rect.width - b.left - b.right).max(0.0), (l.rect.height - b.top - b.bottom).max(0.0));
                bounds_of(self.frame.rect_to_screen(&self.ctx, &self.input.scroll, r, pad))
            }
        };
        let grow = resolve_margin(margin, (view[2] - view[0], view[3] - view[1]));
        Some(([view[0] - grow[0], view[1] - grow[1], view[2] + grow[2], view[3] + grow[3]], grow))
    }

    /// Where `node` is and how much of it is in `view` (the root's view,
    /// window coordinates): its box on screen, cut by every box between it
    /// and the root that clips, then by the view.
    fn measure_view(&self, node: NodeId, root: Option<NodeId>, view: Option<Bounds>, scroll_margin: &[Margin; 4]) -> View {
        let none = View { bounding: Rect::default(), inter: Rect::default(), ratio: 0.0, hit: false };
        let Some(bounding) = self.bounding_of(node) else { return none };
        let scroll = &self.input.scroll;
        let Some(view) = view else { return View { bounding, ..none } };
        let mut inter = bounds_of(bounding);
        let mut cur = node;
        let mut under_root = root.is_none();
        let mut clipped = true; // (a fixed node is not clipped by the boxes above it)
        // (nor is a node by a box above its containing block: gap 560)
        let skips = self.frame.clip_skips(&self.ctx, node);
        while let Some(p) = self.ctx.node(cur).and_then(|n| n.parent) {
            if Some(p) == root {
                under_root = true;
                break;
            }
            if self.frame.is_fixed(cur) {
                clipped = false;
            }
            if clipped
                && let Some(pl) = self.frame.layout(p)
                && pl.style.paint.clip
                && !self.frame.is_viewport(p)
                && !skips.contains(&p)
            {
                let b = pl.style.layout.border;
                let (w, h) = ((pl.rect.width - b.left - b.right).max(0.0), (pl.rect.height - b.top - b.bottom).max(0.0));
                let g = resolve_margin(scroll_margin, (w, h));
                let pad = Rect::new(pl.rect.x + b.left - g[0], pl.rect.y + b.top - g[1], w + g[0] + g[2], h + g[1] + g[3]);
                inter = cut(inter, bounds_of(self.frame.rect_to_screen(&self.ctx, scroll, p, pad)));
            }
            cur = p;
        }
        if !under_root {
            return View { bounding, ..none };
        }
        let inter = cut(inter, view);
        let hit = inter[0] <= inter[2] && inter[1] <= inter[3];
        let area = bounding.width * bounding.height;
        let inter_rect = if hit { rect_of(inter) } else { Rect::default() };
        let ratio = match (hit, area > 0.0) {
            (false, _) => 0.0,
            (true, true) => (inter_rect.width * inter_rect.height / area).clamp(0.0, 1.0),
            (true, false) => 1.0,
        };
        View { bounding, inter: inter_rect, ratio, hit }
    }

    /// The box of `node` on screen (`getBoundingClientRect`): None when it
    /// is not shown (an entry then has an empty box, as on the web).
    fn bounding_of(&self, node: NodeId) -> Option<Rect> {
        if !self.frame.is_displayed(&self.ctx, node) || self.frame.in_skipped(&self.ctx, node) {
            return None;
        }
        let l = self.frame.layout(node)?;
        Some(self.frame.rect_to_screen(&self.ctx, &self.input.scroll, node, l.rect))
    }

    /// One intersection observer: look at the groups of children near the
    /// view and at the nodes in them, and at the nodes last told to be in
    /// view; tell what changed.
    fn intersect_pass(&mut self, slot: usize, time: f64, relaid: bool, made: &mut Vec<(ObserverEntry, Use)>) {
        let Some(Some(o)) = self.observers.list.get_mut(slot) else { return };
        let (id, used) = (ObserverId::new(slot, o.generation), o.used);
        let Body::Intersect(io) = &mut o.body else { return };
        if io.nodes.is_empty() {
            return;
        }
        // (take the state out, so the frame can be read while it changes)
        let mut nodes = std::mem::take(&mut io.nodes);
        let mut parents = std::mem::take(&mut io.parents);
        let mut hot = std::mem::take(&mut io.hot);
        let (root, margin, scroll_margin, thresholds, fresh) = (io.root, io.margin, io.scroll_margin, std::mem::take(&mut io.thresholds), std::mem::replace(&mut io.fresh, false));
        let structure = self.ctx.structure_version();
        let refile = fresh || (relaid && io.filed != structure);
        io.filed = structure;
        let root_view = self.root_view(root, &margin);
        let view = root_view.map(|v| v.0);
        let grow = root_view.map_or([0.0; 4], |v| v.1);
        let root_bounds = view.map_or_else(Rect::default, rect_of);
        let mut checked = 0u64;
        let mut skipped = 0u64;
        let tell = |node: NodeId, seen: &mut Seen, v: View, made: &mut Vec<(ObserverEntry, Use)>| {
            let index = threshold_index(&thresholds, v.ratio, v.hit);
            let now = Seen { index, hit: v.hit };
            if now != *seen {
                *seen = now;
                let e = ObserverEntry { observer: id, node, kind: ObserverKind::Intersection, time, bounding_rect: v.bounding, intersection_rect: v.inter, root_bounds, ratio: v.ratio, is_intersecting: v.hit, ..Default::default() };
                made.push((e, used));
            }
            *seen != Seen::OUT
        };
        // The parents to look at. With the window as the root: those near
        // the view (a walk down the tree that leaves out what draws far
        // from it, `FrameState::near_nodes`), and those with a node that
        // was in view or past a threshold (it may have left) or with a
        // new node (`hot`). The others stay out of view: nothing to tell.
        // A feed of cards with an observed picture each costs the cards
        // near the view, and a page of new cards costs the new ones.
        #[cfg(test)]
        let measure_all = self.observers.measure_all;
        #[cfg(not(test))]
        let measure_all = false;
        let near = match (root, view) {
            _ if measure_all => None,
            (None, Some(v)) => {
                let mut found = Vec::new();
                let want = |n: NodeId| parents.contains_key(&n);
                self.frame.near_nodes(&self.ctx, &self.input.scroll, v, &|size| resolve_margin(&scroll_margin, size), &want, &mut found).then_some(found)
            }
            _ => None,
        };
        let parent_list: Vec<NodeId> = match near {
            Some(found) => {
                // (`hot`: kept from pass to pass, so this does not grow
                // with the number of parents)
                let mut list: Vec<NodeId> = hot.iter().copied().chain(found).collect();
                list.sort_unstable();
                list.dedup();
                list
            }
            None => parents.keys().copied().collect(),
        };
        // (what the nodes above give to the view, shared by the parents)
        let mut memo = rf_util::FastMap::default();
        for parent in parent_list {
            let Some(kids) = self.ctx.node(parent).map(|n| n.children.clone()) else {
                parents.remove(&parent);
                hot.remove(&parent);
                continue;
            };
            let mut groups = match parents.get_mut(&parent).and_then(Option::take).filter(|g| g.children == kids.len() && !relaid) {
                Some(g) => g,
                None => {
                    let groups = kids
                        .chunks(GROUP)
                        .map(|chunk| {
                            let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                            let mut hot = 0;
                            for c in chunk {
                                let Some(seen) = nodes.get(c) else { continue };
                                hot += (*seen != Seen::OUT) as u32;
                                // (a node whose box is not known counts as everywhere)
                                let r = self.frame.rect_in_parent(*c).unwrap_or([f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY]);
                                b = [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])];
                            }
                            (b, hot)
                        })
                        .collect();
                    Groups { groups, children: kids.len() }
                }
            };
            let inside = match view {
                None => Inside::Nothing,
                Some(_) if measure_all => Inside::All,
                Some(_) => self.frame.observer_view(&self.ctx, &self.input.scroll, parent, root, grow, &|size| resolve_margin(&scroll_margin, size), &mut memo),
            };
            for (chunk, group) in kids.chunks(GROUP).zip(&mut groups.groups) {
                if group.0[0] > group.0[2] {
                    continue; // (no observed node in it)
                }
                let away = match &inside {
                    Inside::Nothing => true,
                    Inside::All => false,
                    Inside::Clip { clip, off, origin } => far(group.0, *origin, *off, *clip),
                    Inside::Turned { clip, off, origin, turn } => crate::frame::FrameState::far_turned(turn, group.0, *origin, *off, *clip),
                };
                // (a group with a new node counts it as one to look at:
                // it gets its first entry wherever it is)
                if away && group.1 == 0 {
                    skipped += 1;
                    continue;
                }
                let mut hot = 0;
                for &c in chunk {
                    let Some(seen) = nodes.get_mut(&c) else { continue };
                    // (in a group near the view: a node that is not shown,
                    // or whose own box is far, needs no measure either; a
                    // frame costs the nodes near the view, not the group)
                    let gone = || {
                        !measure_all
                            && (self.frame.layout(c).is_none_or(|l| l.style.layout.display == rf_layout::Display::None)
                                || match &inside {
                                    Inside::Clip { clip, off, origin } => self.frame.rect_in_parent(c).is_some_and(|r| far(r, *origin, *off, *clip)),
                                    Inside::Turned { clip, off, origin, turn } => self.frame.rect_in_parent(c).is_some_and(|r| crate::frame::FrameState::far_turned(turn, r, *origin, *off, *clip)),
                                    _ => false,
                                })
                    };
                    let v = if *seen != Seen::NEW && (away || gone()) {
                        // (out of view: no need to measure what is in view;
                        // a node that leaves the view gets an entry, with
                        // its box)
                        let bounding = if *seen != Seen::OUT { self.bounding_of(c).unwrap_or_default() } else { Rect::default() };
                        View { bounding, inter: Rect::default(), ratio: 0.0, hit: false }
                    } else {
                        checked += 1;
                        self.measure_view(c, root, view, &scroll_margin)
                    };
                    hot += tell(c, seen, v, made) as u32;
                }
                group.1 = hot;
            }
            match groups.groups.iter().any(|g| g.1 > 0) {
                true => hot.insert(parent),
                false => hot.remove(&parent),
            };
            parents.insert(parent, Some(groups));
        }
        // nodes whose parent is not filed (a node observed before it had
        // one; a node that moved comes with a new layout)
        let filed: Vec<NodeId> = if refile { nodes.keys().copied().filter(|n| self.ctx.node(*n).and_then(|x| x.parent).is_none_or(|p| !parents.contains_key(&p))).collect() } else { Vec::new() };
        for n in filed {
            if let Some(p) = self.ctx.node(n).and_then(|x| x.parent) {
                parents.insert(p, None);
                hot.insert(p);
                if let Some(Some(o)) = self.observers.list.get_mut(slot)
                    && let Body::Intersect(io) = &mut o.body
                {
                    io.fresh = true;
                }
                self.observers.dirty = true;
            } else if let Some(seen) = nodes.get_mut(&n) {
                // (not in a tree: never in view)
                tell(n, seen, View { bounding: Rect::default(), inter: Rect::default(), ratio: 0.0, hit: false }, made);
            }
        }
        self.observers.stats.checked += checked;
        self.observers.stats.groups_skipped += skipped;
        if let Some(Some(o)) = self.observers.list.get_mut(slot)
            && let Body::Intersect(io) = &mut o.body
        {
            // (nodes observed while the state was out are in `io.nodes`;
            // nearly always there are none: the maps go back as they are)
            match io.nodes.is_empty() {
                true => io.nodes = nodes,
                false => nodes.into_iter().for_each(|(n, s)| {
                    io.nodes.entry(n).or_insert(s);
                }),
            }
            match io.parents.is_empty() {
                true => io.parents = parents,
                false => parents.into_iter().for_each(|(p, g)| {
                    io.parents.entry(p).or_insert(g);
                }),
            }
            match io.hot.is_empty() {
                true => io.hot = hot,
                false => io.hot.extend(hot),
            }
            io.thresholds = thresholds;
        }
    }

    /// An entry of a hidden observer of markup: the node's action and
    /// properties. A handler in braces runs now, in this frame.
    fn tell_markup(&mut self, e: &ObserverEntry) {
        let node = e.node;
        let (name, action) = match e.kind {
            ObserverKind::Resize => {
                let (w, h) = e.content_box;
                if self.signals.binds_any(node, &[atoms::CONTENT_WIDTH]) || self.ctx.get_set(node, atoms::CONTENT_WIDTH).is_some() {
                    let _ = self.ctx.set(node, atoms::CONTENT_WIDTH, w as f64);
                }
                if self.signals.binds_any(node, &[atoms::CONTENT_HEIGHT]) || self.ctx.get_set(node, atoms::CONTENT_HEIGHT).is_some() {
                    let _ = self.ctx.set(node, atoms::CONTENT_HEIGHT, h as f64);
                }
                let a = Action { event: "resize", node, target: node, dx: w, dy: h, ..Default::default() };
                (self.handler_of(node, atoms::ON_RESIZE), a)
            }
            ObserverKind::Intersection => {
                // (the first entry of a node that is not in view: `in-view`
                // is false without being set, for `get` and for selectors.
                // Setting it would style each new row of a feed once more
                // in the next update, for nothing. A signal bound to it
                // gets the `false`.)
                if e.is_intersecting || self.ctx.get_set(node, atoms::IN_VIEW).is_some() || self.signals.binds_any(node, &[atoms::IN_VIEW]) {
                    let _ = self.ctx.set(node, atoms::IN_VIEW, e.is_intersecting);
                }
                if e.is_intersecting && self.ctx.get_set(node, atoms::INTERSECT_ONCE) == Some(&Value::Bool(true)) {
                    // triggerOnce: seen once, it is no longer watched
                    self.set_observe_marks(node, Some(Marks { resize: self.observers.marked.get(&node).is_some_and(|m| m.resize), intersect: None }));
                }
                let a = Action { event: "intersect", node, target: node, dx: e.ratio, payload: Value::Bool(e.is_intersecting), ..Default::default() };
                (self.handler_of(node, atoms::ON_INTERSECT), a)
            }
        };
        let Some(name) = name else { return };
        if name.starts_with('{') {
            self.run_handler(node, &name);
        } else {
            self.input.pending.push(Action { name: Arc::clone(&name), ..action });
        }
    }

    /// An entry of the observer of lazy images: an image that came near
    /// the view loads its file. True: update again now.
    fn lazy_seen(&mut self, e: &ObserverEntry) -> bool {
        if !e.is_intersecting {
            return false;
        }
        if let Some(id) = self.observers.lazy_observer {
            self.observers.unobserve(id, e.node);
        }
        let Some((src, svg)) = self.observers.lazy.remove(&e.node) else { return false };
        self.load_image_src(e.node, &src, svg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_margins_parse_like_css_margin() {
        assert_eq!(parse_margin("").unwrap(), [Margin::Px(0.0); 4]);
        assert_eq!(parse_margin("200px").unwrap(), [Margin::Px(200.0); 4]);
        assert_eq!(parse_margin("0px 0px -50% 0px").unwrap(), [Margin::Px(0.0), Margin::Px(0.0), Margin::Percent(-50.0), Margin::Px(0.0)]);
        assert_eq!(parse_margin("10px 20px").unwrap(), [Margin::Px(10.0), Margin::Px(20.0), Margin::Px(10.0), Margin::Px(20.0)]);
        assert!(parse_margin("10em").is_err());
        assert!(parse_margin("1px 2px 3px 4px 5px").is_err());
        assert_eq!(resolve_margin(&parse_margin("0 0 -50% 10%").unwrap(), (200.0, 100.0)), [20.0, 0.0, 0.0, -50.0]);
    }

    #[test]
    fn threshold_index_is_the_first_threshold_above_the_ratio() {
        let t = [0.0, 0.5, 1.0];
        assert_eq!(threshold_index(&t, 0.0, false), 0);
        assert_eq!(threshold_index(&t, 0.0, true), 1);
        assert_eq!(threshold_index(&t, 0.6, true), 2);
        assert_eq!(threshold_index(&t, 1.0, true), 3);
    }

    #[test]
    fn the_markup_properties_are_one_row_of_atoms() {
        for w in MARKUP.windows(2) {
            assert_eq!(w[1].0, w[0].0 + 1, "the observer properties of the spec must stay together, from on-resize to intersect-once");
        }
    }
}
