//! Selecting the text of plain text nodes (not fields) with the mouse, as
//! the CSS `user-select` property allows, and copying it.
//!
//! The model: a selection runs in tree order from one point in a text node
//! to a point in the same or a later text node. Every text node between
//! the two whose `user-select` lets it be selected is selected, the first
//! and the last one in part. A text node is one unit: its spans take the
//! node's value. Text fields (`input`, `textarea`) keep their own
//! selection (edit.rs), whatever `user-select` says.
//!
//! `user-select` is inherited. `auto` (the default) takes the value from
//! above; at the top it means `none`: selection is opt-in, and a node (or
//! a node above it) sets `text`, `all` or `contain` to allow it. The HTML
//! preset sets `text` on `:root`, so a ported page selects as in a browser. Widget chrome (buttons, menus,
//! tabs, rows ...) sets `none` as a default of its node type (rf-widgets).
//! `none` stops it below (a child can set `text` again). `all` selects the
//! whole box with one click, and a selection that reaches into the box
//! takes all of it. A selection that starts inside a `contain` box stays
//! inside it.
//!
//! Native widgets take part (native.rs, `NativeWidget::selectable`): one
//! that is selected as a whole is one unit in the selection, like a text
//! node with one character; one that shows text of its own is like a text
//! node. The same `user-select` rules decide for them, the same press,
//! drag, Select All and copy work on them, and the engine paints the
//! selection. So a widget does not write this again.
//!
//! A press on text looks up the values of the pressed node and the nodes
//! above it; only a selection walks the text nodes.

use crate::input::{DOUBLE_CLICK_TIME, DRAG_THRESHOLD, Modifiers};
use crate::{NodeId, Ui, atoms};
use rf_core::{Atom, Value};
use rf_text::TextLayout;
use rf_util::FastMap;
use std::sync::Arc;

/// A place in the text: (text node, byte offset in its laid-out text).
type Point = (NodeId, usize);

/// A selection of plain text (see the module documentation).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextSelection {
    /// What the press selected (a point, a word, a whole node): it stays
    /// selected while a drag extends the selection either way.
    first: (Point, Point),
    /// Where the drag is now.
    focus: Point,
    /// `user-select: contain`: the selection stays inside this node.
    pub within: Option<NodeId>,
    /// The mouse button is down: moves extend the selection.
    pub dragging: bool,
}

/// What `user-select` gives a node, with what it inherits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    /// The value in effect: `auto` (nothing set here or above: not
    /// selectable, selection is opt-in; the HTML preset sets `text` on
    /// `:root` as browsers do),
    /// `text`, `none`, `all` or `contain`.
    value: Atom,
    /// The outermost node with `all` at or above the node.
    all: Option<NodeId>,
    /// The nearest node with `contain` at or above the node.
    contain: Option<NodeId>,
}

impl Rule {
    const TOP: Rule = Rule { value: atoms::AUTO, all: None, contain: None };

    /// The rule of `node`, a child of a node with this rule. `own`: the
    /// value set on the node (or by a sheet).
    fn child(self, node: NodeId, own: Option<Atom>) -> Rule {
        let mut r = self;
        match own {
            None | Some(atoms::AUTO) => {}
            Some(v) => r.value = v,
        }
        if own == Some(atoms::ALL) && r.all.is_none() {
            r.all = Some(node);
        }
        if own == Some(atoms::CONTAIN) {
            r.contain = Some(node);
        }
        r
    }

    fn selectable(&self) -> bool {
        self.value != atoms::NONE && self.value != atoms::AUTO
    }
}

impl Ui {
    /// The `user-select` set on `node`, given to it by a sheet, or a
    /// default of its node type (widget chrome says `none`).
    fn own_user_select(&self, node: NodeId) -> Option<Atom> {
        match self.ctx.get_set(node, atoms::USER_SELECT).or_else(|| self.frame.sheet_value(node, atoms::USER_SELECT)) {
            Some(Value::Atom(a)) => Some(*a),
            Some(_) => None,
            None => match self.ctx.type_default(node, atoms::USER_SELECT) {
                Some(Value::Atom(a)) => Some(a),
                _ => None,
            },
        }
    }

    /// True when the user can select the text of `node` with the mouse:
    /// a plain text node (or a native widget that offers a selection)
    /// whose `user-select` is not `none`, and no `on-drag` above it (a
    /// press there starts a drag). The mouse cursor `auto` is the text
    /// cursor over such text.
    pub(crate) fn text_selectable(&self, node: NodeId) -> bool {
        if self.unit_len(node).is_none() || self.press_drags(node) {
            return false;
        }
        // the nearest value that is not `auto` decides (no list needed)
        let mut cur = Some(node);
        while let Some(n) = cur {
            match self.own_user_select(n) {
                None | Some(atoms::AUTO) => {}
                Some(v) => return v != atoms::NONE,
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        // nothing set anywhere: selection is opt-in
        false
    }

    /// A press on `node` starts a drag: it or a node above it has `on-drag`
    /// `on-pan`, `on-swipe` or `draggable` (HTML). Such a press does not
    /// select text.
    fn press_drags(&self, node: NodeId) -> bool {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.handler_of(n, atoms::ON_DRAG).is_some() || self.handler_of(n, atoms::ON_PAN).is_some() || self.handler_of(n, atoms::ON_SWIPE).is_some() || self.ctx.get_set(n, atoms::DRAGGABLE) == Some(&Value::Bool(true)) {
                return true;
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        false
    }

    /// The rule of `node`, from the values on it and above it.
    fn user_select_rule(&self, node: NodeId) -> Rule {
        let mut chain = Vec::new();
        let mut cur = Some(node);
        while let Some(n) = cur {
            chain.push(n);
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        chain.iter().rev().fold(Rule::TOP, |r, &n| r.child(n, self.own_user_select(n)))
    }

    /// The laid-out text of a plain text node (not a field, not hidden).
    fn plain_text(&self, node: NodeId) -> Option<&Arc<TextLayout>> {
        let l = self.frame.layout(node)?;
        if l.field.is_some() || l.style.layout.display == rf_layout::Display::None {
            return None;
        }
        l.text.as_ref()
    }

    /// How long the selectable content of `node` is: the laid-out text of a
    /// plain text node, or what a native widget offers (native.rs). None:
    /// the node has nothing to select.
    fn unit_len(&self, node: NodeId) -> Option<usize> {
        match self.plain_text(node) {
            Some(t) => Some(t.text_len),
            None => self.native_select_len(node).filter(|_| self.frame.layout(node).is_some_and(|l| l.style.layout.display != rf_layout::Display::None)),
        }
    }

    /// The text nodes at and below `top` in tree order, with their rules
    /// and text lengths. Hidden subtrees are left out.
    fn text_nodes(&self, top: NodeId) -> Vec<(NodeId, Rule, usize)> {
        let above = self.ctx.node(top).and_then(|n| n.parent).map_or(Rule::TOP, |p| self.user_select_rule(p));
        let mut out = Vec::new();
        let mut stack = vec![(top, above)];
        while let Some((n, parent)) = stack.pop() {
            let Some(l) = self.frame.layout(n) else { continue };
            if l.style.layout.display == rf_layout::Display::None {
                continue;
            }
            let rule = parent.child(n, self.own_user_select(n));
            if let Some(len) = self.unit_len(n) {
                out.push((n, rule, len));
            }
            if let Some(x) = self.ctx.node(n) {
                stack.extend(x.children.iter().rev().map(|&c| (c, rule)));
            }
        }
        out
    }

    /// The offset in the text of `node` under the window point (x, y).
    fn text_point(&self, node: NodeId, x: f32, y: f32) -> usize {
        let Some(t) = self.plain_text(node) else { return self.native_select_at(node, x, y) };
        let (px, py) = self.frame.point_in(&self.ctx, &self.input.scroll, node, x, y);
        // (vertical text: the point on its horizontal lines)
        let (px, py) = match self.frame.layout(node) {
            Some(l) => crate::frame::text_point((l.content.width, l.content.height), &l.style.text, px, py),
            None => (px, py),
        };
        t.hit(px, py).0
    }

    /// The text a text node lays out, as one string (the offsets of its
    /// layout are offsets in it).
    fn laid_text(&self, node: NodeId) -> String {
        if self.plain_text(node).is_none() {
            return self.native_select_text(node);
        }
        self.frame.laid_text(&self.ctx, node, self.languages.active_table())
    }

    /// The primary button went down on `hit`, not on a text field: start
    /// a text selection when the text there can be selected, else drop the
    /// one there is. A second click selects a word, a third the whole
    /// text node; Shift extends the selection there is.
    pub(crate) fn text_select_down(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) {
        let old = self.input.text_sel.take();
        // a press that can start an `on-drag` drag or a drag scroll
        // (`scroll-drag: mouse`) does not select, nor does a finger or a pen
        let start = hit.filter(|&n| self.unit_len(n).is_some() && !self.press_drags(n) && !self.drag_scroll_armed() && self.input.press_kind == crate::PointerKind::Mouse).map(|n| (n, self.user_select_rule(n))).filter(|(_, r)| r.selectable());
        let Some((n, rule)) = start else {
            if old.is_some() {
                self.apply_text_selection();
            }
            return;
        };
        let at = self.text_point(n, x, y);
        let now = self.now();
        let clicks = match self.input.text_clicks {
            Some((m, c, t, (px, py))) if m == n && now - t <= DOUBLE_CLICK_TIME && (x - px).hypot(y - py) <= DRAG_THRESHOLD => c % 3 + 1,
            _ => 1,
        };
        self.input.text_clicks = Some((n, clicks, now, (x, y)));
        let len = self.unit_len(n).unwrap_or(0);
        let (a, z) = match clicks {
            // (a widget that is selected as a whole: any press takes all of it)
            _ if self.native_selects_whole(n) => (0, 1),
            2 => rf_text::words::word_at(&self.laid_text(n), at),
            3 => (0, len),
            _ => (at, at),
        };
        let mut sel = TextSelection { first: ((n, a), (n, z)), focus: (n, z), within: rule.contain, dragging: true };
        if let Some(old) = old.filter(|o| mods.shift && clicks == 1 && o.within == sel.within) {
            sel.first = old.first;
            sel.focus = (n, at);
        }
        self.input.text_sel = Some(sel);
        self.apply_text_selection();
    }

    /// The pointer moved while the button is down: extend the selection to
    /// the text under it (over other things it stays as it is).
    pub(crate) fn text_select_drag(&mut self, x: f32, y: f32) {
        let Some(s) = self.input.text_sel.filter(|s| s.dragging) else { return };
        let Some(n) = self.hit_test(x, y).filter(|&n| self.unit_len(n).is_some()) else { return };
        if s.within.is_some_and(|w| !self.ctx.tree().is_ancestor(w, n)) {
            return;
        }
        let focus = (n, self.text_point(n, x, y));
        if focus != s.focus {
            self.input.text_sel = Some(TextSelection { focus, ..s });
            self.apply_text_selection();
        }
    }

    /// The text node at the window point (x, y) when the user can select
    /// its text (see the module documentation). rf-widgets opens its edit
    /// menu (Copy, Select All) over it.
    pub fn selectable_text_at(&self, x: f32, y: f32) -> Option<NodeId> {
        self.hit_test(x, y).filter(|&n| self.text_selectable(n))
    }

    /// Select all plain text the user can select, as a browser's Select
    /// All: inside the nearest `user-select: contain` box around `near`,
    /// else in the whole UI. Text fields keep their own selection.
    pub fn select_all_text(&mut self, near: Option<NodeId>) {
        let within = near.and_then(|n| self.user_select_rule(n).contain);
        let Some(top) = within.or(self.ctx.root()) else { return };
        let list = self.text_nodes(top);
        let (Some(first), Some(last)) = (list.iter().find(|e| e.1.selectable()), list.iter().rfind(|e| e.1.selectable())) else { return };
        let start = (first.0, 0);
        self.input.text_sel = Some(TextSelection { first: (start, start), focus: (last.0, last.2), within, dragging: false });
        self.apply_text_selection();
    }

    /// Drop the selection of plain text.
    pub(crate) fn clear_text_selection(&mut self) {
        if self.input.text_sel.take().is_some() {
            self.apply_text_selection();
        }
    }

    /// Work out the selected part of every text node (`FrameState::selected`,
    /// which painting reads) from the selection.
    fn apply_text_selection(&mut self) {
        let mut out = FastMap::default();
        if let Some(s) = self.input.text_sel
            && let Some(top) = s.within.or(self.ctx.root())
        {
            let list = self.text_nodes(top);
            let index = |p: Point| list.iter().position(|e| e.0 == p.0).map(|i| (i, p.1.min(list[i].2)));
            if let (Some(f0), Some(f1), Some(q)) = (index(s.first.0), index(s.first.1), index(s.focus)) {
                // the press's selection stays; the drag adds to it on one side
                let (mut a, mut z) = if q < f0 { (q, f1) } else { (f0, q.max(f1)) };
                // a selection that reaches into an `all` box takes all of it
                if let Some(r) = list[a.0].1.all
                    && let Some(i) = list.iter().position(|e| e.1.all == Some(r))
                {
                    a = (i, 0);
                }
                if let Some(r) = list[z.0].1.all
                    && let Some(i) = list.iter().rposition(|e| e.1.all == Some(r))
                {
                    z = (i, list[i].2);
                }
                for (i, &(n, rule, len)) in list.iter().enumerate().take(z.0 + 1).skip(a.0) {
                    let from = if i == a.0 { a.1 } else { 0 };
                    let to = if i == z.0 { z.1 } else { len };
                    if rule.selectable() && from < to {
                        out.insert(n, (from, to));
                    }
                }
            }
        }
        if out != self.frame.selected {
            self.frame.selected = out;
            self.frame.invalidate_paint();
        }
    }

    /// The selected plain text in tree order, one line per text node, or
    /// `None` when none is selected.
    pub(crate) fn selected_plain_text(&self) -> Option<String> {
        let sel = self.text_selection();
        let part = |&(n, a, z): &(NodeId, usize, usize)| match self.plain_text(n) {
            Some(_) => self.laid_text(n).get(a..z).unwrap_or_default().to_string(),
            None => self.native_copy(n, a, z).map(|c| c.text).unwrap_or_default(),
        };
        (!sel.is_empty()).then(|| sel.iter().map(part).collect::<Vec<_>>().join("\n"))
    }

    /// The selected part of each text node that is not a field: (node,
    /// start byte, end byte), in tree order. Empty when nothing is
    /// selected. See [`Ui::selected_text`] for the text.
    pub fn text_selection(&self) -> Vec<(NodeId, usize, usize)> {
        if self.frame.selected.is_empty() {
            return Vec::new();
        }
        let Some(top) = self.input.text_sel.and_then(|s| s.within).or(self.ctx.root()) else { return Vec::new() };
        self.text_nodes(top).into_iter().filter_map(|(n, _, _)| self.frame.selected.get(&n).map(|&(a, z)| (n, a, z))).collect()
    }
}
