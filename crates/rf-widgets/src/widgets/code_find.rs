//! The find bar of the `code-editor`: find, replace and go to a line.
//!
//! Ctrl+F (Cmd+F on macOS) in an editor opens it at the top right of the
//! editor, Ctrl+H (Cmd+Alt+F) with the replace field, Ctrl+G with a line
//! field. The bar is made of nodes, as the other widgets are: inputs,
//! buttons and a text. It is a child of the editor, which places it over
//! the text and keeps the caret's line out from under it. The bar is made
//! at the first Ctrl+F; an editor that never searches has none.
//!
//! In the find field: typing searches at once; Enter and F3 go to the
//! next match, Shift+Enter and Shift+F3 to the one before; Alt+C, Alt+W
//! and Alt+R switch case, whole word and regex; Escape closes the bar and
//! the focus goes back to the text. In the replace field: Enter replaces
//! the match and goes to the next; Ctrl+Alt+Enter replaces all (one undo
//! step). In the line field: `42` or `42:7` (line, column); the editor
//! shows the line while it is typed, Enter goes there.
//!
//! The editor property `find-bar="none"` turns the bar off: the editor
//! then only sends `on-find`, for an app with a find bar of its own.
//!
//! Parts (`code-editor::part(...)`): `find-bar`, `find-row`,
//! `replace-row`, `goto-row`, `find-input`, `replace-input`,
//! `goto-input`, `find-count`, `find-expand`, `find-toggle` (with `case`,
//! `word`, `regex`), `find-button` (with `prev`, `next`, `close`,
//! `replace`, `all`).

use super::Widgets;
use super::shared::class_if;
use crate::code::{self, CodeCommand, FindOptions, keys};
use crate::tree::{add, add_type, flag, icon, inside, show, string};
use renderfi::{Action, Context, EditKeys, Error, Key, Modifiers, NodeId, Ui, Value, atoms};

/// Typing in the find field.
pub(crate) const INPUT: &str = "widget:code-find-input";
/// Typing in the line field.
pub(crate) const GOTO: &str = "widget:code-goto-input";
/// A click on a button or toggle of the bar.
pub(crate) const BUTTON: &str = "widget:code-find-button";

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let row = [("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0")];
    add_type(ctx, "code-find-bar", "box", "The find bar of a code-editor (Ctrl+F). Made by the widgets.",
        &[("role", "group"), ("label", "Find"), ("flex-direction", "column"), ("on-press", BUTTON), ("cursor", "default")], vec![])?;
    add_type(ctx, "code-find-row", "box", "The row of the find field in the find bar. Made by the widgets.", &row, vec![])?;
    add_type(ctx, "code-replace-row", "box", "The row of the replace field in the find bar. Made by the widgets.", &row, vec![])?;
    add_type(ctx, "code-goto-row", "box", "The row of the line field (Ctrl+G) in the find bar. Made by the widgets.", &row, vec![])?;
    let field = |role: &'static str, on: &'static str| [("role", role), ("on-change", on), ("flex-grow", "1"), ("min-width", "0"), ("overflow", "hidden"), ("justify-content", "center"), ("cursor", "text")];
    add_type(ctx, "code-find-input", "input", "The find field of the find bar. Made by the widgets.", &field("searchbox", INPUT), vec![])?;
    add_type(ctx, "code-replace-input", "input", "The replace field of the find bar. Made by the widgets.", &field("textbox", ""), vec![])?;
    add_type(ctx, "code-goto-input", "input", "The line field of the find bar. Made by the widgets.", &field("textbox", GOTO), vec![])?;
    let button = [("on-click", BUTTON), ("flex-shrink", "0"), ("justify-content", "center"), ("align-items", "center"), ("user-select", "none")];
    add_type(ctx, "code-find-toggle", "button", "A switch of the find bar: match case, whole word, regex. Made by the widgets.", &[&button[..], &[("role", "checkbox")]].concat(), vec![])?;
    add_type(ctx, "code-find-button", "button", "A button of the find bar. Made by the widgets.", &button, vec![])?;
    add_type(ctx, "code-find-expand", "button", "The button that shows the replace field. Made by the widgets.", &button, vec![])?;
    add_type(ctx, "code-find-count", "text", "The number of matches in the find bar ('3 of 12'). Made by the widgets.",
        &[("role", "status"), ("white-space", "nowrap"), ("flex-shrink", "0")], vec![])?;
    Ok(())
}

/// What the bar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindMode {
    Find,
    Replace,
    GoToLine,
}

/// The find bar of one editor.
pub(crate) struct FindBar {
    pub editor: NodeId,
    pub bar: NodeId,
    find_row: NodeId,
    replace_row: NodeId,
    goto_row: NodeId,
    pub input: NodeId,
    pub replace: NodeId,
    pub goto: NodeId,
    pub count: NodeId,
    expand: NodeId,
    toggles: [NodeId; 3],
    mode: FindMode,
    open: bool,
    /// The search is wrong (a bad regex): the message the count shows.
    error: Option<String>,
}

/// The toggles in their order: case, whole word, regex (class, face, language key).
const TOGGLES: [(&str, &str, &str); 3] = [("case", "Aa", "rf.code.match-case"), ("word", "ab", "rf.code.whole-word"), ("regex", ".*", "rf.code.regex")];

/// What a button shows: an icon (by name) or a short text.
enum Face<'a> {
    Icon(&'a str),
    Text(&'a str),
}

/// A button with an icon or a short text.
fn button(ui: &mut Ui, parent: NodeId, index: usize, ty: &str, class: &str, face: Face, tip: &str) -> Result<NodeId, Error> {
    let b = add(ui, parent, index, ty, class)?;
    match face {
        Face::Icon(src) => {
            icon(ui, b, 0, src, "")?;
        }
        Face::Text(text) => {
            let t = ui.add(Some(b), "text", "")?;
            ui.set(t, atoms::TEXT, text)?;
            ui.set(t, atoms::POINTER_EVENTS, "none")?;
        }
    }
    ui.set(b, atoms::LABEL, tip)?;
    ui.set(b, atoms::TOOLTIP, tip)?;
    Ok(b)
}

impl FindBar {
    /// Make the bar inside `editor` (hidden).
    fn build(ui: &mut Ui, editor: NodeId) -> Result<FindBar, Error> {
        let keys = ui.edit_keys();
        let bar = ui.add(None, "code-find-bar", "")?;
        ui.set(bar, atoms::DISPLAY, "none")?;
        ui.append_child(editor, bar)?;
        crate::tree::mark_part(ui, bar, editor, "code-find-bar", "")?;
        let find_row = add(ui, bar, 0, "code-find-row", "")?;
        let replace_row = add(ui, bar, 1, "code-replace-row", "")?;
        let goto_row = add(ui, bar, 2, "code-goto-row", "")?;
        let expand = button(ui, find_row, 0, "code-find-expand", "", Face::Icon("rf-right"), &format!("Toggle Replace ({})", keys::shortcut(keys, CodeCommand::Replace)))?;
        let input = add(ui, find_row, 1, "code-find-input", "")?;
        ui.set(input, atoms::PLACEHOLDER, "Find")?;
        ui.set(input, atoms::PLACEHOLDER_KEY, "rf.code.find")?;
        ui.set(input, atoms::LABEL, "Find")?;
        ui.set(input, atoms::LABEL_KEY, "rf.code.find")?;
        let mut toggles = [NodeId::default(); 3];
        for (i, (class, text, key)) in TOGGLES.into_iter().enumerate() {
            toggles[i] = button(ui, find_row, 2 + i, "code-find-toggle", class, Face::Text(text), super::lang::english(key))?;
            ui.set(toggles[i], atoms::LABEL_KEY, key)?;
            ui.set(toggles[i], "tooltip-key", key)?;
            ui.set(toggles[i], atoms::CHECKED, false)?;
        }
        let count = add(ui, find_row, 5, "code-find-count", "")?;
        super::lang::set_text(ui, count, "rf.code.no-results")?;
        let next = keys::shortcut(keys, CodeCommand::FindNext);
        let prev = keys::shortcut(keys, CodeCommand::FindPrevious);
        button(ui, find_row, 6, "code-find-button", "prev", Face::Icon("rf-up"), &format!("Previous Match (Shift+Enter, {prev})"))?;
        button(ui, find_row, 7, "code-find-button", "next", Face::Icon("rf-down"), &format!("Next Match (Enter, {next})"))?;
        button(ui, find_row, 8, "code-find-button", "close", Face::Icon("rf-close"), "Close (Escape)")?;
        let replace = add(ui, replace_row, 0, "code-replace-input", "")?;
        ui.set(replace, atoms::PLACEHOLDER, "Replace")?;
        ui.set(replace, atoms::PLACEHOLDER_KEY, "rf.code.replace")?;
        ui.set(replace, atoms::LABEL, "Replace")?;
        ui.set(replace, atoms::LABEL_KEY, "rf.code.replace")?;
        let all = if keys == EditKeys::Mac { "Cmd+Alt+Enter" } else { "Ctrl+Alt+Enter" };
        let one = button(ui, replace_row, 1, "code-find-button", "replace", Face::Text("Replace"), "Replace (Enter)")?;
        let every = button(ui, replace_row, 2, "code-find-button", "replace-all", Face::Text("All"), &format!("Replace All ({all})"))?;
        for (b, key) in [(one, "rf.code.replace"), (every, "rf.code.all")] {
            if let Some(&t) = crate::tree::children(ui, b).first() {
                ui.set(t, atoms::TEXT_KEY, key)?;
            }
        }
        let goto = add(ui, goto_row, 0, "code-goto-input", "")?;
        ui.set(goto, atoms::LABEL, "Go to Line")?;
        ui.set(goto, atoms::LABEL_KEY, "rf.code.go-to-line")?;
        Ok(FindBar { editor, bar, find_row, replace_row, goto_row, input, replace, goto, count, expand, toggles, mode: FindMode::Find, open: false, error: None })
    }

    pub(crate) fn options(&self, ui: &Ui) -> FindOptions {
        let on = |i: usize| flag(ui, self.toggles[i], atoms::CHECKED);
        FindOptions { case_sensitive: on(0), whole_word: on(1), regex: on(2) }
    }

    /// Show the rows of `mode`.
    fn show_mode(&mut self, ui: &mut Ui, mode: FindMode) -> Result<(), Error> {
        let read_only = ui.get(self.editor, ui.context().intern("read-only")) == Ok(Value::Bool(true));
        let mode = if mode == FindMode::Replace && read_only { FindMode::Find } else { mode };
        self.mode = mode;
        show(ui, self.find_row, mode != FindMode::GoToLine)?;
        show(ui, self.replace_row, mode == FindMode::Replace)?;
        show(ui, self.goto_row, mode == FindMode::GoToLine)?;
        show(ui, self.expand, !read_only)?;
        let e = self.expand;
        if let Some(&svg) = crate::tree::children(ui, e).first() {
            ui.set(svg, atoms::SRC, if mode == FindMode::Replace { "rf-down" } else { "rf-right" })?;
        }
        ui.set(e, atoms::CHECKED, mode == FindMode::Replace)?;
        class_if(ui, self.bar, "replace", mode == FindMode::Replace)?;
        class_if(ui, self.bar, "goto", mode == FindMode::GoToLine)
    }
}

/// What the count shows: "3 of 12", "? of 12" (no match selected), "No
/// results", or the error. (language key, English text, text-args)
fn count_text(ui: &mut Ui, bar: &FindBar) -> (Option<&'static str>, String, String) {
    if let Some(e) = &bar.error {
        return (None, e.clone(), String::new());
    }
    let total = code::with_doc(ui, bar.editor, |d| d.find.as_ref().map_or(0, |f| f.matches.len())).unwrap_or(0);
    if total == 0 {
        return (Some("rf.code.no-results"), super::lang::english("rf.code.no-results").into(), String::new());
    }
    let (i, n) = match code::find_position(ui, bar.editor) {
        Some((i, n)) => ((i + 1).to_string(), n),
        None => ("?".into(), total),
    };
    (Some("rf.code.match-of"), format!("{i} of {n}"), format!("i={i};n={n}"))
}

/// `42` or `42:7` (from 1): the line and the column (from 0).
fn parse_line(text: &str) -> Option<(usize, Option<usize>)> {
    let t = text.trim().trim_start_matches(':');
    let (l, c) = t.split_once([':', ',']).map_or((t, None), |(l, c)| (l, Some(c)));
    let line = l.trim().parse::<usize>().ok()?.max(1) - 1;
    let col = c.and_then(|c| c.trim().parse::<usize>().ok()).map(|c| c.max(1) - 1);
    Some((line, col))
}

impl Widgets {
    fn code_bar(&self, editor: NodeId) -> Option<usize> {
        self.code_bars.iter().position(|b| b.editor == editor)
    }

    /// The bar that has the focus (or holds `node`).
    fn code_bar_at(&self, ui: &Ui, node: NodeId) -> Option<usize> {
        self.code_bars.iter().position(|b| b.open && inside(ui, node, b.bar))
    }

    /// The editor sent its find action (`code::FIND_ACTION`).
    pub(crate) fn code_find_action(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let mode = match a.payload.as_str() {
            Some("replace") => FindMode::Replace,
            Some("goto") => FindMode::GoToLine,
            Some("close") => return self.close_find_bar(ui, a.node),
            _ => FindMode::Find,
        };
        self.open_find_bar(ui, a.node, mode)
    }

    /// Open (or switch) the find bar of `editor`. The selection of the
    /// editor fills the find field when it is on one line.
    pub fn open_find_bar(&mut self, ui: &mut Ui, editor: NodeId, mode: FindMode) -> Result<(), Error> {
        let i = match self.code_bar(editor).filter(|&i| ui.context().node(self.code_bars[i].bar).is_some()) {
            Some(i) => i,
            None => {
                self.code_bars.retain(|b| b.editor != editor);
                self.code_bars.push(FindBar::build(ui, editor)?);
                self.code_bars.len() - 1
            }
        };
        self.code_bars[i].show_mode(ui, mode)?;
        let b = &self.code_bars[i];
        let (bar, input, replace, goto) = (b.bar, b.input, b.replace, b.goto);
        show(ui, bar, true)?;
        self.code_bars[i].open = true;
        if mode == FindMode::GoToLine {
            let (n, line) = code::with_doc(ui, editor, |d| (d.line_count(), d.pos(d.primary_sel().head).line)).unwrap_or((1, 0));
            ui.set(goto, atoms::PLACEHOLDER, format!("Go to line 1 to {n} (now {}), line:column", line + 1))?;
            ui.set(goto, atoms::TEXT, "")?;
            ui.focus(Some(goto));
            return Ok(());
        }
        // the selection, when it is on one line, is what to find
        let picked = code::with_doc(ui, editor, |d| {
            let s = d.primary_sel();
            let t = d.slice(s.start(), s.end());
            (!t.is_empty() && !t.contains('\n')).then_some(t)
        })
        .flatten();
        if let Some(t) = picked {
            let t = if self.code_bars[i].options(ui).regex { rf_syntax::regex::escape(&t) } else { t };
            ui.set(input, atoms::TEXT, t)?;
        }
        let query = string(ui, input, atoms::TEXT);
        // Ctrl+H with a query: the replace field gets the keys
        let to = if mode == FindMode::Replace && !query.is_empty() { replace } else { input };
        ui.focus(Some(to));
        let len = string(ui, to, atoms::TEXT).len();
        ui.select_text(to, 0, len);
        self.code_search(ui, i)
    }

    /// Close the bar of `editor`: the matches go and the focus goes back to the text.
    pub fn close_find_bar(&mut self, ui: &mut Ui, editor: NodeId) -> Result<(), Error> {
        let Some(i) = self.code_bar(editor) else { return Ok(()) };
        let b = &mut self.code_bars[i];
        if !b.open {
            return Ok(());
        }
        b.open = false;
        let (bar, had_focus) = (b.bar, ui.focused().is_some_and(|f| inside(ui, f, b.bar)));
        show(ui, bar, false)?;
        let _ = code::find(ui, editor, "", FindOptions::default());
        if had_focus || ui.focused().is_none() {
            ui.focus(Some(editor));
        }
        Ok(())
    }

    /// Search the editor for what the find field holds.
    fn code_search(&mut self, ui: &mut Ui, i: usize) -> Result<(), Error> {
        let b = &self.code_bars[i];
        let (editor, input, options) = (b.editor, b.input, b.options(ui));
        let query = string(ui, input, atoms::TEXT);
        let found = code::find(ui, editor, &query, options);
        let error = found.as_ref().err().map(|e| format!("Bad regex: {e}"));
        class_if(ui, input, "error", error.is_some())?;
        class_if(ui, input, "no-results", matches!(found, Ok(0)) && !query.is_empty())?;
        self.code_bars[i].error = error;
        self.code_count(ui, i)
    }

    /// Show the count of bar `i`.
    fn code_count(&mut self, ui: &mut Ui, i: usize) -> Result<(), Error> {
        let (key, text, args) = count_text(ui, &self.code_bars[i]);
        let count = self.code_bars[i].count;
        if string(ui, count, atoms::TEXT) != text {
            ui.set(count, atoms::TEXT_KEY, key.map_or(Value::Null, Value::from))?;
            ui.set(count, atoms::TEXT_ARGS, args)?;
            ui.set(count, atoms::TEXT, text)?;
        }
        Ok(())
    }

    fn code_step(&mut self, ui: &mut Ui, i: usize, back: bool) -> Result<(), Error> {
        let editor = self.code_bars[i].editor;
        // a query typed but not searched yet (the field was changed by code)
        if code::with_doc(ui, editor, |d| d.find.is_none()).unwrap_or(true) {
            self.code_search(ui, i)?;
        }
        code::find_next(ui, editor, back);
        self.code_count(ui, i)
    }

    fn code_replace(&mut self, ui: &mut Ui, i: usize, all: bool) -> Result<(), Error> {
        let (editor, replace) = (self.code_bars[i].editor, self.code_bars[i].replace);
        let with = string(ui, replace, atoms::TEXT);
        if code::with_doc(ui, editor, |d| d.find.is_none()).unwrap_or(true) {
            self.code_search(ui, i)?;
        }
        if all {
            code::replace_all(ui, editor, &with);
        } else {
            code::replace_next(ui, editor, &with);
        }
        self.code_count(ui, i)
    }

    /// The line field changed (`preview`) or Enter (go and close).
    fn code_goto(&mut self, ui: &mut Ui, i: usize, go: bool) -> Result<(), Error> {
        let b = &self.code_bars[i];
        let (editor, goto) = (b.editor, b.goto);
        if let Some((line, col)) = parse_line(&string(ui, goto, atoms::TEXT)) {
            code::go_to_line(ui, editor, line);
            if let Some(col) = col {
                let at = code::with_doc(ui, editor, |d| {
                    let l = d.pos(d.primary_sel().head).line;
                    d.fit(d.line_start(l) + col.min(d.line(l).len()))
                });
                if let Some(at) = at {
                    code::set_selections(ui, editor, &[(at, at)]);
                }
            }
        }
        if go { self.close_find_bar(ui, editor) } else { Ok(()) }
    }

    /// Flip toggle `t` (0 case, 1 word, 2 regex) and search again.
    fn code_toggle(&mut self, ui: &mut Ui, i: usize, t: usize) -> Result<(), Error> {
        let node = self.code_bars[i].toggles[t];
        let on = !flag(ui, node, atoms::CHECKED);
        ui.set(node, atoms::CHECKED, on)?;
        self.code_search(ui, i)
    }

    /// Actions of the bar's own nodes.
    pub(crate) fn code_find_input(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(i) = self.code_bars.iter().position(|b| inside(ui, a.node, b.bar)) else { return Ok(()) };
        match &*a.name {
            INPUT if a.event == "change" => self.code_search(ui, i),
            GOTO if a.event == "change" => self.code_goto(ui, i, false),
            BUTTON if a.event == "click" => self.code_button(ui, i, a.node),
            // a press on the bar itself: not for the text under it
            _ => Ok(()),
        }
    }

    fn code_button(&mut self, ui: &mut Ui, i: usize, node: NodeId) -> Result<(), Error> {
        let b = &self.code_bars[i];
        if let Some(t) = b.toggles.iter().position(|&n| n == node) {
            return self.code_toggle(ui, i, t);
        }
        if node == b.expand {
            let mode = if b.mode == FindMode::Replace { FindMode::Find } else { FindMode::Replace };
            self.code_bars[i].show_mode(ui, mode)?;
            return Ok(());
        }
        match string(ui, node, atoms::CLASS).as_str() {
            "prev" => self.code_step(ui, i, true),
            "next" => self.code_step(ui, i, false),
            "close" => self.close_find_bar(ui, self.code_bars[i].editor),
            "replace" => self.code_replace(ui, i, false),
            "replace-all" => self.code_replace(ui, i, true),
            _ => Ok(()),
        }
    }

    /// A key while the focus is in a find bar. True if used.
    pub(crate) fn code_bar_key(&mut self, ui: &mut Ui, key: &Key, m: Modifiers) -> bool {
        let Some(focus) = ui.focused() else { return false };
        let Some(i) = self.code_bar_at(ui, focus) else { return false };
        let keys = ui.edit_keys();
        let cmd = if keys == EditKeys::Mac { m.logo } else { m.ctrl || m.logo };
        let b = &self.code_bars[i];
        let (editor, input, replace, goto) = (b.editor, b.input, b.replace, b.goto);
        let r = match (key, keys::command_of(keys, key, m)) {
            (Key::Escape, _) => self.close_find_bar(ui, editor),
            (Key::Enter, _) if focus == goto => self.code_goto(ui, i, true),
            (Key::Enter, _) if focus == replace && cmd && m.alt => self.code_replace(ui, i, true),
            (Key::Enter, _) if focus == replace && !cmd => self.code_replace(ui, i, false),
            (Key::Enter, _) if focus == input && !cmd && !m.alt => self.code_step(ui, i, m.shift),
            (_, Some(CodeCommand::FindNext)) => self.code_step(ui, i, false),
            (_, Some(CodeCommand::FindPrevious)) => self.code_step(ui, i, true),
            (_, Some(CodeCommand::Find)) => self.open_find_bar(ui, editor, FindMode::Find),
            (_, Some(CodeCommand::Replace)) => self.open_find_bar(ui, editor, FindMode::Replace),
            (_, Some(CodeCommand::GoToLine)) => self.open_find_bar(ui, editor, FindMode::GoToLine),
            (Key::Char(c), _) if m.alt && !cmd && !m.ctrl && focus != goto => match c.to_ascii_lowercase() {
                'c' => self.code_toggle(ui, i, 0),
                'w' => self.code_toggle(ui, i, 1),
                'r' => self.code_toggle(ui, i, 2),
                _ => return false,
            },
            _ => return false,
        };
        debug_assert!(r.is_ok(), "find bar key: {r:?}");
        true
    }

    /// Per frame: the counts of the open bars follow the text and the
    /// carets (F3 in the text, an edit, a click on a match). Bars of
    /// editors that are gone go too.
    pub(crate) fn code_bars_frame(&mut self, ui: &mut Ui) -> bool {
        self.code_bars.retain(|b| ui.context().node(b.editor).is_some() && ui.context().node(b.bar).is_some());
        let before = ui.context().paint_version();
        for i in 0..self.code_bars.len() {
            if self.code_bars[i].open {
                let r = self.code_count(ui, i);
                debug_assert!(r.is_ok(), "find bar count: {r:?}");
            }
        }
        ui.context().paint_version() != before
    }

    /// The find bar of `editor`: its nodes, for tests and apps that style
    /// or drive it. None: it was not opened yet.
    pub fn find_bar(&self, editor: NodeId) -> Option<FindBarNodes> {
        let b = &self.code_bars[self.code_bar(editor)?];
        Some(FindBarNodes { bar: b.bar, input: b.input, replace: b.replace, goto: b.goto, count: b.count, open: b.open, mode: b.mode })
    }
}

/// The nodes of a find bar ([`Widgets::find_bar`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FindBarNodes {
    pub bar: NodeId,
    /// The find field, the replace field and the line field.
    pub input: NodeId,
    pub replace: NodeId,
    pub goto: NodeId,
    /// The text with "3 of 12".
    pub count: NodeId,
    pub open: bool,
    pub mode: FindMode,
}

#[cfg(test)]
mod tests {
    use super::parse_line;

    #[test]
    fn line_field() {
        assert_eq!(parse_line("12"), Some((11, None)));
        assert_eq!(parse_line(" 3:7 "), Some((2, Some(6))));
        assert_eq!(parse_line(":5"), Some((4, None)));
        assert_eq!(parse_line("0"), Some((0, None)));
        assert_eq!(parse_line("x"), None);
    }
}
