//! The web's animation and transition events as actions: `on-animationstart`,
//! `on-animationiteration`, `on-animationend`, `on-animationcancel`,
//! `on-transitionrun`, `on-transitionstart`, `on-transitionend` and
//! `on-transitioncancel`.
//!
//! The animator finds the events (animate/events.rs). Here the UI keeps
//! the nodes with such a handler, tells the animator which kinds to make,
//! and sends each event to the nearest node at or above the one that
//! animates with a handler of its kind (the event bubbles, as on the web
//! and as `on-click` does). A handler in braces runs at once and reads the
//! event as `event`; a named handler is an action for `take_actions`.
//! With no such handler anywhere nothing is made and nothing is looked at.

use crate::animate::MotionEventKind;
use crate::signals::HandlerEvent;
use crate::{Action, NodeId, Ui, Value, atoms};
use rf_core::Atom;
use rf_util::FastMap;

/// The handler properties, in the order of `MotionEventKind` (one row
/// of atoms in the spec).
const HANDLERS: [Atom; 8] = [
    atoms::ON_ANIMATIONSTART,
    atoms::ON_ANIMATIONITERATION,
    atoms::ON_ANIMATIONEND,
    atoms::ON_ANIMATIONCANCEL,
    atoms::ON_TRANSITIONRUN,
    atoms::ON_TRANSITIONSTART,
    atoms::ON_TRANSITIONEND,
    atoms::ON_TRANSITIONCANCEL,
];

/// The handler property of events of `kind`.
fn handler_prop(kind: MotionEventKind) -> Atom {
    HANDLERS[kind as usize]
}

/// The nodes with a handler of animation or transition events.
#[derive(Default)]
pub(crate) struct MotionListeners {
    /// Each node and the kinds it has handlers for (bits of `MotionEventKind::bit`).
    nodes: FastMap<NodeId, u8>,
}

impl Ui {
    /// Before a frame is styled: the nodes that changed and have one of
    /// the handlers are kept, nodes that lost them or were destroyed are
    /// dropped, and the animator learns which kinds of events to make.
    /// One search in the sorted properties of each changed node.
    pub(crate) fn motion_listeners_sync(&mut self) {
        if !cfg!(feature = "animations") {
            return;
        }
        let mut dirty = false;
        if !self.motion_listeners.nodes.is_empty() && !self.ctx.tree().detached().is_empty() {
            let gone: Vec<NodeId> = self.ctx.tree().detached().iter().copied().filter(|n| self.ctx.node(*n).is_none()).collect();
            for n in gone {
                dirty |= self.motion_listeners.nodes.remove(&n).is_some();
            }
        }
        let (first, last) = (HANDLERS[0], HANDLERS[HANDLERS.len() - 1]);
        for &id in self.ctx.tree().changed() {
            let Some(n) = self.ctx.node(id) else { continue };
            let i = n.props.partition_point(|(a, _)| *a < first);
            let mut bits = 0u8;
            for (a, v) in n.props[i..].iter().take_while(|(a, _)| *a <= last) {
                if matches!(v, Value::String(s) if !s.is_empty())
                    && let Some(k) = HANDLERS.iter().position(|h| h == a)
                {
                    bits |= 1 << k;
                }
            }
            let old = match bits {
                0 if self.motion_listeners.nodes.is_empty() => None,
                0 => self.motion_listeners.nodes.remove(&id),
                b => self.motion_listeners.nodes.insert(id, b),
            };
            dirty |= old != (bits != 0).then_some(bits);
        }
        if dirty {
            let bits = self.motion_listeners.nodes.values().fold(0, |a, b| a | b);
            self.frame.animator.set_listen(bits);
        }
    }

    /// After the layout: the events that came due go to their handlers.
    /// Nothing is done when no animation or transition is watched.
    pub(crate) fn motion_events(&mut self) {
        let now = self.animation_time();
        self.frame.animator.tick_events(now);
        if !self.frame.animator.has_events() {
            return;
        }
        for e in self.frame.animator.take_events() {
            if self.ctx.node(e.node).is_none() {
                continue;
            }
            let Some((node, name)) = self.find_handler(e.node, handler_prop(e.kind)) else { continue };
            if name.starts_with('{') {
                let pseudo = self.pseudo_element(e.node);
                let label = if e.kind.is_animation() { "animationName" } else { "propertyName" };
                let event = HandlerEvent {
                    fields: vec![
                        ("type", Value::String(e.kind.event().into())),
                        (label, Value::String(e.name.clone())),
                        ("elapsedTime", Value::Float(e.elapsed)),
                        ("pseudoElement", Value::String(pseudo.into())),
                    ],
                };
                self.run_handler_with(node, &name, Some(&event));
            } else {
                let a = Action { name, event: e.kind.event(), node, target: e.node, dx: e.elapsed as f32, payload: Value::String(e.name), ..Default::default() };
                let doc = self.document_for(node);
                self.queue_action_of(doc, a);
            }
        }
    }

    /// `::before` or `::after` for a node that such a rule made, else "".
    fn pseudo_element(&self, node: NodeId) -> &'static str {
        let base = self.frame.generated;
        match self.ctx.node(node).map(|n| n.ty.0.wrapping_sub(base)) {
            Some(0) if base != 0 => "::before",
            Some(1) if base != 0 => "::after",
            _ => "",
        }
    }

    /// The time until a watched animation or transition sends its next
    /// event (see `Ui::next_frame_in`).
    pub(crate) fn motion_event_wait(&self) -> Option<f64> {
        self.frame.animator.event_wait(self.animation_time())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handlers_are_one_row_of_atoms_in_the_order_of_the_kinds() {
        for (k, h) in HANDLERS.iter().enumerate() {
            assert_eq!(h.0, HANDLERS[0].0 + k as u32, "the spec keeps the handler properties together");
            let kind = MotionEventKind::ALL[k];
            assert_eq!(rf_core::builtin::ATOMS[h.0 as usize], format!("on-{}", kind.event()));
        }
    }
}
