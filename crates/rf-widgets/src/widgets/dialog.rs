//! `dialog`: a window inside the window, modal or not.
//!
//! ```text
//! <dialog id="rename" title="Rename" modal on-close="rename.done">
//!   <input id="new-name" text="Cube"/>
//!   <dialog-buttons>
//!     <dialog-button value="cancel" cancel>Cancel</dialog-button>
//!     <dialog-button value="ok" default>Rename</dialog-button>
//!   </dialog-buttons>
//! </dialog>
//! ```
//!
//! A dialog in markup is hidden until its `open` property is set. It then
//! shows in the top layer (above everything) and stays where it is in the
//! tree, so its part of the page styles it; a modal one moves into a
//! `backdrop` that takes its place, and moves back when it closes. [`Widgets::open_dialog`], [`Widgets::confirm`] and
//! [`Widgets::prompt`] build dialogs in code; those are destroyed when they
//! close.
//!
//! - `modal` (the core focus scope): a backdrop covers the window, the
//!   rest of the UI is inert and Tab stays inside. A dialog that is not
//!   modal floats over the UI and can be dragged by its title.
//! - Enter picks the `default` button, Escape the `cancel` one (or the
//!   result "cancel"). A click on a `dialog-button` picks it.
//! - `closedby` (HTML's): `any` also closes it on a press outside it, as
//!   Escape does; `none` keeps it open on Escape. A press outside does
//!   not close it by default, as with a browser's showModal().
//! - Picking a button closes the dialog and sends its `on-close` action
//!   with the event "close". [`result`] reads what was picked from it.
//! - Dialogs stack: a dialog opened from a dialog is on top, and the focus
//!   goes back to the first one when it closes.
//!
//! Parts: `dialog-header` (made by the widget) with `dialog-title` and a
//! `dialog-close` button. A modal dialog lies in a `backdrop` (a node of
//! the core) that covers the window: CSS styles it as `dialog::backdrop`.

use super::{Anchor, Widgets, action, parts};
use crate::tree::{add_type, ancestors, children, closest, copy_props, flag, is, parent, prop, resting_rect, root_rect, string, type_id};
use renderfi::{Action, Atom, Context, Error, Key, Kind as PropKind, NodeId, TypeId, Ui, Value, atoms};

/// Seconds the closing animation of a dialog runs before it goes.
pub const CLOSE_TIME: f64 = 0.12;

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, PropKind::String, "", doc);
    let b = |name: &str, doc: &str| prop(name, PropKind::Bool, false, doc);
    add_type(ctx, "dialog", "box", "A dialog window: a title, content and a row of dialog-buttons. Shows while `open` is set; `modal` makes it a focus scope with a backdrop.",
        &[("display", "none"), ("flex-direction", "column"), ("role", "dialog"), ("on-key", action::KEY), ("focusable", "false")],
        vec![
            s("title", "Text of the title bar."),
            s("title-key", "Language key of the title."),
            b("open", "The dialog shows. Setting it opens the dialog; picking a button clears it."),
            s("on-close", "Action name sent with the event 'close' when a button is picked (Enter, Escape, a click). Its payload is the button's value."),
            s("closedby", "What closes it besides its buttons: any (Escape, and a press outside it), closerequest (Escape; the default) or none."),
        ])?;
    add_type(ctx, "dialog-header", "box", "The title bar of a dialog; drag it to move a dialog that is not modal. Made by the widget.",
        &[("on-drag", action::DIALOG_DRAG), ("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "dialog-title", "text", "The title text of a dialog. Made by the widget.", &[("pointer-events", "none"), ("flex-grow", "1"), ("role", "heading")], vec![])?;
    add_type(ctx, "dialog-close", "svg", "The close button in the title bar: the same as Escape. Made by the widget.",
        &[("on-click", action::DIALOG_CLOSE), ("focusable", "false"), ("cursor", "pointer"), ("role", "button"), ("label-key", "rf.close"), ("label", "Close")], vec![])?;
    add_type(ctx, "dialog-message", "text", "The message of a dialog made with Widgets::open_dialog, confirm or prompt.", &[], vec![])?;
    add_type(ctx, "dialog-buttons", "box", "The row of buttons at the bottom of a dialog.", &[("flex-direction", "row"), ("justify-content", "flex-end"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "dialog-button", "text", "A button of a dialog: a click, or Enter while it has the focus, closes the dialog with its value.",
        &[("on-click", action::DIALOG_BUTTON), ("role", "button"), ("cursor", "pointer"), ("text-align", "center"), ("white-space", "nowrap")],
        vec![
            s("value", "The result the dialog closes with. Default: the text."),
            b("default", "Enter picks this button."),
            b("cancel", "Escape (and the close button) picks this button."),
        ])?;
    Ok(())
}

/// Type ids and property atoms of the dialog types.
#[derive(Clone, Copy)]
pub(crate) struct DialogNames {
    pub dialog: TypeId,
    pub drawer: super::drawer::DrawerNames,
    header: TypeId,
    button: TypeId,
    open: Atom,
    default: Atom,
    cancel: Atom,
    on_close: Atom,
    value: Atom,
    title: Atom,
    title_key: Atom,
}

impl DialogNames {
    pub(crate) fn new(ui: &Ui) -> Result<DialogNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(DialogNames {
            dialog: type_id(ui, "dialog")?,
            drawer: super::drawer::DrawerNames::new(ui)?,
            header: type_id(ui, "dialog-header")?,
            button: type_id(ui, "dialog-button")?,
            open: a("open"),
            default: a("default"),
            cancel: a("cancel"),
            on_close: a("on-close"),
            value: a("value"),
            title: a("title"),
            title_key: a("title-key"),
        })
    }
}

/// What a dialog's result is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The picked button's value.
    Buttons,
    /// True for "ok".
    Confirm,
    /// The text of this input for "ok", else null.
    Prompt(NodeId),
    /// A drawer: why it closed ("escape", "backdrop", "swipe", "app").
    Drawer,
}

/// An open (or closing) dialog.
pub(crate) struct OpenDialog {
    node: NodeId,
    backdrop: Option<NodeId>,
    /// Where a dialog from markup goes back to: (parent, index).
    home: Option<(NodeId, usize)>,
    kind: Kind,
    /// The `modal` set on the node before it closed (closing clears it).
    modal: Option<Value>,
    /// The focus before it opened.
    back: Option<NodeId>,
    /// A floating dialog is placed once it has a size; a push drawer is
    /// measured (`drawer::measure_push`).
    placed: bool,
    /// When the closing animation ends.
    closing: Option<f64>,
    /// Where the dialog was when a drag started.
    drag_from: (f32, f32),
}

impl OpenDialog {
    pub(crate) fn node(&self) -> NodeId {
        self.node
    }

    pub(crate) fn is_drawer(&self) -> bool {
        self.kind == Kind::Drawer
    }

    pub(crate) fn is_open(&self) -> bool {
        self.closing.is_none()
    }

    pub(crate) fn backdrop(&self) -> Option<NodeId> {
        self.backdrop
    }
}

/// A dialog to build with [`Widgets::open_dialog`].
#[derive(Clone, Debug, Default)]
pub struct DialogSpec<'a> {
    pub title: &'a str,
    /// Language key of the title.
    pub title_key: &'a str,
    /// A text under the title (optional).
    pub message: &'a str,
    pub message_key: &'a str,
    /// The buttons, left to right: (value, text, language key of the text).
    pub buttons: &'a [(&'a str, &'a str, &'a str)],
    /// The value of the button Enter picks ("" for none).
    pub default: &'a str,
    /// The value of the button Escape picks ("" for none: the result is "cancel").
    pub cancel: &'a str,
    /// A backdrop, the rest inert, Tab trapped inside.
    pub modal: bool,
    /// Role `alertdialog` instead of `dialog`: an urgent question.
    pub alert: bool,
    /// Nodes to show between the message and the buttons (the dialog takes them).
    pub content: Option<NodeId>,
    /// The action sent when it closes. Its payload is the picked button's value.
    pub on_close: &'a str,
}

impl<'a> DialogSpec<'a> {
    /// A modal dialog with OK and Cancel (Enter and Escape).
    pub fn new(title: &'a str, on_close: &'a str) -> DialogSpec<'a> {
        DialogSpec { title, on_close, buttons: OK_CANCEL, default: "ok", cancel: "cancel", modal: true, ..DialogSpec::default() }
    }
}

const OK_CANCEL: &[(&str, &str, &str)] = &[("cancel", "Cancel", "rf.cancel"), ("ok", "OK", "rf.ok")];

/// What the user picked, from the "close" action of a dialog:
/// [`Widgets::open_dialog`] and markup dialogs give the button's value
/// (a string), [`Widgets::confirm`] true or false, [`Widgets::prompt`] the
/// typed text, or null when it was cancelled.
pub fn result(a: &Action) -> &Value {
    &a.payload
}

/// Build the title bar of a dialog, then show its title.
pub(crate) fn sync(ui: &mut Ui, n: &super::Names, dialog: NodeId) -> Result<(), Error> {
    let d = &n.dialog;
    if !parts::built(ui, dialog, d.header) {
        let header = parts::add(ui, dialog, 0, "dialog-header", "")?;
        parts::add(ui, header, 0, "dialog-title", "")?;
        let close = parts::add(ui, header, 1, "dialog-close", "")?;
        ui.set(close, atoms::SRC, "rf-close")?;
    }
    let title = parts::part(ui, parts::part(ui, dialog, 0)?, 0)?;
    copy_props(ui, dialog, title, &[(d.title, atoms::TEXT), (d.title_key, atoms::TEXT_KEY)])?;
    // a dialog is named by its title
    copy_props(ui, dialog, dialog, &[(d.title, atoms::LABEL), (d.title_key, atoms::LABEL_KEY)])
}

impl Widgets {
    // ---- the API ----------------------------------------------------------

    /// Build and open a dialog. Returns its node; it is destroyed when it
    /// closes. Picking a button sends `spec.on_close` with the button's
    /// value as payload (see [`result`]).
    pub fn open_dialog(&mut self, ui: &mut Ui, spec: &DialogSpec) -> Result<NodeId, Error> {
        let node = self.build_dialog(ui, spec)?;
        self.show_dialog(ui, node, true, Kind::Buttons)?;
        Ok(node)
    }

    /// A modal OK / Cancel question. Its "close" action has the payload
    /// true (OK) or false (Cancel, Escape).
    pub fn confirm(&mut self, ui: &mut Ui, title: &str, message: &str, on_close: &str) -> Result<NodeId, Error> {
        let spec = DialogSpec { message, alert: true, ..DialogSpec::new(title, on_close) };
        let node = self.build_dialog(ui, &spec)?;
        self.show_dialog(ui, node, true, Kind::Confirm)?;
        Ok(node)
    }

    /// A modal question with a text field, filled with `text`. Its "close"
    /// action has the typed text as payload (OK, Enter), or null (Cancel,
    /// Escape).
    pub fn prompt(&mut self, ui: &mut Ui, title: &str, message: &str, text: &str, on_close: &str) -> Result<NodeId, Error> {
        // (border-box also on a page of the HTML preset, whose `input` is a content box)
        let input = ui.add(None, "input", "box-sizing: border-box")?;
        ui.set(input, atoms::TEXT, text)?;
        ui.set(input, atoms::CLASS, "dialog-input")?;
        ui.set(input, atoms::ON_SUBMIT, action::DIALOG_SUBMIT)?;
        let spec = DialogSpec { message, content: Some(input), ..DialogSpec::new(title, on_close) };
        let node = self.build_dialog(ui, &spec)?;
        self.show_dialog(ui, node, true, Kind::Prompt(input))?;
        Ok(node)
    }

    /// Close a dialog as if `value` was picked: it sends its "close"
    /// action. Set `open` to false instead to close it without one.
    pub fn close_dialog(&mut self, ui: &mut Ui, dialog: NodeId, value: &str) {
        let r = self.pick(ui, dialog, value);
        debug_assert!(r.is_ok(), "close dialog: {r:?}");
    }

    /// The open dialogs, oldest first (the last one is on top).
    pub fn open_dialogs(&self) -> Vec<NodeId> {
        self.dialogs.iter().filter(|d| d.closing.is_none() && !d.is_drawer()).map(|d| d.node).collect()
    }

    // ---- opening and closing ------------------------------------------------

    fn build_dialog(&mut self, ui: &mut Ui, spec: &DialogSpec) -> Result<NodeId, Error> {
        let (root, _) = root_rect(ui).ok_or(Error::NO_NODE)?;
        let d = self.n.dialog;
        let node = ui.add(Some(root), "dialog", "")?;
        for (p, v) in [(d.title, spec.title), (d.title_key, spec.title_key), (d.on_close, spec.on_close)] {
            if !v.is_empty() {
                ui.set(node, p, v)?;
            }
        }
        if spec.modal {
            ui.set(node, atoms::MODAL, true)?;
        }
        if spec.alert {
            ui.set(node, atoms::ROLE, "alertdialog")?;
        }
        ui.set(node, d.open, true)?;
        sync(ui, &self.n, node)?;
        if !spec.message.is_empty() || !spec.message_key.is_empty() {
            let m = ui.add(Some(node), "dialog-message", "")?;
            ui.set(m, atoms::TEXT, spec.message)?;
            if !spec.message_key.is_empty() {
                ui.set(m, atoms::TEXT_KEY, spec.message_key)?;
            }
        }
        if let Some(c) = spec.content {
            ui.append_child(node, c)?;
        }
        if !spec.buttons.is_empty() {
            let row = ui.add(Some(node), "dialog-buttons", "")?;
            for &(value, text, key) in spec.buttons {
                let b = ui.add(Some(row), "dialog-button", "")?;
                ui.set(b, d.value, value)?;
                ui.set(b, atoms::TEXT, text)?;
                if !key.is_empty() {
                    ui.set(b, atoms::TEXT_KEY, key)?;
                }
                if value == spec.default {
                    ui.set(b, d.default, true)?;
                }
                if value == spec.cancel {
                    ui.set(b, d.cancel, true)?;
                }
            }
        }
        Ok(node)
    }

    /// Open `dialog`: move it on top (in a backdrop when modal), show it
    /// and give the focus to its text field or default button.
    fn show_dialog(&mut self, ui: &mut Ui, dialog: NodeId, owned: bool, kind: Kind) -> Result<(), Error> {
        if let Some(i) = self.dialogs.iter().position(|d| d.node == dialog) {
            if self.dialogs[i].closing.is_none() {
                return Ok(());
            }
            self.finish_dialog(ui, i)?; // opened again while closing
        }
        // the root node, not its rect: a dialog with `open` in markup opens
        // before the first layout (Widgets::new syncs at once)
        let root = ui.context().root().ok_or(Error::NO_NODE)?;
        let home = match parent(ui, dialog) {
            Some(p) if !owned => Some((p, children(ui, p).iter().position(|&c| c == dialog).unwrap_or(0))),
            _ => None,
        };
        let modal = flag(ui, dialog, atoms::MODAL);
        let drawer = kind == Kind::Drawer;
        // A dialog stays where it is in the tree, so it is styled as if in
        // place, and shows in the top layer (the newest on top): a modal
        // one in a backdrop that takes its place, a floating one itself.
        // One made in code is at the end of the root.
        let backdrop = if modal {
            // (the core's `backdrop`: CSS styles it as `dialog::backdrop`)
            let b = ui.add(None, "backdrop", "")?;
            ui.set(b, atoms::ROLE, "none")?;
            match home {
                Some((p, at)) => ui.insert_child(p, at, b)?,
                None => ui.append_child(root, b)?,
            }
            ui.append_child(b, dialog)?;
            if drawer {
                super::drawer::dress_backdrop(ui, b, dialog)?;
            }
            Some(b)
        } else if drawer {
            None // (it overlays its parent, or takes room in it: see drawer.rs)
        } else {
            if parent(ui, dialog).is_none() {
                ui.append_child(root, dialog)?;
            }
            ui.set(dialog, atoms::TOP_LAYER, true)?;
            None
        };
        ui.set(dialog, self.n.dialog.open, true)?;
        if drawer {
            parts::show(ui, dialog, true)?;
        } else {
            // the stylesheet shows it (`dialog.open`), so a skin may lay a
            // dialog out as a grid (the icon beside the message)
            ui.set(dialog, atoms::DISPLAY, Value::Null)?;
        }
        ui.remove_class(dialog, "closing")?;
        ui.add_class(dialog, "open")?;
        if modal {
            ui.add_class(dialog, "modal")?;
        }
        if drawer {
            super::drawer::place(ui, &self.n.dialog.drawer, dialog, modal)?;
        }
        let back = ui.focused();
        let first = match kind {
            Kind::Prompt(input) => Some(input),
            // (a modal drawer: the core's focus scope moves the focus to its
            // first control; with none, keys go to the drawer itself)
            Kind::Drawer => None,
            _ => self.dialog_button(ui, dialog, self.n.dialog.default),
        };
        if let Some(f) = first {
            ui.focus(Some(f));
        }
        self.tip.hide(ui);
        let placed = modal || (drawer && !super::drawer::is_push(ui, &self.n.dialog.drawer, dialog));
        self.dialogs.push(OpenDialog { node: dialog, backdrop, home, kind, modal: None, back, placed, closing: None, drag_from: (0.0, 0.0) });
        if drawer {
            self.emit(ui, dialog, self.n.dialog.drawer.on_open, "open");
        }
        Ok(())
    }

    /// The first `dialog-button` of `dialog` with the flag `which` set.
    fn dialog_button(&self, ui: &Ui, dialog: NodeId, which: Atom) -> Option<NodeId> {
        let mut stack = vec![dialog];
        while let Some(n) = stack.pop() {
            if is(ui, n, self.n.dialog.button) && flag(ui, n, which) {
                return Some(n);
            }
            // not into dialogs inside this one
            if n == dialog || !is(ui, n, self.n.dialog.dialog) {
                stack.extend(children(ui, n).iter().rev());
            }
        }
        None
    }

    /// The user picked `value` in `dialog`: close it and send its action.
    pub(crate) fn pick(&mut self, ui: &mut Ui, dialog: NodeId, value: &str) -> Result<(), Error> {
        let Some(d) = self.dialogs.iter().find(|d| d.node == dialog && d.closing.is_none()) else { return Ok(()) };
        let payload = match d.kind {
            Kind::Buttons | Kind::Drawer => Value::from(value),
            Kind::Confirm => Value::Bool(value == "ok"),
            Kind::Prompt(input) if value == "ok" => ui.get(input, atoms::TEXT)?,
            Kind::Prompt(_) => Value::Null,
        };
        let name = string(ui, dialog, self.n.dialog.on_close);
        self.close(ui, dialog)?;
        if !name.is_empty() {
            let (x, y) = ui.layout(dialog).map_or((0.0, 0.0), |l| (l.rect.x, l.rect.y));
            self.out.push(Action { name: name.into(), event: "close", node: dialog, target: dialog, x, y, payload, ..Default::default() });
        }
        Ok(())
    }

    /// Start closing: the dialog plays its closing animation (class
    /// `closing`), takes no more input, and the focus goes back.
    fn close(&mut self, ui: &mut Ui, dialog: NodeId) -> Result<(), Error> {
        let now = ui.now();
        let Some(d) = self.dialogs.iter_mut().find(|d| d.node == dialog && d.closing.is_none()) else { return Ok(()) };
        let (var, time) = if d.kind == Kind::Drawer { ("--rf-drawer-close-time", super::drawer::CLOSE_TIME) } else { ("--rf-dialog-close-time", CLOSE_TIME) };
        d.closing = Some(now + crate::tree::var_number(ui, dialog, var, time));
        d.modal = ui.context().get_set(dialog, atoms::MODAL).cloned();
        let (back, backdrop, drawer) = (d.back, d.backdrop, d.kind == Kind::Drawer);
        // a push drawer slides out from the size it has now
        if drawer && super::drawer::is_push(ui, &self.n.dialog.drawer, dialog) {
            super::drawer::measure_push(ui, dialog)?;
        }
        ui.set(dialog, self.n.dialog.open, false)?;
        ui.set(dialog, atoms::MODAL, false)?;
        ui.set(dialog, atoms::INERT, true)?;
        ui.remove_class(dialog, "open")?;
        ui.remove_class(dialog, "dragging")?;
        ui.add_class(dialog, "closing")?;
        if let Some(b) = backdrop {
            ui.add_class(b, "closing")?;
        }
        if self.popup.as_ref().is_some_and(|p| crate::tree::inside(ui, p.node, dialog)) {
            self.close_popup(ui);
        }
        let lost = ui.focused().is_none_or(|f| crate::tree::inside(ui, f, dialog) || ui.context().node(f).is_none());
        if lost {
            ui.focus(back.filter(|&b| ui.context().node(b).is_some()));
        }
        Ok(())
    }

    /// The closing animation is over: destroy the dialog, or put a dialog
    /// from markup back where it was, hidden.
    fn finish_dialog(&mut self, ui: &mut Ui, i: usize) -> Result<(), Error> {
        let d = self.dialogs.remove(i);
        if ui.context().node(d.node).is_none() {
            if let Some(b) = d.backdrop {
                let _ = ui.destroy(b);
            }
            return Ok(());
        }
        match d.home {
            Some((home, at)) if ui.context().node(home).is_some() => {
                let at = at.min(children(ui, home).len());
                ui.insert_child(home, at, d.node)?;
                for p in [atoms::INERT, atoms::TOP_LAYER, atoms::LEFT, atoms::TOP] {
                    ui.set(d.node, p, Value::Null)?;
                }
                if d.is_drawer() {
                    super::drawer::unplace(ui, d.node)?;
                }
                ui.set(d.node, atoms::MODAL, d.modal.unwrap_or(Value::Null))?;
                ui.remove_class(d.node, "closing")?;
                ui.remove_class(d.node, "modal")?;
                parts::show(ui, d.node, false)?;
            }
            _ => ui.destroy(d.node)?,
        }
        if let Some(b) = d.backdrop {
            ui.destroy(b)?;
        }
        Ok(())
    }

    // ---- per frame ----------------------------------------------------------

    /// Open dialogs whose `open` was set, close those whose `open` was
    /// cleared (from markup, bindings or code). Called after a change.
    pub(crate) fn dialogs_sync(&mut self, ui: &mut Ui, nodes: &[NodeId]) {
        if ui.context().root().is_none() {
            return; // nowhere to show them yet; set_root syncs again
        }
        for &node in nodes {
            let open = flag(ui, node, self.n.dialog.open);
            let known = self.dialogs.iter().find(|d| d.node == node).map(|d| d.closing.is_none());
            let drawer = is(ui, node, self.n.dialog.drawer.drawer);
            let r = match (open, known) {
                (true, None | Some(false)) => self.show_dialog(ui, node, false, if drawer { Kind::Drawer } else { Kind::Buttons }),
                // a drawer tells the app it closed, also when the app closed it
                (false, Some(true)) if drawer => self.pick(ui, node, "app"),
                (false, Some(true)) => self.close(ui, node),
                _ => Ok(()),
            };
            debug_assert!(r.is_ok(), "dialog sync: {r:?}");
        }
    }

    /// Place new floating dialogs, end closing animations, forget dialogs
    /// the app destroyed. Returns true if something changed.
    pub(crate) fn dialogs_frame(&mut self, ui: &mut Ui) -> bool {
        let now = ui.now();
        let mut changed = false;
        let mut i = 0;
        while i < self.dialogs.len() {
            let d = &self.dialogs[i];
            let gone = ui.context().node(d.node).is_none();
            if gone || d.closing.is_some_and(|t| now >= t) {
                let r = self.finish_dialog(ui, i);
                debug_assert!(r.is_ok(), "finish dialog: {r:?}");
                changed = true;
                continue;
            }
            if !d.placed && d.is_drawer() {
                // a push drawer: its size and edge, for the slide
                let r = super::drawer::measure_push(ui, d.node);
                debug_assert!(r.is_ok(), "measure drawer: {r:?}");
                changed |= r.unwrap_or(false);
                self.dialogs[i].placed = true;
            } else if !d.placed
                && let (Some(l), Some((_, view))) = (ui.layout(d.node), root_rect(ui))
            {
                // centered, a bit above the middle
                let (w, h) = (l.rect.width, l.rect.height);
                let (x, y) = (view.x + (view.width - w) / 2.0, view.y + (view.height - h) / 3.0);
                changed |= super::place(ui, d.node, Anchor::Point(x, y)).is_some();
                self.dialogs[i].placed = true;
            }
            i += 1;
        }
        changed
    }

    /// When the next closing animation ends.
    pub(crate) fn dialogs_wake_at(&self) -> Option<f64> {
        self.dialogs.iter().filter_map(|d| d.closing).reduce(f64::min)
    }

    // ---- input --------------------------------------------------------------

    /// A click on a dialog-button or the close button, or Enter in a prompt.
    pub(crate) fn dialog_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(dialog) = closest(ui, a.node, self.n.dialog.dialog) else { return Ok(()) };
        match &*a.name {
            action::DIALOG_BUTTON => {
                let v = self.button_value(ui, a.node);
                self.pick(ui, dialog, &v)
            }
            action::DIALOG_CLOSE => self.cancel_dialog(ui, dialog),
            action::DIALOG_SUBMIT => self.accept_dialog(ui, dialog),
            action::DIALOG_DRAG => self.drag_dialog(ui, dialog, a),
            _ => Ok(()),
        }
    }

    fn button_value(&self, ui: &Ui, button: NodeId) -> String {
        let v = string(ui, button, self.n.dialog.value);
        if v.is_empty() { string(ui, button, atoms::TEXT) } else { v }
    }

    /// The dialog's `closedby`, in lower case ("" when not set).
    fn closed_by(&self, ui: &Ui, dialog: NodeId) -> String {
        string(ui, dialog, ui.context().intern("closedby")).trim().to_ascii_lowercase()
    }

    /// Escape on a dialog: it cancels, unless `closedby` is `none`.
    fn escape_dialog(&mut self, ui: &mut Ui, dialog: NodeId) -> Result<(), Error> {
        if self.closed_by(ui, dialog) == "none" {
            return Ok(());
        }
        self.cancel_dialog(ui, dialog)
    }

    /// A press outside the newest open dialog with `closedby="any"`
    /// closes it as Escape does. True if it did: the press is used.
    pub(crate) fn dialog_outside_press(&mut self, ui: &mut Ui, x: f32, y: f32) -> bool {
        let Some(d) = self.dialogs.iter().rev().find(|d| d.is_open() && !d.is_drawer()) else { return false };
        let dialog = d.node();
        if self.closed_by(ui, dialog) != "any" {
            return false;
        }
        let inside = resting_rect(ui, dialog).is_some_and(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
        if inside {
            return false;
        }
        let r = self.cancel_dialog(ui, dialog);
        debug_assert!(r.is_ok(), "dialog outside press: {r:?}");
        true
    }

    /// Escape: the cancel button, else the result "cancel". A drawer
    /// closes with "escape".
    fn cancel_dialog(&mut self, ui: &mut Ui, dialog: NodeId) -> Result<(), Error> {
        if is(ui, dialog, self.n.dialog.drawer.drawer) {
            return self.pick(ui, dialog, "escape");
        }
        let v = self.dialog_button(ui, dialog, self.n.dialog.cancel).map_or_else(|| "cancel".to_string(), |b| self.button_value(ui, b));
        self.pick(ui, dialog, &v)
    }

    /// Enter: the default button, if there is one.
    fn accept_dialog(&mut self, ui: &mut Ui, dialog: NodeId) -> Result<(), Error> {
        match self.dialog_button(ui, dialog, self.n.dialog.default) {
            Some(b) => {
                let v = self.button_value(ui, b);
                self.pick(ui, dialog, &v)
            }
            None => Ok(()),
        }
    }

    /// A key that reached the dialog (nothing inside took it). Enter or
    /// Space on a focused dialog-button picks it; Enter picks the default
    /// button, Escape the cancel one.
    pub(crate) fn dialog_key(&mut self, ui: &mut Ui, dialog: NodeId, key: &Key) -> Result<bool, Error> {
        // a drawer has no buttons: only Escape
        if is(ui, dialog, self.n.dialog.drawer.drawer) {
            return match key {
                Key::Escape => self.cancel_dialog(ui, dialog).map(|_| true),
                _ => Ok(false),
            };
        }
        let focused_button = ui.focused().filter(|&f| is(ui, f, self.n.dialog.button) && closest(ui, f, self.n.dialog.dialog) == Some(dialog));
        match (key, focused_button) {
            (Key::Enter | Key::Char(' '), Some(b)) => {
                let v = self.button_value(ui, b);
                self.pick(ui, dialog, &v)?;
            }
            (Key::Enter, None) => self.accept_dialog(ui, dialog)?,
            (Key::Escape, _) => self.escape_dialog(ui, dialog)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The open dialog (or drawer) at or above `node`.
    pub(crate) fn dialog_of(&self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        ancestors(ui, node).find(|&n| (is(ui, n, self.n.dialog.dialog) || is(ui, n, self.n.dialog.drawer.drawer)) && self.dialogs.iter().any(|d| d.node == n && d.closing.is_none()))
    }

    /// Enter and Escape while typing in a field of an open dialog: Enter
    /// in a one-line input without its own on-submit picks the default
    /// button, Escape cancels. Returns true if used.
    pub(crate) fn dialog_field_key(&mut self, ui: &mut Ui, key: &Key) -> bool {
        let Some(field) = ui.editing() else { return false };
        let Some(dialog) = self.dialog_of(ui, field) else { return false };
        let r = match key {
            Key::Escape if is(ui, dialog, self.n.dialog.dialog) => self.escape_dialog(ui, dialog),
            Key::Escape => self.cancel_dialog(ui, dialog),
            Key::Enter if !crate::tree::is_a(ui, field, "textarea") && string(ui, field, atoms::ON_SUBMIT).is_empty() && is(ui, dialog, self.n.dialog.dialog) => self.accept_dialog(ui, dialog),
            _ => return false,
        };
        debug_assert!(r.is_ok(), "dialog field key: {r:?}");
        true
    }

    /// Drag a floating dialog by its title bar (inside the window).
    fn drag_dialog(&mut self, ui: &mut Ui, dialog: NodeId, a: &Action) -> Result<(), Error> {
        let Some(i) = self.dialogs.iter().position(|d| d.node == dialog && d.backdrop.is_none() && d.closing.is_none()) else { return Ok(()) };
        let Some(r) = resting_rect(ui, dialog) else { return Ok(()) };
        if a.event == "drag-start" {
            self.dialogs[i].drag_from = (r.x, r.y);
        }
        let Some((_, view)) = root_rect(ui) else { return Ok(()) };
        let (fx, fy) = self.dialogs[i].drag_from;
        let x = (fx + a.dx).min(view.x + view.width - r.width).max(view.x);
        let y = (fy + a.dy).min(view.y + view.height - r.height).max(view.y);
        crate::tree::place_at(ui, dialog, x, y)
    }
}
