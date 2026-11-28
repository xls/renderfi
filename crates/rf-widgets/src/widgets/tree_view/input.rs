//! What the user does in a tree-view: pointer, keys, renaming and drag
//! and drop.

use super::{Drag, DropPosition, ItemId, TreeEvent, TreeMove, TreeView, starts_any_case};
use crate::tree::{is, screen_rect};
use crate::widgets::{Widgets, action_for};
use renderfi::{Action, Atom, Error, Key, Modifiers, NodeId, Ui, Value, atoms};

/// Seconds the pointer rests on a closed item during a drag before it opens.
const AUTO_EXPAND: f64 = 0.6;
/// Distance from the top or bottom edge where a drag scrolls the view.
const EDGE: f32 = 24.0;
/// Fastest auto-scroll, in pixels per second.
const SCROLL_SPEED: f32 = 900.0;
/// Type-ahead forgets the typed letters after this many seconds.
const FIND_TIMEOUT: f64 = 1.0;

/// Which part of a row was hit.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Row,
    Twirl,
    Toggle(usize),
    /// A widget of a template row: the press is its own business.
    Widget,
}

impl TreeView {
    // ---- selection ------------------------------------------------------------------

    /// The active item and the selection, sorted: to see if they changed.
    fn selection_state(&self) -> (Option<ItemId>, Vec<ItemId>) {
        let mut sel = self.model.selection().to_vec();
        sel.sort_unstable();
        (self.model.active(), sel)
    }

    /// The visible row of the active item.
    fn active_index(&self) -> Option<usize> {
        self.model.active().and_then(|a| self.index_of(a))
    }

    /// Select the visible rows from the anchor to `to` (adding to the
    /// selection with `add`).
    fn select_range(&mut self, to: usize, add: bool) {
        let from = self.anchor.and_then(|a| self.index_of(a)).unwrap_or(to);
        if !add {
            self.model.clear_selection();
        }
        let (a, b) = (from.min(to), from.max(to));
        for i in (a..=b).filter(|&i| !self.rows[i].loading) {
            let id = self.rows[i].id;
            self.model.set_selected(id, true);
        }
    }

    /// A click (or press) on an item with modifiers, like in file managers.
    /// Returns true if the selection or the active item changed.
    fn select_by_pointer(&mut self, i: usize, mods: Modifiers) -> bool {
        let id = self.rows[i].id;
        let before = self.selection_state();
        if mods.shift {
            self.select_range(i, mods.ctrl);
        } else if mods.ctrl {
            let on = !self.model.is_selected(id);
            self.model.set_selected(id, on);
            self.anchor = Some(id);
        } else if self.model.is_selected(id) {
            // maybe the start of a drag of all selected items: wait for the click
            self.pending_click = Some(id);
        } else {
            self.model.select_only(id);
            self.anchor = Some(id);
        }
        self.model.set_active(Some(id));
        self.stale = true;
        before != self.selection_state()
    }

    /// Move the active item to row `i` by keyboard. Returns true if the
    /// selection or the active item changed.
    fn move_to(&mut self, i: usize, mods: Modifiers) -> bool {
        if self.rows.is_empty() {
            return false;
        }
        let mut i = i.min(self.rows.len() - 1);
        if self.rows[i].loading {
            // a loading row is not an item: the next row that is (or its parent)
            let forward = self.active_index().is_none_or(|a| i > a);
            i = if forward && i + 1 < self.rows.len() { i + 1 } else { i - 1 };
        }
        let id = self.rows[i].id;
        let before = self.selection_state();
        if mods.shift {
            if self.anchor.is_none() {
                self.anchor = self.model.active();
            }
            self.select_range(i, mods.ctrl);
        } else if !mods.ctrl {
            self.model.select_only(id);
            self.anchor = Some(id);
        }
        self.model.set_active(Some(id));
        self.reveal = Some(id);
        self.stale = true;
        before != self.selection_state()
    }

    /// Type-ahead: the next row (from the active one) whose label starts
    /// with the typed letters.
    fn find_next(&mut self, c: char, now: f64) -> Option<usize> {
        if now - self.find.1 > FIND_TIMEOUT {
            self.find.0.clear();
        }
        self.find.1 = now;
        self.find.0.extend(c.to_lowercase());
        // the same letter again goes to the next item with that letter
        let first = self.find.0.chars().next();
        let same = self.find.0.chars().all(|x| Some(x) == first);
        let text = if same { self.find.0.chars().next().unwrap().to_string() } else { self.find.0.clone() };
        let n = self.rows.len();
        let cur = self.active_index();
        let start = match cur {
            Some(i) if same => i + 1,
            Some(i) => i,
            None => 0,
        };
        (0..n).map(|k| (start + k) % n).find(|&i| !self.rows[i].loading && starts_any_case(&self.model.item(self.rows[i].id).label, &text))
    }

    // ---- drag and drop --------------------------------------------------------------

    /// Where dragged items would go with the pointer at screen `y`.
    fn drop_target(&self, ui: &Ui, rh: f32, y: f32) -> Option<(usize, DropPosition, TreeMove)> {
        let drag = self.drag.as_ref()?;
        let body = screen_rect(ui, self.body)?;
        let n = self.rows.len();
        if n == 0 {
            return None;
        }
        let local = y - body.y;
        let (i, pos) = if local >= n as f32 * rh {
            // below the last row: after the last top-level item
            let i = self.rows.iter().rposition(|v| v.depth == 0)?;
            (i, DropPosition::After)
        } else {
            let i = (local.max(0.0) / rh) as usize;
            let f = local / rh - i as f32;
            (i, if f < 0.25 { DropPosition::Before } else if f > 0.75 { DropPosition::After } else { DropPosition::Into })
        };
        // after an open item: before its first child
        let (target, position) = match pos {
            DropPosition::After if i + 1 < n && self.rows[i + 1].depth > self.rows[i].depth => (self.rows[i + 1].id, DropPosition::Before),
            _ => (self.rows[i].id, pos),
        };
        let m = TreeMove { items: drag.items.clone(), target, position };
        self.model.can_move(&m).then_some((i, pos, m))
    }

    /// Find the drop target again (the pointer or the rows moved).
    pub(super) fn retarget(&mut self, ui: &Ui, rh: f32, now: f64) {
        let Some((_, y)) = ui.pointer() else { return };
        let target = self.drop_target(ui, rh, y);
        // a closed item under the pointer opens after a while
        let closed = match &target {
            Some((i, DropPosition::Into, _)) if !self.rows[*i].loading => {
                let id = self.rows[*i].id;
                (self.has_children(id) && !self.is_open(id)).then_some(id)
            }
            _ => None,
        };
        let Some(d) = self.drag.as_mut() else { return };
        d.hover = match (closed, d.hover) {
            (Some(id), Some((h, t))) if h == id => Some((h, t)),
            (Some(id), _) => Some((id, now)),
            (None, _) => None,
        };
        let same = |a: &Option<(usize, DropPosition, TreeMove)>, b: &Option<(usize, DropPosition, TreeMove)>| a.as_ref().map(|t| (t.0, t.1)) == b.as_ref().map(|t| (t.0, t.1));
        if !same(&d.target, &target) {
            d.target = target;
            self.stale = true;
        }
    }
}

impl Widgets {
    /// Keys for a focused tree-view. Returns true if one was used.
    pub(crate) fn tree_key(&mut self, ui: &mut Ui, node: NodeId, key: &Key, mods: Modifiers) -> Result<bool, Error> {
        let Some(ti) = self.tree_index(node) else { return Ok(false) };
        // a key that a widget in a row did not use is not for the rows
        if ui.focused() != Some(node) {
            return Ok(false);
        }
        let tn = self.n.tree;
        let rh = {
            let t = &self.trees[ti];
            t.row_height(ui, &tn)
        };
        let now = ui.now();
        let t = &mut self.trees[ti];
        t.sync_rows();
        if t.rows.is_empty() {
            return Ok(false);
        }
        let n = t.rows.len();
        let cur = t.active_index();
        let page = ((ui.layout(node).map_or(rh, |l| l.rect.height) / rh) as usize).max(2) - 1;
        let changed = match key {
            Key::Up => t.move_to(cur.map_or(0, |i| i.saturating_sub(1)), mods),
            Key::Down => t.move_to(cur.map_or(0, |i| i + 1), mods),
            Key::Home => t.move_to(0, mods),
            Key::End => t.move_to(n - 1, mods),
            Key::PageUp => t.move_to(cur.map_or(0, |i| i.saturating_sub(page)), mods),
            Key::PageDown => t.move_to(cur.map_or(0, |i| i + page), mods),
            Key::Left | Key::Right => {
                let i = cur.unwrap_or(0);
                let id = t.rows[i].id;
                let (has, open) = (t.has_children(id), t.is_open(id));
                match (key, has, open) {
                    (Key::Left, true, true) | (Key::Right, true, false) => {
                        self.tree_toggle_row(ui, ti, i, *key == Key::Right, mods.shift);
                        false
                    }
                    _ if cur.is_none() => t.move_to(0, Modifiers::default()),
                    (Key::Right, true, true) => t.move_to(i + 1, Modifiers::default()),
                    (Key::Left, _, _) => match t.model.parent(id).and_then(|p| t.index_of(p)) {
                        Some(p) => t.move_to(p, Modifiers::default()),
                        None => false,
                    },
                    _ => false,
                }
            }
            Key::Char(' ') if mods.ctrl || cur.is_some_and(|i| !t.model.is_selected(t.rows[i].id)) => {
                let Some(i) = cur else { return Ok(false) };
                let id = t.rows[i].id;
                let on = !t.model.is_selected(id);
                t.model.set_selected(id, on);
                t.stale = true;
                true
            }
            Key::Char('a') if mods.ctrl => {
                for i in (0..n).filter(|&i| !t.rows[i].loading) {
                    let id = t.rows[i].id;
                    t.model.set_selected(id, true);
                }
                t.stale = true;
                true
            }
            Key::Char('*') => {
                // open every sibling of the active item (WAI-ARIA)
                let Some(id) = t.model.active() else { return Ok(false) };
                let siblings: Vec<ItemId> = t.model.children_of(t.model.parent(id)).to_vec();
                for s in siblings {
                    let t = &self.trees[ti];
                    if let Some(i) = t.index_of(s).filter(|_| t.has_children(s) && !t.is_open(s)) {
                        self.tree_toggle_row(ui, ti, i, true, false);
                    }
                }
                false
            }
            Key::Enter => {
                let Some(id) = t.model.active() else { return Ok(false) };
                self.tree_emit_item(ui, ti, tn.on_activate, "activate", TreeEvent::Activate { item: id }, id);
                false
            }
            Key::F(2) => {
                let Some(id) = t.model.active() else { return Ok(false) };
                self.start_rename(ui, ti, id)?;
                return Ok(true);
            }
            Key::Char(c) if !mods.ctrl && !mods.alt && !mods.logo && !c.is_control() && *c != ' ' => match t.find_next(*c, now) {
                Some(i) => t.move_to(i, Modifiers::default()),
                None => false,
            },
            _ => return Ok(false),
        };
        self.changed_selection(ui, ti, changed);
        self.tree_frame(ui, ti).map(|_| true)
    }

    /// Send `on-change` when `changed`.
    fn changed_selection(&mut self, ui: &Ui, ti: usize, changed: bool) -> bool {
        if changed {
            self.tree_emit(ui, ti, atoms::ON_CHANGE, "change", TreeEvent::Select, None);
        }
        changed
    }

    /// Open or close the item of row `i` for the user (`all`: everything
    /// inside it too): it slides, and `on-expand` is sent.
    pub(super) fn tree_toggle_row(&mut self, ui: &Ui, ti: usize, i: usize, open: bool, all: bool) {
        let t = &mut self.trees[ti];
        let item = t.rows[i].id;
        t.set_row_open(i, open, all);
        let tn = self.n.tree;
        self.tree_emit_item(ui, ti, tn.on_expand, if open { "expand" } else { "collapse" }, TreeEvent::Expand { item, open }, item);
    }

    /// Queue an action of tree `ti` whose payload is the id of `item`.
    pub(super) fn tree_emit_item(&mut self, ui: &Ui, ti: usize, prop: Atom, event: &'static str, detail: TreeEvent, item: ItemId) {
        let at = self.out.len();
        self.tree_emit(ui, ti, prop, event, detail, None);
        if let Some(a) = self.out.get_mut(at) {
            a.payload = Value::Int(item.0 as i64);
        }
    }

    /// Queue an action of tree `ti` named by its property `prop`, and keep
    /// `event` for [`Widgets::tree_event`].
    pub(super) fn tree_emit(&mut self, ui: &Ui, ti: usize, prop: Atom, event: &'static str, detail: TreeEvent, at: Option<(f32, f32)>) {
        let t = &mut self.trees[ti];
        if let Some(mut a) = action_for(ui, t.node, prop, event) {
            if let Some((x, y)) = at {
                (a.x, a.y) = (x, y);
            }
            t.event = Some(detail);
            self.out.push(a);
        }
    }

    /// Pointer actions of the rows and the empty space of a tree-view.
    pub(crate) fn tree_pointer(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let tn = self.n.tree;
        let Some(view) = crate::tree::closest(ui, a.node, tn.view) else { return Ok(()) };
        let Some(ti) = self.tree_index(view) else { return Ok(()) };
        self.trees[ti].sync_rows();
        // which row and part
        let in_widget = self.tree_row_widget(ui, ti, a.target, a.node);
        let hit = {
            let t = &self.trees[ti];
            t.slot_by_node(a.node).map(|(slot, i)| {
                let part = if a.target != a.node && is(ui, a.target, tn.twirl) {
                    Part::Twirl
                } else if let Some(k) = slot.toggles.iter().position(|&n| n == a.target) {
                    Part::Toggle(k)
                } else if in_widget {
                    Part::Widget
                } else {
                    Part::Row
                };
                (i, part)
            })
        };
        let rh = self.trees[ti].row_height(ui, &tn);
        let now = ui.now();
        match (a.event, hit) {
            ("press", Some((i, part))) => {
                let t = &mut self.trees[ti];
                t.pending_click = None;
                t.pressed = None;
                self.commit_rename(ui)?;
                let t = &mut self.trees[ti];
                if i >= t.rows.len() {
                    return Ok(());
                }
                use renderfi::PointerButton::{Primary, Secondary};
                match (a.button, part) {
                    (Primary, Part::Twirl) => {
                        let open = t.is_open(t.rows[i].id);
                        self.tree_toggle_row(ui, ti, i, !open, a.mods.shift);
                    }
                    (Primary, Part::Toggle(_) | Part::Widget) => {}
                    (Primary, Part::Row) => {
                        t.pressed = Some(t.rows[i].id);
                        let changed = t.select_by_pointer(i, a.mods);
                        self.changed_selection(ui, ti, changed);
                    }
                    (Secondary, _) => {
                        // right-click: the item becomes the selection unless it is in it
                        let id = t.rows[i].id;
                        let changed = if t.model.is_selected(id) {
                            false
                        } else {
                            t.select_by_pointer(i, Modifiers::default())
                        };
                        self.changed_selection(ui, ti, changed);
                        self.tree_emit(ui, ti, tn.on_context_menu, "context-menu", TreeEvent::ContextMenu { item: Some(id) }, Some((a.x, a.y)));
                    }
                    _ => {}
                }
            }
            // a screen reader opens or closes a row (rf_access::EXPAND)
            (event @ ("expand" | "collapse"), Some((i, _))) => {
                let t = &self.trees[ti];
                let id = t.rows[i].id;
                let open = event == "expand";
                if t.has_children(id) && t.is_open(id) != open {
                    self.tree_toggle_row(ui, ti, i, open, false);
                }
            }
            // a press on a loading row, or on the column headers (a click
            // there sorts; it keeps the selection)
            ("press", None) if a.node != view || self.trees[ti].header.is_some_and(|h| crate::tree::inside(ui, a.target, h)) => {}
            ("press", None) => {
                // empty space below the rows
                self.commit_rename(ui)?;
                let t = &mut self.trees[ti];
                if a.button == renderfi::PointerButton::Primary && !a.mods.ctrl && !a.mods.shift && !t.model.selection().is_empty() {
                    t.model.clear_selection();
                    t.stale = true;
                    self.changed_selection(ui, ti, true);
                } else if a.button == renderfi::PointerButton::Secondary {
                    self.tree_emit(ui, ti, tn.on_context_menu, "context-menu", TreeEvent::ContextMenu { item: None }, Some((a.x, a.y)));
                }
            }
            ("click", Some((i, part))) => {
                let t = &mut self.trees[ti];
                let pending = t.pending_click.take();
                if i >= t.rows.len() {
                    return Ok(());
                }
                let id = t.rows[i].id;
                match part {
                    Part::Toggle(k) if k < t.model.toggles.len() => {
                        let on = !t.model.flag(id, k);
                        t.model.set_flag(id, k, on);
                        t.stale = true;
                        self.tree_emit(ui, ti, tn.on_toggle, "toggle", TreeEvent::Toggle { item: id, toggle: k, on }, None);
                    }
                    Part::Row if pending == Some(id) => {
                        let changed = t.model.selection() != [id];
                        t.model.select_only(id);
                        t.anchor = Some(id);
                        t.stale = true;
                        self.changed_selection(ui, ti, changed);
                    }
                    _ => {}
                }
            }
            ("double-click", Some((i, Part::Row))) => {
                let t = &self.trees[ti];
                if let Some(v) = t.rows.get(i) {
                    let id = v.id;
                    // with on-activate a double-click activates, else it renames
                    if action_for(ui, t.node, tn.on_activate, "activate").is_some() {
                        self.tree_emit_item(ui, ti, tn.on_activate, "activate", TreeEvent::Activate { item: id }, id);
                    } else {
                        self.start_rename(ui, ti, id)?;
                    }
                }
            }
            ("drag-start", _) => {
                let t = &mut self.trees[ti];
                t.pending_click = None;
                if t.pressed.take().is_some() {
                    // drop targets need every row where it rests
                    t.slides.clear();
                    let sel = t.model.selected();
                    let items: Vec<ItemId> = sel.iter().copied().filter(|&i| !sel.iter().any(|&o| o != i && t.model.is_inside(i, o))).collect();
                    if !items.is_empty() {
                        t.drag = Some(Drag { items, target: None, hover: None, last: now, wake: None });
                        t.retarget(ui, rh, now);
                    }
                }
            }
            ("drag", _) => self.trees[ti].retarget(ui, rh, now),
            ("drag-end", _) => {
                let t = &mut self.trees[ti];
                t.retarget(ui, rh, now);
                if let Some(d) = t.drag.take() {
                    t.stale = true;
                    if let Some((_, _, m)) = d.target {
                        self.tree_emit(ui, ti, tn.on_move, "move", TreeEvent::Move(m), None);
                    }
                }
            }
            ("drag-cancel", _) => {
                let t = &mut self.trees[ti];
                if t.drag.take().is_some() {
                    t.stale = true;
                }
            }
            _ => {}
        }
        self.tree_frame(ui, ti).map(|_| ())
    }

    /// While dragging: scroll near the edges and open closed items the
    /// pointer rests on. Returns true if something changed.
    pub(crate) fn drag_frame(&mut self, ui: &mut Ui, ti: usize, now: f64) -> bool {
        let tn = self.n.tree;
        let t = &mut self.trees[ti];
        let Some(d) = t.drag.as_mut() else { return false };
        let dt = (now - d.last).clamp(0.0, 0.05) as f32;
        d.last = now;
        let hover = d.hover;
        let rh = t.row_height(ui, &tn);
        let mut changed = false;
        let mut near_edge = false;
        // auto-scroll
        if let (Some((_, y)), Some(r)) = (ui.pointer(), screen_rect(ui, t.node)) {
            let near_top = EDGE - (y - r.y);
            let near_bottom = EDGE - (r.y + r.height - y);
            let speed = if near_top > 0.0 { -near_top.min(EDGE) } else if near_bottom > 0.0 { near_bottom.min(EDGE) } else { 0.0 } / EDGE * SCROLL_SPEED;
            near_edge = speed != 0.0;
            if speed != 0.0 && dt > 0.0 {
                let (sx, sy) = ui.scroll_offset(t.node);
                ui.set_scroll_offset(t.node, sx, sy + speed * dt);
                changed |= ui.scroll_offset(t.node).1 != sy;
            }
        }
        // auto-expand
        if let Some((id, since)) = hover
            && now - since >= AUTO_EXPAND
            && let Some(i) = t.index_of(id)
        {
            if let Some(d) = t.drag.as_mut() {
                d.hover = None;
            }
            self.tree_toggle_row(ui, ti, i, true, false);
            changed = true;
        }
        let t = &mut self.trees[ti];
        if changed {
            let r = t.refresh(ui, &tn);
            debug_assert!(r.is_ok(), "tree-view: {r:?}");
            t.retarget(ui, rh, now);
        }
        // the next frame: soon while scrolling, else when a closed item opens
        if let Some(d) = t.drag.as_mut() {
            let edge = near_edge.then_some(now + 1.0 / 60.0);
            d.wake = edge.into_iter().chain(d.hover.map(|(_, since)| since + AUTO_EXPAND)).reduce(f64::min);
        }
        self.tree_after(ui, ti);
        changed
    }

    /// When a dragging tree-view needs the next frame without input.
    pub(crate) fn trees_wake_at(&self) -> Option<f64> {
        // a slide wants the next frame soon (120 frames a second)
        let slides = self.trees.iter().filter(|t| !t.slides.is_empty()).map(|t| t.clock + 1.0 / 120.0);
        self.trees.iter().filter_map(|t| t.drag.as_ref()?.wake).chain(slides).reduce(f64::min)
    }

    /// True while a tree-view has the focus, so plain letters are for its
    /// type-ahead and not for shortcuts.
    pub(crate) fn tree_focused(&self, ui: &Ui) -> bool {
        ui.focused().is_some_and(|f| self.tree_index(f).is_some())
    }

    // ---- renaming -------------------------------------------------------------------

    /// Show the rename field on `item`'s row with its label selected.
    pub(crate) fn start_rename(&mut self, ui: &mut Ui, ti: usize, item: ItemId) -> Result<(), Error> {
        self.commit_rename(ui)?;
        self.commit_edit(ui)?;
        let t = &mut self.trees[ti];
        t.sync_rows();
        if !t.model.contains(item) || t.index_of(item).is_none() {
            return Ok(());
        }
        t.renaming = Some(item);
        t.reveal = Some(item);
        t.stale = true;
        let label = t.model.item(item).label.clone();
        ui.set(t.editor, atoms::TEXT, label)?;
        let (editor, node) = (t.editor, t.node);
        self.tree_frame(ui, ti)?;
        ui.focus(Some(editor));
        self.rename = Some(node);
        Ok(())
    }

    /// Keep the typed name (Enter, or the field lost the keyboard).
    pub(crate) fn commit_rename(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(ti) = self.rename.and_then(|n| self.tree_index(n)) else {
            self.rename = None;
            return Ok(());
        };
        let t = &self.trees[ti];
        let Some(id) = t.renaming else { return self.end_rename(ui) };
        let typed = match ui.get(t.editor, atoms::TEXT)? {
            Value::String(s) => s.trim().to_string(),
            _ => String::new(),
        };
        self.end_rename(ui)?;
        let t = &mut self.trees[ti];
        if typed.is_empty() || !t.model.contains(id) || t.model.item(id).label == typed {
            return Ok(());
        }
        let old = std::mem::replace(&mut t.model.item_mut(id).label, typed);
        t.stale = true;
        let tn = self.n.tree;
        self.tree_emit(ui, ti, tn.on_rename, "rename", TreeEvent::Rename { item: id, old }, None);
        self.tree_frame(ui, ti).map(|_| ())
    }

    /// Throw the typed name away (Escape).
    pub(crate) fn cancel_rename(&mut self, ui: &mut Ui) {
        let r = self.end_rename(ui);
        debug_assert!(r.is_ok(), "cancel rename: {r:?}");
    }

    /// Hide the rename field; the keyboard goes back to the tree-view.
    fn end_rename(&mut self, ui: &mut Ui) -> Result<(), Error> {
        let Some(ti) = self.rename.take().and_then(|n| self.tree_index(n)) else { return Ok(()) };
        let t = &mut self.trees[ti];
        t.renaming = None;
        t.stale = true;
        if ui.focused() == Some(t.editor) || ui.editing() == Some(t.editor) {
            ui.focus(Some(t.node));
        }
        self.tree_frame(ui, ti).map(|_| ())
    }

    /// Keep the typed name when the field lost the keyboard (a click
    /// elsewhere, Tab). Returns true if renaming ended.
    pub(crate) fn rename_ended(&mut self, ui: &mut Ui) -> bool {
        let Some(tree) = self.rename else { return false };
        let editor = self.tree_index(tree).map(|i| self.trees[i].editor);
        if editor.is_some() && ui.editing() == editor {
            return false;
        }
        let r = self.commit_rename(ui);
        debug_assert!(r.is_ok(), "commit rename: {r:?}");
        true
    }
}
