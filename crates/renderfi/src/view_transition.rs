//! View transitions (CSS View Transitions 1): [`Ui::start_view_transition`].
//!
//! 1. The start takes a picture of every node that shows and has a
//!    `view-transition-name`, and of the window without them (the group
//!    `root`). A picture is the display list of the subtree: a GPU backend
//!    draws it into a texture once and keeps it (the layer's cache key),
//!    the CPU draws it like any list.
//! 2. The app makes its change.
//! 3. The next update finds the named nodes again and puts the parts of the
//!    transition in the top layer, as nodes the stylesheets can style:
//!    `view-transition`, in it `view-transition-group`, in it
//!    `view-transition-image-pair`, in it `view-transition-old` and
//!    `view-transition-new`. CSS selects them with
//!    `::view-transition-group(name)` and the others. A group moves and
//!    sizes from the old box to the new one (keyframes made for it); the old
//!    picture fades out, the new one fades in. The named nodes themselves
//!    are not drawn in place while it runs: the new part draws them.
//! 4. When no part moves any more, the parts go.
//!
//! The parts are made once per transition. A sheet with their rules is put
//! first in the cascade, so the app's rules win. Without a transition
//! nothing of this costs anything.

use crate::{NodeId, Ui, Value};
use rf_render::{DisplayList, Rect};
use rf_util::{FastMap, FastSet};
use std::sync::Arc;

/// What the display list needs during a view transition (in `FrameState`).
#[derive(Default)]
pub(crate) struct Paint {
    /// The named nodes: drawn by the parts, not in place.
    pub hidden: FastSet<NodeId>,
    /// The parts that draw a picture: `view-transition-old` and `-new` nodes.
    pub pictures: FastMap<NodeId, Picture>,
    /// While the old state is taken: the named nodes in the order the
    /// display list meets them (paint order, `z-index` too).
    pub order: Option<std::cell::RefCell<Vec<NodeId>>>,
}

/// A picture of a node: its display list (its corner at 0,0) and its size.
#[derive(Clone)]
pub(crate) struct Picture {
    pub list: Arc<DisplayList>,
    pub size: (f32, f32),
    /// The layer key and version for a picture that does not change (the
    /// old state): a GPU keeps its texture.
    pub cache: Option<(u64, u64)>,
    /// For an old picture: the new part of the same pair. The two fade into
    /// each other so that their opacities add up (see [`old_opacity`]).
    pub pair: Option<NodeId>,
}

/// The opacity to draw an old picture with, under the new picture of its
/// pair. The web blends the two with `plus-lighter`, so an old picture at
/// opacity `old` and a new one at `new` (with `old + new = 1`) cover the
/// box fully. Drawn one over the other, the old one needs
/// `old / (1 - new)` for the same sum.
pub(crate) fn old_opacity(old: f32, new: f32) -> f32 {
    if new >= 1.0 { old } else { (old / (1.0 - new)).min(1.0) }
}

/// Draw `p` scaled into the box `r` with the opacity `op`.
pub(crate) fn draw(dl: &mut DisplayList, p: &Picture, r: Rect, op: f32) {
    if op <= 0.0 || p.size.0 <= 0.0 || p.size.1 <= 0.0 {
        return;
    }
    dl.push_transform([r.width / p.size.0, 0.0, 0.0, r.height / p.size.1, r.x, r.y], true);
    let mut layer = rf_render::effect::Layer::new(Rect::new(0.0, 0.0, p.size.0, p.size.1));
    layer.opacity = op.min(1.0);
    layer.cache = p.cache;
    dl.push_layer(layer);
    dl.list(p.list.clone(), (0.0, 0.0));
    dl.pop_layer();
    dl.pop_transform();
}

/// The state of view transitions (in `Ui`).
#[derive(Default)]
pub(crate) struct ViewTransitions {
    state: Option<State>,
    /// Counts the pictures (their cache versions).
    shots: u64,
}

enum State {
    /// Pictures taken; the change comes, then the next update starts it.
    Captured { old: Vec<Old>, root: Option<Old> },
    /// The parts are there and move.
    Running {
        overlay: NodeId,
        /// (the `view-transition-new` part, the named node it draws)
        live: Vec<(NodeId, NodeId)>,
        /// An update styled the parts: their animations have started.
        styled: bool,
    },
}

/// One group: its name, its old picture, and its node now with its box.
type Group<'a> = (Arc<str>, Option<&'a Old>, Option<(NodeId, Rect)>);

/// The old picture of one name.
struct Old {
    name: Arc<str>,
    rect: Rect,
    picture: Picture,
}

/// The parts' types, and the rules every transition has.
const PART_TYPES: [&str; 5] = ["view-transition", "view-transition-group", "view-transition-image-pair", "view-transition-old", "view-transition-new"];
const SHEET: &str = "-rf-view-transition";
const BASE_CSS: &str = "
view-transition { position: fixed; left: 0; top: 0; width: 100%; height: 100%; pointer-events: none; top-layer: true; display: block; padding: 0; margin: 0 }
view-transition-group { position: absolute; left: 0; top: 0; transform-origin: 0 0; display: block; padding: 0; margin: 0;
  animation-duration: 0.25s; animation-fill-mode: both; animation-timing-function: ease }
view-transition-image-pair { position: absolute; left: 0; top: 0; width: 100%; height: 100%; display: block; padding: 0; margin: 0;
  animation-duration: inherit; animation-fill-mode: inherit; animation-timing-function: inherit; animation-delay: inherit }
view-transition-old, view-transition-new { position: absolute; left: 0; top: 0; width: 100%; padding: 0; margin: 0;
  animation-duration: inherit; animation-fill-mode: inherit; animation-timing-function: inherit; animation-delay: inherit }
view-transition-old { animation-name: -ua-view-transition-fade-out }
view-transition-new { animation-name: -ua-view-transition-fade-in }
@keyframes -ua-view-transition-fade-out { to { opacity: 0 } }
@keyframes -ua-view-transition-fade-in { from { opacity: 0 } }
";

/// A name as a CSS string (in quotes).
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Ui {
    /// Start a view transition, like `document.startViewTransition` of the
    /// web: take pictures of what shows now, run `change`, and at the next
    /// update morph from the old state to the new one.
    ///
    /// Every node with a `view-transition-name` that shows before and
    /// after moves and sizes from its old box to its new one, while its
    /// old picture fades into its new state (a card that opens into a
    /// page). The window is the group `root`: the rest of the old state
    /// fades out over the new one. The parts are styled with
    /// `::view-transition-group(name)`, `::view-transition-old(name)`,
    /// `::view-transition-new(name)` and `::view-transition-image-pair(name)`
    /// (`*` for all) and CSS animations; the default takes 0.25 s.
    ///
    /// When the user asked for less motion, `change` runs and nothing
    /// moves. A transition that runs ends first. From C:
    /// `rfStartViewTransition` (then the change).
    pub fn start_view_transition(&mut self, change: impl FnOnce(&mut Ui)) {
        self.capture_view_transition();
        change(self);
    }

    /// The first half of [`Ui::start_view_transition`]: take the pictures
    /// now. The change the app makes after it shows with the transition at
    /// the next update.
    pub fn capture_view_transition(&mut self) {
        self.skip_view_transition();
        if !cfg!(feature = "animations") {
            return; // (without animations the change shows at once)
        }
        let Some(root) = self.ctx.root() else { return };
        let Some(window) = self.frame.layout(root).map(|l| l.rect) else { return };
        if self.reduced_motion() {
            return;
        }
        let mut named = self.named_nodes(root);
        // (each named node has a picture of its own: it is left out of the
        // pictures of the nodes around it)
        self.frame.vt.hidden = named.iter().map(|n| n.1).filter(|&n| n != root).collect();
        self.frame.vt_changed();
        // The groups go in the paint order of the old state, the lowest
        // first (CSS View Transitions 1): the picture of the root meets the
        // named nodes in that order. A named node inside another one is
        // not met: it comes after the others.
        self.frame.vt.order = Some(Default::default());
        let root_list = self.node_display_list(root).ok();
        let order = self.frame.vt.order.take().map(|o| o.into_inner()).unwrap_or_default();
        // (a lifted node is met twice: in tree order, where it waits, and
        // where it is drawn; the last one counts)
        rf_util::sort::sort_by_key(&mut named, |&(_, n)| if n == root { 0 } else { order.iter().rposition(|&o| o == n).map_or(usize::MAX, |i| i + 1) });
        let mut root_list = root_list;
        let mut old = Vec::new();
        let mut root_old = None;
        for (name, n) in named {
            let Some(rect) = self.screen_rect(n) else { continue };
            let list = match root_list.take().filter(|_| n == root) {
                Some(l) => l,
                None => match self.node_display_list(n) {
                    Ok(l) => l,
                    Err(_) => continue,
                },
            };
            self.vt.shots += 1;
            let size = self.frame.layout(n).map_or((rect.width, rect.height), |l| (l.rect.width, l.rect.height));
            let picture = Picture { list: Arc::new(list), size, cache: Some((0x5654_0000_0000_0000 ^ self.vt.shots, self.vt.shots)), pair: None };
            let rect = if n == root { window } else { rect };
            let o = Old { name, rect, picture };
            if n == root { root_old = Some(o) } else { old.push(o) }
        }
        self.frame.vt.hidden.clear();
        self.frame.vt_changed();
        self.vt.state = Some(State::Captured { old, root: root_old });
    }

    /// End the running view transition now (like `skipTransition()`): its
    /// parts go and the new state shows. False when none runs. From C:
    /// `rfSkipViewTransition`.
    pub fn skip_view_transition(&mut self) -> bool {
        match self.vt.state.take() {
            None => false,
            Some(State::Captured { .. }) => true,
            Some(State::Running { overlay, .. }) => {
                let _ = self.destroy(overlay);
                self.frame.vt = Paint::default();
                self.frame.vt_changed();
                true
            }
        }
    }

    /// A view transition was started and has not ended.
    pub fn view_transition_active(&self) -> bool {
        self.vt.state.is_some()
    }

    /// The nodes that show and have a view transition name, in tree order:
    /// (name, node). The root is `root` unless it says `none`. A name that
    /// comes twice counts once (the first node).
    fn named_nodes(&self, root: NodeId) -> Vec<(Arc<str>, NodeId)> {
        let atom = self.ctx.lookup_atom("view-transition-name");
        let overlay = match &self.vt.state {
            Some(State::Running { overlay, .. }) => *overlay,
            _ => NodeId::NULL,
        };
        let name_of = |n: NodeId| -> Option<Arc<str>> {
            let a = atom?;
            let v = self.ctx.get_set(n, a).or_else(|| self.frame.sheet_value(n, a))?;
            let s = v.as_str()?.trim();
            (!s.is_empty() && s != "none" && s != "auto").then(|| Arc::from(s))
        };
        let mut out: Vec<(Arc<str>, NodeId)> = Vec::new();
        let root_name = match atom.and_then(|a| self.ctx.get_set(root, a).or_else(|| self.frame.sheet_value(root, a))).and_then(Value::as_str).map(str::trim) {
            Some("none") => None,
            Some(s) if !s.is_empty() => Some(Arc::from(s)),
            _ => Some(Arc::from("root")),
        };
        if let Some(name) = root_name {
            out.push((name, root));
        }
        let Some(r) = self.ctx.node(root) else { return out };
        let mut stack: Vec<NodeId> = r.children.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if n == overlay {
                continue;
            }
            // (nothing below `display: none` shows)
            let Some(l) = self.frame.layout(n) else { continue };
            if l.style.layout.display == rf_layout::Display::None {
                continue;
            }
            if let Some(name) = name_of(n) {
                // (a name that comes twice: the second node takes no part)
                if !out.iter().any(|(m, _)| *m == name) {
                    out.push((name, n));
                }
            }
            if let Some(node) = self.ctx.node(n) {
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    /// In `update`, after the layout: a transition whose pictures are taken
    /// gets its parts. True when it did (the caller styles them in one
    /// more pass).
    pub(crate) fn view_transition_begin(&mut self) -> bool {
        if !cfg!(feature = "animations") || !matches!(self.vt.state, Some(State::Captured { .. })) {
            return false;
        }
        let Some(State::Captured { old, root: root_old }) = self.vt.state.take() else { return false };
        let Some(root) = self.ctx.root() else { return false };
        let named = self.named_nodes(root);
        for ty in PART_TYPES {
            if self.ctx.lookup_atom(ty).and_then(|a| self.ctx.registry().find(a)).is_none() {
                let _ = self.ctx.derive_type(ty, "box", "A part of a view transition (Ui::start_view_transition).", &[]);
            }
        }
        // the groups: the old ones in their order, then the new ones
        let mut groups: Vec<Group> = Vec::new();
        if let Some(o) = &root_old {
            let new = named.iter().find(|(_, n)| *n == root).map(|(_, n)| (*n, o.rect));
            groups.push((o.name.clone(), Some(o), new));
        }
        for o in &old {
            let new = named.iter().find(|(m, n)| *m == o.name && *n != root).and_then(|(_, n)| Some((*n, self.screen_rect(*n)?)));
            groups.push((o.name.clone(), Some(o), new));
        }
        for (m, n) in &named {
            if *n != root && !groups.iter().any(|g| g.0 == *m)
                && let Some(r) = self.screen_rect(*n)
            {
                groups.push((m.clone(), None, Some((*n, r))));
            }
        }
        if groups.is_empty() {
            return false;
        }
        // the rules of this transition: first in the cascade, so the app's win
        let mut css = String::from(BASE_CSS);
        let px = |v: f32| format!("{v:.3}px");
        for (i, (name, o, new)) in groups.iter().enumerate() {
            let q = quoted(name);
            let end = new.map(|n| n.1).or(o.map(|o| o.rect)).unwrap_or_default();
            let anim = match (o, new) {
                (Some(o), Some(_)) => {
                    let r = o.rect;
                    css.push_str(&format!("@keyframes -ua-view-transition-group-anim-{i} {{ from {{ width: {}; height: {}; transform: translate({}, {}) }} }}\n", px(r.width), px(r.height), px(r.x), px(r.y)));
                    format!("-ua-view-transition-group-anim-{i}")
                }
                _ => "none".to_string(),
            };
            css.push_str(&format!(
                "view-transition-group[view-transition-name={q}] {{ width: {}; height: {}; transform: translate({}, {}); animation-name: {anim} }}\n",
                px(end.width),
                px(end.height),
                px(end.x),
                px(end.y)
            ));
            if let Some(o) = o {
                css.push_str(&format!("view-transition-old[view-transition-name={q}] {{ aspect-ratio: {} / {} }}\n", o.picture.size.0.max(0.01), o.picture.size.1.max(0.01)));
            }
            if let Some((_, r)) = new {
                css.push_str(&format!("view-transition-new[view-transition-name={q}] {{ aspect-ratio: {} / {} }}\n", r.width.max(0.01), r.height.max(0.01)));
            }
        }
        match rf_markup::parse_stylesheet(&css) {
            Ok(sheet) => self.put_first_stylesheet(SHEET, Arc::new(sheet)),
            Err(e) => {
                self.frame.warn(format!("view transition: its rules cannot be read: {}", e.first().map_or("", |d| d.message.as_str())));
                return false;
            }
        }
        // the parts, in the top layer
        let Ok(overlay) = self.add(Some(root), "view-transition", "") else { return false };
        let atom = self.ctx.intern("view-transition-name");
        let mut paint = Paint::default();
        let mut live = Vec::new();
        for (name, o, new) in &groups {
            let part = |ui: &mut Ui, parent: NodeId, ty: &str| -> Option<NodeId> {
                let n = ui.add(Some(parent), ty, "").ok()?;
                let _ = ui.ctx.set(n, atom, Value::String(name.clone()));
                Some(n)
            };
            let Some(group) = part(self, overlay, "view-transition-group") else { continue };
            let Some(pair) = part(self, group, "view-transition-image-pair") else { continue };
            let old_part = o.and_then(|o| Some((part(self, pair, "view-transition-old")?, o)));
            let new_part = new.and_then(|(node, _)| Some((part(self, pair, "view-transition-new")?, node)));
            if let Some((n, o)) = old_part {
                // (the window's new state is drawn live under its old picture: no pair)
                let pair = new_part.filter(|(_, node)| *node != root).map(|(p, _)| p);
                paint.pictures.insert(n, Picture { pair, ..o.picture.clone() });
            }
            if let Some((n, node)) = new_part
                && node != root
            {
                live.push((n, node));
                paint.hidden.insert(node);
            }
        }
        self.frame.vt = paint;
        self.frame.vt_changed();
        self.vt.state = Some(State::Running { overlay, live, styled: false });
        true
    }

    /// In `update`, before the styles: a transition whose parts moved and
    /// rest now ends.
    pub(crate) fn view_transition_tick(&mut self) {
        let now = self.animation_time();
        let Some(State::Running { overlay, styled, .. }) = &mut self.vt.state else { return };
        let overlay = *overlay;
        if self.ctx.node(overlay).is_none() {
            self.vt.state = None;
            self.frame.vt = Paint::default();
            self.frame.vt_changed();
            return;
        }
        if !*styled {
            *styled = true;
            return;
        }
        if !self.frame.moves_under(&self.ctx, overlay, now) {
            self.skip_view_transition();
        }
    }

    /// Before a display list is made: the new pictures of the named nodes,
    /// as they are now.
    pub(crate) fn view_transition_paint(&mut self) {
        let Some(State::Running { live, .. }) = &self.vt.state else { return };
        let live = live.clone();
        for (part, node) in live {
            let Some(size) = self.frame.layout(node).map(|l| (l.rect.width, l.rect.height)) else {
                self.frame.vt.pictures.remove(&part);
                continue;
            };
            if let Ok(list) = self.node_display_list(node) {
                self.frame.vt.pictures.insert(part, Picture { list: Arc::new(list), size, cache: None, pair: None });
            }
        }
        self.frame.repaint();
    }

    /// A view transition runs: the app draws again.
    pub(crate) fn view_transition_running(&self) -> bool {
        self.vt.state.is_some()
    }
}
