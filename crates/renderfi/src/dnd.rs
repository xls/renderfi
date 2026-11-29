//! Drag and drop inside the app.
//!
//! A node with `draggable="true"` and `drag-data="application/x-card 42"`
//! (a MIME type, a space, the data) is a drag source. A press on it that
//! moves past 4 px starts a drag that carries the data. The drop targets
//! are the same as for drags from other apps: a node with `on-drop` whose
//! `drop-accept` names the MIME type gets "drop-enter" and "drop-leave"
//! while the drag is over it (and matches `:drop-target`), and "drop" with
//! the data as its payload. So one drop zone takes both.
//!
//! The source's `on-drag` (if it or a node above it has one) gets
//! "drag-start", "drag" for each move, and "drag-end" when the button goes
//! up (payload: true when a target took the drop; `target`: that target),
//! or "drag-cancel" for Escape and a cancelled pointer. The source matches
//! `:dragging` while it is dragged.
//!
//! While it moves, a picture of the source (or of the node `drag-preview`
//! names; `none`: no picture) follows the pointer above everything else.
//! The picture is taken once when the drag starts: a frame of the drag
//! records nothing again. A scroll container whose edge the pointer comes
//! near scrolls by itself ([`AUTO_SCROLL_EDGE`]).
//!
//! When the pointer leaves the window, rf-app's `AppWindow` hands the drag
//! to the system (`rf_app::start_drag_out`), so the other windows of the
//! app, and other apps, can take it the way they take any drop.

use crate::input::{DRAG_THRESHOLD, DropState, TEXT_MIME};
use crate::{Action, NodeId, Rect, Ui, atoms};
use rf_core::Value;
use rf_markup::state;
use std::sync::Arc;

/// A scroll container scrolls by itself while a drag is this close (px)
/// to its edge, faster the closer it is.
pub const AUTO_SCROLL_EDGE: f32 = 40.0;
/// The speed (px/s) of that scrolling at the edge itself.
pub const AUTO_SCROLL_SPEED: f32 = 900.0;
/// The opacity of the picture under the pointer.
const GHOST_OPACITY: f32 = 0.85;

/// A drag of a `draggable` node with `drag-data`.
#[derive(Clone, Debug)]
pub(crate) struct DragOut {
    pub source: NodeId,
    /// The source's `on-drag` handler: node and action.
    handler: Option<(NodeId, Arc<str>)>,
    pub mime: String,
    pub data: String,
    /// Where the press was.
    press: (f32, f32),
    /// The pointer's place in the picture.
    grab: (f32, f32),
    /// When the auto-scroll last stepped (None: not scrolling).
    scrolled_at: Option<f64>,
}

/// The picture of a dragged node (frame.rs draws it last).
#[derive(Clone, Debug)]
pub(crate) struct Ghost {
    pub list: Arc<rf_render::DisplayList>,
    pub at: (f32, f32),
    pub size: (f32, f32),
    pub opacity: f32,
}

/// `drag-data`: the MIME type and the data. None: no data.
pub(crate) fn parse_drag_data(s: &str) -> Option<(String, String)> {
    let s = s.trim_start();
    let (mime, data) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
    (!mime.is_empty() && mime.contains('/')).then(|| (mime.to_string(), data.to_string()))
}

impl Ui {
    /// The MIME type and the data of the drag inside the app that runs
    /// now (a `draggable` node with `drag-data`).
    pub fn drag_payload(&self) -> Option<(&str, &str)> {
        self.input.drag_out.as_ref().map(|d| (d.mime.as_str(), d.data.as_str()))
    }

    /// The node that is dragged inside the app now.
    pub fn drag_source(&self) -> Option<NodeId> {
        self.input.drag_out.as_ref().map(|d| d.source)
    }

    /// The nearest node at or above `node` that is a drag source, unless
    /// an `on-drag` handler comes first.
    fn drag_source_above(&self, node: NodeId) -> Option<NodeId> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.drag_source_of(n) {
                return Some(n);
            }
            if self.handler_of(n, atoms::ON_DRAG).is_some() {
                return None;
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    /// The pressed pointer moved to (x, y). Starts a drag of a source past
    /// the threshold, or moves the running one. True when a drag of a
    /// source has the pointer.
    pub(crate) fn drag_out_move(&mut self, x: f32, y: f32, out: &mut Vec<Action>) -> bool {
        if self.input.drag_out.is_some() {
            self.drag_out_moved(x, y, out);
            return true;
        }
        let Some((sx, sy)) = self.input.press_pos else { return false };
        if (x - sx).hypot(y - sy) < DRAG_THRESHOLD || self.input.drag.is_some() || self.gesture_has_pointer() || self.drag_scrolling() {
            return false;
        }
        let Some(source) = self.input.pressed.and_then(|p| self.drag_source_above(p)) else { return false };
        let Some((mime, data)) = self.ctx.get_set(source, atoms::DRAG_DATA).and_then(Value::as_str).and_then(parse_drag_data) else { return false };
        let handler = self.find_handler(source, atoms::ON_DRAG);
        let r = self.screen_rect(source).unwrap_or_default();
        let grab = (sx - r.x, sy - r.y);
        self.input.drag_out = Some(Box::new(DragOut { source, handler: handler.clone(), mime: mime.clone(), data: data.clone(), press: (sx, sy), grab, scrolled_at: None }));
        // the press became a drag: nothing looks pressed, the source is dragged
        self.set_state_chain(None, state::ACTIVE);
        self.set_state_chain_single(None, Some(source), state::DRAGGING);
        self.ghost_start(source, grab, (x, y));
        // the drop targets are found as for a drag from another app
        let mut mimes = vec![mime.clone()];
        if crate::input::is_text_name(&mime) {
            mimes.push(TEXT_MIME.to_string());
        }
        self.input.last_drop = None;
        self.input.dnd = Some(Box::new(DropState { mimes, target: None }));
        if let Some((node, name)) = handler {
            out.push(self.drag_out_action(name, "drag-start", node, source, (x, y), Value::from(data.as_str())));
        }
        self.drop_update(x, y, out);
        true
    }

    fn drag_out_moved(&mut self, x: f32, y: f32, out: &mut Vec<Action>) {
        let Some(d) = self.input.drag_out.as_deref() else { return };
        let (source, handler) = (d.source, d.handler.clone());
        if let Some(g) = self.frame.ghost.as_mut() {
            g.at = (x - d.grab.0, y - d.grab.1);
            self.frame.repaint();
        }
        self.drop_update(x, y, out);
        if let Some((node, name)) = handler {
            let target = self.drop_target().unwrap_or(source);
            out.push(self.drag_out_action(name, "drag", node, target, (x, y), Value::Null));
        }
    }

    /// The button went up: drop where the pointer is. True when a drag of
    /// a source ran (then it is not a click).
    pub(crate) fn drag_out_release(&mut self, x: f32, y: f32, out: &mut Vec<Action>) -> bool {
        let Some(d) = self.input.drag_out.take() else { return false };
        let target = self.drop_target();
        self.drop(x, y, d.mime.clone(), d.data.clone().into_bytes(), out);
        self.drag_out_end(&d);
        if let Some((node, name)) = d.handler.clone() {
            let mut a = self.drag_out_action(name, "drag-end", node, target.unwrap_or(d.source), (x, y), Value::Bool(target.is_some()));
            (a.dx, a.dy) = (x - d.press.0, y - d.press.1);
            out.push(a);
        }
        true
    }

    /// Escape, or the system took the pointer. True when a drag of a
    /// source ran.
    pub(crate) fn drag_out_cancel(&mut self, out: &mut Vec<Action>) -> bool {
        let Some(d) = self.input.drag_out.take() else { return false };
        let (x, y) = self.input.pointer.unwrap_or(d.press);
        self.drop_retarget(None, None, (x, y), out);
        self.input.dnd = None;
        self.drag_out_end(&d);
        if let Some((node, name)) = d.handler.clone() {
            out.push(self.drag_out_action(name, "drag-cancel", node, d.source, (x, y), Value::Null));
        }
        true
    }

    fn drag_out_end(&mut self, d: &DragOut) {
        self.set_state_chain_single(Some(d.source), None, state::DRAGGING);
        if self.frame.ghost.take().is_some() {
            self.frame.repaint();
        }
    }

    fn drag_out_action(&self, name: Arc<str>, event: &'static str, node: NodeId, target: NodeId, (x, y): (f32, f32), payload: Value) -> Action {
        let (dx, dy) = self.input.drag_out.as_ref().map_or((0.0, 0.0), |d| (x - d.press.0, y - d.press.1));
        Action { name, event, node, target, x, y, dx, dy, mods: self.input.mods, payload, ..Default::default() }
    }

    /// The picture that follows the pointer: of the source, of the node
    /// `drag-preview` names, or none.
    fn ghost_start(&mut self, source: NodeId, grab: (f32, f32), (x, y): (f32, f32)) {
        let preview = self.ctx.get_set(source, atoms::DRAG_PREVIEW).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let node = match preview.as_str() {
            "" => Some(source),
            "none" => None,
            id => self.find(id),
        };
        let Some(node) = node else { return };
        let Some(size) = self.frame.layout(node).map(|l| (l.rect.width, l.rect.height)) else { return };
        let Ok(list) = self.node_display_list(node) else { return };
        // another node's picture: the pointer holds it at its middle
        let grab = if node == source { grab } else { (size.0 / 2.0, size.1 / 2.0) };
        if let Some(d) = self.input.drag_out.as_mut() {
            d.grab = grab;
        }
        self.frame.ghost = Some(Ghost { list: Arc::new(list), at: (x - grab.0, y - grab.1), size, opacity: GHOST_OPACITY });
        self.frame.repaint();
    }

    // ---- auto-scroll ------------------------------------------------------

    /// True while a drag scrolls a container by itself.
    pub(crate) fn drag_out_scrolling(&self) -> bool {
        self.input.drag_out.as_ref().is_some_and(|d| d.scrolled_at.is_some())
    }

    /// In `update`: while a drag of a source is near the edge of a scroll
    /// container that can move that way, scroll it, and find the drop
    /// target again.
    pub(crate) fn drag_out_autoscroll(&mut self) {
        let Some((x, y)) = self.input.pointer else { return };
        let now = self.now();
        let step = self.autoscroll_step(x, y);
        let Some(d) = self.input.drag_out.as_mut() else { return };
        let Some((node, vx, vy)) = step else {
            d.scrolled_at = None;
            return;
        };
        let dt = d.scrolled_at.map_or(0.0, |t| (now - t).clamp(0.0, 0.1)) as f32;
        d.scrolled_at = Some(now);
        if dt > 0.0 {
            let (sx, sy) = self.scroll_offset(node);
            self.set_scroll_offset(node, sx + vx * dt, sy + vy * dt);
            let mut out = Vec::new();
            self.drop_update(x, y, &mut out);
            self.input.pending.extend(out);
        }
    }

    /// The innermost scroll container under (x, y) whose edge is near and
    /// that can scroll towards it: the container and its speed (px/s).
    fn autoscroll_step(&self, x: f32, y: f32) -> Option<(NodeId, f32, f32)> {
        let mut cur = self.hit_test_any(x, y);
        while let Some(n) = cur {
            if self.scroller(n).is_some()
                && let Some(r) = self.screen_rect(n)
            {
                let (mx, my) = self.frame.max_scroll(n);
                let (sx, sy) = self.scroll_offset(n);
                let speed = |near: f32| AUTO_SCROLL_SPEED * ((AUTO_SCROLL_EDGE - near) / AUTO_SCROLL_EDGE).clamp(0.0, 1.0);
                let axis = |pos: f32, start: f32, len: f32, off: f32, max: f32| -> f32 {
                    let edge = AUTO_SCROLL_EDGE.min(len / 3.0);
                    if pos - start < edge && off > 0.0 {
                        -speed((pos - start) * AUTO_SCROLL_EDGE / edge.max(1.0))
                    } else if start + len - pos < edge && off < max {
                        speed((start + len - pos) * AUTO_SCROLL_EDGE / edge.max(1.0))
                    } else {
                        0.0
                    }
                };
                let inside = x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height;
                let (vx, vy) = if inside { (axis(x, r.x, r.width, sx, mx), axis(y, r.y, r.height, sy, my)) } else { (0.0, 0.0) };
                if vx != 0.0 || vy != 0.0 {
                    return Some((n, vx, vy));
                }
            }
            cur = self.ctx.node(n).and_then(|p| p.parent);
        }
        None
    }
}

impl crate::frame::FrameState {
    /// Draw the picture of a dragged node over everything (`display_list`).
    pub(crate) fn draw_ghost(&self, dl: &mut rf_render::DisplayList) {
        let Some(g) = &self.ghost else { return };
        let mut layer = rf_render::effect::Layer::new(Rect::new(g.at.0, g.at.1, g.size.0, g.size.1));
        layer.opacity = g.opacity;
        dl.push_layer(layer);
        dl.list(g.list.clone(), g.at);
        dl.pop_layer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_data_is_a_mime_type_then_the_data() {
        assert_eq!(parse_drag_data("application/x-card 42"), Some(("application/x-card".into(), "42".into())));
        assert_eq!(parse_drag_data("  text/plain hello world"), Some(("text/plain".into(), "hello world".into())));
        assert_eq!(parse_drag_data("application/x-empty"), Some(("application/x-empty".into(), String::new())));
        assert_eq!(parse_drag_data("42"), None, "no MIME type");
        assert_eq!(parse_drag_data(""), None);
    }
}
