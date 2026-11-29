//! Copy, cut and paste: the keys of each platform, in one table, and what
//! the UI asks of the clipboard.
//!
//! renderfi has no OS code, so it does not touch the clipboard itself.
//! When the user copies in a text field, a rich text field or a native
//! widget (the code editor), the UI keeps a [`ClipboardRequest`]. The host
//! (rf-app's `AppWindow`, the C API's run loop) takes the requests with
//! [`Ui::take_clipboard_requests`], moves them to the OS, and gives pasted
//! data back with [`Ui::paste`]. So copy and paste work with no app code.
//!
//! The keys ([`EditKeys`]) are the same for every editable widget:
//!
//! | | macOS | Windows and Linux |
//! |---|---|---|
//! | copy | Cmd+C | Ctrl+C, Ctrl+Insert |
//! | cut | Cmd+X | Ctrl+X, Shift+Delete |
//! | paste | Cmd+V | Ctrl+V, Shift+Insert |
//! | select all | Cmd+A | Ctrl+A |
//! | undo | Cmd+Z | Ctrl+Z |
//! | redo | Cmd+Shift+Z, Cmd+Y | Ctrl+Shift+Z, Ctrl+Y |
//!
//! On Windows and Linux the Super key also works in place of Ctrl
//! (Super+C, Super+V, Super+X), for desktops that pass these keys on.
//! Omarchy (Hyprland) turns Super+C, V and X into Ctrl+C, V, X (or
//! Ctrl+Insert and Shift+Insert in a terminal), sometimes with Super still
//! held: all of these work.
//!
//! On Linux (X11, Wayland) the host turns on the primary selection
//! ([`Ui::set_primary_selection`]): selected text becomes the primary
//! selection, and a middle click in a field pastes it.

use crate::input::{Action, Key, Modifiers};
use crate::richtext::Clip;
use crate::{NodeId, Ui};

/// A command that edits text, as the keys of [`EditKeys`] give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditCommand {
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
}

impl EditCommand {
    /// All commands, in the order of an edit menu.
    pub const ALL: [EditCommand; 6] = [EditCommand::Undo, EditCommand::Redo, EditCommand::Cut, EditCommand::Copy, EditCommand::Paste, EditCommand::SelectAll];

    /// Copy, cut or paste: the commands that use the clipboard.
    pub fn uses_clipboard(self) -> bool {
        matches!(self, EditCommand::Copy | EditCommand::Cut | EditCommand::Paste)
    }

    /// The name used in language keys and actions: "copy", "cut", "paste",
    /// "select-all", "undo", "redo".
    pub fn name(self) -> &'static str {
        match self {
            EditCommand::Copy => "copy",
            EditCommand::Cut => "cut",
            EditCommand::Paste => "paste",
            EditCommand::SelectAll => "select-all",
            EditCommand::Undo => "undo",
            EditCommand::Redo => "redo",
        }
    }

    /// The command of a name from [`EditCommand::name`].
    pub fn from_name(name: &str) -> Option<EditCommand> {
        EditCommand::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// The key table for edit commands: macOS or Windows and Linux. The UI
/// uses [`EditKeys::native`] unless the app sets another one with
/// [`Ui::set_edit_keys`] (tests check both tables on any OS this way).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKeys {
    /// Command (the `logo` modifier) with C, X, V, A, Z and Y.
    Mac,
    /// Ctrl (or Super) with C, X, V, A, Z and Y, and Ctrl+Insert,
    /// Shift+Insert and Shift+Delete.
    Pc,
}

impl Default for EditKeys {
    fn default() -> EditKeys {
        EditKeys::native()
    }
}

impl EditKeys {
    /// The table of the OS this is built for: `Mac` on Apple systems,
    /// else `Pc`.
    pub const fn native() -> EditKeys {
        if cfg!(target_vendor = "apple") { EditKeys::Mac } else { EditKeys::Pc }
    }

    /// The command of a key press, if it is one.
    pub fn command(self, key: &Key, mods: Modifiers) -> Option<EditCommand> {
        // AltGr is Ctrl+Alt on Windows: it types characters, it is no shortcut
        if mods.alt {
            return None;
        }
        let held = match self {
            EditKeys::Mac => mods.logo,
            // Super too: some desktops send Super+C on, or keep Super held
            // while they send Ctrl+C (Omarchy)
            EditKeys::Pc => mods.ctrl || mods.logo,
        };
        match key {
            Key::Char(c) if held => Some(match c.to_ascii_lowercase() {
                'c' => EditCommand::Copy,
                'x' => EditCommand::Cut,
                'v' => EditCommand::Paste,
                'a' => EditCommand::SelectAll,
                'z' if mods.shift => EditCommand::Redo,
                'z' => EditCommand::Undo,
                'y' => EditCommand::Redo,
                _ => return None,
            }),
            Key::Insert if self == EditKeys::Pc && mods.ctrl && !mods.shift => Some(EditCommand::Copy),
            Key::Insert if self == EditKeys::Pc && mods.shift && !mods.ctrl => Some(EditCommand::Paste),
            Key::Delete if self == EditKeys::Pc && mods.shift && !mods.ctrl => Some(EditCommand::Cut),
            _ => None,
        }
    }
}

/// What the UI asks of the clipboard. The host carries it out (see the
/// module documentation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardRequest {
    /// Put this on the clipboard (`primary`: on the primary selection).
    /// `clip.html` goes as `text/html` next to the text.
    Set { primary: bool, clip: Clip },
    /// Read the clipboard (`primary`: the primary selection) and give the
    /// data to [`Ui::paste`]. `rich`: HTML is wanted when there is some
    /// (a rich text field), else plain text.
    Paste { primary: bool, rich: bool },
}

/// What a native widget needs to know about the edit keys and the
/// clipboard (see [`crate::WidgetCx::edit_command`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditEnv {
    pub keys: EditKeys,
    /// The UI serves copy, cut and paste ([`Ui::set_clipboard_keys`]).
    pub clipboard: bool,
    /// The host has a primary selection ([`Ui::set_primary_selection`]).
    pub primary: bool,
}

/// What selection the primary selection last got.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Field(NodeId, usize, usize),
    Text(crate::select::TextSelection),
    /// A native widget, and how many times it said its selection changed.
    Native(NodeId, u64),
}

/// The clipboard state of a UI (kept in the input state).
pub(crate) struct ClipState {
    pub env: EditEnv,
    pub requests: Vec<ClipboardRequest>,
    /// Bumped when a native widget says its selection changed.
    pub native_changes: u64,
    seen: Option<Seen>,
}

impl Default for ClipState {
    fn default() -> ClipState {
        ClipState { env: EditEnv { keys: EditKeys::native(), clipboard: true, primary: false }, requests: Vec::new(), native_changes: 0, seen: None }
    }
}

impl Ui {
    /// The key table of edit commands (default: [`EditKeys::native`]).
    pub fn set_edit_keys(&mut self, keys: EditKeys) {
        self.input.clip.env.keys = keys;
    }

    pub fn edit_keys(&self) -> EditKeys {
        self.input.clip.env.keys
    }

    /// The edit command of a key press with this UI's key table.
    pub fn edit_command_of(&self, key: &Key, mods: Modifiers) -> Option<EditCommand> {
        self.input.clip.env.keys.command(key, mods)
    }

    /// On by default: copy, cut and paste keys (and the edit menu of
    /// rf-widgets) in text fields and native widgets become
    /// [`ClipboardRequest`]s for the host. Off: the UI leaves these keys
    /// alone (fields do nothing with them, the code editor only sends its
    /// events), for apps that handle them themselves.
    pub fn set_clipboard_keys(&mut self, on: bool) {
        self.input.clip.env.clipboard = on;
    }

    pub fn clipboard_keys(&self) -> bool {
        self.input.clip.env.clipboard
    }

    /// Hosts with a primary selection (X11, Wayland) turn this on: then
    /// selected text goes to the primary selection, and a middle click in
    /// a text field or the code editor pastes it. Off by default.
    pub fn set_primary_selection(&mut self, on: bool) {
        self.input.clip.env.primary = on;
    }

    pub fn primary_selection(&self) -> bool {
        self.input.clip.env.primary
    }

    pub(crate) fn edit_env(&self) -> EditEnv {
        self.input.clip.env
    }

    /// Ask the host for something (a native widget's requests come here too).
    pub fn push_clipboard_request(&mut self, request: ClipboardRequest) {
        self.input.clip.requests.push(request);
    }

    /// What the UI asks of the clipboard since the last call, oldest
    /// first. The host calls this after input (rf-app does it for you).
    /// With the primary selection on, a new selection is added here once
    /// the mouse button is up, so a drag does not copy at every move.
    pub fn take_clipboard_requests(&mut self) -> Vec<ClipboardRequest> {
        if self.input.clip.env.primary {
            self.offer_primary();
        }
        std::mem::take(&mut self.input.clip.requests)
    }

    /// The selection as the primary selection: when it changed and is not
    /// being dragged any more.
    fn offer_primary(&mut self) {
        let seen = if let Some(e) = self.input.edit {
            if e.dragging {
                return;
            }
            Some(Seen::Field(e.node, e.caret, e.anchor))
        } else if let Some(f) = self.native_selecting() {
            if self.native_buttons_down() {
                return;
            }
            Some(Seen::Native(f, self.input.clip.native_changes))
        } else if let Some(s) = self.input.text_sel {
            if s.dragging {
                return;
            }
            Some(Seen::Text(s))
        } else {
            None
        };
        if seen == self.input.clip.seen {
            return;
        }
        self.input.clip.seen = seen;
        // an empty selection keeps what the primary selection had (as on X11)
        if seen.is_some()
            && let Some(text) = self.selected_text().filter(|t| !t.is_empty())
        {
            self.input.clip.requests.push(ClipboardRequest::Set { primary: true, clip: Clip { text, html: None } });
        }
    }

    /// Run an edit command on what has the focus: the edited text field,
    /// a native widget (the code editor), or plain text (copy the
    /// selection; Select All: all the text, see [`Ui::select_all_text`]).
    /// The edit menu uses this; a screen reader's copy, cut and paste too.
    /// Copy, cut and paste add [`ClipboardRequest`]s (even with
    /// [`Ui::set_clipboard_keys`] off: this is an explicit call).
    pub fn edit_command(&mut self, cmd: EditCommand) -> Vec<Action> {
        if self.input.edit.is_none()
            && let Some(mut out) = self.rich_edit_command(cmd)
        {
            self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
            return out;
        }
        if self.input.edit.is_some() {
            let mut out = self.field_command(cmd);
            self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
            return out;
        }
        // (a widget that does not use the command leaves it to the text selection)
        if let Some(f) = self.input.focused.filter(|&f| self.is_native(f))
            && let Some(out) = self.native_command(f, cmd)
        {
            return out;
        }
        match cmd {
            EditCommand::Copy => self.copy_plain_text(),
            EditCommand::SelectAll => self.select_all_text(self.input.text_sel.and_then(|s| s.within)),
            _ => {}
        }
        Vec::new()
    }

    /// What is selected outside text fields, for the clipboard: the
    /// selection of the focused native widget that keeps one, else the
    /// selected plain text.
    pub(crate) fn unedited_clip(&self) -> Option<Clip> {
        match self.native_selected_clip() {
            Some(own) => own,
            None => self.plain_clip(),
        }
    }

    /// The selected plain text for the clipboard (text that is not in a
    /// field, and the native widgets that take part in the selection).
    fn plain_clip(&self) -> Option<Clip> {
        match self.text_selection()[..] {
            // one native widget alone: what it gives, with its richer form
            // (a formula as MathML next to its source)
            [(n, a, z)] if self.is_native(n) => self.native_copy(n, a, z),
            _ => self.selected_plain_text().map(|text| Clip { text, html: None }),
        }
    }

    /// Copy the selected plain text.
    pub(crate) fn copy_plain_text(&mut self) {
        if let Some(clip) = self.plain_clip() {
            self.push_clipboard_request(ClipboardRequest::Set { primary: false, clip });
        }
    }

    /// An edit command for the edited field.
    pub(crate) fn field_command(&mut self, cmd: EditCommand) -> Vec<Action> {
        let Some(e) = self.edit_state() else { return Vec::new() };
        // a readonly field copies and selects; Cut and Paste do nothing (as in browsers)
        if matches!(cmd, EditCommand::Cut | EditCommand::Paste) && self.ctx.get_set(e.node, crate::atoms::READONLY) == Some(&rf_core::Value::Bool(true)) {
            return Vec::new();
        }
        match cmd {
            EditCommand::Copy | EditCommand::Cut => {
                let Some(clip) = self.copy_selection() else { return Vec::new() };
                self.push_clipboard_request(ClipboardRequest::Set { primary: false, clip });
                if cmd == EditCommand::Cut { self.insert_text("") } else { Vec::new() }
            }
            EditCommand::Paste => {
                let rich = self.field(e.node).rich && self.is_textarea(e.node);
                self.push_clipboard_request(ClipboardRequest::Paste { primary: false, rich });
                Vec::new()
            }
            EditCommand::SelectAll => {
                let len = self.doc_view(e.node).len();
                self.select_text(e.node, 0, len);
                Vec::new()
            }
            EditCommand::Undo | EditCommand::Redo => self.undo(cmd == EditCommand::Redo),
        }
    }

    /// Paste data from the clipboard into what has the focus: the edited
    /// field (HTML with its styles into a rich textarea, else the text),
    /// or a native widget (the code editor pastes one line per caret when
    /// the counts match). The host calls this with the answer to a
    /// [`ClipboardRequest::Paste`]. Returns the `on-change` actions. The
    /// UI's hooks ([`Ui::add_hook`]) see the text first and can take it.
    pub fn paste(&mut self, text: Option<&str>, html: Option<&str>) -> Vec<Action> {
        if self.has_hooks()
            && let Some(actions) = self.hook_paste(text, html)
        {
            return actions;
        }
        if self.input.edit.is_none()
            && let Some(mut out) = self.rich_paste(text, html)
        {
            self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
            return out;
        }
        if self.input.edit.is_some() {
            let mut out = self.paste_field(text, html);
            self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
            return out;
        }
        let text = match (text, html) {
            (Some(t), _) => t.to_string(),
            (None, Some(h)) => crate::richtext::from_html(h).text,
            (None, None) => return Vec::new(),
        };
        self.input.serial += 1;
        self.native_paste(&text)
    }

    /// A text field (`input`, `textarea`) or a native widget that edits
    /// text (role `textbox`, such as the code editor).
    pub fn is_editable(&self, node: NodeId) -> bool {
        if self.is_input(node) || self.is_contenteditable(node) {
            return true;
        }
        let role = self.ctx.get_set(node, crate::atoms::ROLE).cloned().or_else(|| self.ctx.type_default(node, crate::atoms::ROLE));
        self.is_native(node) && matches!(role, Some(rf_core::Value::Atom(a)) if self.ctx.atom_name(a).as_deref() == Some("textbox"))
    }

    /// The editable node ([`Ui::is_editable`]) at a point, or above the
    /// node there. rf-widgets opens its edit menu on it.
    pub fn editable_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let mut at = self.hit_test(x, y);
        while let Some(n) = at {
            if self.is_editable(n) {
                return Some(n);
            }
            at = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    /// Before an edit menu opens over `node` at a point: the node gets the
    /// focus, and in a text field a point outside the selection moves the
    /// caret there (a native widget does this on its right-click itself).
    pub fn focus_for_edit_menu(&mut self, node: NodeId, x: f32, y: f32) {
        if !self.is_input(node) {
            if self.focused() != Some(node) {
                self.focus(Some(node));
            }
            return;
        }
        let editing = self.editing() == Some(node);
        if !editing {
            self.focus(Some(node));
        }
        let (at, _) = self.offset_at(node, x, y);
        let inside = editing && self.selection().is_some_and(|(_, a, b)| a <= at && at <= b);
        if !inside {
            self.select_text(node, at, at);
        }
    }

    /// Middle click at a point of a field: the caret goes there and the
    /// primary selection is asked for.
    pub(crate) fn paste_primary_at(&mut self, hit: Option<NodeId>, x: f32, y: f32) {
        let Some(n) = hit.filter(|&n| self.is_input(n)) else { return };
        if self.editing() != Some(n) {
            self.focus(Some(n));
        }
        let (at, _) = self.offset_at(n, x, y);
        self.select_text(n, at, at);
        let rich = self.field(n).rich && self.is_textarea(n);
        self.push_clipboard_request(ClipboardRequest::Paste { primary: true, rich });
    }
}
