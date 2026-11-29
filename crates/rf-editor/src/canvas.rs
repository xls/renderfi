//! Editing with the pointer in the app's own picture: click to select,
//! drag a handle to resize, drag an element to move it.
//!
//! The canvas turns input into calls of the [`Editor`] and says what to
//! draw over the app ([`Canvas::marks`]): the engine draws those shapes
//! (`Ui::set_marks`) and knows nothing about editing. The same geometry
//! that is drawn is hit ([`handles`], [`handle_at`]).

use crate::Editor;
use renderfi::{Input, Key, Mark, NodeId, PointerButton, Rect, Ui};

/// The side of a handle's square.
const SIZE: f32 = 8.0;
/// A press becomes a drag after this many pixels.
const SLOP: f32 = 4.0;

const ACCENT: u32 = 0xFF4A_8CFF;
const PADDING: u32 = 0xFF6A_A84F;
const MARGIN: u32 = 0xFFE6_9138;
const GAP: u32 = 0xFFA1_5CE0;
const DROP: u32 = 0xFFFF_4081;

/// What a handle changes. Sides are 0 top, 1 right, 2 bottom, 3 left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    /// The right edge: the width.
    Width,
    /// The bottom edge: the height.
    Height,
    /// The bottom right corner: both.
    Size,
    Padding(usize),
    Margin(usize),
    /// The room between two items of a flex or grid container. `across`:
    /// the items are side by side (the handle moves left and right).
    Gap { across: bool },
}

/// One handle of the selected node: what it changes and where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    pub kind: HandleKind,
    pub node: NodeId,
    pub rect: Rect,
}

fn square(x: f32, y: f32, size: f32) -> Rect {
    Rect::new(x - size / 2.0, y - size / 2.0, size, size)
}

fn contains(r: Rect, x: f32, y: f32, grow: f32) -> bool {
    x >= r.x - grow && x < r.x + r.width + grow && y >= r.y - grow && y < r.y + r.height + grow
}

/// A computed style value as text.
fn css(ui: &Ui, node: NodeId, prop: &str) -> String {
    ui.computed(node, prop).map(|v| ui.format_value(&v)).unwrap_or_default().trim_matches('"').to_string()
}

fn number(ui: &Ui, node: NodeId, prop: &str) -> f32 {
    css(ui, node, prop).split_whitespace().next().and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

/// The boxes of the children of `node` that take part in its layout.
fn items(ui: &Ui, node: NodeId) -> Vec<Rect> {
    let children = ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default();
    children.iter().filter(|&&c| css(ui, c, "display") != "none" && css(ui, c, "position") != "absolute").filter_map(|&c| ui.box_model(c).map(|b| b.border)).collect()
}

/// The handles of `node`, in the order they are hit: the size, the
/// padding, the margin, then the gaps of a flex or grid container.
pub fn handles(ui: &Ui, node: NodeId) -> Vec<Handle> {
    let Some(b) = ui.box_model(node) else { return Vec::new() };
    let mut out = Vec::new();
    let mut add = |kind, rect| out.push(Handle { kind, node, rect });
    let r = b.border;
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    add(HandleKind::Size, square(right, bottom, SIZE));
    add(HandleKind::Width, square(right, r.y + r.height / 2.0, SIZE));
    add(HandleKind::Height, square(r.x + r.width / 2.0, bottom, SIZE));
    // padding on the content box's edges at a third, margin on the margin
    // box's edges at two thirds: they do not cover the size handles
    if r.width >= 6.0 * SIZE && r.height >= 4.0 * SIZE {
        let on = |r: Rect, part: f32| [(r.x + r.width * part, r.y), (r.x + r.width, r.y + r.height * part), (r.x + r.width * part, r.y + r.height), (r.x, r.y + r.height * part)];
        for (side, (x, y)) in on(b.content, 1.0 / 3.0).into_iter().enumerate() {
            add(HandleKind::Padding(side), square(x, y, SIZE - 2.0));
        }
        for (side, (x, y)) in on(b.margin, 2.0 / 3.0).into_iter().enumerate() {
            add(HandleKind::Margin(side), square(x, y, SIZE - 2.0));
        }
    }
    if matches!(css(ui, node, "display").as_str(), "flex" | "grid") {
        let list = items(ui, node);
        for pair in list.windows(2).take(32) {
            let (a, b) = (pair[0], pair[1]);
            if b.x >= a.x + a.width - 0.5 {
                let (top, low) = (a.y.max(b.y), (a.y + a.height).min(b.y + b.height));
                add(HandleKind::Gap { across: true }, square((a.x + a.width + b.x) / 2.0, (top + low) / 2.0, SIZE - 2.0));
            } else if b.y >= a.y + a.height - 0.5 {
                let (left, end) = (a.x.max(b.x), (a.x + a.width).min(b.x + b.width));
                add(HandleKind::Gap { across: false }, square((left + end) / 2.0, (a.y + a.height + b.y) / 2.0, SIZE - 2.0));
            }
        }
    }
    out
}

/// The handle at a window point (a little room around each counts).
pub fn handle_at(handles: &[Handle], x: f32, y: f32) -> Option<Handle> {
    handles.iter().copied().find(|h| contains(h.rect, x, y, 2.0))
}

/// The parent of `node` lays its children out in a row.
fn in_row(ui: &Ui, parent: NodeId) -> bool {
    css(ui, parent, "display") == "flex" && css(ui, parent, "flex-direction").starts_with("row")
}

/// The values of a node when a handle drag began.
#[derive(Clone, Copy, Debug)]
struct Start {
    x: f32,
    y: f32,
    size: (f32, f32),
    padding: [f32; 4],
    margin: [f32; 4],
    gap: f32,
    grow: f32,
}

/// What a handle writes for a pointer that moved by `dx`, `dy`: style
/// properties and their values.
///
/// The size goes to `width` and `height`. In a flex parent the size along
/// the parent's direction goes to `flex-basis`, or to `flex-grow` when the
/// node grows (the share changes with the size).
fn handle_values(ui: &Ui, h: &Handle, start: &Start, dx: f32, dy: f32) -> Vec<(&'static str, String)> {
    let px = |v: f32| format!("{}", v.max(0.0).round());
    let parent = ui.context().node(h.node).and_then(|n| n.parent);
    let flex = parent.is_some_and(|p| css(ui, p, "display") == "flex");
    let row = parent.is_some_and(|p| in_row(ui, p));
    // one size: along the parent's direction or across it
    let size = |along: bool, plain: &'static str, from: f32, by: f32| -> (&'static str, String) {
        let to = (from + by).max(0.0);
        match (flex && along, start.grow > 0.0 && from > 0.0) {
            (true, true) => ("flex-grow", format!("{}", ((start.grow * to / from) * 100.0).round() / 100.0)),
            (true, false) => ("flex-basis", px(to)),
            (false, _) => (plain, px(to)),
        }
    };
    let edges = |from: [f32; 4], side: usize, by: f32| {
        let mut e = from;
        e[side] = (e[side] + by).max(0.0);
        e.iter().map(|v| px(*v)).collect::<Vec<_>>().join(" ")
    };
    // how far the pointer went into the box (padding grows) on each side
    let inward = [dy, -dx, -dy, dx];
    match h.kind {
        HandleKind::Width => vec![size(row, "width", start.size.0, dx)],
        HandleKind::Height => vec![size(flex && !row, "height", start.size.1, dy)],
        HandleKind::Size => vec![size(row, "width", start.size.0, dx), size(flex && !row, "height", start.size.1, dy)],
        HandleKind::Padding(side) => vec![("padding", edges(start.padding, side, inward[side]))],
        HandleKind::Margin(side) => vec![("margin", edges(start.margin, side, -inward[side]))],
        HandleKind::Gap { across } => vec![("gap", px(start.gap + if across { dx } else { dy }))],
    }
}

/// Where a dragged element would go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    pub parent: NodeId,
    pub before: Option<NodeId>,
    /// What marks the place: a line between siblings, or the container's box.
    pub mark: Rect,
    pub inside: bool,
}

#[derive(Clone, Debug, Default)]
enum Drag {
    #[default]
    None,
    /// A press on an element that may become a move.
    Press { x: f32, y: f32, copy: bool },
    Move { copy: bool },
    Handle { handle: Handle, start: Start, label: String },
}

/// The pointer's state in editor mode.
#[derive(Default)]
pub struct Canvas {
    drag: Drag,
    hover: Option<NodeId>,
    drop: Option<Drop>,
    /// Markup that the next click puts into the app (from the palette).
    armed: Option<String>,
    /// A node of the app that is not edited (the docked inspector).
    pub skip: Option<NodeId>,
}

impl Canvas {
    /// The next click in the app inserts `markup` there (`None`: not any more).
    pub fn arm(&mut self, markup: Option<String>) {
        (self.armed, self.drop) = (markup, None);
    }

    pub fn armed(&self) -> Option<&str> {
        self.armed.as_deref()
    }

    /// The pointer drags something.
    pub fn dragging(&self) -> bool {
        !matches!(self.drag, Drag::None | Drag::Press { .. })
    }

    /// The node the editor works with at a window point: the topmost
    /// node there that came from markup.
    pub fn node_at(&self, ed: &mut Editor, ui: &Ui, x: f32, y: f32) -> Option<NodeId> {
        let at = ui.node_at(x, y)?;
        if self.skip.is_some_and(|s| ui.context().tree().is_ancestor(s, at)) {
            return None;
        }
        ed.editable_at(ui, at)
    }

    /// Where something dropped at a window point goes: before or after
    /// the element there (the near half), or into a container (its middle).
    pub fn drop_at(&self, ed: &mut Editor, ui: &Ui, x: f32, y: f32, moving: &[NodeId]) -> Option<Drop> {
        let target = self.node_at(ed, ui, x, y)?;
        let tree = ui.context().tree();
        if moving.iter().any(|&m| tree.is_ancestor(m, target)) {
            return None;
        }
        let r = ui.box_model(target)?.border;
        let holds_text = ui.context().lookup_atom("text").is_some_and(|a| ui.context().type_info(target).is_some_and(|t| t.property(a).is_some()));
        let parent = ed.markup_parent(ui, target);
        let row = parent.is_some_and(|p| in_row(ui, p));
        let (pos, size) = if row { (x - r.x, r.width) } else { (y - r.y, r.height) };
        let edge = if holds_text { size / 2.0 } else { (size / 4.0).min(12.0) };
        let line = |at_end: bool| match (row, at_end) {
            (true, false) => Rect::new(r.x - 1.0, r.y, 2.0, r.height),
            (true, true) => Rect::new(r.x + r.width - 1.0, r.y, 2.0, r.height),
            (false, false) => Rect::new(r.x, r.y - 1.0, r.width, 2.0),
            (false, true) => Rect::new(r.x, r.y + r.height - 1.0, r.width, 2.0),
        };
        match parent {
            Some(p) if pos < edge => Some(Drop { parent: p, before: Some(target), mark: line(false), inside: false }),
            Some(p) if pos >= size - edge => {
                let list = ed.markup_children(ui, p);
                let next = list.iter().position(|&c| c == target).and_then(|k| list.get(k + 1)).copied();
                Some(Drop { parent: p, before: next, mark: line(true), inside: false })
            }
            _ if !holds_text => Some(Drop { parent: target, before: None, mark: r, inside: true }),
            _ => None,
        }
    }

    fn start_of(ui: &Ui, node: NodeId, x: f32, y: f32) -> Option<Start> {
        let b = ui.box_model(node)?;
        Some(Start { x, y, size: (b.border.width, b.border.height), padding: b.padding_widths, margin: b.margin_widths, gap: number(ui, node, "gap"), grow: number(ui, node, "flex-grow") })
    }

    /// Does the editor need `input` while the app keeps running (the
    /// inspector's edit mode)? Only what the editor's own marks need: a
    /// press on a handle of the selected element, the click that places
    /// an armed palette entry, the rest of a drag the editor started, and
    /// Escape while it drags or places. All other input is the app's:
    /// give only these events to [`Canvas::event`]. Elements are selected
    /// in the inspector then (its pick, its tree), not by a click here.
    pub fn wants(&self, ed: &Editor, ui: &Ui, input: &Input) -> bool {
        let busy = !matches!(self.drag, Drag::None) || self.armed.is_some();
        match *input {
            Input::PointerMove { .. } | Input::PointerUp { button: PointerButton::Primary, .. } | Input::PointerCancel => busy,
            Input::PointerDown { x, y, button: PointerButton::Primary, .. } => self.armed.is_some() || matches!(*ed.selection(), [one] if handle_at(&handles(ui, one), x, y).is_some()),
            Input::Key { key: Key::Escape, pressed: true, .. } => busy,
            _ => false,
        }
    }

    /// An input event of the app's window in editor mode. True when the
    /// editor used it: the app must not see it. The pointer and the keys
    /// are the editor's; the wheel still scrolls the app. While the app
    /// keeps running, ask [`Canvas::wants`] first.
    pub fn event(&mut self, ed: &mut Editor, ui: &mut Ui, input: &Input) -> bool {
        match *input {
            Input::PointerMove { x, y } => {
                match &mut self.drag {
                    Drag::Handle { handle, start, label } => {
                        let values = handle_values(ui, handle, start, x - start.x, y - start.y);
                        *label = values.iter().map(|(n, v)| format!("{n}: {v}")).collect::<Vec<_>>().join("  ");
                        for (name, value) in values {
                            let _ = ed.set_style(ui, handle.node, name, Some(&value));
                        }
                    }
                    Drag::Press { x: px, y: py, copy } if (x - *px).abs() + (y - *py).abs() > SLOP => self.drag = Drag::Move { copy: *copy },
                    _ => {}
                }
                if matches!(self.drag, Drag::Move { .. }) || self.armed.is_some() {
                    let moving = if self.armed.is_some() { Vec::new() } else { ed.selection().to_vec() };
                    self.drop = self.drop_at(ed, ui, x, y, &moving);
                } else if matches!(self.drag, Drag::None) {
                    self.hover = self.node_at(ed, ui, x, y);
                }
                true
            }
            Input::PointerDown { x, y, button: PointerButton::Primary, mods } => {
                if let Some(markup) = self.armed.take() {
                    if let Some(d) = self.drop_at(ed, ui, x, y, &[]) {
                        let _ = ed.insert(ui, d.parent, d.before, &markup);
                    }
                    self.drop = None;
                    return true;
                }
                // a handle of the selected node first
                if let [one] = *ed.selection()
                    && let Some(handle) = handle_at(&handles(ui, one), x, y)
                    && let Some(start) = Canvas::start_of(ui, one, x, y)
                {
                    ed.seal();
                    self.drag = Drag::Handle { handle, start, label: String::new() };
                    return true;
                }
                let hit = self.node_at(ed, ui, x, y);
                let mut selection = ed.selection().to_vec();
                match (hit, mods.shift) {
                    (Some(n), true) => match selection.iter().position(|&s| s == n) {
                        Some(k) => drop(selection.remove(k)),
                        None => selection.push(n),
                    },
                    (Some(n), false) if !selection.contains(&n) => selection = vec![n],
                    (Some(_), false) => {}
                    (None, false) => selection.clear(),
                    (None, true) => {}
                }
                ed.select(ui, &selection);
                self.hover = None;
                if hit.is_some() && !mods.shift {
                    self.drag = Drag::Press { x, y, copy: mods.ctrl };
                }
                true
            }
            Input::PointerUp { x, y, button: PointerButton::Primary } => {
                match std::mem::take(&mut self.drag) {
                    Drag::Move { copy } => {
                        let nodes = ed.selection().to_vec();
                        if let Some(d) = self.drop_at(ed, ui, x, y, &nodes) {
                            let _ = ed.move_to(ui, &nodes, d.parent, d.before, copy || ui.modifiers().ctrl);
                        }
                    }
                    Drag::Handle { .. } => ed.seal(),
                    _ => {}
                }
                self.drop = None;
                true
            }
            Input::PointerCancel => {
                (self.drag, self.drop) = (Drag::None, None);
                true
            }
            Input::PointerLeave => {
                self.hover = None;
                false
            }
            Input::PointerDown { .. } | Input::PointerUp { .. } => true,
            Input::Key { ref key, pressed, mods } => {
                if !pressed {
                    return true;
                }
                let nodes = ed.selection().to_vec();
                match key {
                    Key::Escape if self.dragging() || self.armed.is_some() => (self.drag, self.drop, self.armed) = (Drag::None, None, None),
                    Key::Escape => ed.select(ui, &[]),
                    Key::Delete | Key::Backspace => drop(ed.remove(ui, &nodes)),
                    Key::Char('z' | 'Z') if mods.ctrl && mods.shift => drop(ed.redo(ui)),
                    Key::Char('z') if mods.ctrl => drop(ed.undo(ui)),
                    Key::Char('y') if mods.ctrl => drop(ed.redo(ui)),
                    Key::Char('d') if mods.ctrl => drop(self.duplicate(ed, ui)),
                    // other keys with Ctrl or Alt are shortcuts of the app (its menu, its "Edit Layout")
                    _ if mods.ctrl || mods.alt || mods.logo || matches!(key, Key::F(_)) => return false,
                    _ => {}
                }
                true
            }
            Input::Text(_) | Input::ImePreedit(_) => true,
            _ => false,
        }
    }

    /// A copy of each selected node, right after it.
    pub fn duplicate(&mut self, ed: &mut Editor, ui: &mut Ui) -> Result<Vec<NodeId>, String> {
        let mut copies = Vec::new();
        for node in ed.selection().to_vec() {
            let parent = ed.markup_parent(ui, node).ok_or_else(|| format!("{} has no parent from the same markup", ui.describe(node)))?;
            let list = ed.markup_children(ui, parent);
            let next = list.iter().position(|&c| c == node).and_then(|k| list.get(k + 1)).copied();
            copies.extend(ed.move_to(ui, &[node], parent, next, true)?);
        }
        ed.select(ui, &copies);
        Ok(copies)
    }

    /// What to draw over the app now: the selection with its handles and
    /// its padding and margin, the items and tracks of a flex or grid
    /// container, the node under the pointer, the place of a drop.
    pub fn marks(&self, ed: &Editor, ui: &Ui) -> Vec<Mark> {
        let mut out = Vec::new();
        let fill = |rect: Rect, color: u32| Mark::Fill { rect, color, radius: 0.0 };
        let selection = ed.selection();
        if let Some(b) = self.hover.filter(|h| !selection.contains(h)).and_then(|h| ui.box_model(h)) {
            out.push(Mark::Outline { rect: b.border, color: 0x994A_8CFF, width: 1.0 });
        }
        for &node in selection {
            let Some(b) = ui.box_model(node) else { continue };
            if selection.len() == 1 {
                // the box model: the margin and the padding as bands
                for (outer, inner, color) in [(b.margin, b.border, 0x38E6_9138), (b.padding, b.content, 0x386A_A84F)] {
                    let (ox, oy, ix, iy) = (outer.x + outer.width, outer.y + outer.height, inner.x + inner.width, inner.y + inner.height);
                    let bands = [Rect::new(outer.x, outer.y, outer.width, inner.y - outer.y), Rect::new(outer.x, iy, outer.width, oy - iy), Rect::new(outer.x, inner.y, inner.x - outer.x, inner.height), Rect::new(ix, inner.y, ox - ix, inner.height)];
                    out.extend(bands.into_iter().filter(|r| r.width > 0.0 && r.height > 0.0).map(|r| fill(r, color)));
                }
                self.layout_marks(ui, node, b.content, &mut out);
            }
            out.push(Mark::Outline { rect: b.border, color: ACCENT, width: if selection.len() == 1 { 1.5 } else { 1.0 } });
        }
        if let [node] = *selection {
            for h in handles(ui, node) {
                let color = match h.kind {
                    HandleKind::Padding(_) => PADDING,
                    HandleKind::Margin(_) => MARGIN,
                    HandleKind::Gap { .. } => GAP,
                    _ => 0xFFFF_FFFF,
                };
                out.push(Mark::Fill { rect: h.rect, color, radius: 1.0 });
                out.push(Mark::Outline { rect: h.rect, color: if color == 0xFFFF_FFFF { ACCENT } else { 0xFFFF_FFFF }, width: 1.0 });
            }
            if let Some(b) = ui.box_model(node) {
                let text = match &self.drag {
                    Drag::Handle { label, .. } if !label.is_empty() => label.clone(),
                    _ => format!("{}  {} x {}", ui.describe(node), b.border.width.round(), b.border.height.round()),
                };
                let y = if b.margin.y >= 20.0 { b.margin.y - 20.0 } else { b.margin.y + b.margin.height + 4.0 };
                out.push(Mark::Label { x: b.margin.x.max(0.0), y, text });
            }
        }
        if let Some(d) = &self.drop {
            out.push(if d.inside { Mark::Outline { rect: d.mark, color: DROP, width: 2.0 } } else { fill(d.mark, DROP) });
        }
        out
    }

    /// A flex or grid container: an outline around each item, and for a
    /// grid the lines of its tracks.
    fn layout_marks(&self, ui: &Ui, node: NodeId, content: Rect, out: &mut Vec<Mark>) {
        let display = css(ui, node, "display");
        if !matches!(display.as_str(), "flex" | "grid") {
            return;
        }
        let list = items(ui, node);
        for r in list.iter().take(256) {
            out.push(Mark::Outline { rect: *r, color: 0x90A1_5CE0, width: 1.0 });
        }
        if display == "grid" {
            // the track lines: where items begin and end, across the content box
            let mut xs: Vec<f32> = list.iter().flat_map(|r| [r.x, r.x + r.width]).collect();
            let mut ys: Vec<f32> = list.iter().flat_map(|r| [r.y, r.y + r.height]).collect();
            for v in [&mut xs, &mut ys] {
                v.sort_by(f32::total_cmp);
                v.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            }
            out.extend(xs.iter().take(64).map(|&x| Mark::Fill { rect: Rect::new(x - 0.5, content.y, 1.0, content.height), color: 0x70A1_5CE0, radius: 0.0 }));
            out.extend(ys.iter().take(64).map(|&y| Mark::Fill { rect: Rect::new(content.x, y - 0.5, content.width, 1.0), color: 0x70A1_5CE0, radius: 0.0 }));
        }
    }
}
