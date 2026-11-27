//! Toasts: short messages that slide in at a corner of the window and go
//! away by themselves.
//!
//! ```no_run
//! # use rf_widgets::{Widgets, toast::ToastKind};
//! # fn f(ui: &mut renderfi::Ui, widgets: &mut Widgets) -> Result<(), renderfi::Error> {
//! let t = widgets.toast(ui, "Saved scene.blend", ToastKind::Success, 4.0)?;
//! widgets.toast_action(ui, t, "Undo", "edit.undo")?; // a button that sends edit.undo
//! # Ok(()) }
//! ```
//!
//! Toasts stack in a `toast-stack` at the bottom right (move it with CSS),
//! the newest at the bottom. The pointer over a toast pauses its timer. A
//! click on its close button, or on its action button, dismisses it.
//! Info and success toasts have the role `status` (read when the reader is
//! idle), warnings and errors `alert` (read at once). The time comes from
//! `Ui::now`, so tests use `Ui::set_time`; apps wake up at
//! [`Widgets::wake_at`].

use super::{Widgets, action};
use crate::tree::{add_type, root_rect};
use renderfi::{Action, Context, Error, NodeId, Ui, atoms};
use std::sync::Arc;

/// Seconds the closing animation of a toast runs before it goes.
pub const TOAST_CLOSE_TIME: f64 = 0.16;
/// At most this many toasts show; a new one dismisses the oldest.
pub const MAX_TOASTS: usize = 5;

/// What a toast tells: its look, icon and role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    /// The class of the toast node.
    pub fn class(self) -> &'static str {
        match self {
            ToastKind::Info => "info",
            ToastKind::Success => "success",
            ToastKind::Warning => "warning",
            ToastKind::Error => "error",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            ToastKind::Info => "rf-info",
            ToastKind::Success => "rf-ok",
            ToastKind::Warning => "rf-warn",
            ToastKind::Error => "rf-error",
        }
    }
}

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    add_type(ctx, "toast-stack", "box", "Holds the toasts at a corner of the window. Made by Widgets::toast.",
        &[("position", "absolute"), ("right", "0"), ("bottom", "0"), ("flex-direction", "column"), ("align-items", "flex-end"), ("role", "none")], vec![])?;
    add_type(ctx, "toast", "box", "A short message made by Widgets::toast; class info, success, warning or error.",
        &[("on-hover", action::TOAST), ("flex-direction", "row"), ("align-items", "center"), ("role", "status")], vec![])?;
    add_type(ctx, "toast-text", "text", "The message of a toast. Made by the widget.", &[("flex-grow", "1"), ("flex-shrink", "1")], vec![])?;
    add_type(ctx, "toast-action", "text", "The action button of a toast (Widgets::toast_action).",
        &[("on-click", action::TOAST_ACTION), ("role", "button"), ("cursor", "pointer"), ("white-space", "nowrap"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "toast-close", "svg", "The close button of a toast. Made by the widget.",
        &[("on-click", action::TOAST_CLOSE), ("focusable", "false"), ("role", "button"), ("cursor", "pointer"), ("label-key", "rf.close"), ("label", "Close"), ("flex-shrink", "0")],
        vec![])?;
    Ok(())
}

/// One shown toast.
pub(crate) struct Toast {
    node: NodeId,
    /// When it closes; None: it stays until dismissed.
    until: Option<f64>,
    /// Seconds left while the pointer is over it (the timer is paused).
    paused: Option<f64>,
    /// The action of its action button.
    action: Option<Arc<str>>,
    /// When the closing animation ends.
    closing: Option<f64>,
}

#[derive(Default)]
pub(crate) struct Toasts {
    stack: Option<NodeId>,
    list: Vec<Toast>,
}

impl Widgets {
    /// Show a toast with `text`. It closes after `timeout` seconds (0:
    /// it stays until dismissed). Returns its node.
    pub fn toast(&mut self, ui: &mut Ui, text: &str, kind: ToastKind, timeout: f64) -> Result<NodeId, Error> {
        let (root, _) = root_rect(ui).ok_or(Error::InvalidHandle)?;
        let stack = match self.toasts.stack.filter(|&s| ui.context().node(s).is_some()) {
            Some(s) => s,
            None => ui.add(Some(root), "toast-stack", "")?,
        };
        self.toasts.stack = Some(stack);
        let open: Vec<NodeId> = self.toasts.list.iter().filter(|t| t.closing.is_none()).map(|t| t.node).collect();
        if open.len() >= MAX_TOASTS {
            self.dismiss_toast(ui, open[0]);
        }
        let node = ui.add(Some(stack), "toast", "")?;
        ui.set(node, atoms::CLASS, kind.class())?;
        if matches!(kind, ToastKind::Warning | ToastKind::Error) {
            ui.set(node, atoms::ROLE, "alert")?;
        }
        let icon = ui.add(Some(node), "svg", "")?;
        ui.set(icon, atoms::SRC, kind.icon())?;
        ui.set(icon, atoms::CLASS, "toast-icon")?;
        let t = ui.add(Some(node), "toast-text", "")?;
        ui.set(t, atoms::TEXT, text)?;
        let close = ui.add(Some(node), "toast-close", "")?;
        ui.set(close, atoms::SRC, "rf-close")?;
        crate::tree::adopt_parts(ui, node, node, &|_, _| false)?; // `toast::part(icon)`, `text`, `close`
        let until = (timeout > 0.0).then(|| ui.now() + timeout);
        self.toasts.list.push(Toast { node, until, paused: None, action: None, closing: None });
        Ok(node)
    }

    /// Give a toast a button with `label` that sends the action `name`
    /// (event "click") and dismisses the toast.
    pub fn toast_action(&mut self, ui: &mut Ui, toast: NodeId, label: &str, name: &str) -> Result<(), Error> {
        let t = self.toasts.list.iter_mut().find(|t| t.node == toast).ok_or(Error::InvalidHandle)?;
        t.action = Some(name.into());
        let b = ui.add(None, "toast-action", "")?;
        ui.set(b, atoms::TEXT, label)?;
        // before the close button
        let at = crate::tree::children(ui, toast).len().saturating_sub(1);
        ui.insert_child(toast, at, b)?;
        crate::tree::mark_part(ui, b, toast, "toast-action", "")
    }

    /// Start closing a toast (it slides out).
    pub fn dismiss_toast(&mut self, ui: &mut Ui, toast: NodeId) {
        let now = ui.now();
        let Some(t) = self.toasts.list.iter_mut().find(|t| t.node == toast && t.closing.is_none()) else { return };
        t.closing = Some(now + crate::tree::var_number(ui, toast, "--toast-close-time", TOAST_CLOSE_TIME));
        let r = ui.add_class(toast, "closing").and_then(|_| ui.set(toast, atoms::INERT, true));
        debug_assert!(r.is_ok(), "dismiss toast: {r:?}");
    }

    /// The toasts that show, oldest first.
    pub fn toasts(&self) -> Vec<NodeId> {
        self.toasts.list.iter().filter(|t| t.closing.is_none()).map(|t| t.node).collect()
    }

    /// The pointer came to or left a toast (pause its timer), or a click
    /// on its action or close button.
    pub(crate) fn toast_input(&mut self, ui: &mut Ui, a: &Action) {
        let Some(toast) = crate::tree::ancestors(ui, a.node).find(|&n| self.toasts.list.iter().any(|t| t.node == n)) else { return };
        let now = ui.now();
        let Some(t) = self.toasts.list.iter_mut().find(|t| t.node == toast) else { return };
        match (&*a.name, a.event) {
            (action::TOAST, "enter") => {
                if let Some(until) = t.until.take() {
                    t.paused = Some((until - now).max(0.0));
                }
            }
            (action::TOAST, "leave") => {
                if let Some(left) = t.paused.take() {
                    t.until = Some(now + left);
                }
            }
            (action::TOAST_ACTION, "click") => {
                if let Some(name) = t.action.clone() {
                    let (x, y) = (a.x, a.y);
                    self.out.push(Action { name, event: "click", node: toast, target: a.node, x, y, ..Default::default() });
                }
                self.dismiss_toast(ui, toast);
            }
            (action::TOAST_CLOSE, "click") => self.dismiss_toast(ui, toast),
            _ => {}
        }
    }

    /// Close toasts whose time is up, remove those that finished closing.
    /// Returns true if something changed.
    pub(crate) fn toasts_frame(&mut self, ui: &mut Ui) -> bool {
        if self.toasts.list.is_empty() {
            return false;
        }
        let now = ui.now();
        let due: Vec<NodeId> = self.toasts.list.iter().filter(|t| t.closing.is_none() && t.until.is_some_and(|u| now >= u)).map(|t| t.node).collect();
        for &t in &due {
            self.dismiss_toast(ui, t);
        }
        let before = self.toasts.list.len();
        self.toasts.list.retain(|t| {
            let alive = ui.context().node(t.node).is_some();
            let done = t.closing.is_some_and(|c| now >= c);
            if alive && done {
                let _ = ui.destroy(t.node);
            }
            alive && !done
        });
        !due.is_empty() || self.toasts.list.len() != before
    }

    /// When the next toast closes or ends closing.
    pub(crate) fn toasts_wake_at(&self) -> Option<f64> {
        self.toasts.list.iter().filter_map(|t| t.closing.or(t.until)).reduce(f64::min)
    }
}
