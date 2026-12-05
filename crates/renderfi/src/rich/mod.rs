//! Rich text editing in place: the `contenteditable` property, with the
//! editing APIs that rich text editors of the web build on (beforeinput,
//! input, selectionchange, a Selection with anchor and focus, commands
//! like execCommand).
//!
//! How it works:
//! - A node with `contenteditable` (the host) gets a model: a list of
//!   blocks of styled text ([`Doc`], doc.rs). It is read from the host's
//!   `markup` property, or from the nodes inside the host, when the host
//!   first shows up in an update.
//! - The view (view.rs) makes real nodes from the model: a `p`, `h1`,
//!   `blockquote` or `li` per block, with `strong`, `em`, `u`, `s`,
//!   `code` and `a` spans inside (core types with a class when the HTML
//!   preset is off). So CSS styles the content like any other markup.
//! - Every edit is a splice of blocks: the view makes the nodes of only the
//!   changed blocks again. Typing changes one text node, so only its
//!   paragraph is laid out again, also in a long document.
//! - The caret and the selection live in the model (block, byte offset).
//!   They are drawn with the selection of plain text (select.rs) and a
//!   caret in the text node of the focus block.
//! - keys.rs turns keys, the pointer, the input method and the clipboard
//!   into edits. Each edit asks the host's beforeinput callback first
//!   (it can cancel), then is one undo step, then sends `input`.
//!
//! An app that has no editable node pays one property lookup per changed
//! node in an update, and nothing per frame.

mod doc;
mod keys;
mod view;

pub use doc::{Align, Block, BlockKind, Doc, MixedStyles, Pos, Sel, from_markup, to_markup};

use crate::{Action, NodeId, Ui, atoms};
use rf_core::Value;
use rf_text::Attrs;
use rf_util::FastMap;
use std::sync::Arc;

/// What [`Ui::text_edit`] does (see `RfTextCommand` in the spec for each).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextCommand {
    InsertText,
    InsertParagraph,
    InsertLineBreak,
    DeleteBackward,
    DeleteForward,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Code,
    Link,
    RemoveFormat,
    Paragraph,
    Heading,
    Blockquote,
    BulletList,
    NumberedList,
    Indent,
    Outdent,
    AlignStart,
    AlignCenter,
    AlignEnd,
    AlignJustify,
    Undo,
    Redo,
    SelectAll,
    Copy,
    Cut,
    Paste,
    PastePlain,
    SetMarkup,
    /// The color of the text: `text` is a CSS color (`#e5534b`,
    /// `rgb(...)`, a name); empty takes it away.
    TextColor,
    /// A highlight: `text` is the CSS color behind the text. When all the
    /// selection has that color already, or `text` is empty, the
    /// highlight goes.
    Highlight,
    /// The font size: `text` is a CSS size (`18px`, `12pt`, `1.5rem`,
    /// `large`); empty takes it away.
    FontSize,
    /// The font: `text` is a CSS font-family list (`Georgia, serif`);
    /// empty takes it away.
    FontFamily,
}

/// A command for [`Ui::text_edit`] and where it runs.
#[derive(Clone, Copy, Debug)]
pub struct TextEditInfo<'a> {
    /// The editable node, or a node inside it. None: the focused one.
    pub node: Option<NodeId>,
    pub command: TextCommand,
    /// InsertText: the text; Link: the target (empty: no link);
    /// SetMarkup: the markup; TextColor, Highlight: a CSS color;
    /// FontSize: a CSS size; FontFamily: a font-family list. Else empty.
    pub text: &'a str,
    /// Heading: 1 to 6.
    pub level: u32,
}

impl TextEditInfo<'static> {
    /// A command without text, on the focused editable node.
    pub fn new(command: TextCommand) -> Self {
        TextEditInfo { node: None, command, text: "", level: 0 }
    }
}

/// The styles at the selection, for a toolbar ([`Ui::text_format`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextFormat {
    /// The styles all the selected text has; with only a caret, what
    /// typing there gives. `link` is the target when all of it links there;
    /// `color`, `background`, `font_size` and `font_family` are the value
    /// all of it has (None: none, or mixed: see `mixed`).
    pub marks: Attrs,
    /// The value styles that differ over the selection.
    pub mixed: MixedStyles,
    /// The block of the focus.
    pub block: BlockKind,
    pub indent: u8,
    pub align: Align,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// The inputType of beforeinput and input, as in the Input Events spec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditInputType {
    InsertText,
    InsertReplacementText,
    InsertLineBreak,
    InsertParagraph,
    InsertOrderedList,
    InsertUnorderedList,
    InsertFromPaste,
    InsertFromDrop,
    InsertCompositionText,
    InsertLink,
    DeleteContentBackward,
    DeleteContentForward,
    DeleteWordBackward,
    DeleteWordForward,
    DeleteByCut,
    DeleteByDrag,
    HistoryUndo,
    HistoryRedo,
    FormatBold,
    FormatItalic,
    FormatUnderline,
    FormatStrikeThrough,
    FormatCode,
    FormatRemove,
    FormatBlock,
    FormatIndent,
    FormatOutdent,
    FormatJustifyLeft,
    FormatJustifyCenter,
    FormatJustifyRight,
    FormatJustifyFull,
    FormatFontColor,
    FormatBackColor,
    FormatFontName,
    FormatFontSize,
}

impl EditInputType {
    /// All of them, in the order of `RfEditInputType`.
    pub const ALL: [EditInputType; 35] = [
        EditInputType::InsertText,
        EditInputType::InsertReplacementText,
        EditInputType::InsertLineBreak,
        EditInputType::InsertParagraph,
        EditInputType::InsertOrderedList,
        EditInputType::InsertUnorderedList,
        EditInputType::InsertFromPaste,
        EditInputType::InsertFromDrop,
        EditInputType::InsertCompositionText,
        EditInputType::InsertLink,
        EditInputType::DeleteContentBackward,
        EditInputType::DeleteContentForward,
        EditInputType::DeleteWordBackward,
        EditInputType::DeleteWordForward,
        EditInputType::DeleteByCut,
        EditInputType::DeleteByDrag,
        EditInputType::HistoryUndo,
        EditInputType::HistoryRedo,
        EditInputType::FormatBold,
        EditInputType::FormatItalic,
        EditInputType::FormatUnderline,
        EditInputType::FormatStrikeThrough,
        EditInputType::FormatCode,
        EditInputType::FormatRemove,
        EditInputType::FormatBlock,
        EditInputType::FormatIndent,
        EditInputType::FormatOutdent,
        EditInputType::FormatJustifyLeft,
        EditInputType::FormatJustifyCenter,
        EditInputType::FormatJustifyRight,
        EditInputType::FormatJustifyFull,
        EditInputType::FormatFontColor,
        EditInputType::FormatBackColor,
        EditInputType::FormatFontName,
        EditInputType::FormatFontSize,
    ];

    /// The name of the web: insertText, formatBold ...
    pub fn name(self) -> &'static str {
        match self {
            EditInputType::InsertText => "insertText",
            EditInputType::InsertReplacementText => "insertReplacementText",
            EditInputType::InsertLineBreak => "insertLineBreak",
            EditInputType::InsertParagraph => "insertParagraph",
            EditInputType::InsertOrderedList => "insertOrderedList",
            EditInputType::InsertUnorderedList => "insertUnorderedList",
            EditInputType::InsertFromPaste => "insertFromPaste",
            EditInputType::InsertFromDrop => "insertFromDrop",
            EditInputType::InsertCompositionText => "insertCompositionText",
            EditInputType::InsertLink => "insertLink",
            EditInputType::DeleteContentBackward => "deleteContentBackward",
            EditInputType::DeleteContentForward => "deleteContentForward",
            EditInputType::DeleteWordBackward => "deleteWordBackward",
            EditInputType::DeleteWordForward => "deleteWordForward",
            EditInputType::DeleteByCut => "deleteByCut",
            EditInputType::DeleteByDrag => "deleteByDrag",
            EditInputType::HistoryUndo => "historyUndo",
            EditInputType::HistoryRedo => "historyRedo",
            EditInputType::FormatBold => "formatBold",
            EditInputType::FormatItalic => "formatItalic",
            EditInputType::FormatUnderline => "formatUnderline",
            EditInputType::FormatStrikeThrough => "formatStrikeThrough",
            EditInputType::FormatCode => "formatCode",
            EditInputType::FormatRemove => "formatRemove",
            EditInputType::FormatBlock => "formatBlock",
            EditInputType::FormatIndent => "formatIndent",
            EditInputType::FormatOutdent => "formatOutdent",
            EditInputType::FormatJustifyLeft => "formatJustifyLeft",
            EditInputType::FormatJustifyCenter => "formatJustifyCenter",
            EditInputType::FormatJustifyRight => "formatJustifyRight",
            EditInputType::FormatJustifyFull => "formatJustifyFull",
            EditInputType::FormatFontColor => "formatFontColor",
            EditInputType::FormatBackColor => "formatBackColor",
            EditInputType::FormatFontName => "formatFontName",
            EditInputType::FormatFontSize => "formatFontSize",
        }
    }

    /// The index in `RfEditInputType`.
    pub fn index(self) -> u32 {
        EditInputType::ALL.iter().position(|&t| t == self).unwrap_or(0) as u32
    }
}

/// A place in editable content as the web's Selection gives it: a text
/// node (of one block) and a byte offset in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextPoint {
    pub node: NodeId,
    pub offset: usize,
}

/// The selection of editable content ([`Ui::editable_selection`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditableSelection {
    /// The editable node.
    pub editable: NodeId,
    pub anchor: TextPoint,
    pub focus: TextPoint,
    /// The same ends in the model: (block, byte offset).
    pub anchor_pos: Pos,
    pub focus_pos: Pos,
}

impl EditableSelection {
    pub fn is_collapsed(&self) -> bool {
        self.anchor_pos == self.focus_pos
    }
}

/// An edit about to happen, for the beforeinput callback.
#[derive(Clone, Debug)]
pub struct BeforeInput<'a> {
    pub editable: NodeId,
    pub input_type: EditInputType,
    /// The inserted text (insertText, a plain paste, insertLink: the target).
    pub data: Option<&'a str>,
    /// The range it changes, in text order (the web's getTargetRanges).
    pub target: (TextPoint, TextPoint),
}

/// The beforeinput callback of an editable node: false cancels the edit.
pub type BeforeInputFn = Box<dyn FnMut(&BeforeInput) -> bool + Send>;

/// How an edit joins the undo history: runs of typing (or of deleting)
/// in one block merge into one step, and so do runs of one value style
/// on the same selection (a color picker sends a color for each move).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepKind {
    Typing,
    Delete,
    Style(EditInputType),
    Other,
}

/// One undo step: the blocks at `at` were `before` and became `after`.
struct Step {
    at: usize,
    before: Vec<Block>,
    after: Vec<Block>,
    sel_before: Sel,
    sel_after: Sel,
    kind: StepKind,
}

/// Most undo steps kept per editable node.
const UNDO_LIMIT: usize = 500;

#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The caret moved since the last edit: the next edit is a new step.
    sealed: bool,
}

impl History {
    fn record(&mut self, step: Step) {
        self.redo.clear();
        let merge = !self.sealed
            && step.kind != StepKind::Other
            && self.undo.last().is_some_and(|l| {
                let same = l.kind == step.kind && l.at == step.at;
                match step.kind {
                    StepKind::Style(_) => same && l.after.len() == step.before.len() && l.sel_after == step.sel_before,
                    _ => same && l.after.len() == 1 && step.before.len() == 1 && step.after.len() == 1,
                }
            });
        if merge {
            let last = self.undo.last_mut().unwrap();
            last.after = step.after;
            last.sel_after = step.sel_after;
        } else {
            self.undo.push(step);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.sealed = false;
    }
}

/// Docs this big (bytes of text) write `markup` only when asked
/// (`Ui::get`, the end of the edit), so typing never copies them.
const EAGER_MARKUP: usize = 64 * 1024;

/// One editable node.
pub(crate) struct Editable {
    pub doc: Doc,
    /// contenteditable="plaintext-only".
    pub plain: bool,
    /// The text node of each block.
    pub nodes: Vec<NodeId>,
    /// The children of the host the blocks make, in order, with the number
    /// of blocks in each (a list holds a run of items).
    pub tops: Vec<(NodeId, usize)>,
    pub sel: Sel,
    /// The caret is drawn at the end of a wrapped line (see edit.rs).
    pub upstream: bool,
    /// The x (window) the caret keeps while it moves up and down.
    pub goal_x: Option<f32>,
    /// Styles chosen at a caret (Ctrl+B with nothing selected) for the
    /// next typed text.
    pub typing: Option<(Pos, Attrs)>,
    history: History,
    /// The IME composition shown at the caret.
    pub preedit: String,
    /// A composition just ended: the next text is its commit.
    pub composed: bool,
    /// The markup last written to the property (None: not written).
    pub written: Option<Arc<str>>,
    /// The property is behind the model (a big document).
    pub stale: bool,
    pub filter: Option<BeforeInputFn>,
    /// The mouse: a drag extends the selection; a click count unit.
    pub dragging: bool,
    pub unit: u8,
    pub unit_range: (Pos, Pos),
    /// A press inside the selection: a drag moves the selected content.
    pub drag_move: Option<(f32, f32)>,
    pub drop_at: Option<Pos>,
    /// Scroll the caret into view at the next paint.
    pub reveal: bool,
}

/// The editable nodes of a UI.
#[derive(Default)]
pub(crate) struct RichStore {
    pub hosts: FastMap<NodeId, Editable>,
    /// The stylesheet for content without the HTML preset is in.
    pub sheet: bool,
    /// The host whose caret and selection the frame shows.
    pub shown: Option<NodeId>,
    /// The paste that was asked for is plain text (Ctrl+Shift+V).
    pub paste_plain: bool,
    /// The block nodes that have a selected part in `FrameState::selected`.
    pub marked: Vec<NodeId>,
}

/// What `contenteditable` asks for: None (not editable), Some(false)
/// rich text, Some(true) plain text only.
fn mode_of(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "" | "true" => Some(false),
            "plaintext-only" => Some(true),
            _ => None,
        },
        Some(Value::Bool(true)) => Some(false),
        _ => None,
    }
}

impl Ui {
    // ---- the hosts ------------------------------------------------------

    /// Find new editable nodes and changes of the ones there are (called
    /// in each update, before styles and layout).
    pub(crate) fn rich_sync(&mut self) {
        if !self.rich.hosts.is_empty() && !self.ctx.tree().detached().is_empty() {
            let gone: Vec<NodeId> = self.rich.hosts.keys().copied().filter(|&h| self.ctx.node(h).is_none()).collect();
            for h in gone {
                self.rich.hosts.remove(&h);
                if self.rich.shown == Some(h) {
                    self.rich.shown = None;
                }
            }
        }
        let changed: Vec<NodeId> = self.ctx.tree().changed().iter().copied().filter(|&n| self.rich.hosts.contains_key(&n) || self.ctx.get_set(n, atoms::CONTENTEDITABLE).is_some()).collect();
        for n in changed {
            self.rich_sync_node(n);
        }
    }

    /// Bring one node in line with its `contenteditable` and `markup`.
    pub(crate) fn rich_sync_node(&mut self, n: NodeId) {
        if self.ctx.node(n).is_none() {
            return;
        }
        let mode = mode_of(self.ctx.get_set(n, atoms::CONTENTEDITABLE));
        let markup = match self.ctx.get_set(n, atoms::MARKUP) {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        let Some(e) = self.rich.hosts.get_mut(&n) else {
            if let Some(plain) = mode {
                self.rich_mount(n, plain, markup);
            }
            return;
        };
        let Some(plain) = mode else {
            // not editable any more: the nodes stay as they are
            self.rich.hosts.remove(&n);
            self.rich_show();
            return;
        };
        e.plain = plain;
        if let Some(m) = markup
            && e.written.as_deref() != Some(&*m)
        {
            // the app (or a signal) set other content
            let blocks = from_markup(&m, plain);
            e.written = Some(m);
            e.history = History::default();
            let all = e.doc.blocks.len();
            let sp = e.doc.splice(0, all, blocks);
            e.sel = Sel::caret(Pos::default());
            e.typing = None;
            self.rich_render(n, &sp);
            self.rich_placeholder(n);
            self.rich_show();
        }
    }

    /// Make `host` editable: read its content and make the nodes of the model.
    fn rich_mount(&mut self, host: NodeId, plain: bool, markup: Option<Arc<str>>) {
        let src = match &markup {
            Some(m) => m.to_string(),
            None => self.rich_nodes_markup(host),
        };
        let doc = Doc { blocks: from_markup(&src, plain) };
        if !self.rich.sheet && !self.html_preset() {
            self.rich.sheet = true;
            self.rich_add_sheet();
        }
        let e = Editable {
            doc,
            plain,
            nodes: Vec::new(),
            tops: Vec::new(),
            sel: Sel::default(),
            upstream: false,
            goal_x: None,
            typing: None,
            history: History::default(),
            preedit: String::new(),
            composed: false,
            written: markup,
            stale: false,
            filter: None,
            dragging: false,
            unit: 1,
            unit_range: (Pos::default(), Pos::default()),
            drag_move: None,
            drop_at: None,
            reveal: false,
        };
        self.rich.hosts.insert(host, e);
        self.rich_build_all(host);
        if self.rich.hosts.get(&host).is_some_and(|e| e.written.is_none()) {
            self.rich_write_markup(host);
        }
        self.rich_placeholder(host);
        if self.input.focused == Some(host) {
            self.rich_show();
        }
    }

    /// The editable node at or above `node`.
    pub(crate) fn rich_host_of(&self, node: NodeId) -> Option<NodeId> {
        if self.rich.hosts.is_empty() {
            return None;
        }
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.rich.hosts.contains_key(&n) {
                return Some(n);
            }
            cur = self.ctx.node(n).and_then(|x| x.parent);
        }
        None
    }

    /// The editable node that has the focus.
    pub(crate) fn rich_focused(&self) -> Option<NodeId> {
        self.input.focused.filter(|f| self.rich.hosts.contains_key(f))
    }

    /// The editable node a call means: `node` or the one above it, else
    /// the focused one. Registers a node that got contenteditable since
    /// the last update.
    fn rich_target(&mut self, node: Option<NodeId>) -> Option<NodeId> {
        if let Some(n) = node {
            if let Some(h) = self.rich_host_of(n) {
                return Some(h);
            }
            if mode_of(self.ctx.get_set(n, atoms::CONTENTEDITABLE)).is_some() {
                self.rich_sync_node(n);
                return self.rich.hosts.contains_key(&n).then_some(n);
            }
            return None;
        }
        self.rich_focused()
    }

    fn rich_target_ref(&self, node: Option<NodeId>) -> Option<NodeId> {
        match node {
            Some(n) => self.rich_host_of(n),
            None => self.rich_focused(),
        }
    }

    /// True when `node` is an editable node (contenteditable).
    pub fn is_contenteditable(&self, node: NodeId) -> bool {
        self.rich.hosts.contains_key(&node)
    }

    /// The focus changed: show or hide the caret.
    pub(crate) fn rich_focus_changed(&mut self, old: Option<NodeId>, new: Option<NodeId>) {
        if self.rich.hosts.is_empty() {
            return;
        }
        if let Some(o) = old.filter(|o| Some(*o) != new)
            && let Some(e) = self.rich.hosts.get_mut(&o)
        {
            e.history.sealed = true;
            e.dragging = false;
            if !e.preedit.is_empty() {
                // the composition stays as typed text, as a blur does on
                // the web; the input method drops its own
                let out = self.rich_commit_preedit(o);
                self.input.pending.extend(out);
                self.input.ime_reset = true;
            }
            if self.rich.hosts.get(&o).is_some_and(|e| e.stale) {
                self.rich_write_markup_now(o);
            }
        }
        self.rich_show();
    }

    // ---- the central edit -----------------------------------------------

    /// Ask the beforeinput callback of `host` about an edit.
    fn rich_allow(&mut self, host: NodeId, input_type: EditInputType, data: Option<&str>, target: (Pos, Pos)) -> bool {
        let Some(mut f) = self.rich.hosts.get_mut(&host).and_then(|e| e.filter.take()) else { return true };
        let (a, b) = (target.0.min(target.1), target.0.max(target.1));
        let info = BeforeInput { editable: host, input_type, data, target: (self.rich_point(host, a), self.rich_point(host, b)) };
        let ok = f(&info);
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.filter.get_or_insert(f);
        }
        ok
    }

    /// A model position as a node and offset.
    pub(crate) fn rich_point(&self, host: NodeId, p: Pos) -> TextPoint {
        let node = self.rich.hosts.get(&host).and_then(|e| e.nodes.get(p.block).copied()).unwrap_or(NodeId::NULL);
        TextPoint { node, offset: p.offset }
    }

    /// Run an edit: ask beforeinput, change the model with `f` (it gives
    /// the splice and the new selection), record it for undo, make the
    /// changed nodes, write `markup`, and give the actions.
    pub(crate) fn rich_edit(&mut self, host: NodeId, input_type: EditInputType, data: Option<&str>, target: (Pos, Pos), kind: StepKind, f: impl FnOnce(&mut Doc) -> Option<(doc::Splice, Sel)>) -> Vec<Action> {
        if !self.rich_allow(host, input_type, data, target) {
            return Vec::new();
        }
        let Some(e) = self.rich.hosts.get_mut(&host) else { return Vec::new() };
        let before = e.sel;
        let Some((mut sp, sel)) = f(&mut e.doc) else { return Vec::new() };
        e.doc.normalize_lists(&mut sp);
        let sel = Sel { anchor: e.doc.clamp(sel.anchor), focus: e.doc.clamp(sel.focus) };
        let after = e.doc.blocks[sp.at..sp.at + sp.inserted].to_vec();
        e.history.record(Step { at: sp.at, before: sp.removed.clone(), after, sel_before: before, sel_after: sel, kind });
        e.sel = sel;
        e.goal_x = None;
        e.upstream = false;
        e.reveal = true;
        if e.typing.as_ref().is_some_and(|(p, _)| *p != sel.focus) {
            e.typing = None;
        }
        self.input.serial += 1;
        self.rich_render(host, &sp);
        self.rich_changed(host, input_type, true)
    }

    /// After the model of `host` changed: write `markup`, the placeholder
    /// state, the caret, and the actions (beforeinput, input,
    /// selectionchange).
    fn rich_changed(&mut self, host: NodeId, input_type: EditInputType, sel_moved: bool) -> Vec<Action> {
        self.rich_write_markup(host);
        self.rich_placeholder(host);
        self.rich_show();
        let mut out = Vec::new();
        let payload = Value::String(Arc::from(input_type.name()));
        for (prop, event) in [(atoms::ON_BEFOREINPUT, "beforeinput"), (atoms::ON_INPUT, "input")] {
            if let Some(name) = self.handler_of(host, prop) {
                out.push(Action { name, event, node: host, target: host, payload: payload.clone(), mods: self.input.mods, ..Default::default() });
            }
        }
        if sel_moved && let Some(name) = self.handler_of(host, atoms::ON_SELECTIONCHANGE) {
            out.push(Action { name, event: "selectionchange", node: host, target: host, mods: self.input.mods, ..Default::default() });
        }
        out
    }

    /// Move the selection of `host` (no edit). Gives selectionchange.
    pub(crate) fn rich_select(&mut self, host: NodeId, sel: Sel, keep_goal: bool) -> Vec<Action> {
        let Some(e) = self.rich.hosts.get_mut(&host) else { return Vec::new() };
        let sel = Sel { anchor: e.doc.clamp(sel.anchor), focus: e.doc.clamp(sel.focus) };
        if !keep_goal {
            e.goal_x = None;
        }
        e.history.sealed = true;
        e.reveal = true;
        if e.typing.as_ref().is_some_and(|(p, _)| *p != sel.focus || !sel.is_collapsed()) {
            e.typing = None;
        }
        if e.sel == sel {
            self.rich_show();
            return Vec::new();
        }
        e.sel = sel;
        self.rich_show();
        match self.handler_of(host, atoms::ON_SELECTIONCHANGE) {
            Some(name) => vec![Action { name, event: "selectionchange", node: host, target: host, mods: self.input.mods, ..Default::default() }],
            None => Vec::new(),
        }
    }

    /// Write the `markup` property of `host` (later for a big document).
    fn rich_write_markup(&mut self, host: NodeId) {
        let Some(e) = self.rich.hosts.get_mut(&host) else { return };
        let size: usize = e.doc.blocks.iter().map(|b| b.len() + 1).sum();
        let bound = self.signals.is_bound(host, atoms::MARKUP);
        if size > EAGER_MARKUP && !bound {
            e.stale = true;
            return;
        }
        self.rich_write_markup_now(host);
    }

    fn rich_write_markup_now(&mut self, host: NodeId) {
        let Some(e) = self.rich.hosts.get_mut(&host) else { return };
        let m: Arc<str> = Arc::from(to_markup(&e.doc.blocks));
        e.stale = false;
        if e.written.as_deref() == Some(&*m) {
            return;
        }
        e.written = Some(m.clone());
        let _ = self.ctx.set(host, atoms::MARKUP, Value::String(m));
    }

    /// The markup of `host` when its property is behind (for `Ui::get`).
    pub(crate) fn rich_newer_markup(&self, node: NodeId) -> Option<Arc<str>> {
        let e = self.rich.hosts.get(&node).filter(|e| e.stale)?;
        Some(Arc::from(to_markup(&e.doc.blocks)))
    }

    /// `:placeholder-shown` on the host while the content is empty.
    fn rich_placeholder(&mut self, host: NodeId) {
        let Some(e) = self.rich.hosts.get(&host) else { return };
        let empty = e.doc.is_empty() && e.preedit.is_empty();
        let had = self.input.states.get(&host).is_some_and(|s| s & rf_markup::state::PLACEHOLDER_SHOWN != 0);
        if empty != had {
            let (old, new) = if empty { (vec![], vec![host]) } else { (vec![host], vec![]) };
            let changed = self.update_bits(old, new, rf_markup::state::PLACEHOLDER_SHOWN);
            self.restyle(&changed, rf_markup::state::PLACEHOLDER_SHOWN);
        }
    }

    /// The value a screen reader reads: the plain text.
    pub(crate) fn rich_access_text(&self, host: NodeId) -> Option<String> {
        Some(self.rich.hosts.get(&host)?.doc.plain_text())
    }

    /// The caret for a screen reader: characters of the plain text before it.
    pub(crate) fn rich_access_caret(&self, host: NodeId) -> Option<usize> {
        let e = self.rich.hosts.get(&host)?;
        let f = e.sel.focus;
        let before: usize = e.doc.blocks[..f.block].iter().map(|b| b.text.text.chars().count() + 1).sum();
        Some(before + e.doc.blocks[f.block].text.text[..f.offset].chars().count())
    }

    // ---- the API --------------------------------------------------------

    /// Run a command on editable content, like execCommand on the web:
    /// format, change blocks, insert, delete, undo, the clipboard. None
    /// when the node is not editable (and, for `node: None`, when no
    /// editable node has the focus). The actions are those of an edit by
    /// the user: beforeinput, input, selectionchange.
    pub fn text_edit(&mut self, info: &TextEditInfo) -> Option<Vec<Action>> {
        let host = self.rich_target(info.node)?;
        let mut out = self.rich_command(host, info.command, info.text, info.level);
        self.sync_two_way();
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        Some(out)
    }

    /// The styles at the selection of editable content (None: the focused
    /// one), for the state of a toolbar.
    pub fn text_format(&self, node: Option<NodeId>) -> Option<TextFormat> {
        let host = self.rich_target_ref(node)?;
        let e = self.rich.hosts.get(&host)?;
        let (a, b) = e.sel.ordered();
        let (marks, mixed) = match &e.typing {
            Some((p, m)) if *p == e.sel.focus && e.sel.is_collapsed() => (m.clone(), MixedStyles::default()),
            _ if a == b => (self.rich_typing_attrs(e, a), MixedStyles::default()),
            _ => e.doc.marks_mixed(a, b),
        };
        let blk = &e.doc.blocks[e.sel.focus.block.min(e.doc.blocks.len() - 1)];
        Some(TextFormat { marks, mixed, block: blk.kind, indent: blk.indent, align: blk.align, can_undo: !e.history.undo.is_empty(), can_redo: !e.history.redo.is_empty() })
    }

    /// The selection of editable content (None: the focused one), as the
    /// web's `getSelection()` gives it. None when the node is not editable.
    pub fn editable_selection(&self, node: Option<NodeId>) -> Option<EditableSelection> {
        let host = self.rich_target_ref(node)?;
        let e = self.rich.hosts.get(&host)?;
        Some(EditableSelection { editable: host, anchor: self.rich_point(host, e.sel.anchor), focus: self.rich_point(host, e.sel.focus), anchor_pos: e.sel.anchor, focus_pos: e.sel.focus })
    }

    /// The model position of a node and offset of editable content: the
    /// node is the text node of a block, or a span inside it (the offset
    /// is then in the span's text).
    pub fn editable_pos(&self, editable: NodeId, point: TextPoint) -> Option<Pos> {
        let e = self.rich.hosts.get(&editable)?;
        if let Some(i) = e.nodes.iter().position(|&n| n == point.node) {
            return Some(e.doc.clamp(Pos::new(i, point.offset)));
        }
        // a span: its offset in the block is the length of the text before it
        let mut cur = point.node;
        while let Some(p) = self.ctx.node(cur).and_then(|x| x.parent) {
            if let Some(i) = e.nodes.iter().position(|&n| n == p) {
                let before = self.rich_text_before(p, point.node);
                return Some(e.doc.clamp(Pos::new(i, before + point.offset)));
            }
            cur = p;
        }
        None
    }

    /// Select in editable content, like `Selection.setBaseAndExtent`:
    /// equal ends put only the caret there. The node gets the focus.
    /// False when the node is not editable or a point is not inside it.
    pub fn select_in_editable(&mut self, editable: NodeId, anchor: TextPoint, focus: TextPoint) -> bool {
        let Some(host) = self.rich_target(Some(editable)) else { return false };
        let (Some(a), Some(f)) = (self.editable_pos(host, anchor), self.editable_pos(host, focus)) else { return false };
        self.select_editable_pos(host, Sel { anchor: a, focus: f });
        true
    }

    /// Like [`Ui::select_in_editable`] with model positions.
    pub fn select_editable_pos(&mut self, editable: NodeId, sel: Sel) -> Vec<Action> {
        let Some(host) = self.rich_target(Some(editable)) else { return Vec::new() };
        if self.input.focused != Some(host) {
            self.focus(Some(host));
        }
        self.rich_select(host, sel, false)
    }

    /// Move the focus of the selection and keep its anchor
    /// (`Selection.extend`).
    pub fn extend_editable_selection(&mut self, editable: NodeId, focus: TextPoint) -> bool {
        let Some(host) = self.rich_target(Some(editable)) else { return false };
        let Some(f) = self.editable_pos(host, focus) else { return false };
        let anchor = self.rich.hosts[&host].sel.anchor;
        self.rich_select(host, Sel { anchor, focus: f }, false);
        true
    }

    /// Collapse the selection to its start or its end
    /// (`collapseToStart`, `collapseToEnd`).
    pub fn collapse_editable_selection(&mut self, editable: NodeId, to_end: bool) -> bool {
        let Some(host) = self.rich_target(Some(editable)) else { return false };
        let (a, b) = self.rich.hosts[&host].sel.ordered();
        self.rich_select(host, Sel::caret(if to_end { b } else { a }), false);
        true
    }

    /// The content of an editable node as markup (also its `markup`
    /// property, see the module documentation).
    pub fn editable_markup(&self, node: NodeId) -> Option<String> {
        let e = self.rich.hosts.get(&self.rich_host_of(node)?)?;
        Some(to_markup(&e.doc.blocks))
    }

    /// The content of an editable node as plain text: one line per block.
    pub fn editable_text(&self, node: NodeId) -> Option<String> {
        let e = self.rich.hosts.get(&self.rich_host_of(node)?)?;
        Some(e.doc.plain_text())
    }

    /// The blocks of an editable node (the model).
    pub fn editable_blocks(&self, node: NodeId) -> Option<&[Block]> {
        Some(&self.rich.hosts.get(&self.rich_host_of(node)?)?.doc.blocks)
    }

    /// The text node of each block of an editable node, in order.
    pub fn editable_block_nodes(&self, node: NodeId) -> Option<&[NodeId]> {
        Some(&self.rich.hosts.get(&self.rich_host_of(node)?)?.nodes)
    }

    /// Set the beforeinput callback of an editable node: it sees each edit
    /// before it happens; false cancels it (preventDefault). None removes
    /// it. False when the node is not editable.
    pub fn set_before_input(&mut self, node: NodeId, callback: Option<BeforeInputFn>) -> bool {
        let Some(host) = self.rich_target(Some(node)) else { return false };
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.filter = callback;
        }
        true
    }
}
