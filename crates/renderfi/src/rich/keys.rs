//! Input for editable content: the commands (shared by the keys and by
//! `Ui::text_edit`), the keys, the pointer, the input method, the
//! clipboard, and drag and drop.
//!
//! Moves by character and by word use the text of the blocks
//! (`rf_text::words`, which keeps a character and its marks together).
//! Moves by line (Up, Down, Home, End, PageUp, PageDown) use the laid-out
//! text of the block nodes, so they follow wrapped lines; Up and Down go
//! on into the block above or below at the x the caret keeps. Left and
//! Right go back and forth in the text, the other way round in a block
//! whose text runs right to left.

use super::doc::{Block, BlockKind, Doc, Pos, Sel};
use super::{EditInputType as In, Editable, StepKind, TextCommand};
use crate::clipboard::{ClipboardRequest, EditCommand};
use crate::input::{DOUBLE_CLICK_TIME, DRAG_THRESHOLD, Key, Modifiers};
use crate::richtext::Clip;
use crate::{Action, NodeId, Rect, Ui, atoms};
use rf_text::words::{next, next_word, prev, prev_word, word_at};
use rf_text::{Attrs, RichText, TextBlock, TextLayout};
use std::sync::Arc;

/// Which mark a command toggles.
#[derive(Clone, Copy)]
enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
}

impl Mark {
    fn get(self, a: &Attrs) -> bool {
        match self {
            Mark::Bold => a.bold,
            Mark::Italic => a.italic,
            Mark::Underline => a.underline,
            Mark::Strike => a.strike,
            Mark::Code => a.code,
        }
    }

    fn set(self, a: &mut Attrs, on: bool) {
        match self {
            Mark::Bold => a.bold = on,
            Mark::Italic => a.italic = on,
            Mark::Underline => a.underline = on,
            Mark::Strike => a.strike = on,
            Mark::Code => a.code = on,
        }
    }

    fn input(self) -> In {
        match self {
            Mark::Bold => In::FormatBold,
            Mark::Italic => In::FormatItalic,
            Mark::Underline => In::FormatUnderline,
            Mark::Strike => In::FormatStrikeThrough,
            Mark::Code => In::FormatCode,
        }
    }
}

/// A value style a command sets (None: takes it away).
enum StyleValue {
    Color(Option<u32>),
    Background(Option<u32>),
    Size(Option<u32>),
    Family(Option<Arc<str>>),
}

/// `s` as typed text: `\r\n` and `\r` are line breaks, control
/// characters other than line breaks and tabs go.
fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").chars().map(|c| if c == '\r' { '\n' } else { c }).filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect()
}

impl Ui {
    fn rich(&self, host: NodeId) -> &Editable {
        &self.rich.hosts[&host]
    }

    /// The style typing at `p` gives: that of the character before (at the
    /// start of a block: of the first character), without a link that ends
    /// there.
    pub(crate) fn rich_typing_attrs(&self, e: &Editable, p: Pos) -> Attrs {
        if e.plain {
            return Attrs::default();
        }
        let t = &e.doc.blocks[p.block].text;
        let mut a = t.attrs_at(p.offset);
        if a.link.is_some() && (p.offset == 0 || p.offset >= t.len() || t.attrs_at(p.offset + 1).link != a.link) {
            a.link = None;
        }
        a
    }

    // ---- commands -------------------------------------------------------

    /// Run `cmd` on `host` (see [`TextCommand`]).
    pub(crate) fn rich_command(&mut self, host: NodeId, cmd: TextCommand, text: &str, level: u32) -> Vec<Action> {
        let plain = self.rich(host).plain;
        let formats = !matches!(
            cmd,
            TextCommand::InsertText
                | TextCommand::InsertParagraph
                | TextCommand::InsertLineBreak
                | TextCommand::DeleteBackward
                | TextCommand::DeleteForward
                | TextCommand::Undo
                | TextCommand::Redo
                | TextCommand::SelectAll
                | TextCommand::Copy
                | TextCommand::Cut
                | TextCommand::Paste
                | TextCommand::PastePlain
                | TextCommand::SetMarkup
        );
        if plain && formats {
            return Vec::new();
        }
        match cmd {
            TextCommand::InsertText => self.rich_insert(host, text, In::InsertText),
            TextCommand::InsertParagraph => self.rich_enter(host, false),
            TextCommand::InsertLineBreak => self.rich_enter(host, true),
            TextCommand::DeleteBackward => self.rich_delete(host, false, false),
            TextCommand::DeleteForward => self.rich_delete(host, true, false),
            TextCommand::Bold => self.rich_toggle(host, Mark::Bold),
            TextCommand::Italic => self.rich_toggle(host, Mark::Italic),
            TextCommand::Underline => self.rich_toggle(host, Mark::Underline),
            TextCommand::Strikethrough => self.rich_toggle(host, Mark::Strike),
            TextCommand::Code => self.rich_toggle(host, Mark::Code),
            TextCommand::Link => self.rich_link(host, text),
            TextCommand::RemoveFormat => self.rich_restyle(host, In::FormatRemove, None, StepKind::Other, &|a: &mut Attrs| *a = Attrs::default()),
            TextCommand::TextColor | TextCommand::Highlight | TextCommand::FontSize | TextCommand::FontFamily => self.rich_value_style(host, cmd, text),
            TextCommand::Paragraph => self.rich_blocks(host, In::FormatBlock, &mut |_, b: &mut Block| b.kind = BlockKind::Paragraph),
            TextCommand::Heading => {
                let n = level.clamp(1, 6) as u8;
                self.rich_blocks(host, In::FormatBlock, &mut |_, b: &mut Block| {
                    if b.kind.is_list() {
                        b.indent = 0;
                    }
                    b.kind = BlockKind::Heading(n);
                })
            }
            TextCommand::Blockquote => self.rich_toggle_kind(host, BlockKind::Quote, In::FormatBlock),
            TextCommand::BulletList => self.rich_toggle_kind(host, BlockKind::Bullet, In::InsertUnorderedList),
            TextCommand::NumberedList => self.rich_toggle_kind(host, BlockKind::Numbered, In::InsertOrderedList),
            TextCommand::Indent => self.rich_indent(host, true),
            TextCommand::Outdent => self.rich_indent(host, false),
            TextCommand::AlignStart => self.rich_align(host, super::Align::Start, In::FormatJustifyLeft),
            TextCommand::AlignCenter => self.rich_align(host, super::Align::Center, In::FormatJustifyCenter),
            TextCommand::AlignEnd => self.rich_align(host, super::Align::End, In::FormatJustifyRight),
            TextCommand::AlignJustify => self.rich_align(host, super::Align::Justify, In::FormatJustifyFull),
            TextCommand::Undo => self.rich_undo(host, false),
            TextCommand::Redo => self.rich_undo(host, true),
            TextCommand::SelectAll => {
                let end = self.rich(host).doc.end();
                self.rich_select(host, Sel { anchor: Pos::default(), focus: end }, false)
            }
            TextCommand::Copy => {
                self.rich_copy(host);
                Vec::new()
            }
            TextCommand::Cut => {
                if self.rich(host).sel.is_collapsed() {
                    return Vec::new();
                }
                self.rich_copy(host);
                self.rich_delete_selection(host, In::DeleteByCut)
            }
            TextCommand::Paste | TextCommand::PastePlain => {
                self.rich.paste_plain = cmd == TextCommand::PastePlain || plain;
                self.push_clipboard_request(ClipboardRequest::Paste { primary: false, rich: !self.rich.paste_plain });
                Vec::new()
            }
            TextCommand::SetMarkup => {
                let blocks = super::from_markup(text, plain);
                let all = (Pos::default(), self.rich(host).doc.end());
                self.rich_edit(host, In::InsertReplacementText, Some(text), all, StepKind::Other, |doc| {
                    let n = doc.blocks.len();
                    let sp = doc.splice(0, n, blocks);
                    Some((sp, Sel::caret(Pos::default())))
                })
            }
        }
    }

    /// Replace the selection with typed (or inserted) text, in the style
    /// typing gives. A line break makes a new block.
    pub(crate) fn rich_insert(&mut self, host: NodeId, s: &str, input: In) -> Vec<Action> {
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        let s = clean(s);
        if s.is_empty() && a == b {
            return Vec::new();
        }
        let attrs = match &e.typing {
            Some((p, m)) if *p == a && a == b => m.clone(),
            _ => self.rich_typing_attrs(e, a),
        };
        let shape = e.doc.blocks[a.block].clone();
        let frag: Vec<Block> = s
            .split('\n')
            .map(|line| {
                let mut t = RichText::default();
                t.push(line, &attrs);
                shape.with_text(t)
            })
            .collect();
        let typed = s.chars().count() == 1 && frag.len() == 1;
        let kind = if typed { StepKind::Typing } else { StepKind::Other };
        self.rich_edit(host, input, Some(&s), (a, b), kind, move |doc| {
            let (sp, caret) = doc.replace(a, b, &frag);
            Some((sp, Sel::caret(caret)))
        })
    }

    /// Put blocks in place of the selection (a paste, a drop).
    fn rich_insert_blocks(&mut self, host: NodeId, frag: Vec<Block>, input: In, data: Option<&str>) -> Vec<Action> {
        let (a, b) = self.rich(host).sel.ordered();
        if frag.iter().all(|f| f.is_empty()) && frag.len() <= 1 && a == b {
            return Vec::new();
        }
        self.rich_edit(host, input, data, (a, b), StepKind::Other, move |doc| {
            let (sp, caret) = doc.replace(a, b, &frag);
            Some((sp, Sel::caret(caret)))
        })
    }

    /// Enter (a new block) or Shift+Enter (a line break in the block).
    fn rich_enter(&mut self, host: NodeId, line_break: bool) -> Vec<Action> {
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        if line_break && !e.plain {
            // a line break inside the block (a br)
            let attrs = self.rich_typing_attrs(e, a);
            let mut t = RichText::default();
            t.push("\n", &attrs);
            let frag = vec![e.doc.blocks[a.block].with_text(t)];
            return self.rich_insert_blocks(host, frag, In::InsertLineBreak, None);
        }
        let blk = e.doc.blocks[a.block].clone();
        // Enter in an empty list item or quote leaves it (a level out)
        if a == b && blk.is_empty() && (blk.kind.is_list() || blk.kind == BlockKind::Quote) {
            let i = a.block;
            return self.rich_edit(host, In::InsertParagraph, None, (a, b), StepKind::Other, move |doc| {
                let sp = doc.reshape(i, i, &mut |_, b| {
                    if b.kind.is_list() && b.indent > 0 {
                        b.indent -= 1;
                    } else {
                        b.kind = BlockKind::Paragraph;
                        b.indent = 0;
                    }
                });
                Some((sp, Sel::caret(Pos::new(i, 0))))
            });
        }
        // after a heading comes a paragraph
        let at_end = b.offset >= e.doc.blocks[b.block].len();
        let mut next = blk.with_text(RichText::default());
        if matches!(blk.kind, BlockKind::Heading(_)) && at_end {
            next.kind = BlockKind::Paragraph;
        }
        let frag = vec![blk.with_text(RichText::default()), next];
        self.rich_edit(host, In::InsertParagraph, None, (a, b), StepKind::Other, move |doc| {
            let (sp, caret) = doc.replace(a, b, &frag);
            Some((sp, Sel::caret(caret)))
        })
    }

    /// Delete the selection.
    fn rich_delete_selection(&mut self, host: NodeId, input: In) -> Vec<Action> {
        let (a, b) = self.rich(host).sel.ordered();
        if a == b {
            return Vec::new();
        }
        self.rich_edit(host, input, None, (a, b), StepKind::Other, move |doc| {
            let (sp, caret) = doc.replace(a, b, &[]);
            Some((sp, Sel::caret(caret)))
        })
    }

    /// Backspace (`forward`: Delete), by character or by word.
    fn rich_delete(&mut self, host: NodeId, forward: bool, word: bool) -> Vec<Action> {
        let e = self.rich(host);
        let input = match (forward, word) {
            (false, false) => In::DeleteContentBackward,
            (true, false) => In::DeleteContentForward,
            (false, true) => In::DeleteWordBackward,
            (true, true) => In::DeleteWordForward,
        };
        if !e.sel.is_collapsed() {
            return self.rich_delete_selection(host, input);
        }
        let p = e.sel.focus;
        let blk = &e.doc.blocks[p.block];
        if !forward && p.offset == 0 {
            // at the start of a block: a list item, a quote or an indent
            // goes a level out first; else the block joins the one before
            let i = p.block;
            if blk.kind.is_list() || blk.kind == BlockKind::Quote || blk.indent > 0 {
                return self.rich_edit(host, input, None, (p, p), StepKind::Other, move |doc| {
                    let sp = doc.reshape(i, i, &mut |_, b| {
                        if b.kind.is_list() {
                            if b.indent > 0 {
                                b.indent -= 1;
                            } else {
                                b.kind = BlockKind::Paragraph;
                            }
                        } else if b.kind == BlockKind::Quote {
                            b.kind = BlockKind::Paragraph;
                        } else {
                            b.indent -= 1;
                        }
                    });
                    Some((sp, Sel::caret(Pos::new(i, 0))))
                });
            }
            if i == 0 {
                return Vec::new();
            }
            let prev = Pos::new(i - 1, e.doc.blocks[i - 1].len());
            return self.rich_edit(host, input, None, (prev, p), StepKind::Other, move |doc| {
                let (sp, caret) = doc.replace(prev, p, &[]);
                Some((sp, Sel::caret(caret)))
            });
        }
        if forward && p.offset >= blk.len() {
            if p.block + 1 >= e.doc.blocks.len() {
                return Vec::new();
            }
            let next = Pos::new(p.block + 1, 0);
            return self.rich_edit(host, input, None, (p, next), StepKind::Other, move |doc| {
                let (sp, caret) = doc.replace(p, next, &[]);
                Some((sp, Sel::caret(caret)))
            });
        }
        let t = &blk.text.text;
        let other = match (forward, word) {
            (false, false) => prev(t, p.offset),
            (true, false) => next(t, p.offset),
            (false, true) => prev_word(t, p.offset),
            (true, true) => next_word(t, p.offset),
        };
        let (x, y) = (Pos::new(p.block, other.min(p.offset)), Pos::new(p.block, other.max(p.offset)));
        if x == y {
            return Vec::new();
        }
        self.rich_edit(host, input, None, (x, y), StepKind::Delete, move |doc| {
            let (sp, caret) = doc.replace(x, y, &[]);
            Some((sp, Sel::caret(caret)))
        })
    }

    /// Turn a mark on for the selection, or off when all of it has it.
    /// With only a caret: for the next typed text.
    fn rich_toggle(&mut self, host: NodeId, mark: Mark) -> Vec<Action> {
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        if a == b {
            let mut m = match &e.typing {
                Some((p, m)) if *p == a => m.clone(),
                _ => self.rich_typing_attrs(e, a),
            };
            let on = !mark.get(&m);
            mark.set(&mut m, on);
            if let Some(e) = self.rich.hosts.get_mut(&host) {
                e.typing = Some((a, m));
            }
            return Vec::new();
        }
        let on = !mark.get(&e.doc.marks(a, b));
        self.rich_restyle(host, mark.input(), None, StepKind::Other, &move |x: &mut Attrs| mark.set(x, on))
    }

    /// TextColor, Highlight, FontSize and FontFamily: set the value `text`
    /// on the selection (empty: take it away); with only a caret, for the
    /// next typed text. A value that does not parse changes nothing. A
    /// highlight that all the selection has already goes away.
    fn rich_value_style(&mut self, host: NodeId, cmd: TextCommand, text: &str) -> Vec<Action> {
        let text = text.trim();
        let color = || if text.is_empty() { Some(None) } else { rf_core::value::parse_color(text).map(Some) };
        let (input, value) = match cmd {
            TextCommand::TextColor => (In::FormatFontColor, color().map(StyleValue::Color)),
            TextCommand::Highlight => (In::FormatBackColor, color().map(StyleValue::Background)),
            TextCommand::FontSize => (In::FormatFontSize, if text.is_empty() { Some(StyleValue::Size(None)) } else { super::doc::parse_font_size(text).map(|s| StyleValue::Size(Some(s))) }),
            _ => (In::FormatFontName, Some(StyleValue::Family(super::doc::parse_font_family(text)))),
        };
        let Some(mut value) = value else { return Vec::new() };
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        let typing = match &e.typing {
            Some((p, m)) if *p == a && a == b => m.clone(),
            _ if a == b => self.rich_typing_attrs(e, a),
            _ => e.doc.marks(a, b),
        };
        if let StyleValue::Background(Some(c)) = value
            && typing.background == Some(c)
        {
            value = StyleValue::Background(None);
        }
        let apply = move |x: &mut Attrs| match &value {
            StyleValue::Color(c) => x.color = *c,
            StyleValue::Background(c) => x.background = *c,
            StyleValue::Size(s) => x.font_size = *s,
            StyleValue::Family(f) => x.font_family = f.clone(),
        };
        if a == b {
            let mut m = typing;
            apply(&mut m);
            if let Some(e) = self.rich.hosts.get_mut(&host) {
                e.typing = Some((a, m));
            }
            return Vec::new();
        }
        let data = (!text.is_empty()).then_some(text);
        self.rich_restyle(host, input, data, StepKind::Style(input), &apply)
    }

    /// Change the style of the selection with `f` (one undo step; the
    /// selection stays).
    fn rich_restyle(&mut self, host: NodeId, input: In, data: Option<&str>, kind: StepKind, f: &dyn Fn(&mut Attrs)) -> Vec<Action> {
        let sel = self.rich(host).sel;
        let (a, b) = sel.ordered();
        if a == b {
            return Vec::new();
        }
        self.rich_edit(host, input, data, (a, b), kind, move |doc| Some((doc.restyle(a, b, f), sel)))
    }

    /// Make the selection a link (an empty target: no link). With only a
    /// caret, the target is inserted as linked text.
    fn rich_link(&mut self, host: NodeId, target: &str) -> Vec<Action> {
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        let link: Option<Arc<str>> = (!target.is_empty()).then(|| Arc::from(target));
        if a == b {
            let Some(l) = link else { return Vec::new() };
            let mut m = self.rich_typing_attrs(e, a);
            m.link = Some(l);
            let blk = e.doc.blocks[a.block].clone();
            let mut t = RichText::default();
            t.push(target, &m);
            let frag = vec![blk.with_text(t)];
            return self.rich_insert_blocks(host, frag, In::InsertLink, Some(target));
        }
        self.rich_restyle(host, In::InsertLink, Some(target), StepKind::Other, &move |x: &mut Attrs| x.link = link.clone())
    }

    /// Change the blocks of the selection with `f`.
    fn rich_blocks(&mut self, host: NodeId, input: In, f: &mut dyn FnMut(usize, &mut Block)) -> Vec<Action> {
        let sel = self.rich(host).sel;
        let (a, b) = sel.ordered();
        let before: Vec<Block> = self.rich(host).doc.blocks[a.block..=b.block].to_vec();
        let mut changed: Vec<Block> = before.clone();
        for (k, blk) in changed.iter_mut().enumerate() {
            f(a.block + k, blk);
        }
        if changed == before {
            return Vec::new();
        }
        self.rich_edit(host, input, None, (a, b), StepKind::Other, move |doc| Some((doc.splice(a.block, before.len(), changed), sel)))
    }

    /// Make the selected blocks `kind`, or paragraphs when all are.
    fn rich_toggle_kind(&mut self, host: NodeId, kind: BlockKind, input: In) -> Vec<Action> {
        let (a, b) = self.rich(host).sel.ordered();
        let all = self.rich(host).doc.blocks[a.block..=b.block].iter().all(|x| x.kind == kind);
        self.rich_blocks(host, input, &mut |_, x| {
            if all {
                x.kind = BlockKind::Paragraph;
                x.indent = 0;
            } else {
                if !x.kind.is_list() || !kind.is_list() {
                    x.indent = 0;
                }
                x.kind = kind;
            }
        })
    }

    /// Indent or outdent the selected blocks.
    fn rich_indent(&mut self, host: NodeId, inward: bool) -> Vec<Action> {
        let (a, _) = self.rich(host).sel.ordered();
        // a list item goes in only under an item at least as deep before it
        let prev = (a.block > 0).then(|| self.rich(host).doc.blocks[a.block - 1].clone());
        let mut last: Option<Block> = prev;
        let input = if inward { In::FormatIndent } else { In::FormatOutdent };
        self.rich_blocks(host, input, &mut |_, x| {
            if inward {
                if x.kind.is_list() {
                    if last.as_ref().is_some_and(|p| p.kind.is_list() && p.indent >= x.indent) {
                        x.indent += 1;
                    }
                } else if x.indent < 8 {
                    x.indent += 1;
                }
            } else if x.kind.is_list() && x.indent == 0 {
                x.kind = BlockKind::Paragraph;
            } else {
                x.indent = x.indent.saturating_sub(1);
            }
            last = Some(x.clone());
        })
    }

    fn rich_align(&mut self, host: NodeId, align: super::Align, input: In) -> Vec<Action> {
        self.rich_blocks(host, input, &mut |_, x| x.align = align)
    }

    /// Undo or redo the last edit of `host`.
    fn rich_undo(&mut self, host: NodeId, redo: bool) -> Vec<Action> {
        let input = if redo { In::HistoryRedo } else { In::HistoryUndo };
        let e = self.rich(host);
        let has = if redo { !e.history.redo.is_empty() } else { !e.history.undo.is_empty() };
        if !has {
            return Vec::new();
        }
        let sel = e.sel.ordered();
        if !self.rich_allow(host, input, None, sel) {
            return Vec::new();
        }
        let Some(e) = self.rich.hosts.get_mut(&host) else { return Vec::new() };
        let step = if redo { e.history.redo.pop() } else { e.history.undo.pop() };
        let Some(step) = step else { return Vec::new() };
        let (gone, put, sel) = if redo { (step.before.len(), step.after.clone(), step.sel_after) } else { (step.after.len(), step.before.clone(), step.sel_before) };
        let sp = e.doc.splice(step.at, gone, put);
        e.sel = Sel { anchor: e.doc.clamp(sel.anchor), focus: e.doc.clamp(sel.focus) };
        e.history.sealed = true;
        e.typing = None;
        e.goal_x = None;
        e.reveal = true;
        if redo { e.history.undo.push(step) } else { e.history.redo.push(step) }
        self.input.serial += 1;
        self.rich_render(host, &sp);
        self.rich_changed(host, input, true)
    }

    // ---- the clipboard ----------------------------------------------------

    /// The selection for the clipboard: plain text and markup.
    pub(crate) fn rich_clip(&self, host: NodeId) -> Option<Clip> {
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        if a == b {
            return None;
        }
        let blocks = e.doc.slice(a, b);
        let text = blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("\n");
        let html = (!e.plain).then(|| super::to_markup(&blocks));
        Some(Clip { text, html })
    }

    fn rich_copy(&mut self, host: NodeId) {
        if let Some(clip) = self.rich_clip(host) {
            self.push_clipboard_request(ClipboardRequest::Set { primary: false, clip });
        }
    }

    /// Clipboard data for the focused editable node: the markup (HTML) with
    /// its styles, else the text.
    pub(crate) fn rich_paste(&mut self, text: Option<&str>, html: Option<&str>) -> Option<Vec<Action>> {
        let host = self.rich_focused()?;
        let plain = std::mem::take(&mut self.rich.paste_plain) || self.rich(host).plain;
        self.input.serial += 1;
        let frag = match (html, text) {
            (Some(h), _) if !plain => super::from_markup(h, false),
            (_, Some(t)) => self.rich_plain_blocks(host, t),
            (Some(h), None) => self.rich_plain_blocks(host, &super::Doc { blocks: super::from_markup(h, true) }.plain_text()),
            (None, None) => return Some(Vec::new()),
        };
        Some(self.rich_insert_blocks(host, frag, In::InsertFromPaste, text))
    }

    /// Plain text as blocks of the kind of the block at the selection.
    fn rich_plain_blocks(&self, host: NodeId, text: &str) -> Vec<Block> {
        let e = self.rich(host);
        let (a, _) = e.sel.ordered();
        let shape = e.doc.blocks[a.block].clone();
        let attrs = self.rich_typing_attrs(e, a);
        clean(text)
            .split('\n')
            .map(|l| {
                let mut t = RichText::default();
                t.push(l, &attrs);
                shape.with_text(t)
            })
            .collect()
    }

    /// An edit command of the menu or the keys (copy, cut, paste, select
    /// all, undo, redo) for the focused editable node.
    pub(crate) fn rich_edit_command(&mut self, cmd: EditCommand) -> Option<Vec<Action>> {
        let host = self.rich_focused()?;
        let c = match cmd {
            EditCommand::Copy => TextCommand::Copy,
            EditCommand::Cut => TextCommand::Cut,
            EditCommand::Paste => TextCommand::Paste,
            EditCommand::SelectAll => TextCommand::SelectAll,
            EditCommand::Undo => TextCommand::Undo,
            EditCommand::Redo => TextCommand::Redo,
        };
        Some(self.rich_command(host, c, "", 0))
    }

    // ---- where things are -----------------------------------------------

    /// The laid-out text of block `i` of `host`.
    fn rich_layout(&self, host: NodeId, i: usize) -> Option<(NodeId, Arc<TextLayout>)> {
        let n = *self.rich(host).nodes.get(i)?;
        let l = self.frame.layout(n)?;
        Some((n, l.text.clone()?))
    }

    /// The model position under the window point (x, y): in the block
    /// under it, else in the nearest block above or below.
    pub(crate) fn rich_pos_at(&self, host: NodeId, x: f32, y: f32) -> Option<(Pos, bool)> {
        let e = self.rich(host);
        let mut best: Option<(f32, usize, f32, f32)> = None;
        for (i, &n) in e.nodes.iter().enumerate() {
            let Some(l) = self.frame.layout(n) else { continue };
            let (px, py) = self.frame.point_in(&self.ctx, &self.input.scroll, n, x, y);
            let h = l.content.height.max(1.0);
            let d = if py < 0.0 {
                -py
            } else if py > h {
                py - h
            } else {
                0.0
            };
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i, px, py.clamp(0.0, h - 0.5)));
            }
            if d == 0.0 {
                break;
            }
        }
        let (_, i, px, py) = best?;
        let (_, t) = self.rich_layout(host, i)?;
        let (at, up) = t.hit(px, py);
        Some((e.doc.clamp(Pos::new(i, at)), up))
    }

    /// The caret of `p` in its block's layout: (node, block, x, top, height).
    fn rich_caret_at(&self, host: NodeId, p: Pos, upstream: bool) -> Option<(NodeId, TextBlock, f32, f32, f32)> {
        let (n, t) = self.rich_layout(host, p.block)?;
        let b = TextBlock::single(t);
        let (x, top, h) = b.caret_at(p.offset, upstream);
        Some((n, b, x, top, h))
    }

    /// The caret of the focused editable node in window coordinates: for the
    /// candidate window of an input method.
    pub(crate) fn rich_ime_area(&self) -> Option<Rect> {
        let host = self.rich_focused()?;
        let e = self.rich(host);
        let p = e.sel.focus;
        let (n, _, x, top, h) = self.rich_caret_at(host, Pos::new(p.block, p.offset + e.preedit.len()), e.upstream)?;
        Some(self.frame.rect_out(&self.ctx, &self.input.scroll, n, Rect::new(x, top, 2.0, h)))
    }

    /// One line up or down from `p` at the window x `gx`: in the block, or
    /// into the block above or below. Past the first or last line: the
    /// start or end of the content.
    fn rich_line(&self, host: NodeId, p: Pos, upstream: bool, up: bool, gx: Option<f32>) -> (Pos, bool, f32) {
        let e = self.rich(host);
        let Some((n, b, x, top, h)) = self.rich_caret_at(host, p, upstream) else {
            return (if up { Pos::default() } else { e.doc.end() }, false, gx.unwrap_or(0.0));
        };
        let gx = gx.unwrap_or_else(|| self.frame.rect_out(&self.ctx, &self.input.scroll, n, Rect::new(x, top, 0.0, h)).x);
        let local = |node: NodeId| self.frame.point_in(&self.ctx, &self.input.scroll, node, gx, 0.0).0;
        let y = if up { top - 0.5 } else { top + h + 0.5 };
        if y >= 0.0 && y < b.height {
            let (i, u) = b.hit(local(n), y);
            return (Pos::new(p.block, i), u, gx);
        }
        let nb = if up { p.block.checked_sub(1) } else { Some(p.block + 1).filter(|&i| i < e.doc.blocks.len()) };
        let Some(nb) = nb else { return (if up { Pos::new(0, 0) } else { e.doc.end() }, false, gx) };
        let Some((nn, t)) = self.rich_layout(host, nb) else { return (Pos::new(nb, 0), false, gx) };
        let y = if up { (t.height - 0.5).max(0.0) } else { 0.5 };
        let (i, u) = TextBlock::single(t).hit(local(nn), y);
        (Pos::new(nb, i), u, gx)
    }

    /// Home and End: the start or end of the visual line of the caret.
    fn rich_line_edge(&self, host: NodeId, p: Pos, upstream: bool, end: bool) -> (Pos, bool) {
        let Some((_, b, ..)) = self.rich_caret_at(host, p, upstream) else { return (p, false) };
        match b.line_of(p.offset, upstream) {
            Some(ln) if end => (Pos::new(p.block, ln.end), ln.soft),
            Some(ln) => (Pos::new(p.block, ln.start), false),
            None => (p, false),
        }
    }

    /// A step left or right from `p` (by character or word; across blocks).
    fn rich_step(doc: &Doc, p: Pos, forward: bool, word: bool) -> Pos {
        let t = &doc.blocks[p.block].text.text;
        if forward {
            if p.offset >= t.len() {
                return if p.block + 1 < doc.blocks.len() { Pos::new(p.block + 1, 0) } else { p };
            }
            Pos::new(p.block, if word { next_word(t, p.offset) } else { next(t, p.offset) })
        } else {
            if p.offset == 0 {
                return if p.block > 0 { Pos::new(p.block - 1, doc.blocks[p.block - 1].len()) } else { p };
            }
            Pos::new(p.block, if word { prev_word(t, p.offset) } else { prev(t, p.offset) })
        }
    }

    /// The block's text runs right to left (its first line does).
    fn rich_rtl(&self, host: NodeId, block: usize) -> bool {
        if self.rich_layout(host, block).is_some_and(|(_, t)| t.lines.first().is_some_and(|l| l.rtl)) {
            return true;
        }
        // the first strong character of the text (the block's own direction)
        let text = &self.rich(host).doc.blocks[block].text.text;
        let classes: Vec<u8> = text.chars().take(256).map(rf_text::bidi::class).collect();
        rf_text::bidi::first_strong(&classes) == Some(1)
    }

    // ---- keys ---------------------------------------------------------------

    /// A key press while an editable node has the focus.
    pub(crate) fn rich_key(&mut self, key: &Key, mods: Modifiers) -> Vec<Action> {
        let Some(host) = self.rich_focused() else { return Vec::new() };
        let primary = match self.edit_keys() {
            crate::EditKeys::Mac => mods.logo,
            crate::EditKeys::Pc => mods.ctrl || mods.logo,
        };
        let ch = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        // paste as plain text
        if primary && mods.shift && ch == Some('v') {
            return if self.clipboard_keys() { self.rich_command(host, TextCommand::PastePlain, "", 0) } else { Vec::new() };
        }
        let e = self.rich(host);
        let collapsed = e.sel.is_collapsed();
        if let Some(cmd) = self.edit_command_of(key, mods).filter(|_| !(*key == Key::Delete && collapsed)) {
            if cmd.uses_clipboard() && !self.clipboard_keys() {
                return Vec::new();
            }
            return self.rich_edit_command(cmd).unwrap_or_default();
        }
        if primary && !mods.alt && let Some(c) = ch {
            let cmd = match (c, mods.shift) {
                ('b', false) => Some(TextCommand::Bold),
                ('i', false) => Some(TextCommand::Italic),
                ('u', false) => Some(TextCommand::Underline),
                ('e', false) => Some(TextCommand::Code),
                ('x', true) | ('s', true) => Some(TextCommand::Strikethrough),
                ('7', true) => Some(TextCommand::NumberedList),
                ('8', true) => Some(TextCommand::BulletList),
                ('b', true) => Some(TextCommand::Blockquote),
                ('l', true) => Some(TextCommand::AlignStart),
                ('e', true) => Some(TextCommand::AlignCenter),
                ('r', true) => Some(TextCommand::AlignEnd),
                ('j', true) => Some(TextCommand::AlignJustify),
                // Ctrl+K: a link goes; else the app asks for the target (the key action)
                ('k', false) if self.text_format(Some(host)).is_some_and(|f| f.marks.link.is_some()) => Some(TextCommand::Link),
                _ => None,
            };
            if let Some(cmd) = cmd {
                return self.rich_command(host, cmd, "", 0);
            }
        }
        // Ctrl+Alt+1..6: headings, Ctrl+Alt+0: a paragraph
        if primary && mods.alt && let Some(d) = ch.and_then(|c| c.to_digit(10)) {
            return match d {
                0 => self.rich_command(host, TextCommand::Paragraph, "", 0),
                1..=6 => self.rich_command(host, TextCommand::Heading, "", d),
                _ => Vec::new(),
            };
        }
        let word = mods.ctrl || mods.alt;
        match key {
            Key::Enter => return self.rich_enter(host, mods.shift),
            Key::Backspace => return self.rich_delete(host, false, word),
            Key::Delete => return self.rich_delete(host, true, word),
            Key::Tab => {
                let (a, _) = e.sel.ordered();
                if e.doc.blocks[a.block].kind.is_list() && !e.plain {
                    return self.rich_indent(host, !mods.shift);
                }
                // elsewhere Tab moves the focus on, as in a browser
                self.focus_step(!mods.shift);
                return Vec::new();
            }
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown => {}
            _ => return self.rich_key_action(host, key, mods),
        }
        if matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End) {
            self.fresh_layout();
        }
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        let (mut focus, mut upstream, mut goal) = (e.sel.focus, false, None);
        match key {
            Key::Left | Key::Right => {
                let rtl = self.rich_rtl(host, e.sel.focus.block);
                let forward = (*key == Key::Right) != rtl;
                if !e.sel.is_collapsed() && !mods.shift {
                    focus = if forward { b } else { a };
                } else {
                    focus = Self::rich_step(&e.doc, e.sel.focus, forward, word);
                }
            }
            Key::Home | Key::End if mods.ctrl || (primary && matches!(self.edit_keys(), crate::EditKeys::Mac)) => {
                focus = if *key == Key::Home { Pos::default() } else { e.doc.end() };
            }
            Key::Home | Key::End => {
                (focus, upstream) = self.rich_line_edge(host, e.sel.focus, e.upstream, *key == Key::End);
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let up = matches!(key, Key::Up | Key::PageUp);
                // a page: as many lines as fit in the view
                let lines = if matches!(key, Key::PageUp | Key::PageDown) {
                    let view = self.viewport.1.max(1.0);
                    let lh = self.rich_caret_at(host, e.sel.focus, e.upstream).map_or(16.0, |c| c.4.max(1.0));
                    ((view / lh) as usize).saturating_sub(1).max(1)
                } else {
                    1
                };
                let (mut p, mut u, mut g) = (e.sel.focus, e.upstream, e.goal_x);
                for _ in 0..lines {
                    let (np, nu, ng) = self.rich_line(host, p, u, up, g);
                    if np == p {
                        break;
                    }
                    (p, u, g) = (np, nu, Some(ng));
                }
                (focus, upstream, goal) = (p, u, g);
            }
            _ => {}
        }
        let anchor = if mods.shift { e.sel.anchor } else { focus };
        let keep = goal.is_some();
        let out = self.rich_select(host, Sel { anchor, focus }, keep);
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.upstream = upstream;
            if keep {
                e.goal_x = goal;
            }
        }
        self.rich_show();
        out
    }

    /// A key the editor does not use: the `on-key` action, as for any
    /// focused node.
    fn rich_key_action(&self, host: NodeId, key: &Key, mods: Modifiers) -> Vec<Action> {
        let Some((node, name)) = self.find_handler(host, atoms::ON_KEY) else { return Vec::new() };
        let (x, y) = self.input.pointer.unwrap_or((0.0, 0.0));
        vec![Action { name, event: "key", node, target: host, x, y, key: Some(key.clone()), mods, ..Default::default() }]
    }

    /// Typed text for the focused editable node (the commit of an input
    /// method is insertCompositionText).
    pub(crate) fn rich_text(&mut self, s: &str) -> Option<Vec<Action>> {
        let host = self.rich_focused()?;
        let composed = self.rich.hosts.get_mut(&host).is_some_and(|e| std::mem::take(&mut e.composed));
        Some(self.rich_insert(host, s, if composed { In::InsertCompositionText } else { In::InsertText }))
    }

    /// The IME composition for the focused editable node: shown at the
    /// caret, underlined, until the input method commits it.
    pub(crate) fn rich_preedit(&mut self, text: String) -> bool {
        let Some(host) = self.rich_focused() else { return false };
        if self.rich(host).preedit == text {
            return true;
        }
        // a composition replaces the selection
        if !text.is_empty() && self.rich(host).preedit.is_empty() && !self.rich(host).sel.is_collapsed() {
            let out = self.rich_delete_selection(host, In::DeleteContentBackward);
            self.input.pending.extend(out);
        }
        let Some(e) = self.rich.hosts.get_mut(&host) else { return true };
        e.composed = text.is_empty() && !e.preedit.is_empty();
        e.preedit = text;
        e.reveal = true;
        let b = e.sel.focus.block;
        self.rich_refill(host, b);
        self.rich_placeholder(host);
        self.rich_show();
        true
    }

    /// The input method finished its composition (`Input::ImeFinish`): it
    /// stays as typed text.
    pub(crate) fn rich_finish_preedit(&mut self) -> Vec<Action> {
        match self.rich_focused() {
            Some(host) => self.rich_commit_preedit(host),
            None => Vec::new(),
        }
    }

    /// The composition of `host` becomes typed text (insertCompositionText),
    /// as on the web when the input method finishes, the focus goes or a
    /// press moves the caret.
    pub(crate) fn rich_commit_preedit(&mut self, host: NodeId) -> Vec<Action> {
        let Some(e) = self.rich.hosts.get_mut(&host) else { return Vec::new() };
        let text = std::mem::take(&mut e.preedit);
        if text.is_empty() {
            return Vec::new();
        }
        e.composed = false;
        let b = e.sel.focus.block;
        self.rich_refill(host, b);
        self.rich_insert(host, &text, In::InsertCompositionText)
    }

    // ---- the pointer ------------------------------------------------------

    /// The primary button went down on `hit`: in an editable node, place
    /// the caret, select a word (double click) or a block (triple click),
    /// extend the selection (Shift), or get ready to drag the selection.
    /// False when `hit` is not in an editable node.
    pub(crate) fn rich_pointer_down(&mut self, hit: Option<NodeId>, x: f32, y: f32, mods: Modifiers) -> bool {
        let Some(host) = hit.and_then(|h| self.rich_host_of(h)) else { return false };
        if self.input.focused != Some(host) {
            self.focus(Some(host));
        }
        if !self.rich(host).preedit.is_empty() {
            // the composition stays; the input method drops its own
            let out = self.rich_commit_preedit(host);
            self.input.pending.extend(out);
            self.input.ime_reset = true;
        }
        let Some((p, upstream)) = self.rich_pos_at(host, x, y) else { return true };
        let now = self.now();
        let clicks = match self.input.text_clicks {
            Some((m, c, t, (px, py))) if m == host && now - t <= DOUBLE_CLICK_TIME && (x - px).hypot(y - py) <= DRAG_THRESHOLD => c % 3 + 1,
            _ => 1,
        };
        self.input.text_clicks = Some((host, clicks, now, (x, y)));
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        if clicks == 1 && !mods.shift && a != b && a <= p && p <= b {
            // a press in the selection: a drag moves it, a click puts the caret here
            let e = self.rich.hosts.get_mut(&host).unwrap();
            e.drag_move = Some((x, y));
            e.drop_at = Some(p);
            e.dragging = false;
            return true;
        }
        let range = match clicks {
            2 => {
                let (s, t) = word_at(&e.doc.blocks[p.block].text.text, p.offset);
                (Pos::new(p.block, s), Pos::new(p.block, t))
            }
            3 => (Pos::new(p.block, 0), Pos::new(p.block, e.doc.blocks[p.block].len())),
            _ => (p, p),
        };
        let sel = if mods.shift && clicks == 1 { Sel { anchor: e.sel.anchor, focus: p } } else { Sel { anchor: range.0, focus: range.1 } };
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.dragging = true;
            e.unit = clicks as u8;
            e.unit_range = range;
            e.drag_move = None;
        }
        let out = self.rich_select(host, sel, false);
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.upstream = upstream && clicks == 1;
        }
        self.rich_show();
        self.input.pending.extend(out);
        true
    }

    /// The pointer moved with the button down: extend the selection (by
    /// the unit of the press), or follow a drag of the selection.
    pub(crate) fn rich_drag(&mut self, x: f32, y: f32) {
        let Some(host) = self.rich_focused() else { return };
        let e = self.rich(host);
        if let Some((sx, sy)) = e.drag_move {
            if (x - sx).hypot(y - sy) > DRAG_THRESHOLD
                && let Some((p, _)) = self.rich_pos_at(host, x, y)
                && let Some(e) = self.rich.hosts.get_mut(&host)
            {
                e.drop_at = Some(p);
                e.dragging = true;
            }
            return;
        }
        if !e.dragging {
            return;
        }
        let Some((p, upstream)) = self.rich_pos_at(host, x, y) else { return };
        let e = self.rich(host);
        let (r0, r1) = e.unit_range;
        let sel = match e.unit {
            2 => {
                let (s, t) = word_at(&e.doc.blocks[p.block].text.text, p.offset);
                if p < r0 { Sel { anchor: r1, focus: Pos::new(p.block, s) } } else { Sel { anchor: r0, focus: Pos::new(p.block, t).max(r1) } }
            }
            3 => {
                if p < r0 { Sel { anchor: r1, focus: Pos::new(p.block, 0) } } else { Sel { anchor: r0, focus: Pos::new(p.block, e.doc.blocks[p.block].len()).max(r1) } }
            }
            _ => Sel { anchor: e.sel.anchor, focus: p },
        };
        let out = self.rich_select(host, sel, false);
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.upstream = upstream && e.unit == 1;
        }
        self.input.pending.extend(out);
    }

    /// The button went up: end a drag; a drag of the selection moves the
    /// selected content to where it was let go.
    pub(crate) fn rich_pointer_up(&mut self) {
        let Some(host) = self.rich_focused() else { return };
        let Some(e) = self.rich.hosts.get_mut(&host) else { return };
        let moving = e.drag_move.take();
        let dragged = std::mem::replace(&mut e.dragging, false);
        let at = e.drop_at.take();
        let (Some(_), Some(p)) = (moving, at) else { return };
        let (a, b) = e.sel.ordered();
        if !dragged || (a <= p && p <= b) {
            // a click in the selection
            let out = self.rich_select(host, Sel::caret(p), false);
            self.input.pending.extend(out);
            return;
        }
        let frag = e.doc.slice(a, b);
        let out = self.rich_delete_selection(host, In::DeleteByDrag);
        self.input.pending.extend(out);
        // where `p` is after the selection went
        let q = if p < a {
            p
        } else if p.block == b.block {
            Pos::new(a.block, a.offset + (p.offset - b.offset))
        } else {
            Pos::new(p.block - (b.block - a.block), p.offset)
        };
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.sel = Sel::caret(e.doc.clamp(q));
        }
        let out = self.rich_insert_blocks(host, frag, In::InsertFromDrop, None);
        self.input.pending.extend(out);
    }

    /// Text dropped from another app onto an editable node.
    pub(crate) fn rich_drop(&mut self, x: f32, y: f32, mime: &str, data: &[u8]) -> Option<Vec<Action>> {
        let is_text = mime.starts_with("text/plain") || mime.starts_with("text/html") || mime == "text";
        if !is_text {
            return None;
        }
        let host = self.hit_test(x, y).and_then(|h| self.rich_host_of(h))?;
        let s = String::from_utf8_lossy(data).to_string();
        if self.input.focused != Some(host) {
            self.focus(Some(host));
        }
        let (p, _) = self.rich_pos_at(host, x, y)?;
        if let Some(e) = self.rich.hosts.get_mut(&host) {
            e.sel = Sel::caret(p);
        }
        let plain = self.rich(host).plain;
        let frag = if mime.starts_with("text/html") && !plain { super::from_markup(&s, false) } else { self.rich_plain_blocks(host, &s) };
        Some(self.rich_insert_blocks(host, frag, In::InsertFromDrop, Some(&s)))
    }

    /// A click on a link in editable content places the caret; it does not
    /// follow the link (as in browsers): its action goes.
    pub(crate) fn rich_filter_actions(&self, out: &mut Vec<Action>) {
        if self.rich.hosts.is_empty() {
            return;
        }
        out.retain(|a| !(a.event == "click" && &*a.name == "link" && self.rich_host_of(a.node).is_some()));
    }

    /// The selected text of the focused editable node (for the primary
    /// selection and `Ui::selected_text`).
    pub(crate) fn rich_selected_text(&self) -> Option<String> {
        let host = self.rich_focused()?;
        let e = self.rich(host);
        let (a, b) = e.sel.ordered();
        (a != b).then(|| e.doc.slice_text(a, b))
    }

    /// Scroll the caret of the focused editable node into view (after a
    /// move or an edit; called before painting).
    pub(crate) fn rich_reveal(&mut self) {
        let Some(host) = self.rich_focused() else { return };
        let Some(e) = self.rich.hosts.get_mut(&host) else { return };
        if !std::mem::take(&mut e.reveal) {
            return;
        }
        let block = e.sel.focus.block;
        if let Some(&n) = e.nodes.get(block) {
            self.scroll_into_view(n, crate::scroll::ScrollIntoView::default());
        }
    }
}
