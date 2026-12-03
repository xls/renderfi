//! `code-editor`: a code editor for IDEs, shader editors and tools.
//!
//! ```text
//! <code-editor id="src" language="rust" minimap on-change="src.change"
//!              on-save="src.save" on-request="src.ask" style="flex-grow: 1"/>
//! ```
//!
//! It is a native widget (`renderfi::native`): one node draws the gutter,
//! the text, the selections, the scroll bar and the popups. The text is an
//! `rf_text::TextBuffer` (paragraphs in chunks with Fenwick trees), so
//! typing, Ctrl+D and scrolling cost the same in ten lines and in a
//! million. Why a native widget in rf-widgets and not a built-in text
//! field: a code editor needs many carets, its own rows (folding), gutters
//! and popups; the text field's internals have one caret and lay out every
//! paragraph. Everything here uses the public API, like any app's widget.
//!
//! - **Highlighting** by `rf-syntax`: grammars as small data files, an
//!   incremental line-state tokenizer (an edit tokenizes from the changed
//!   line until the state matches again), colors from CSS variables
//!   (`--rf-code-keyword`, ...; [`rf_syntax::theme`] has dark and light ones).
//!   The `language` property takes a name or a file extension.
//! - **Gutter:** line numbers, fold markers, and markers the app sets
//!   ([`set_markers`]: breakpoints, bookmarks, git changes, the current
//!   line of a debugger), with diagnostics.
//! - **Folding** by brackets or indentation (the grammar says), or ranges
//!   the app gives ([`set_fold_ranges`]). Folded lines take no layout.
//! - **Many carets:** Ctrl/Cmd+click, Ctrl+D (next match), Ctrl+Shift+L
//!   (all matches), Ctrl+Alt+Up/Down, Alt+drag (a column). Typing,
//!   deleting, copy and paste work at all carets; each command is one undo
//!   step.
//! - **Editing aids:** auto-indent, bracket and quote pairs, the matching
//!   bracket, Ctrl+/ (comments), Tab and Shift+Tab, Alt+Up/Down (move
//!   lines), Shift+Alt+Down (duplicate), Ctrl+Shift+K (delete lines).
//! - **Find and replace** with regexes (`rf_syntax::regex`, no
//!   backtracking): a built-in find bar (Ctrl+F, Ctrl+H, Ctrl+G for a
//!   line; the widgets make it, `find-bar="none"` turns it off) and
//!   [`find`], [`find_next`], [`replace_next`], [`replace_all`] from code.
//!   Matches show in the text and on the scroll bar.
//! - **Commands and keys** in one table ([`keys`]): the keys of the
//!   platform (Ctrl, or Cmd on macOS), [`run`] and [`commands`].
//! - **Popups** (completions, signature help, tooltips) are nodes in the
//!   top layer (`crate::overlay`): no box cuts them. A running
//!   `Widgets` makes them (`Widgets::install` and `attach`), as it makes
//!   the find bar. `rf_widgets::install` alone adds only the type: then
//!   [`set_completions`], [`set_signature`] and [`set_hover`] put the
//!   warning [`POPUPS_NEED_WIDGETS`] (`Ui::take_warnings`).
//! - **Minimap** (`minimap` property or `--rf-code-minimap: on` in CSS): one
//!   low-resolution picture, changed only where lines change.
//! - **Diagnostics** ([`set_diagnostics`]): squiggly lines and messages on
//!   hover.
//! - **Editor services** for a language server: completion lists
//!   ([`set_completions`]), hover text ([`set_hover`]), signature help
//!   ([`set_signature`]), go to definition (Alt+click and F12 send
//!   [`CodeEvent::Definition`]), semantic tokens ([`set_semantic_tokens`]),
//!   inlay hints ([`set_inlay_hints`], kept but not drawn yet), change
//!   events with UTF-16 columns, and edits applied as one undo step
//!   ([`apply_edits`]).
//!
//! What the user did arrives as actions named by the `on-*` properties
//! (event "emit", the payload names what happened) and in detail from
//! [`take_events`].
//!
//! **Copy and paste** work with no app code: the keys are the platform's
//! (`renderfi::EditKeys`: Cmd+C on macOS; Ctrl+C, Ctrl+Insert, Shift+Insert
//! and Shift+Delete on Windows and Linux), copy and cut put the text on the
//! clipboard through the host (rf-app, the C API), and pasted text comes
//! back to all carets (one line per caret when the counts match). On Linux
//! the selection is the primary selection, and a middle click pastes it.
//! [`CodeEvent::Copy`], [`CodeEvent::Cut`] and [`CodeEvent::Paste`] still
//! tell the app. An app that wants the clipboard for itself calls
//! `Ui::set_clipboard_keys(false)`: then it answers [`CodeEvent::Paste`]
//! with [`paste`].

mod aids;
mod find;
mod fold;
mod inline;
pub mod keys;
mod model;
mod services;
mod view;
mod wrap;

pub use find::FindOptions;
pub use keys::CodeCommand;
pub use fold::Folds;
pub use model::{ChangeEvent, Diagnostic, Doc, EditKind, InlayHint, Marker, MarkerKind, Metrics, Mono, Pos, Sel, SemanticToken, Severity, TextEdit, col_from_utf16, utf16_col};
pub use services::{CompletionItem, CompletionKind, Completions, HoverPicture, Inline, InlineKind, LineDecorator, SignatureHelp};
pub use view::{CodeEditor, ColorEdit};

/// The action the editor sends when a color square is clicked: the
/// widgets open the color picker for it ([`Widgets::open_code_color`]).
///
/// [`Widgets::open_code_color`]: crate::Widgets
pub(crate) const COLOR_ACTION: &str = "widget:code-color";

/// The action the editor sends for its find bar (payload "find",
/// "replace", "goto" or "close"): the widgets open or close the bar.
pub(crate) const FIND_ACTION: &str = "widget:code-find";

/// The editor's popups as nodes in the top layer (see `crate::overlay`).
pub const POPUPS: crate::overlay::OverlaySource = view::popups::SOURCE;

use renderfi::native::prop;
use renderfi::{Error, Kind, NodeId, TypeId, Ui, Value, WidgetCx};

/// What the user did, oldest first ([`take_events`]).
#[derive(Clone, Debug, PartialEq)]
pub enum CodeEvent {
    /// The text changed (one per changed range, in the order applied).
    /// Action: `on-change`, payload "change".
    Change(ChangeEvent),
    /// Many changes at once (or a new text): read the whole text.
    /// Action: `on-change`, payload "resync".
    Resync,
    /// A caret or selection moved. Action: `on-cursor`, payload "cursor".
    Cursor,
    /// Ctrl+S. Action: `on-save`, payload "save".
    Save,
    /// Ctrl+C (Cmd+C): this text was copied (the host put it on the
    /// clipboard). Action: `on-clipboard`, payload "copy".
    Copy(String),
    /// Ctrl+X: the same, and the text was removed. Payload "cut".
    Cut(String),
    /// Ctrl+V: a paste was asked for; the host reads the clipboard and the
    /// text comes in by itself. (With `Ui::set_clipboard_keys(false)` the
    /// app reads it and calls [`paste`].) Payload "paste".
    Paste,
    /// Ctrl+F (or Ctrl+H with `replace`). With `find-bar="none"` the app
    /// shows its own find bar; else the built-in one opens. Action:
    /// `on-find`, payload "find" or "replace".
    Find { replace: bool },
    /// Ctrl+G: go to a line. Like [`CodeEvent::Find`]: the built-in bar
    /// asks for the line, unless `find-bar="none"`. Action: `on-find`,
    /// payload "goto".
    GoToLine,
    /// A completion list is wanted at `offset` (a word started, a trigger
    /// character such as `.` was typed, or Ctrl+Space). Answer with
    /// [`set_completions`]. Action: `on-request`, payload "completion".
    Completion { offset: usize, trigger: Option<char> },
    /// The pointer rests on `offset`: answer with [`set_hover`] if there
    /// is something to say. Payload "hover".
    Hover { offset: usize },
    /// `(` or `,` was typed: answer with [`set_signature`]. Payload "signature".
    Signature { offset: usize, trigger: Option<char> },
    /// An item of the completion list went in: `index` is its place in
    /// the items given to [`set_completions`] (a language server may then
    /// add imports for it). Payload "accepted".
    CompletionAccepted { index: usize },
    /// Go to the definition of what is at `offset` (Alt+click, or
    /// Ctrl+click when `multi-cursor-modifier` is "alt"; F12). Payload "definition".
    Definition { offset: usize },
    /// The marker column of the gutter was clicked (toggle a breakpoint).
    /// Action: `on-gutter`, payload "gutter".
    GutterClick { line: usize },
}

impl CodeEvent {
    /// The property naming its action, and the payload.
    fn action(&self) -> (&'static str, &'static str) {
        match self {
            CodeEvent::Change(_) => ("on-change", "change"),
            CodeEvent::Resync => ("on-change", "resync"),
            CodeEvent::Cursor => ("on-cursor", "cursor"),
            CodeEvent::Save => ("on-save", "save"),
            CodeEvent::Copy(_) => ("on-clipboard", "copy"),
            CodeEvent::Cut(_) => ("on-clipboard", "cut"),
            CodeEvent::Paste => ("on-clipboard", "paste"),
            CodeEvent::Find { replace } => ("on-find", if *replace { "replace" } else { "find" }),
            CodeEvent::GoToLine => ("on-find", "goto"),
            CodeEvent::Completion { .. } => ("on-request", "completion"),
            CodeEvent::Hover { .. } => ("on-request", "hover"),
            CodeEvent::Signature { .. } => ("on-request", "signature"),
            CodeEvent::CompletionAccepted { .. } => ("on-request", "accepted"),
            CodeEvent::Definition { .. } => ("on-request", "definition"),
            CodeEvent::GutterClick { .. } => ("on-gutter", "gutter"),
        }
    }
}

/// Register the `code-editor` type. [`crate::install`] calls it.
pub(crate) fn register(ui: &mut Ui) -> Result<TypeId, Error> {
    let s = |name: &str, v: &str| prop(name, Kind::String, v);
    let b = |name: &str, v: bool| prop(name, Kind::Bool, v);
    let props = vec![
        s("text", ""),
        s("language", ""),
        b("line-numbers", true),
        b("minimap", false),
        b("read-only", false),
        prop("tab-size", Kind::Int, 4),
        b("use-tabs", false),
        b("word-wrap", false),
        s("multi-cursor-modifier", "ctrl"),
        s("completion-triggers", "."),
        s("completion-word-chars", ""),
        s("find-bar", "auto"),
        s("on-change", ""),
        s("on-cursor", ""),
        s("on-save", ""),
        s("on-clipboard", ""),
        s("on-find", ""),
        s("on-request", ""),
        s("on-gutter", ""),
    ];
    let defaults = [
        ("focusable", Value::Bool(true)),
        ("role", Value::from("textbox")),
        ("label", Value::from("Code editor")),
        ("label-key", Value::from("rf.code-editor")),
        ("overflow", Value::from("hidden")),
        ("font-family", Value::from("mono")),
        ("cursor", Value::from("text")),
    ];
    ui.register_native("code-editor", "box", props, &defaults, |cx| Box::new(CodeEditor::new(cx)))
}

/// Run `f` on the editor of `node` and send what it caused (changes,
/// caret moves) as events. None: not a code editor.
pub fn with<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut CodeEditor, &mut WidgetCx) -> R) -> Option<R> {
    ui.with_native::<CodeEditor, _>(node, |e, cx| {
        e.sync_rows();
        let r = f(e, cx);
        e.flush(cx);
        r
    })
}

/// Read or change the document of `node` directly (the text, carets,
/// folds, ...). Changes are sent as events like the user's.
pub fn with_doc<R>(ui: &mut Ui, node: NodeId, f: impl FnOnce(&mut Doc) -> R) -> Option<R> {
    with(ui, node, |e, _| f(&mut e.doc))
}

/// Give the editor a new text (undo and diagnostics start over).
pub fn set_text(ui: &mut Ui, node: NodeId, text: &str) -> bool {
    with(ui, node, |e, _| e.set_text(text)).is_some()
}

/// The whole text.
pub fn text(ui: &mut Ui, node: NodeId) -> Option<String> {
    with_doc(ui, node, |d| d.text())
}

/// Color as `language` (a name or file extension: `rust`, `rs`, `glsl`;
/// "" for plain text). The same as the `language` property.
pub fn set_language(ui: &mut Ui, node: NodeId, language: &str) -> bool {
    ui.set(node, "language", language).is_ok() && ui.is_native(node)
}

/// The selections as (anchor, head) byte offsets; the primary one first.
pub fn selections(ui: &mut Ui, node: NodeId) -> Vec<(usize, usize)> {
    with_doc(ui, node, |d| {
        let p = d.primary_sel();
        std::iter::once((p.anchor, p.head)).chain(d.sels.iter().filter(|s| **s != p).map(|s| (s.anchor, s.head))).collect()
    })
    .unwrap_or_default()
}

/// Set the selections ((anchor, head) byte offsets; the first is the
/// primary one) and scroll to it.
pub fn set_selections(ui: &mut Ui, node: NodeId, sels: &[(usize, usize)]) {
    with(ui, node, |e, cx| {
        let mut v: Vec<Sel> = sels.iter().map(|&(a, h)| Sel::new(a, h)).collect();
        if v.is_empty() {
            v.push(Sel::caret(0));
        }
        let first = v[0];
        e.doc.seal();
        e.doc.set_sels(v, 0);
        // the first given stays the primary one after sorting
        e.doc.primary = e.doc.sels.iter().position(|s| s.start() <= first.start() && s.end() >= first.end()).unwrap_or(0);
        e.reveal_caret(cx);
    });
}

/// Show line `line` (from 0) and put the caret at its start.
pub fn go_to_line(ui: &mut Ui, node: NodeId, line: usize) {
    with(ui, node, |e, cx| {
        let at = e.doc.line_start(line.min(e.doc.line_count().saturating_sub(1)));
        e.doc.folds.reveal(line);
        e.doc.select(at, at);
        e.reveal_caret(cx);
    });
}

/// Set the diagnostics (they replace the ones before).
pub fn set_diagnostics(ui: &mut Ui, node: NodeId, mut diagnostics: Vec<Diagnostic>) {
    diagnostics.sort_by_key(|d| (d.start, d.end));
    with(ui, node, |e, cx| {
        e.doc.diagnostics = diagnostics;
        cx.request_repaint();
    });
}

/// Set the gutter markers (they replace the ones before).
pub fn set_markers(ui: &mut Ui, node: NodeId, markers: Vec<Marker>) {
    with(ui, node, |e, cx| {
        e.doc.markers = markers;
        cx.request_repaint();
    });
}

/// Ranges (first line, last line) that can fold, from the app (a language
/// server's folding ranges). They come before the grammar's own rule.
pub fn set_fold_ranges(ui: &mut Ui, node: NodeId, ranges: Vec<(usize, usize)>) {
    with(ui, node, |e, cx| {
        e.doc.folds.ranges = ranges.into_iter().filter(|r| r.1 > r.0).collect();
        cx.request_repaint();
    });
}

/// Fold the block at `line`, or the lines `line..=last` when given.
pub fn fold(ui: &mut Ui, node: NodeId, line: usize, last: Option<usize>) -> bool {
    with(ui, node, |e, _| {
        let end = last.or_else(|| e.doc.fold_end(line));
        let done = end.is_some_and(|end| e.doc.folds.fold(line, end));
        e.doc.carets_out_of_folds();
        done
    })
    .unwrap_or(false)
}

pub fn unfold(ui: &mut Ui, node: NodeId, line: usize) -> bool {
    with(ui, node, |e, _| e.doc.folds.unfold(line)).unwrap_or(false)
}

pub fn fold_all(ui: &mut Ui, node: NodeId) {
    with(ui, node, |e, _| e.doc.fold_all());
}

pub fn unfold_all(ui: &mut Ui, node: NodeId) {
    with(ui, node, |e, _| e.doc.folds.unfold_all());
}

/// The folded ranges (first line, last line).
pub fn folded(ui: &mut Ui, node: NodeId) -> Vec<(usize, usize)> {
    with_doc(ui, node, |d| d.folds.folded().to_vec()).unwrap_or_default()
}

/// Search and show every match; the caret goes to the next one. Returns
/// the number of matches or why the regex is wrong. "" ends the search.
pub fn find(ui: &mut Ui, node: NodeId, query: &str, options: FindOptions) -> Result<usize, String> {
    with(ui, node, |e, cx| {
        let n = e.doc.find(query, options)?;
        if n > 0 {
            // from the start of the selection, so a selected match stays
            let s = e.doc.primary_sel();
            e.doc.select(s.start(), s.start());
            e.doc.find_next(false);
            e.reveal_caret(cx);
        }
        Ok(n)
    })
    .unwrap_or(Ok(0))
}

/// Select the next (or previous) match. False: no match.
pub fn find_next(ui: &mut Ui, node: NodeId, back: bool) -> bool {
    with(ui, node, |e, cx| {
        let r = e.doc.find_next(back);
        e.reveal_caret(cx);
        r
    })
    .unwrap_or(false)
}

/// The selected match and the number of matches: (index, count).
pub fn find_position(ui: &mut Ui, node: NodeId) -> Option<(usize, usize)> {
    with_doc(ui, node, |d| d.find_position())?
}

/// Replace the selected match and go to the next one.
pub fn replace_next(ui: &mut Ui, node: NodeId, with_text: &str) -> bool {
    with(ui, node, |e, cx| {
        let r = e.doc.replace_next(with_text);
        e.reveal_caret(cx);
        r
    })
    .unwrap_or(false)
}

/// Replace every match as one undo step; returns how many.
pub fn replace_all(ui: &mut Ui, node: NodeId, with_text: &str) -> usize {
    with_doc(ui, node, |d| d.replace_all(with_text)).unwrap_or(0)
}

/// Run a command, as its key does ([`keys::shortcut`] names the key).
/// Find, Replace and Go to Line open the built-in find bar (the widgets
/// must live in the UI: `Widgets::attach`). False: not a code editor.
pub fn run(ui: &mut Ui, node: NodeId, command: CodeCommand) -> bool {
    #[cfg(feature = "basic")]
    {
        use crate::widgets::FindMode;
        let mode = match command {
            CodeCommand::Find => Some((FindMode::Find, CodeEvent::Find { replace: false })),
            CodeCommand::Replace => Some((FindMode::Replace, CodeEvent::Find { replace: true })),
            CodeCommand::GoToLine => Some((FindMode::GoToLine, CodeEvent::GoToLine)),
            _ => None,
        };
        if let Some((mode, event)) = mode {
            // (the widgets open the bar now; a key sends them an action)
            let Some(bar) = with(ui, node, |e, cx| {
                e.notify(cx, event);
                e.find_bar
            }) else {
                return false;
            };
            if bar {
                crate::Widgets::with(ui, |w, ui| w.open_find_bar(ui, node, mode));
            }
            return true;
        }
    }
    with(ui, node, |e, cx| e.run(cx, command)).is_some()
}

/// The command list: every command with its name and its key in the
/// UI's key set (`Ui::edit_keys`: Ctrl on Windows and Linux, Cmd on macOS).
pub fn commands(ui: &Ui) -> Vec<(CodeCommand, &'static str, &'static str)> {
    let keys = ui.edit_keys();
    CodeCommand::ALL.iter().map(|&c| (c, c.name(), keys::shortcut(keys, c))).collect()
}

/// True while the built-in find bar of the editor shows.
pub fn find_bar_open(ui: &mut Ui, node: NodeId) -> bool {
    ui.with_native::<CodeEditor, _>(node, |e, _| e.find_bar_open()).unwrap_or(false)
}

/// Paste text at every caret (one line per caret when the counts match).
pub fn paste(ui: &mut Ui, node: NodeId, text: &str) {
    with(ui, node, |e, cx| e.paste_text(cx, text));
}

/// The selected text, as Ctrl+C gives it.
pub fn copy(ui: &mut Ui, node: NodeId) -> String {
    with_doc(ui, node, |d| d.copy_text()).unwrap_or_default()
}

pub fn undo(ui: &mut Ui, node: NodeId) -> bool {
    with_doc(ui, node, |d| d.undo()).unwrap_or(false)
}

pub fn redo(ui: &mut Ui, node: NodeId) -> bool {
    with_doc(ui, node, |d| d.redo()).unwrap_or(false)
}

/// Apply edits (byte ranges in the current text, such as a formatter's or
/// a language server's) as one undo step. The carets move with the text.
pub fn apply_edits(ui: &mut Ui, node: NodeId, edits: Vec<TextEdit>) -> bool {
    with_doc(ui, node, |d| d.apply(edits, None, EditKind::Other)).unwrap_or(false)
}

/// The warning when a popup should open in a UI without a running
/// [`crate::Widgets`].
pub const POPUPS_NEED_WIDGETS: &str = "code-editor: the completion list, signature help and hover are top-layer nodes that rf_widgets::Widgets makes. \
This UI has no Widgets, so they do not show. Use Widgets::install(ui, &info) and then attach(ui) in place of rf_widgets::install.";

/// The popups are nodes that a running `Widgets` makes from the editor's
/// specs (see [`crate::overlay`]). Without one they never show: say so
/// (`Ui::take_warnings`, once; rf-app prints it).
fn check_popups(ui: &mut Ui) {
    #[cfg(feature = "basic")]
    if crate::Widgets::running(ui) {
        return;
    }
    ui.warn(POPUPS_NEED_WIDGETS);
}

/// Show a completion list (None closes it). Typing goes on filtering it;
/// Enter or Tab puts the chosen item in. The list needs a running
/// [`crate::Widgets`] in the UI; without one, this puts a warning.
pub fn set_completions(ui: &mut Ui, node: NodeId, list: Option<Completions>) {
    if list.is_some() {
        check_popups(ui);
    }
    with(ui, node, |e, cx| e.set_completions(cx, list));
}

/// True while the completion list is open.
pub fn completion_open(ui: &mut Ui, node: NodeId) -> bool {
    ui.with_native::<CodeEditor, _>(node, |e, _| e.completion.is_some()).unwrap_or(false)
}

/// What the editor shows over the text now: the labels of the completion
/// list (best first), the signature help and the hover text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Popups {
    pub completions: Vec<String>,
    pub signature: Option<SignatureHelp>,
    pub hover: Option<String>,
    /// The picture of the hover tooltip ([`set_hover_picture`]).
    pub picture: Option<HoverPicture>,
    /// What the selected item of the completion list is ("" for nothing).
    pub completion_doc: String,
}

pub fn popups(ui: &mut Ui, node: NodeId) -> Popups {
    ui.with_native::<CodeEditor, _>(node, |e, _| Popups {
        completions: e.completion.as_ref().map(|c| c.shown.iter().map(|&i| c.list.items[i].label.clone()).collect()).unwrap_or_default(),
        signature: e.signature.clone(),
        hover: e.hover_text().map(str::to_string),
        picture: e.hover_picture().cloned(),
        completion_doc: e.completion.as_ref().and_then(|c| c.current()).map(|i| i.doc.clone()).unwrap_or_default(),
    })
    .unwrap_or_default()
}

/// What to show for the place the pointer rests on (the answer to
/// [`CodeEvent::Hover`]): the byte range it is about and the text ("" for nothing).
pub fn set_hover(ui: &mut Ui, node: NodeId, range: (usize, usize), text: &str) {
    if !text.is_empty() {
        check_popups(ui);
    }
    with(ui, node, |e, cx| e.set_hover(cx, range, text.to_string(), None));
}

/// Like [`set_hover`], with a picture over the text: an image preview.
/// The picture is an image the UI has (`Ui::set_image`, a loaded image) or
/// an SVG, drawn at the size given.
pub fn set_hover_picture(ui: &mut Ui, node: NodeId, range: (usize, usize), text: &str, picture: HoverPicture) {
    check_popups(ui);
    with(ui, node, |e, cx| e.set_hover(cx, range, text.to_string(), Some(picture)));
}

/// Decorate the lines: color squares before color values (a click opens
/// the color picker, which writes the picked color over the value) and
/// numbers that a sideways drag changes. The decorator is asked for the
/// lines in view only. None: no decorations.
pub fn set_line_decorator(ui: &mut Ui, node: NodeId, decorator: Option<std::sync::Arc<dyn LineDecorator>>) {
    with(ui, node, |e, cx| {
        e.deco.set(decorator);
        e.color_edit = None;
        cx.request_repaint();
    });
}

/// The decorations of line `line` (from 0), as the decorator gave them.
pub fn inlines(ui: &mut Ui, node: NodeId, line: usize) -> Vec<Inline> {
    with(ui, node, |e, _| if line < e.doc.line_count() { e.deco.of(line, e.doc.line(line)).map(|v| v.to_vec()).unwrap_or_default() } else { Vec::new() }).unwrap_or_default()
}

/// The color value the color picker edits now, if any.
pub fn color_edit(ui: &mut Ui, node: NodeId) -> Option<ColorEdit> {
    ui.with_native::<CodeEditor, _>(node, |e, _| e.color_edit).flatten()
}

/// Edit the color value at `offset` with the color picker, as a click on
/// its square does. This only marks the value: [`pick_color`] also opens
/// the picker. False: no color value is there.
pub fn begin_color_edit(ui: &mut Ui, node: NodeId, offset: usize) -> bool {
    with(ui, node, |e, cx| {
        let edit = e.color_value_at(cx, offset);
        e.color_edit = edit;
        if edit.is_some() {
            e.doc.seal();
        }
        edit.is_some()
    })
    .unwrap_or(false)
}

/// Open the color picker for the color value at `offset` (the widgets
/// must live in the UI: `Widgets::attach`). False: no color value is
/// there, or no picker opened.
#[cfg(feature = "pickers")]
pub fn pick_color(ui: &mut Ui, node: NodeId, offset: usize) -> bool {
    begin_color_edit(ui, node, offset) && crate::Widgets::with(ui, |w, ui| w.open_code_color(ui, node).is_ok() && w.popup_open()).unwrap_or(false)
}

/// The answer of the color picker: write `argb` (0xAARRGGBB) over the
/// color value being edited, in the value's own notation (the decorator's
/// `recolor`). The value keeps its alpha. All answers of one picker are
/// one undo step. False: no color value is being edited.
pub fn recolor(ui: &mut Ui, node: NodeId, argb: u32) -> bool {
    ui.with_native::<CodeEditor, _>(node, |e, cx| e.recolor(cx, argb)).unwrap_or(false)
}

/// Show signature help over the caret (None hides it).
pub fn set_signature(ui: &mut Ui, node: NodeId, help: Option<SignatureHelp>) {
    if help.is_some() {
        check_popups(ui);
    }
    with(ui, node, |e, cx| {
        e.signature = help;
        cx.request_repaint();
    });
}

/// Colors from a language server; they win over the tokenizer's. They
/// move with edits until the next call.
pub fn set_semantic_tokens(ui: &mut Ui, node: NodeId, mut tokens: Vec<SemanticToken>) {
    tokens.sort_by_key(|t| (t.start, t.end));
    with(ui, node, |e, cx| {
        e.doc.semantic = tokens;
        cx.request_repaint();
    });
}

/// Inlay hints (type and parameter hints). They are kept and moved with
/// edits; drawing them is not done yet.
pub fn set_inlay_hints(ui: &mut Ui, node: NodeId, hints: Vec<InlayHint>) {
    with_doc(ui, node, |d| d.hints = hints);
}

/// What the user did since the last call, oldest first.
pub fn take_events(ui: &mut Ui, node: NodeId) -> Vec<CodeEvent> {
    with(ui, node, |e, _| std::mem::take(&mut e.events)).unwrap_or_default()
}

/// A place as (line, UTF-16 column), the way a language server counts.
pub fn pos_utf16(ui: &mut Ui, node: NodeId, offset: usize) -> (usize, usize) {
    with_doc(ui, node, |d| d.pos_utf16(offset)).unwrap_or_default()
}

/// The byte offset of (line, UTF-16 column).
pub fn offset_utf16(ui: &mut Ui, node: NodeId, line: usize, col16: usize) -> usize {
    with_doc(ui, node, |d| d.offset_utf16(line, col16)).unwrap_or(0)
}

impl CodeEditor {
    /// Scroll the primary caret into view at the next paint.
    pub(crate) fn reveal_caret(&mut self, cx: &mut WidgetCx) {
        self.reveal_next();
        cx.request_repaint();
    }
}

/// Turn word wrap on or off (the `word-wrap` property; Alt+Z does it too).
/// With wrap on, long lines break into rows at the width of the text and
/// nothing scrolls sideways. False: not a code editor.
pub fn set_word_wrap(ui: &mut Ui, node: NodeId, on: bool) -> bool {
    with(ui, node, |e, cx| e.set_wrap(cx, on)).is_some()
}

/// True when word wrap is on.
pub fn word_wrap(ui: &mut Ui, node: NodeId) -> bool {
    ui.with_native::<CodeEditor, _>(node, |e, _| e.wrap_on()).unwrap_or(false)
}
